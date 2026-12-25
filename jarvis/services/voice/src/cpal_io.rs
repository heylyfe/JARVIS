use crate::audio::{AudioData, CancellationToken};
use crate::error::{VoiceError, VoiceResult};
use crate::io::{AudioDeviceInfo, AudioInput, AudioOutput};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Data, Device, Host, SampleFormat, Stream, StreamConfig};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct CpalAudioInput;

#[derive(Clone, Debug, Default)]
pub struct CpalAudioOutput;

enum CaptureMessage {
    Audio(AudioData),
    Error(String),
}

struct PlaybackState {
    samples: Vec<f32>,
    position: usize,
    finished: bool,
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
        let (sender, receiver) = mpsc::sync_channel::<CaptureMessage>(8);
        let dropped = Arc::new(AtomicUsize::new(0));
        let stream_cancel = CancellationToken::new();
        let stream = build_input_stream(
            &device,
            &config,
            sample_format,
            sender,
            Arc::clone(&dropped),
            stream_cancel.clone(),
        )?;
        stream
            .play()
            .map_err(|error| VoiceError::AudioInput(error.to_string()))?;
        let result = loop {
            if cancel.is_cancelled() {
                break Err(VoiceError::Cancelled);
            }
            if stream_cancel.is_cancelled() {
                break Err(VoiceError::AudioInput(
                    "capture stream stopped".to_string(),
                ));
            }
            if dropped.swap(0, Ordering::AcqRel) > 0 {
                break Err(VoiceError::AudioInput(
                    "capture queue overflow; audio was dropped".to_string(),
                ));
            }
            match receiver.recv_timeout(Duration::from_millis(20)) {
                Ok(CaptureMessage::Audio(audio)) => {
                    let converted = audio.resampled(target_sample_rate)?;
                    if let Err(error) = on_audio(converted) {
                        break Err(error);
                    }
                }
                Ok(CaptureMessage::Error(message)) => {
                    break Err(VoiceError::AudioInput(message));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    if cancel.is_cancelled() {
                        break Err(VoiceError::Cancelled);
                    }
                    break Err(VoiceError::AudioInput(
                        "capture stream disconnected".to_string(),
                    ));
                }
            }
        };
        drop(stream);
        result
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
        let state = Arc::new(Mutex::new(PlaybackState {
            samples: converted.to_mono(),
            position: 0,
            finished: false,
        }));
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
    dropped: Arc<AtomicUsize>,
    stream_cancel: CancellationToken,
) -> VoiceResult<Stream> {
    ensure_input_format(sample_format)?;
    let error_sender = sender.clone();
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
                        let _ = sender.try_send(CaptureMessage::Error(error.to_string()));
                        data_cancel.cancel();
                    }
                }
            },
            move |error| {
                let _ = error_sender.try_send(CaptureMessage::Error(error.to_string()));
                error_cancel.cancel();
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
                let channels = stream_config.channels as usize;
                let mut interleaved = vec![0.0; data.len()];
                match state.try_lock() {
                    Ok(mut state) => {
                        for frame in 0..data.len() / channels {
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
                        if state.position >= state.samples.len() {
                            state.finished = true;
                        }
                    }
                    Err(_) => {}
                }
                if let Err(error) = fill_data(data, &interleaved) {
                    let _ = data_error_sender.send(error.to_string());
                    data_cancel.cancel();
                }
            },
            move |error| {
                let _ = error_sender.send(error.to_string());
                error_cancel.cancel();
            },
            Some(Duration::from_secs(5)),
        )
        .map_err(|error| VoiceError::AudioOutput(error.to_string()))
}

fn ensure_input_format(format: SampleFormat) -> VoiceResult<()> {
    match format {
        SampleFormat::I8
        | SampleFormat::I16
        | SampleFormat::I32
        | SampleFormat::U8
        | SampleFormat::U16
        | SampleFormat::U32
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
        | SampleFormat::I32
        | SampleFormat::U8
        | SampleFormat::U16
        | SampleFormat::U32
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
        SampleFormat::I32 => signed!(i32, 2_147_483_648.0),
        SampleFormat::U8 => unsigned!(u8, 128.0),
        SampleFormat::U16 => unsigned!(u16, 32_768.0),
        SampleFormat::U32 => unsigned!(u32, 2_147_483_648.0),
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
        SampleFormat::I32 => signed!(i32, 2_147_483_647.0),
        SampleFormat::U8 => unsigned!(u8, 127.5),
        SampleFormat::U16 => unsigned!(u16, 32_767.5),
        SampleFormat::U32 => unsigned!(u32, 2_147_483_647.5),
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
