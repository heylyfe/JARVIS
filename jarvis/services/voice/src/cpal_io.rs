use crate::audio::{AudioData, CancellationToken};
use crate::error::{VoiceError, VoiceResult};
use crate::io::{AudioDeviceInfo, AudioInput, AudioOutput};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Data, Device, ErrorKind, Host, Sample, SampleFormat, Stream, StreamConfig, I24, U24};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct CpalAudioInput;

#[derive(Clone, Debug, Default)]
pub struct CpalAudioOutput;

impl CpalAudioInput {
    /// Checks that a default microphone can be opened before the host starts.
    /// ALSA always names a "default" device, so asking for its configuration is
    /// what tells us whether a real capture device is present.
    pub fn check_available(&self) -> VoiceResult<()> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or_else(|| {
            VoiceError::AudioInput("no default input device is available".to_string())
        })?;
        device
            .default_input_config()
            .map(|_| ())
            .map_err(|error| VoiceError::AudioInput(error.to_string()))
    }
}

impl CpalAudioOutput {
    /// Checks that a default speaker or headphones can be opened.
    pub fn check_available(&self) -> VoiceResult<()> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or_else(|| {
            VoiceError::AudioOutput("no default output device is available".to_string())
        })?;
        device
            .default_output_config()
            .map(|_| ())
            .map_err(|error| VoiceError::AudioOutput(error.to_string()))
    }
}

enum CaptureMessage {
    Audio(AudioData),
}

/// Sends a device error on its own channel, so a full audio queue never drops
/// the real fault. The channel is unbounded; this only runs on an error.
fn report_capture_error(
    sender: &mpsc::Sender<String>,
    stream_cancel: &CancellationToken,
    message: String,
) {
    let _ = sender.send(message);
    stream_cancel.cancel();
}

/// Full silent output callbacks kept after the last sample, so dropping the
/// stream does not cut the last words still sitting in the device buffer.
const TRAILING_SILENT_CALLBACKS: u8 = 2;

struct PlaybackState {
    samples: Vec<f32>,
    position: usize,
    finished: bool,
    trailing: u8,
}

impl PlaybackState {
    fn new(samples: Vec<f32>) -> Self {
        Self {
            samples,
            position: 0,
            finished: false,
            trailing: TRAILING_SILENT_CALLBACKS,
        }
    }
}

/// Fills one interleaved output buffer from the mono samples. After the last
/// sample has been written, later callbacks count down the silent tail before
/// reporting finished.
fn fill_playback(state: &mut PlaybackState, channels: usize, frames: usize) -> Vec<f32> {
    let channels = channels.max(1);
    let mut interleaved = vec![0.0; frames * channels];
    let had_samples = state.position < state.samples.len();
    for frame in 0..frames {
        let sample = state
            .samples
            .get(state.position)
            .copied()
            .unwrap_or(0.0);
        if state.position < state.samples.len() {
            state.position += 1;
        }
        for channel in 0..channels {
            interleaved[frame * channels + channel] = sample;
        }
    }
    if state.position >= state.samples.len() && !state.finished && !had_samples {
        state.trailing = state.trailing.saturating_sub(1);
        if state.trailing == 0 {
            state.finished = true;
        }
    }
    interleaved
}

impl AudioInput for CpalAudioInput {
    fn name(&self) -> &str {
        "cpal-input"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        let host = cpal::default_host();
        let default_id = host
            .default_input_device()
            .and_then(|device| device.id().ok())
            .map(|id| id.to_string());
        let devices = host
            .input_devices()
            .map_err(|error| VoiceError::AudioInput(error.to_string()))?;
        let mut result = Vec::new();
        for device in devices {
            let mut info = device_info(&device).map_err(VoiceError::AudioInput)?;
            info.is_default = default_id.as_deref() == Some(info.id.as_str());
            result.push(info);
        }
        Ok(result)
    }

