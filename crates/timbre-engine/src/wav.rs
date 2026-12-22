//! WAV import/export for the engine.
//!
//! The engine works in 32-bit float internally. WAV files can arrive as
//! 16/24/32-bit PCM or float. Separation stems are exported as 16-bit PCM with
//! 6 dB of headroom (gain `0.5`), while the clean mix is written as 32-bit
//! float at unity gain.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::error::{Context, EngineError, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    sample_rate: u32,
    channels: Vec<Vec<f32>>,
}

impl Audio {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> &[Vec<f32>] {
        &self.channels
    }

    pub(crate) fn validate_channel_lengths(&self) -> Result<()> {
        let frames = self.channels.first().map(Vec::len).unwrap_or(0);
        if self.channels.iter().any(|channel| channel.len() != frames) {
            return Err(EngineError::InvalidAudio(
                "all channels must have the same length".into(),
            ));
        }
        Ok(())
    }

    pub fn frame_count(&self) -> usize {
        self.channels.first().map(Vec::len).unwrap_or(0)
    }

    pub fn channel_count(&self) -> usize {
        self.channels.len()
    }

    /// Duplicate mono to stereo, keep the first two channels otherwise.
    ///
    /// # Errors
    /// Returns [`EngineError::InvalidAudio`] when the audio has no channels or
    /// its channels have mismatched lengths.
    pub fn to_stereo(&self) -> Result<Audio> {
        self.validate_channel_lengths()?;
        match self.channels.len() {
            0 => Err(EngineError::InvalidAudio("audio has no channels".into())),
            1 => Ok(Audio {
                sample_rate: self.sample_rate,
                channels: vec![self.channels[0].clone(), self.channels[0].clone()],
            }),
            2 => Ok(self.clone()),
            _ => Ok(Audio {
                sample_rate: self.sample_rate,
                channels: vec![self.channels[0].clone(), self.channels[1].clone()],
            }),
        }
    }

    /// Average all channels sample-by-sample into a single track, keeping the sample rate.
    ///
    /// # Errors
    /// Returns [`EngineError::InvalidAudio`] when the audio has no channels or
    /// its channels have mismatched lengths.
    pub fn to_mono(&self) -> Result<Audio> {
        if self.channels.is_empty() {
            return Err(EngineError::InvalidAudio("audio has no channels".into()));
        }
        self.validate_channel_lengths()?;
        let channels = self.channels.len() as f32;
        let frames = self.frame_count();
        let mut mixed = Vec::with_capacity(frames);
        for frame in 0..frames {
            let sum: f32 = self.channels.iter().map(|channel| channel[frame]).sum();
            mixed.push(sum / channels);
        }
        Ok(Audio {
            sample_rate: self.sample_rate,
            channels: vec![mixed],
        })
    }

    /// Build an audio buffer, validating that channels are non-empty and equally long.
    ///
    /// # Errors
    /// Returns [`EngineError::InvalidAudio`] when `channels` is empty or its
    /// channels have different lengths.
    pub fn from_channels(sample_rate: u32, channels: Vec<Vec<f32>>) -> Result<Self> {
        if channels.is_empty() {
            return Err(EngineError::InvalidAudio(
                "audio needs at least one channel".into(),
            ));
        }
        let frames = channels[0].len();
        if channels.iter().any(|channel| channel.len() != frames) {
            return Err(EngineError::InvalidAudio(
                "all channels must have the same length".into(),
            ));
        }
        Ok(Audio {
            sample_rate,
            channels,
        })
    }
}

