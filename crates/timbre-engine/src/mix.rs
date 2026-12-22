//! Multi-track mixer rendering.
//!
//! Stems are placed on a shared timeline in frames: a zero offset starts at
//! frame 0, a positive offset adds leading silence, and a negative offset trims
//! the leading source samples. All stems must share one sample rate.

use crate::error::{EngineError, Result};
use crate::wav::Audio;

const MAX_MIX_OFFSET_MS: f64 = 10.0 * 60.0 * 1000.0;

pub struct MixInput {
    pub audio: Audio,
    pub gain_db: f32,
    pub pan: f32,
    pub offset_ms: f64,
}

/// Render stems onto a shared timeline as stereo 32-bit float audio.
///
/// # Errors
/// Returns [`EngineError::InvalidOptions`] for an empty stem list,
/// [`EngineError::SampleRateMismatch`] when stems disagree on sample rate,
/// [`EngineError::InvalidAudio`] when a stem has no channels or mismatched
/// channel lengths, and [`EngineError::InvalidOptions`] for non-finite or
/// excessive offsets.
pub fn render_mix(stems: &[MixInput], master_gain_db: f32) -> Result<Audio> {
    let Some(first) = stems.first() else {
        return Err(EngineError::InvalidOptions(
            "mix needs at least one stem".into(),
        ));
    };
    let sample_rate = first.audio.sample_rate();
    for stem in &stems[1..] {
        if stem.audio.sample_rate() != sample_rate {
            return Err(EngineError::SampleRateMismatch {
                expected: sample_rate,
                actual: stem.audio.sample_rate(),
            });
        }
    }
    if stems.iter().any(|stem| stem.audio.channels().is_empty()) {
        return Err(EngineError::InvalidAudio("audio has no channels".into()));
    }
    for stem in stems {
        stem.audio.validate_channel_lengths()?;
    }

    let mut offsets = Vec::with_capacity(stems.len());
    for stem in stems {
        if !stem.offset_ms.is_finite() || stem.offset_ms.abs() > MAX_MIX_OFFSET_MS {
            return Err(EngineError::InvalidOptions(format!(
                "stem offset must be finite and within +/- {MAX_MIX_OFFSET_MS} ms"
            )));
        }
        offsets.push((stem.offset_ms / 1000.0 * sample_rate as f64).round() as i64);
    }
    let total_frames = stems
        .iter()
        .zip(offsets.iter())
        .map(|(stem, offset)| {
            let end = offset.saturating_add(stem.audio.frame_count() as i64);
            end.max(0)
        })
        .max()
        .unwrap_or(0) as usize;

    let mut left = vec![0.0f32; total_frames];
    let mut right = vec![0.0f32; total_frames];
    for (stem, offset) in stems.iter().zip(offsets.iter().copied()) {
        let audio = &stem.audio;
        let frames = audio.frame_count();
        let skip = offset.saturating_neg().max(0) as usize;
        if skip >= frames {
            continue;
        }
        let start = offset.max(0) as usize;
        let gain = 10f32.powf(stem.gain_db / 20.0);
        let pan = stem.pan.clamp(-1.0, 1.0);
        let left_gain = gain * if pan > 0.0 { 1.0 - pan } else { 1.0 };
        let right_gain = gain * if pan < 0.0 { 1.0 + pan } else { 1.0 };
        let (source_left, source_right) = if audio.channel_count() == 1 {
            let channel = &audio.channels()[0];
            (channel, channel)
        } else {
            (&audio.channels()[0], &audio.channels()[1])
        };
        for source_frame in skip..frames {
            let target = start.saturating_add(source_frame - skip);
            if target >= total_frames {
                break;
            }
            left[target] += source_left[source_frame] * left_gain;
            right[target] += source_right[source_frame] * right_gain;
        }
    }

    let master_gain = 10f32.powf(master_gain_db / 20.0);
    for sample in left.iter_mut().chain(right.iter_mut()) {
        *sample *= master_gain;
    }
    Audio::from_channels(sample_rate, vec![left, right])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::Audio;

    fn all_ones(sample_rate: u32, channels: usize, frames: usize) -> Audio {
        Audio::from_channels(sample_rate, vec![vec![1.0; frames]; channels]).unwrap()
    }

    #[test]
    fn negative_offset_trims_prefix_without_rebasing() {
        for channels in [1, 2] {
            let input = MixInput {
                audio: all_ones(48_000, channels, 96_000),
                gain_db: 0.0,
                pan: 0.0,
                offset_ms: -500.0,
            };
            let mixed = render_mix(&[input], 0.0).unwrap();

            assert_eq!(mixed.sample_rate(), 48_000);
            assert_eq!(mixed.channel_count(), 2);
            assert_eq!(mixed.frame_count(), 72_000);
            for channel in mixed.channels() {
                assert!((channel[0] - 1.0).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn positive_offset_adds_leading_silence() {
        let input = MixInput {
            audio: all_ones(48_000, 2, 96_000),
            gain_db: 0.0,
            pan: 0.0,
            offset_ms: 500.0,
        };
        let mixed = render_mix(&[input], 0.0).unwrap();

        assert_eq!(mixed.sample_rate(), 48_000);
        assert_eq!(mixed.frame_count(), 120_000);
        for frame in 0..24_000 {
            assert_eq!(mixed.channels()[0][frame], 0.0);
            assert_eq!(mixed.channels()[1][frame], 0.0);
        }
        assert!((mixed.channels()[0][24_000] - 1.0).abs() < 1e-6);
        assert!((mixed.channels()[1][24_000] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn invalid_offsets_are_rejected_before_allocation() {
        for offset in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 10_000_000.0] {
            let stems = [MixInput {
                audio: all_ones(48_000, 1, 16),
                gain_db: 0.0,
                pan: 0.0,
                offset_ms: offset,
            }];
            let error = render_mix(&stems, 0.0).unwrap_err();
            assert!(matches!(error, EngineError::InvalidOptions(_)), "{error}");
        }
    }

    #[test]
    fn mixed_sample_rates_are_rejected() {
        let stems = [
            MixInput {
                audio: all_ones(48_000, 2, 48_000),
                gain_db: 0.0,
                pan: 0.0,
                offset_ms: 0.0,
            },
            MixInput {
                audio: all_ones(44_100, 2, 44_100),
                gain_db: 0.0,
                pan: 0.0,
                offset_ms: 0.0,
            },
        ];
        let error = render_mix(&stems, 0.0).expect_err("mixed sample rates must be rejected");
        assert!(error.to_string().contains("sample rate"), "{error}");
    }

    #[test]
    fn master_gain_applies_after_mix() {
        let half = Audio::from_channels(48_000, vec![vec![0.25; 480], vec![0.25; 480]]).unwrap();
        let stems = [
            MixInput {
                audio: half.clone(),
                gain_db: 0.0,
                pan: 0.0,
                offset_ms: 0.0,
            },
            MixInput {
                audio: half,
                gain_db: 0.0,
                pan: 0.0,
                offset_ms: 0.0,
            },
        ];
        let mixed = render_mix(&stems, 20.0 * 2f32.log10()).unwrap();

        assert_eq!(mixed.frame_count(), 480);
        for channel in mixed.channels() {
            for sample in channel {
                assert!((sample - 1.0).abs() < 1e-4);
            }
        }
    }
}