    fn capture(
        &self,
        device_id: Option<&str>,
        target_sample_rate: u32,
        cancel: &CancellationToken,
        on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        cancel.check()?;
        let host = cpal::default_host();
        let device = select_input(&host, device_id)?;
        let supported = device
            .default_input_config()
            .map_err(|error| VoiceError::AudioInput(error.to_string()))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.config();
        let (sender, receiver) = mpsc::sync_channel::<CaptureMessage>(CAPTURE_QUEUE_CAPACITY);
        let (error_sender, error_receiver) = mpsc::channel::<String>();
        let dropped = Arc::new(AtomicUsize::new(0));
        let stream_cancel = CancellationToken::new();
        let stream = build_input_stream(
            &device,
            &config,
            sample_format,
            sender,
            error_sender,
            Arc::clone(&dropped),
            stream_cancel.clone(),
        )?;
        stream
            .play()
            .map_err(|error| VoiceError::AudioInput(error.to_string()))?;
        let result = capture_loop(
            &receiver,
            &error_receiver,
            &dropped,
            target_sample_rate,
            cancel,
            &stream_cancel,
            on_audio,
        );
        drop(stream);
        result
    }
}

/// Buffers queued between the audio callback and the capture loop. The loop
/// normally drains a buffer every few milliseconds; this covers a short CPU
/// stall without dropping speech.
const CAPTURE_QUEUE_CAPACITY: usize = 64;