/// Read a PCM or float WAV file into an [`Audio`] buffer.
///
/// # Errors
/// Returns [`EngineError`] if the file cannot be opened or parsed, uses an
/// unsupported bit depth, is truncated, or contains invalid channel data.
pub fn read_wav(path: &Path) -> Result<Audio> {
    let mut reader =
        WavReader::open(path).with_context(|| format!("could not open {}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let frames = reader.len() as usize / channels;

    let mut interleaved = Vec::with_capacity(frames * channels);
    match spec.sample_format {
        SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                interleaved.push(sample?);
            }
        }
        SampleFormat::Int => {
            if spec.bits_per_sample == 0 || spec.bits_per_sample > 32 {
                return Err(EngineError::UnsupportedWavDepth(spec.bits_per_sample));
            }
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            for sample in reader.samples::<i32>() {
                interleaved.push(sample? as f32 / max);
            }
        }
    }

    if interleaved.len() < frames * channels {
        return Err(EngineError::TruncatedWav {
            expected: frames * channels,
            actual: interleaved.len(),
        });
    }

    let mut out = vec![Vec::with_capacity(frames); channels];
    for frame in 0..frames {
        for channel in 0..channels {
            out[channel].push(interleaved[frame * channels + channel]);
        }
    }

    Audio::from_channels(spec.sample_rate, out)
        .with_context(|| format!("invalid audio in {}", path.display()))
}

fn pcm16_sample(sample: f32, gain: f32) -> i16 {
    let value = (sample * gain).clamp(-1.0, 1.0);
    (value * i16::MAX as f32).round() as i16
}

/// Incremental PCM16 WAV writer with the same clamp and rounding rules as
/// [`write_pcm16`].
pub struct Pcm16Writer {
    writer: WavWriter<BufWriter<File>>,
}

impl Pcm16Writer {
    /// Create a 16-bit PCM WAV writer.
    ///
    /// # Errors
    /// Returns [`EngineError::InvalidAudio`] for zero channels and [`EngineError`]
    /// for filesystem or WAV header failures.
    pub fn create(path: &Path, channels: u16, sample_rate: u32) -> Result<Self> {
        if channels == 0 {
            return Err(EngineError::InvalidAudio(
                "WAV needs at least one channel".into(),
            ));
        }
        let spec = WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let writer = WavWriter::create(path, spec)
            .with_context(|| format!("could not write {}", path.display()))?;
        Ok(Self { writer })
    }

    fn write_sample(&mut self, sample: f32, gain: f32) -> Result<()> {
        self.writer.write_sample(pcm16_sample(sample, gain))?;
        Ok(())
    }

    /// Write interleaved samples for whole frames.
    ///
    /// # Errors
    /// Returns [`EngineError`] if writing to the WAV file fails.
    pub fn write_interleaved(&mut self, samples: &[f32], gain: f32) -> Result<()> {
        for &sample in samples {
            self.write_sample(sample, gain)?;
        }
        Ok(())
    }

    /// Finalize the WAV header and close the file.
    ///
    /// # Errors
    /// Returns [`EngineError`] if finalizing the WAV file fails.
    pub fn finish(self) -> Result<()> {
        self.writer.finalize()?;
        Ok(())
    }
}

/// Write an [`Audio`] buffer as 16-bit PCM WAV.
///
/// # Errors
/// Returns [`EngineError`] if the channels are invalid or writing fails.
pub fn write_pcm16(path: &Path, audio: &Audio, gain: f32) -> Result<()> {
    audio.validate_channel_lengths()?;
    let mut writer = Pcm16Writer::create(path, audio.channel_count() as u16, audio.sample_rate)?;
    for frame in 0..audio.frame_count() {
        for channel in &audio.channels {
            writer.write_sample(channel[frame], gain)?;
        }
    }
    writer.finish()
}

