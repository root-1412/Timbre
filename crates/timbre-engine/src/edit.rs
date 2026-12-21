//! Single-track editor rendering: trim, fades, and gain.

use anyhow::{Result, bail};

use crate::wav::Audio;

pub fn render_edit(
    audio: &Audio,
    trim_start: f64,
    trim_end: f64,
    fade_in: f64,
    fade_out: f64,
    gain_db: f32,
) -> Result<Audio> {
    let stereo = audio.stereo()?;
    let rate = audio.sample_rate as f64;
    let total = stereo.frames();
    let start = (trim_start.max(0.0) * rate).round() as usize;
    let end = (trim_end.max(0.0) * rate).round() as usize;
    let start = start.min(total);
    let end = end.min(total);
    if end <= start {
        bail!("the trim region is empty");
    }
    let frames = end - start;
    let gain = 10f32.powf(gain_db / 20.0);
    let fade_in_frames = ((fade_in.max(0.0) * rate).round() as usize).min(frames);
    let fade_out_frames = ((fade_out.max(0.0) * rate).round() as usize).min(frames);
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
        left.push(stereo.channels[0][start + index] * envelope);
        right.push(stereo.channels[1][start + index] * envelope);
    }
    Audio::from_channels(audio.sample_rate, vec![left, right])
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

        let expected_in = render_edit(&audio, 0.0, 1.0, 1.0, 0.0, 0.0).unwrap();
        let clamped_in = render_edit(&audio, 0.0, 1.0, 10.0, 0.0, 0.0).unwrap();
        assert_eq!(clamped_in, expected_in);

        let expected_out = render_edit(&audio, 0.0, 1.0, 0.0, 1.0, 0.0).unwrap();
        let clamped_out = render_edit(&audio, 0.0, 1.0, 0.0, 10.0, 0.0).unwrap();
        assert_eq!(clamped_out, expected_out);
    }

    #[test]
    fn fade_cover_entire_region_starts_and_ends_as_preview() {
        let sample_rate = 48_000;
        let frames = 48_000;
        let audio = all_ones(sample_rate, frames);
        let gain_db = -6.0;
        let gain = 10f32.powf(gain_db / 20.0);

        let faded_in = render_edit(&audio, 0.0, 1.0, 1.0, 0.0, gain_db).unwrap();
        assert!(faded_in.channels[0][0].abs() < 1e-6);
        assert!(faded_in.channels[1][0].abs() < 1e-6);
        let mid = frames / 2;
        let expected_mid = gain * (mid as f32 / frames as f32);
        assert!((faded_in.channels[0][mid] - expected_mid).abs() < 1e-4);

        let faded_out = render_edit(&audio, 0.0, 1.0, 0.0, 1.0, gain_db).unwrap();
        assert!((faded_out.channels[0][0] - gain).abs() < 1e-5);
        assert!((faded_out.channels[1][0] - gain).abs() < 1e-5);
        let last = frames - 1;
        let expected_last = gain / frames as f32;
        assert!((faded_out.channels[0][last] - expected_last).abs() < 1e-6);
    }

    #[test]
    fn trim_empty_region_is_rejected() {
        let audio = all_ones(48_000, 48_000);

        let error = render_edit(&audio, 0.5, 0.5, 0.0, 0.0, 0.0)
            .expect_err("an empty trim region must be rejected");
        assert!(error.to_string().contains("empty"), "{error}");

        assert!(
            render_edit(&audio, 2.0, 3.0, 0.0, 0.0, 0.0).is_err(),
            "a trim region past the end of the audio must be rejected"
        );
    }
}