fn capture_loop(
    receiver: &Receiver<CaptureMessage>,
    error_receiver: &Receiver<String>,
    dropped: &AtomicUsize,
    target_sample_rate: u32,
    cancel: &CancellationToken,
    stream_cancel: &CancellationToken,
    on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
) -> VoiceResult<()> {
    loop {
        if cancel.is_cancelled() {
            return Err(VoiceError::Cancelled);
        }
        if let Ok(message) = error_receiver.try_recv() {
            return Err(VoiceError::AudioInput(message));
        }
        if stream_cancel.is_cancelled() {
            // The callback sends its error before cancelling; prefer the real
            // device error over the generic stopped text.
            return Err(VoiceError::AudioInput(
                error_receiver
                    .try_recv()
                    .unwrap_or_else(|_| "capture stream stopped".to_string()),
            ));
        }
        if dropped.swap(0, Ordering::AcqRel) > 0 {
            // The input callback drops a new buffer when this bounded queue
            // is full. That can follow a CPU stall or a device burst. Keep
            // the session and carry on with the queued audio.
        }
        match receiver.recv_timeout(Duration::from_millis(20)) {
            Ok(CaptureMessage::Audio(audio)) => {
                let converted = audio.resampled(target_sample_rate)?;
                on_audio(converted)?;
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Ok(message) = error_receiver.try_recv() {
                    return Err(VoiceError::AudioInput(message));
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if cancel.is_cancelled() {
                    return Err(VoiceError::Cancelled);
                }
                if let Ok(message) = error_receiver.try_recv() {
                    return Err(VoiceError::AudioInput(message));
                }
                return Err(VoiceError::AudioInput(
                    "capture stream disconnected".to_string(),
                ));
            }
        }
    }
}

impl AudioOutput for CpalAudioOutput {
    fn name(&self) -> &str {
        "cpal-output"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        let host = cpal::default_host();
        let default_id = host
            .default_output_device()
            .and_then(|device| device.id().ok())
            .map(|id| id.to_string());
        let devices = host
            .output_devices()
            .map_err(|error| VoiceError::AudioOutput(error.to_string()))?;
        let mut result = Vec::new();
        for device in devices {
            let mut info = device_info(&device).map_err(VoiceError::AudioOutput)?;
            info.is_default = default_id.as_deref() == Some(info.id.as_str());
            result.push(info);
        }
        Ok(result)
    }

    fn play(
        &self,
        device_id: Option<&str>,
        audio: AudioData,
        cancel: &CancellationToken,
    ) -> VoiceResult<()> {
        cancel.check()?;
        audio.validate()?;
        if audio.samples.is_empty() {
            return Err(VoiceError::AudioOutput(
                "cannot play empty audio".to_string(),
            ));
        }
        let host = cpal::default_host();
        let device = select_output(&host, device_id)?;
        let supported = device
            .default_output_config()
            .map_err(|error| VoiceError::AudioOutput(error.to_string()))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.config();
        let converted = audio.resampled(config.sample_rate)?;
        let state = Arc::new(Mutex::new(PlaybackState::new(converted.to_mono())));
        let stream_cancel = CancellationToken::new();
        let (error_sender, error_receiver) = mpsc::channel();
        let stream = build_output_stream(
            &device,
            &config,
            sample_format,
            Arc::clone(&state),
            error_sender,
            stream_cancel.clone(),
        )?;
        stream
            .play()
            .map_err(|error| VoiceError::AudioOutput(error.to_string()))?;
        let result = loop {
            if cancel.is_cancelled() {
                break Err(VoiceError::Cancelled);
            }
            if let Ok(message) = error_receiver.try_recv() {
                break Err(VoiceError::AudioOutput(message));
            }
            if stream_cancel.is_cancelled() {
                break Err(VoiceError::AudioOutput(
                    "playback stream stopped".to_string(),
                ));
            }
            if state.lock().expect("playback state lock").finished {
                break Ok(());
            }
            thread::sleep(Duration::from_millis(5));
        };
        drop(stream);
        result
    }
}

fn device_info(device: &Device) -> Result<AudioDeviceInfo, String> {
    let id = device
        .id()
        .map_err(|error| error.to_string())?
        .to_string();
    let name = device
        .description()
        .map_err(|error| error.to_string())?
        .name()
        .to_string();
    Ok(AudioDeviceInfo {
        id,
        name,
        is_default: false,
    })
}

fn select_input(host: &Host, device_id: Option<&str>) -> VoiceResult<Device> {
    match device_id {
        Some(selector) => {
            let mut name_match = None;
            for device in host
                .input_devices()
                .map_err(|error| VoiceError::AudioInput(error.to_string()))?
            {
                let Ok(info) = device_info(&device) else {
                    continue;
                };
                if info.id == selector {
                    return Ok(device);
                }
                if name_match.is_none() && info.name == selector {
                    name_match = Some(device);
                }
            }
            name_match.ok_or_else(|| {
                VoiceError::AudioInput(format!("input device not found: {selector}"))
            })
        }
        None => host.default_input_device().ok_or_else(|| {
            VoiceError::AudioInput("no default input device is available".to_string())
        }),
    }
}

fn select_output(host: &Host, device_id: Option<&str>) -> VoiceResult<Device> {
    match device_id {
        Some(selector) => {
            let mut name_match = None;
            for device in host
                .output_devices()
                .map_err(|error| VoiceError::AudioOutput(error.to_string()))?
            {
                let Ok(info) = device_info(&device) else {
                    continue;
                };
                if info.id == selector {
                    return Ok(device);
                }
                if name_match.is_none() && info.name == selector {
                    name_match = Some(device);
                }
            }
            name_match.ok_or_else(|| {
                VoiceError::AudioOutput(format!("output device not found: {selector}"))
            })
        }
        None => host.default_output_device().ok_or_else(|| {
            VoiceError::AudioOutput("no default output device is available".to_string())
        }),
    }
}

fn build_input_stream(
    device: &Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    sender: SyncSender<CaptureMessage>,
    error_sender: mpsc::Sender<String>,
    dropped: Arc<AtomicUsize>,
    stream_cancel: CancellationToken,
) -> VoiceResult<Stream> {
    ensure_input_format(sample_format)?;
    let data_error_sender = error_sender.clone();
    let stream_config = *config;
    let data_cancel = stream_cancel.clone();
    let error_cancel = stream_cancel;
    device
        .build_input_stream_raw(
            stream_config,
            sample_format,
            move |data, _| {
                match data_to_f32(data) {
                    Ok(samples) => {
                        let audio = AudioData {
                            samples,
                            sample_rate: stream_config.sample_rate,
                            channels: stream_config.channels,
                        };
                        if sender.try_send(CaptureMessage::Audio(audio)).is_err() {
                            dropped.fetch_add(1, Ordering::AcqRel);
                        }
                    }
                    Err(error) => {
                        report_capture_error(
                            &data_error_sender,
                            &data_cancel,
                            error.to_string(),
                        );
                    }
                }
            },
            move |error| {
                if !stops_stream(error.kind()) {
                    return;
                }
                report_capture_error(&error_sender, &error_cancel, error.to_string());
            },
            Some(Duration::from_secs(5)),
        )
        .map_err(|error| VoiceError::AudioInput(error.to_string()))
}

fn build_output_stream(
    device: &Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    state: Arc<Mutex<PlaybackState>>,
    error_sender: mpsc::Sender<String>,
    stream_cancel: CancellationToken,
) -> VoiceResult<Stream> {
    ensure_output_format(sample_format)?;
    let stream_config = *config;
    let data_error_sender = error_sender.clone();
    let data_cancel = stream_cancel.clone();
    let error_cancel = stream_cancel;
    device
        .build_output_stream_raw(
            stream_config,
            sample_format,
            move |data, _| {
                let channels = (stream_config.channels as usize).max(1);
                let frames = data.len() / channels;
                let interleaved = match state.try_lock() {
                    Ok(mut state) => fill_playback(&mut state, channels, frames),
                    Err(_) => vec![0.0; frames * channels],
                };
                if let Err(error) = fill_data(data, &interleaved) {
                    let _ = data_error_sender.send(error.to_string());
                    data_cancel.cancel();
                }
            },
            move |error| {
                if !stops_stream(error.kind()) {
                    return;
                }
                let _ = error_sender.send(error.to_string());
                error_cancel.cancel();
            },
            Some(Duration::from_secs(5)),
        )
        .map_err(|error| VoiceError::AudioOutput(error.to_string()))
}

/// False for a report that the stream outlives: a short glitch when the PC is
/// busy, no real-time priority, or Windows moving it to another device.
fn stops_stream(error: ErrorKind) -> bool {
    !matches!(
        error,
        ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged
    )
}

fn ensure_input_format(format: SampleFormat) -> VoiceResult<()> {
    match format {
        SampleFormat::I8
        | SampleFormat::I16
        | SampleFormat::I24
        | SampleFormat::I32
        | SampleFormat::I64
        | SampleFormat::U8
        | SampleFormat::U16
        | SampleFormat::U24
        | SampleFormat::U32
        | SampleFormat::U64
        | SampleFormat::F32
        | SampleFormat::F64 => Ok(()),
        other => Err(VoiceError::AudioInput(format!(
            "unsupported capture sample format {other:?}"
        ))),
    }
}

fn ensure_output_format(format: SampleFormat) -> VoiceResult<()> {
    match format {
        SampleFormat::I8
        | SampleFormat::I16
        | SampleFormat::I24
        | SampleFormat::I32
        | SampleFormat::I64
        | SampleFormat::U8
        | SampleFormat::U16
        | SampleFormat::U24
        | SampleFormat::U32
        | SampleFormat::U64
        | SampleFormat::F32
        | SampleFormat::F64 => Ok(()),
        other => Err(VoiceError::AudioOutput(format!(
            "unsupported playback sample format {other:?}"
        ))),
    }
}

fn data_to_f32(data: &Data) -> VoiceResult<Vec<f32>> {
    macro_rules! signed {
        ($type:ty, $scale:expr) => {
            data.as_slice::<$type>()
                .expect("sample format checked")
                .iter()
                .map(|sample| *sample as f32 / $scale)
                .collect()
        };
    }
    macro_rules! unsigned {
        ($type:ty, $midpoint:expr) => {
            data.as_slice::<$type>()
                .expect("sample format checked")
                .iter()
                .map(|sample| (*sample as f32 - $midpoint) / $midpoint)
                .collect()
        };
    }
    let samples = match data.sample_format() {
        SampleFormat::I8 => signed!(i8, 128.0),
        SampleFormat::I16 => signed!(i16, 32_768.0),
        SampleFormat::I24 => data
            .as_slice::<I24>()
            .expect("sample format checked")
            .iter()
            .map(|sample| sample.to_sample::<f32>())
            .collect(),
        SampleFormat::I32 => signed!(i32, 2_147_483_648.0),
        SampleFormat::I64 => signed!(i64, 9_223_372_036_854_775_808.0),
        SampleFormat::U8 => unsigned!(u8, 128.0),
        SampleFormat::U16 => unsigned!(u16, 32_768.0),
        SampleFormat::U24 => data
            .as_slice::<U24>()
            .expect("sample format checked")
            .iter()
            .map(|sample| sample.to_sample::<f32>())
            .collect(),
        SampleFormat::U32 => unsigned!(u32, 2_147_483_648.0),
        SampleFormat::U64 => unsigned!(u64, 9_223_372_036_854_775_808.0),
        SampleFormat::F32 => data
            .as_slice::<f32>()
            .expect("sample format checked")
            .to_vec(),
        SampleFormat::F64 => data
            .as_slice::<f64>()
            .expect("sample format checked")
            .iter()
            .map(|sample| *sample as f32)
            .collect(),
        other => {
            return Err(VoiceError::AudioInput(format!(
                "unsupported capture sample format {other:?}"
            )));
        }
    };
    Ok(samples)
}

fn fill_data(data: &mut Data, samples: &[f32]) -> VoiceResult<()> {
    macro_rules! signed {
        ($type:ty, $scale:expr) => {
            for (output, sample) in data
                .as_slice_mut::<$type>()
                .expect("sample format checked")
                .iter_mut()
                .zip(samples)
            {
                *output = (sample.clamp(-1.0, 1.0) * $scale) as $type;
            }
        };
    }
    macro_rules! unsigned {
        ($type:ty, $midpoint:expr) => {
            for (output, sample) in data
                .as_slice_mut::<$type>()
                .expect("sample format checked")
                .iter_mut()
                .zip(samples)
            {
                *output = ((sample.clamp(-1.0, 1.0) + 1.0) * $midpoint) as $type;
            }
        };
    }
    match data.sample_format() {
        SampleFormat::I8 => signed!(i8, 127.0),
        SampleFormat::I16 => signed!(i16, 32_767.0),
        SampleFormat::I24 => data
            .as_slice_mut::<I24>()
            .expect("sample format checked")
            .iter_mut()
            .zip(samples)
            .for_each(|(output, sample)| {
                *output = sample.clamp(-1.0, 1.0).to_sample::<I24>();
            }),
        SampleFormat::I32 => signed!(i32, 2_147_483_647.0),
        SampleFormat::I64 => signed!(i64, 9_223_372_036_854_775_807.0),
        SampleFormat::U8 => unsigned!(u8, 127.5),
        SampleFormat::U16 => unsigned!(u16, 32_767.5),
        SampleFormat::U24 => data
            .as_slice_mut::<U24>()
            .expect("sample format checked")
            .iter_mut()
            .zip(samples)
            .for_each(|(output, sample)| {
                *output = sample.clamp(-1.0, 1.0).to_sample::<U24>();
            }),
        SampleFormat::U32 => unsigned!(u32, 2_147_483_647.5),
        SampleFormat::U64 => unsigned!(u64, 9_223_372_036_854_775_807.5),
        SampleFormat::F32 => data
            .as_slice_mut::<f32>()
            .expect("sample format checked")
            .iter_mut()
            .zip(samples)
            .for_each(|(output, sample)| *output = *sample),
        SampleFormat::F64 => data
            .as_slice_mut::<f64>()
            .expect("sample format checked")
            .iter_mut()
            .zip(samples)
            .for_each(|(output, sample)| *output = f64::from(*sample)),
        other => {
            return Err(VoiceError::AudioOutput(format!(
                "unsupported playback sample format {other:?}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_from<T>(samples: &[T], format: SampleFormat) -> Data {
        unsafe { Data::from_parts(samples.as_ptr() as *mut (), samples.len(), format) }
    }

    fn data_from_mut<T>(samples: &mut [T], format: SampleFormat) -> Data {
        unsafe { Data::from_parts(samples.as_mut_ptr() as *mut (), samples.len(), format) }
    }

    #[test]
    fn a_glitch_does_not_stop_the_stream_but_a_lost_device_does() {
        for kind in [
            ErrorKind::Xrun,
            ErrorKind::RealtimeDenied,
            ErrorKind::DeviceChanged,
        ] {
            assert!(!stops_stream(kind), "{kind:?}");
        }
        for kind in [
            ErrorKind::DeviceNotAvailable,
            ErrorKind::StreamInvalidated,
            ErrorKind::PermissionDenied,
            ErrorKind::BackendError,
        ] {
            assert!(stops_stream(kind), "{kind:?}");
        }
    }

    #[test]
    fn a_device_error_is_kept_when_the_audio_queue_is_full() {
        let (sender, receiver) = mpsc::sync_channel::<CaptureMessage>(1);
        sender
            .try_send(CaptureMessage::Audio(AudioData::mono(
                vec![0.0; 16],
                16_000,
            )))
            .unwrap();
        let (error_sender, error_receiver) = mpsc::channel::<String>();
        let stream_cancel = CancellationToken::new();
        // The device error callback sends on its own channel, so a full audio
        // queue cannot drop the real error.
        report_capture_error(&error_sender, &stream_cancel, "device not available".into());
        let dropped = AtomicUsize::new(0);
        let cancel = CancellationToken::new();
        let mut on_audio = |_audio: AudioData| Ok(());
        let result = capture_loop(
            &receiver,
            &error_receiver,
            &dropped,
            16_000,
            &cancel,
            &stream_cancel,
            &mut on_audio,
        );
        match result {
            Err(VoiceError::AudioInput(message)) => assert_eq!(message, "device not available"),
            other => panic!("expected the device error, got {other:?}"),
        }
    }

    #[test]
    fn a_lost_device_error_is_reported_after_queued_audio() {
        let (sender, receiver) = mpsc::sync_channel::<CaptureMessage>(4);
        let (error_sender, error_receiver) = mpsc::channel::<String>();
        let dropped = AtomicUsize::new(0);
        let cancel = CancellationToken::new();
        let stream_cancel = CancellationToken::new();
        sender
            .try_send(CaptureMessage::Audio(AudioData::mono(
                vec![0.0; 16],
                16_000,
            )))
            .unwrap();
        // The device went away after audio was queued but before the loop read it.
        report_capture_error(&error_sender, &stream_cancel, "device not available".into());
        let mut on_audio = |_audio: AudioData| Ok(());
        let result = capture_loop(
            &receiver,
            &error_receiver,
            &dropped,
            16_000,
            &cancel,
            &stream_cancel,
            &mut on_audio,
        );
        match result {
            Err(VoiceError::AudioInput(message)) => assert_eq!(message, "device not available"),
            other => panic!("expected the device error, got {other:?}"),
        }
    }

    #[test]
    fn capture_keeps_running_after_the_queue_drops_audio() {
        let (sender, receiver) = mpsc::sync_channel::<CaptureMessage>(2);
        let (_error_sender, error_receiver) = mpsc::channel::<String>();
        let dropped = AtomicUsize::new(0);
        let cancel = CancellationToken::new();
        let stream_cancel = CancellationToken::new();
        for _ in 0..2 {
            sender
                .try_send(CaptureMessage::Audio(AudioData::mono(
                    vec![0.0; 16],
                    16_000,
                )))
                .unwrap();
        }
        // The callback saw the queue full while audio was queued.
        dropped.fetch_add(1, Ordering::AcqRel);
        let mut received = 0;
        let mut on_audio = |audio: AudioData| {
            received += 1;
            assert_eq!(audio.sample_rate, 16_000);
            cancel.cancel();
            Ok(())
        };
        let result = capture_loop(
            &receiver,
            &error_receiver,
            &dropped,
            16_000,
            &cancel,
            &stream_cancel,
            &mut on_audio,
        );
        assert!(matches!(result, Err(VoiceError::Cancelled)), "{result:?}");
        assert_eq!(received, 1);
        assert!(CAPTURE_QUEUE_CAPACITY >= 64);
    }

    #[test]
    fn playback_waits_for_a_silent_tail_before_finishing() {
        let mut state = PlaybackState::new(vec![0.25, -0.25]);
        assert_eq!(fill_playback(&mut state, 1, 2), vec![0.25, -0.25]);
        assert!(!state.finished);
        assert_eq!(fill_playback(&mut state, 1, 2), vec![0.0, 0.0]);
        assert!(!state.finished, "one silent buffer is not enough");
        assert_eq!(fill_playback(&mut state, 1, 2), vec![0.0, 0.0]);
        assert!(state.finished);
    }

    #[test]
    fn playback_spreads_mono_samples_over_every_channel() {
        let mut state = PlaybackState::new(vec![0.5, -0.5]);
        assert_eq!(
            fill_playback(&mut state, 2, 2),
            vec![0.5, 0.5, -0.5, -0.5]
        );
        assert!(!state.finished);
    }

    #[test]
    fn wide_and_24_bit_wasapi_formats_convert_both_ways() {
        for format in [
            SampleFormat::I24,
            SampleFormat::I64,
            SampleFormat::U24,
            SampleFormat::U64,
        ] {
            assert!(ensure_input_format(format).is_ok());
            assert!(ensure_output_format(format).is_ok());
        }
        assert!(ensure_input_format(SampleFormat::DsdU8).is_err());

        let i24 = [I24::from_sample(-0.5f32), I24::from_sample(0.5f32)];
        let data = data_from(&i24, SampleFormat::I24);
        let samples = data_to_f32(&data).unwrap();
        assert!(
            (samples[0] + 0.5).abs() < 0.01 && (samples[1] - 0.5).abs() < 0.01,
            "{samples:?}"
        );
        let mut out = [I24::from_sample(0.0f32); 2];
        let mut data = data_from_mut(&mut out, SampleFormat::I24);
        fill_data(&mut data, &[-0.5, 0.5]).unwrap();
        let back: Vec<f32> = out.iter().map(|sample| sample.to_sample::<f32>()).collect();
        assert!(
            (back[0] + 0.5).abs() < 0.01 && (back[1] - 0.5).abs() < 0.01,
            "{back:?}"
        );

        let u24 = [U24::from_sample(0.25f32), U24::from_sample(0.75f32)];
        let data = data_from(&u24, SampleFormat::U24);
        let samples = data_to_f32(&data).unwrap();
        assert!(
            (samples[0] - 0.25).abs() < 0.01 && (samples[1] - 0.75).abs() < 0.01,
            "{samples:?}"
        );
        let mut out = [U24::from_sample(0.0f32); 2];
        let mut data = data_from_mut(&mut out, SampleFormat::U24);
        fill_data(&mut data, &[0.25, 0.75]).unwrap();
        let back: Vec<f32> = out.iter().map(|sample| sample.to_sample::<f32>()).collect();
        assert!(
            (back[0] - 0.25).abs() < 0.01 && (back[1] - 0.75).abs() < 0.01,
            "{back:?}"
        );

        let mut wide = [0i64; 2];
        let mut data = data_from_mut(&mut wide, SampleFormat::I64);
        fill_data(&mut data, &[-0.5, 0.5]).unwrap();
        let samples = data_to_f32(&data).unwrap();
        assert!(
            (samples[0] + 0.5).abs() < 0.01 && (samples[1] - 0.5).abs() < 0.01,
            "{samples:?}"
        );
    }
}
