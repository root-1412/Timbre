//! Single-track editor rendering: trim, fades, and gain.

use serde::{Deserialize, Serialize};

use crate::error::{EngineError, Result};
use crate::wav::Audio;

/// Trim region, fades and gain for [`render_edit`].
///
/// Missing JSON fields use the same defaults as [`EditOptions::default`]. The
/// default `trim_end` means "end of the track": it is represented in Rust by
/// [`f64::INFINITY`], omitted during serialization, and a missing or `null`
/// `trim_end` deserializes back to that default.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EditOptions {
    /// Trim start in seconds, clamped to the track length.
    #[serde(default)]
    pub trim_start: f64,
    /// Trim end in seconds, clamped to the track length. Defaults to the end
    /// of the track.
    #[serde(
        default = "default_trim_end",
        deserialize_with = "deserialize_trim_end",
        skip_serializing_if = "is_default_trim_end"
    )]
    pub trim_end: f64,
    /// Fade-in length in seconds, clamped to the trimmed region.
    #[serde(default)]
    pub fade_in: f64,
    /// Fade-out length in seconds, clamped to the trimmed region.
    #[serde(default)]
    pub fade_out: f64,
    /// Linear gain applied to the trimmed region, in decibels.
    #[serde(default)]
    pub gain_db: f32,
}

fn default_trim_end() -> f64 {
    f64::INFINITY
}

fn is_default_trim_end(value: &f64) -> bool {
    !value.is_finite()
}

fn deserialize_trim_end<'de, D>(deserializer: D) -> std::result::Result<f64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct TrimEndVisitor;

    fn finite<E: serde::de::Error>(value: f64) -> std::result::Result<f64, E> {
        if value.is_finite() {
            Ok(value)
        } else {
            Err(E::custom(format!(
                "trim_end must be a finite number or null, got {value}"
            )))
        }
    }

    impl<'de> serde::de::Visitor<'de> for TrimEndVisitor {
        type Value = f64;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a finite number or null for the end of the track")
        }

        fn visit_none<E>(self) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(default_trim_end())
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(default_trim_end())
        }

        fn visit_some<D2>(self, deserializer: D2) -> std::result::Result<Self::Value, D2::Error>
        where
            D2: serde::Deserializer<'de>,
        {
            finite(f64::deserialize(deserializer)?)
        }

        fn visit_f64<E>(self, value: f64) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            finite(value)
        }

        fn visit_i64<E>(self, value: i64) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(value as f64)
        }

        fn visit_u64<E>(self, value: u64) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(value as f64)
        }
    }

    deserializer.deserialize_option(TrimEndVisitor)
}

impl Default for EditOptions {
    fn default() -> Self {
        Self {
            trim_start: 0.0,
            trim_end: default_trim_end(),
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
        }
    }
}

