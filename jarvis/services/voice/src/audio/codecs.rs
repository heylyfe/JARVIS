use super::AudioData;
use crate::error::{VoiceError, VoiceResult};
use opus_decoder::OpusDecoder;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

impl AudioData {
    pub fn read_flac(path: impl AsRef<Path>) -> VoiceResult<Self> {
        let mut reader = claxon::FlacReader::open(path)
            .map_err(|error| VoiceError::AudioInput(format!("FLAC decode failed: {error}")))?;
        let info = reader.streaminfo();
        if info.channels == 0 || info.channels > u32::from(u16::MAX) {
            return Err(VoiceError::AudioInput(format!(
                "unsupported FLAC channel count {}",
                info.channels
            )));
        }
        if info.bits_per_sample == 0 || info.bits_per_sample > 32 {
            return Err(VoiceError::AudioInput(format!(
                "unsupported FLAC sample depth {}",
                info.bits_per_sample
            )));
        }
        let scale = 2_f32.powi(info.bits_per_sample as i32 - 1);
        let mut samples = Vec::new();
        for sample in reader.samples() {
            let sample = sample
                .map_err(|error| VoiceError::AudioInput(format!("FLAC decode failed: {error}")))?;
            samples.push(sample as f32 / scale);
        }
        Self::new(
            samples,
            info.sample_rate,
            info.channels as u16,
        )
    }

    pub fn read_opus(path: impl AsRef<Path>) -> VoiceResult<Self> {
        let file = File::open(path)?;
        let mut reader = ogg::PacketReader::new(BufReader::new(file));
        let head = reader
            .read_packet_expected()
            .map_err(|error| VoiceError::AudioInput(format!("Ogg Opus header failed: {error}")))?;
        if head.data.len() < 19 || &head.data[..8] != b"OpusHead" {
            return Err(VoiceError::AudioInput(
                "Ogg stream does not start with an OpusHead packet".to_string(),
            ));
        }
        let channels = head.data[9];
        if !matches!(channels, 1 | 2) || head.data[18] != 0 {
            return Err(VoiceError::AudioInput(format!(
                "only mono/stereo family-0 Opus is supported, got channels={channels}, mapping={}",
                head.data[18]
            )));
        }
        let pre_skip = u16::from_le_bytes([head.data[10], head.data[11]]);
        let tags = reader
            .read_packet_expected()
            .map_err(|error| VoiceError::AudioInput(format!("Ogg Opus tags failed: {error}")))?;
        if !tags.data.starts_with(b"OpusTags") {
            return Err(VoiceError::AudioInput(
                "OpusHead is not followed by OpusTags".to_string(),
            ));
        }
        let mut decoder = OpusDecoder::new(16_000, usize::from(channels))
            .map_err(|error| VoiceError::AudioInput(format!("Opus decoder failed: {error}")))?;
        let channel_count = usize::from(channels);
        let mut pcm = vec![0.0; decoder.max_frame_size_per_channel() * channel_count];
        let mut samples = Vec::new();
        while let Some(packet) = reader
            .read_packet()
            .map_err(|error| VoiceError::AudioInput(format!("Ogg Opus decode failed: {error}")))?
        {
            let count = decoder
                .decode_float(&packet.data, &mut pcm, false)
                .map_err(|error| VoiceError::AudioInput(format!("Opus decode failed: {error}")))?;
            samples.extend_from_slice(&pcm[..count * channel_count]);
        }
        let trim = usize::from(pre_skip) * 16_000 / 48_000 * channel_count;
        if trim >= samples.len() {
            return Err(VoiceError::AudioInput(
                "Opus pre-skip removes the entire recording".to_string(),
            ));
        }
        samples.drain(..trim);
        Self::new(samples, 16_000, u16::from(channels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_compressed_audio_is_a_visible_error() {
        let directory = tempfile::tempdir().unwrap();
        let flac = directory.path().join("invalid.flac");
        let opus = directory.path().join("invalid.opus");
        std::fs::write(&flac, b"not flac").unwrap();
        std::fs::write(&opus, b"not opus").unwrap();
        assert!(matches!(AudioData::read_flac(flac), Err(VoiceError::AudioInput(_))));
        assert!(matches!(AudioData::read_opus(opus), Err(VoiceError::AudioInput(_))));
    }
}