/// Write an [`Audio`] buffer as 32-bit float WAV.
///
/// # Errors
/// Returns [`EngineError`] if the channels are invalid or writing fails.
pub fn write_f32(path: &Path, audio: &Audio, gain: f32) -> Result<()> {
    audio.validate_channel_lengths()?;
    let spec = WavSpec {
        channels: audio.channel_count() as u16,
        sample_rate: audio.sample_rate,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut writer = WavWriter::create(path, spec)
        .with_context(|| format!("could not write {}", path.display()))?;
    for frame in 0..audio.frame_count() {
        for channel in &audio.channels {
            writer.write_sample((channel[frame] * gain).clamp(-1.0, 1.0))?;
        }
    }
    writer.finalize()?;
    Ok(())
}

/// Peak absolute sample value, useful for logs and silence checks.
pub fn peak(audio: &Audio) -> f32 {
    audio
        .channels
        .iter()
        .flat_map(|channel| channel.iter())
        .map(|sample| sample.abs())
        .fold(0f32, f32::max)
}

/// RMS in dBFS, useful for near-silence decisions.
pub fn rms_db(audio: &Audio) -> f32 {
    let mut sum = 0f64;
    let mut count = 0usize;
    for channel in &audio.channels {
        for sample in channel {
            sum += (*sample as f64) * (*sample as f64);
            count += 1;
        }
    }
    if count == 0 || sum <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let rms = (sum / count as f64).sqrt();
    20.0 * (rms as f32).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("out.wav");
        let audio = Audio::from_channels(
            48_000,
            vec![
                vec![0.0, 0.5, -0.5, 1.0, -1.0],
                vec![0.0, -0.5, 0.5, -1.0, 1.0],
            ],
        )
        .unwrap();
        write_pcm16(&path, &audio, 1.0).unwrap();
        let read = read_wav(&path).unwrap();
        assert_eq!(read.sample_rate, 48_000);
        assert_eq!(read.channel_count(), 2);
        assert_eq!(read.frame_count(), 5);
        assert!((read.channels[0][1] - 0.5).abs() < 0.001);
        assert!((read.channels[1][3] + 1.0).abs() < 0.001);
    }

    #[test]
    fn pcm16_streaming_writer_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("streamed.wav");
        let mut writer = Pcm16Writer::create(&path, 2, 48_000).unwrap();
        writer
            .write_interleaved(&[0.0, 0.0, 0.5, -0.5, 1.5, -1.5], 1.0)
            .unwrap();
        writer.write_interleaved(&[0.25, -0.25], 2.0).unwrap();
        writer.finish().unwrap();

        let read = read_wav(&path).unwrap();
        assert_eq!(read.sample_rate, 48_000);
        assert_eq!(read.channel_count(), 2);
        assert_eq!(read.frame_count(), 4);
        assert!(read.channels[0][0].abs() < 1e-4);
        assert!((read.channels[0][1] - 0.5).abs() < 1e-3);
        assert!((read.channels[1][1] + 0.5).abs() < 1e-3);
        assert!((read.channels[0][2] - 1.0).abs() < 1e-3);
        assert!((read.channels[1][2] + 1.0).abs() < 1e-3);
        assert!((read.channels[0][3] - 0.5).abs() < 1e-3);
        assert!((read.channels[1][3] + 0.5).abs() < 1e-3);
    }

    #[test]
    fn mono_becomes_stereo() {
        let audio = Audio::from_channels(48_000, vec![vec![0.1, 0.2]]).unwrap();
        let stereo = audio.to_stereo().unwrap();
        assert_eq!(stereo.channel_count(), 2);
        assert_eq!(stereo.channels[0], stereo.channels[1]);
    }

    #[test]
    fn mono_averages_stereo_channels() {
        let audio = Audio::from_channels(16_000, vec![vec![1.0, 0.5], vec![0.0, 0.5]]).unwrap();
        let mono = audio.to_mono().unwrap();
        assert_eq!(mono.channel_count(), 1);
        assert_eq!(mono.channels[0], vec![0.5, 0.5]);
    }

    #[test]
    fn mono_keeps_sample_rate_and_rejects_empty_audio() {
        let audio = Audio::from_channels(16_000, vec![vec![0.25, -0.25]]).unwrap();
        let mono = audio.to_mono().unwrap();
        assert_eq!(mono.sample_rate, 16_000);
        assert_eq!(mono.channels[0], vec![0.25, -0.25]);

        let empty = Audio {
            sample_rate: 16_000,
            channels: Vec::new(),
        };
        assert!(empty.to_mono().is_err());
    }

    #[test]
    fn methods_reject_mismatched_channel_lengths() {
        let audio = Audio {
            sample_rate: 48_000,
            channels: vec![vec![0.0, 0.0], vec![0.0]],
        };
        assert!(audio.to_stereo().is_err());
        assert!(audio.to_mono().is_err());
    }
}