/// Render trim, fades and gain for a track, returning stereo 32-bit float audio.
///
/// # Errors
/// Returns [`EngineError::InvalidOptions`] for an empty trim region and
/// [`EngineError::InvalidAudio`] when `audio` has no valid channels.
pub fn render_edit(audio: &Audio, options: &EditOptions) -> Result<Audio> {
    let stereo = audio.to_stereo()?;
    let rate = audio.sample_rate() as f64;
    let total = stereo.frame_count();
    let start = (options.trim_start.max(0.0) * rate).round() as usize;
    let end = (options.trim_end.max(0.0) * rate).round() as usize;
    let start = start.min(total);
    let end = end.min(total);
    if end <= start {
        return Err(EngineError::InvalidOptions(
            "the trim region is empty".into(),
        ));
    }
    let frames = end - start;
    let gain = 10f32.powf(options.gain_db / 20.0);
    let fade_in_frames = ((options.fade_in.max(0.0) * rate).round() as usize).min(frames);
    let fade_out_frames = ((options.fade_out.max(0.0) * rate).round() as usize).min(frames);
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for index in 0..frames {
        let mut envelope = gain;
        if fade_in_frames > 0 && index < fade_in_frames {
            envelope *= index as f32 / fade_in_frames as f32;
        }
        if fade_out_frames > 0 && index + fade_out_frames >= frames {
            envelope *= (frames - index) as f32 / fade_out_frames as f32;
        }
        left.push(stereo.channels()[0][start + index] * envelope);
        right.push(stereo.channels()[1][start + index] * envelope);
    }
    Audio::from_channels(audio.sample_rate(), vec![left, right])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::Audio;

    fn all_ones(sample_rate: u32, frames: usize) -> Audio {
        Audio::from_channels(sample_rate, vec![vec![1.0; frames]; 2]).unwrap()
    }

    #[test]
    fn fade_longer_than_region_is_clamped() {
        let audio = all_ones(48_000, 48_000);

        let options = |fade_in, fade_out| EditOptions {
            trim_end: 1.0,
            fade_in,
            fade_out,
            ..EditOptions::default()
        };
        let expected_in = render_edit(&audio, &options(1.0, 0.0)).unwrap();
        let clamped_in = render_edit(&audio, &options(10.0, 0.0)).unwrap();
        assert_eq!(clamped_in, expected_in);

        let expected_out = render_edit(&audio, &options(0.0, 1.0)).unwrap();
        let clamped_out = render_edit(&audio, &options(0.0, 10.0)).unwrap();
        assert_eq!(clamped_out, expected_out);
    }

    #[test]
    fn fade_cover_entire_region_starts_and_ends_as_preview() {
        let sample_rate = 48_000;
        let frames = 48_000;
        let audio = all_ones(sample_rate, frames);
        let gain_db = -6.0;
        let gain = 10f32.powf(gain_db / 20.0);

        let fade_in_options = EditOptions {
            trim_end: 1.0,
            fade_in: 1.0,
            gain_db,
            ..EditOptions::default()
        };
        let faded_in = render_edit(&audio, &fade_in_options).unwrap();
        assert!(faded_in.channels()[0][0].abs() < 1e-6);
        assert!(faded_in.channels()[1][0].abs() < 1e-6);
        let mid = frames / 2;
        let expected_mid = gain * (mid as f32 / frames as f32);
        assert!((faded_in.channels()[0][mid] - expected_mid).abs() < 1e-4);

        let fade_out_options = EditOptions {
            trim_end: 1.0,
            fade_out: 1.0,
            gain_db,
            ..EditOptions::default()
        };
        let faded_out = render_edit(&audio, &fade_out_options).unwrap();
        assert!((faded_out.channels()[0][0] - gain).abs() < 1e-5);
        assert!((faded_out.channels()[1][0] - gain).abs() < 1e-5);
        let last = frames - 1;
        let expected_last = gain / frames as f32;
        assert!((faded_out.channels()[0][last] - expected_last).abs() < 1e-6);
    }

    #[test]
    fn trim_empty_region_is_rejected() {
        let audio = all_ones(48_000, 48_000);

        let empty = EditOptions {
            trim_start: 0.5,
            trim_end: 0.5,
            ..EditOptions::default()
        };
        let error = render_edit(&audio, &empty).expect_err("an empty trim region must be rejected");
        assert!(error.to_string().contains("empty"), "{error}");

        let past_end = EditOptions {
            trim_start: 2.0,
            trim_end: 3.0,
            ..EditOptions::default()
        };
        assert!(
            render_edit(&audio, &past_end).is_err(),
            "a trim region past the end of the audio must be rejected"
        );
    }

    #[test]
    fn default_options_keep_the_whole_track() {
        let audio = all_ones(48_000, 480);
        let edited = render_edit(&audio, &EditOptions::default()).unwrap();
        assert_eq!(edited, audio);
    }

    #[test]
    fn serde_defaults_missing_fields_and_treats_null_trim_end_as_track_end() {
        use serde::de::value::{Error as ValueError, MapDeserializer};

        let empty = std::iter::empty::<(&str, ())>();
        let defaults =
            EditOptions::deserialize(MapDeserializer::<_, ValueError>::new(empty)).unwrap();
        assert_eq!(defaults, EditOptions::default());
        assert!(defaults.trim_end.is_infinite());

        let null_end = std::iter::once(("trim_end", ()));
        let options =
            EditOptions::deserialize(MapDeserializer::<_, ValueError>::new(null_end)).unwrap();
        assert_eq!(options, EditOptions::default());

        let finite_end = std::iter::once(("trim_end", 0.5f64));
        let options =
            EditOptions::deserialize(MapDeserializer::<_, ValueError>::new(finite_end)).unwrap();
        assert_eq!(options.trim_end, 0.5);
        assert_eq!(options.trim_start, 0.0);
        assert_eq!(options.gain_db, 0.0);
    }

    #[test]
    fn serde_skips_the_non_finite_default_trim_end() {
        assert!(is_default_trim_end(&default_trim_end()));
        assert!(!is_default_trim_end(&1.0));
    }
}
