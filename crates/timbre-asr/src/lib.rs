//! Timbre speech recognition.
//!
//! Wraps CrispASR's Cohere backend (`cohere_v2`) behind a small serializable
//! API: load a model, transcribe mono audio into timestamped segments, and
//! export the result as SRT or VTT subtitles.

use std::path::Path;

use anyhow::{Result, anyhow};
use serde::Serialize;
use timbre_engine::wav::Audio;

/// Backend name CrispASR uses for the Cohere Transcribe GGUF models.
const BACKEND: &str = "cohere_v2";

/// Silence, in seconds, between two words that starts a new subtitle cue.
const CUE_MAX_GAP_SECONDS: f64 = 0.8;

/// Longest duration, in seconds, of a single subtitle cue.
const CUE_MAX_DURATION_SECONDS: f64 = 6.0;

/// Most words a single subtitle cue may hold.
const CUE_MAX_WORDS: usize = 12;

/// Punctuation that ends a cue once the cue holds at least two words.
const CUE_BREAK_PUNCTUATION: [char; 6] = ['.', '?', '!', '؟', '،', ','];

/// Options for a single transcription run.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscribeOptions {
    /// Requested language as an ISO 639-1 code (`"ar"` for Arabic).
    ///
    /// `None` or `"auto"` lets the model decide, which is the default mode of
    /// the app.
    pub language: Option<String>,
}

/// One timestamped chunk of recognised speech.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptSegment {
    /// Start of the segment, in seconds from the start of the audio.
    pub start: f64,
    /// End of the segment, in seconds from the start of the audio.
    pub end: f64,
    /// The recognised text of the segment.
    pub text: String,
}

/// The result of a transcription run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Transcript {
    /// Language of the transcript.
    ///
    /// The language the model detected, or the requested one when the backend
    /// does not report a detection.
    pub language: String,
    /// The segments, in the order the backend produced them.
    pub segments: Vec<TranscriptSegment>,
    /// All segment text, joined with newlines.
    pub text: String,
}

impl Transcript {
    /// Render the transcript as SubRip (`.srt`) subtitles.
    pub fn to_srt(&self) -> String {
        let mut out = String::new();
        for (index, segment) in self.segments.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            out.push_str(&format!(
                "{}\n{} --> {}\n{}\n",
                index + 1,
                format_timestamp(segment.start, ','),
                format_timestamp(segment.end, ','),
                segment.text,
            ));
        }
        out
    }

    /// Render the transcript as WebVTT (`.vtt`) subtitles.
    pub fn to_vtt(&self) -> String {
        let mut out = String::from("WEBVTT\n\n");
        for segment in &self.segments {
            out.push_str(&format!(
                "{} --> {}\n{}\n\n",
                format_timestamp(segment.start, '.'),
                format_timestamp(segment.end, '.'),
                segment.text,
            ));
        }
        out
    }
}

/// A loaded Cohere model, ready to transcribe.
pub struct TranscribeModel {
    session: crispasr::Session,
    threads: usize,
}

impl TranscribeModel {
    /// Load a Cohere GGUF model from disk.
    ///
    /// `threads` is the worker thread count of the underlying session.
    pub fn load(path: &Path, threads: usize) -> Result<Self> {
        let threads = clamp_thread_count(threads);
        Ok(Self {
            session: open_session(path, threads)?,
            threads,
        })
    }

    /// The worker thread count the model was loaded with.
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Transcribe mono audio into a [`Transcript`].
    ///
    /// The audio is expected to be 16 kHz mono float PCM; only the first
    /// channel is used, so callers should mix multi-channel input down first.
    pub fn transcribe(&self, audio: &Audio, options: &TranscribeOptions) -> Result<Transcript> {
        let pcm = audio
            .channels
            .first()
            .ok_or_else(|| anyhow!("audio has no channels to transcribe"))?;

        let requested = options
            .language
            .as_deref()
            .map(str::trim)
            .filter(|language| !language.is_empty());
        // "auto" means "let the model decide", which is a missing hint, not a language.
        let hint = requested.filter(|language| !language.eq_ignore_ascii_case("auto"));

        let segments = self
            .session
            .transcribe_with_language(pcm, hint)
            .map_err(|error| anyhow!("transcription failed: {error}"))?;

        let segments = segments_from_backend(&segments);
        let text = segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        // The Cohere backend reports "unknown" even for correctly forced
        // Arabic, so fall back to the requested language rather than showing
        // "unknown" in the UI.
        let detected = self.session.detected_language();
        let language = if !detected.trim().is_empty() && !detected.eq_ignore_ascii_case("unknown") {
            detected
        } else {
            requested.unwrap_or("auto").to_string()
        };

        Ok(Transcript {
            language,
            segments,
            text,
        })
    }
}

fn clamp_thread_count(threads: usize) -> usize {
    threads.clamp(1, i32::MAX as usize)
}

fn open_session(path: &Path, threads: usize) -> Result<crispasr::Session> {
    let model_path = path
        .to_str()
        .ok_or_else(|| anyhow!("model path is not valid UTF-8: {}", path.display()))?;
    let threads = threads as i32;
    crispasr::Session::open_with_backend(model_path, BACKEND, threads).map_err(|error| {
        anyhow!(
            "could not open the transcription model {}: {error}",
            path.display()
        )
    })
}

/// Turn the backend segments into subtitle cues.
///
/// The Cohere backend returns one segment for the whole recording, so each
/// segment is split further using its word-level timings. Segments whose text
/// ends up empty (silent or quiet audio) are dropped, so a recording without
/// speech yields no segments at all.
fn segments_from_backend(segments: &[crispasr::SessionSegment]) -> Vec<TranscriptSegment> {
    segments
        .iter()
        .flat_map(split_segment_into_cues)
        .filter(|cue| !cue.text.is_empty())
        .collect()
}

/// Split one backend segment into readable subtitle cues.
///
/// Words without usable timestamps or without text are ignored. A segment
/// with fewer than two usable words keeps its own text and timestamps.
fn split_segment_into_cues(segment: &crispasr::SessionSegment) -> Vec<TranscriptSegment> {
    let words: Vec<&crispasr::SessionWord> = segment
        .words
        .iter()
        .filter(|word| word.has_timestamps() && !word.text.trim().is_empty())
        .collect();

    if words.len() < 2 {
        return vec![TranscriptSegment {
            start: segment.start,
            end: segment.end,
            text: segment.text.trim().to_string(),
        }];
    }

    // Word timings are only trustworthy when the words cover the segment
    // text. A chunk whose alignment failed still carries its text, so keeping
    // the segment as one cue preserves speech that would otherwise vanish from
    // the transcript and every export.
    let words_text = words
        .iter()
        .map(|word| word.text.trim())
        .collect::<Vec<_>>()
        .join(" ");
    if comparable_text(&words_text) != comparable_text(segment.text.trim()) {
        return vec![TranscriptSegment {
            start: segment.start,
            end: segment.end,
            text: segment.text.trim().to_string(),
        }];
    }

    let mut cues = Vec::new();
    let mut current: Vec<&crispasr::SessionWord> = Vec::new();

    for word in &words {
        if let Some(previous) = current.last() {
            let gap = word.start - previous.end;
            let cue_duration = word.end - current[0].start;
            let breaks = gap >= CUE_MAX_GAP_SECONDS
                || cue_duration > CUE_MAX_DURATION_SECONDS
                || current.len() >= CUE_MAX_WORDS;
            if breaks {
                cues.push(cue_from_words(&current));
                current.clear();
            }
        }

        current.push(word);

        // Sentence-ending punctuation closes the cue, but only once it holds
        // at least two words, so a lone word is never a cue of its own.
        if current.len() >= 2 && ends_with_break_punctuation(word) {
            cues.push(cue_from_words(&current));
            current.clear();
        }
    }

    if !current.is_empty() {
        cues.push(cue_from_words(&current));
    }

    cues
}

/// Build one cue from the words it groups.
fn cue_from_words(words: &[&crispasr::SessionWord]) -> TranscriptSegment {
    let text = words
        .iter()
        .map(|word| word.text.trim())
        .collect::<Vec<_>>()
        .join(" ");
    TranscriptSegment {
        start: words.first().map(|word| word.start).unwrap_or_default(),
        end: words.last().map(|word| word.end).unwrap_or_default(),
        text,
    }
}

/// Compare text ignoring whitespace and punctuation.
///
/// Word-level timings may omit punctuation while the segment text keeps it;
/// that alone does not mean text was lost. Letters and digits surviving on
/// both sides is the actual coverage check.
fn comparable_text(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

/// Whether a word ends with punctuation that closes a cue.
fn ends_with_break_punctuation(word: &crispasr::SessionWord) -> bool {
    match word.text.trim().chars().last() {
        Some(last) => CUE_BREAK_PUNCTUATION.contains(&last),
        None => false,
    }
}

/// Format seconds as `HH:MM:SS<separator>mmm`.
///
/// `separator` is `,` for SubRip and `.` for WebVTT.
fn format_timestamp(seconds: f64, separator: char) -> String {
    let total_millis = (seconds.max(0.0) * 1000.0).round() as u64;
    let millis = total_millis % 1000;
    let total_seconds = total_millis / 1000;
    let secs = total_seconds % 60;
    let mins = (total_seconds / 60) % 60;
    let hours = total_seconds / 3600;
    format!("{hours:02}:{mins:02}:{secs:02}{separator}{millis:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_count_is_clamped_once_for_session_and_reporting() {
        assert_eq!(clamp_thread_count(0), 1);
        assert_eq!(clamp_thread_count(4), 4);
        assert_eq!(clamp_thread_count(usize::MAX), i32::MAX as usize);
    }

    #[test]
    fn builds_srt_with_arabic_text() {
        let transcript = Transcript {
            language: "ar".into(),
            segments: vec![TranscriptSegment {
                start: 0.0,
                end: 2.5,
                text: "مرحبا".into(),
            }],
            text: "مرحبا".into(),
        };
        let srt = transcript.to_srt();
        assert!(srt.starts_with("1\n00:00:00,000 --> 00:00:02,500\nمرحبا"));
    }

    #[test]
    fn builds_vtt_timestamp() {
        let transcript = Transcript {
            language: "ar".into(),
            segments: vec![TranscriptSegment {
                start: 1.25,
                end: 3.0,
                text: "اختبار".into(),
            }],
            text: "اختبار".into(),
        };
        assert!(
            transcript
                .to_vtt()
                .contains("00:00:01.250 --> 00:00:03.000")
        );
    }

    #[test]
    fn formats_hours_and_minutes() {
        assert_eq!(format_timestamp(3661.5, ','), "01:01:01,500");
        assert_eq!(format_timestamp(0.0, '.'), "00:00:00.000");
        assert_eq!(format_timestamp(-1.0, ','), "00:00:00,000");
        assert_eq!(format_timestamp(7325.25, '.'), "02:02:05.250");
    }

    #[test]
    fn srt_numbers_segments_and_separates_cues() {
        let transcript = Transcript {
            language: "ar".into(),
            segments: vec![
                TranscriptSegment {
                    start: 0.0,
                    end: 1.0,
                    text: "أولى".into(),
                },
                TranscriptSegment {
                    start: 1.0,
                    end: 2.0,
                    text: "ثانية".into(),
                },
            ],
            text: "أولى\nثانية".into(),
        };
        assert_eq!(
            transcript.to_srt(),
            "1\n00:00:00,000 --> 00:00:01,000\nأولى\n\n2\n00:00:01,000 --> 00:00:02,000\nثانية\n"
        );
    }

    #[test]
    fn model_and_transcript_can_cross_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Transcript>();
        assert_send_sync::<TranscriptSegment>();
        // The desktop shell runs the transcription on a blocking worker.
        fn assert_send<T: Send>() {}
        assert_send::<TranscribeModel>();
    }

    #[test]
    fn vtt_starts_with_the_header() {
        let transcript = Transcript {
            language: "ar".into(),
            segments: vec![TranscriptSegment {
                start: 1.25,
                end: 3.0,
                text: "اختبار".into(),
            }],
            text: "اختبار".into(),
        };
        let vtt = transcript.to_vtt();
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.250 --> 00:00:03.000\nاختبار\n"));
    }

    fn word(text: &str, start: f64, end: f64) -> crispasr::SessionWord {
        crispasr::SessionWord {
            text: text.into(),
            start,
            end,
            confidence: 1.0,
            alternatives: Vec::new(),
        }
    }

    fn segment(
        text: &str,
        start: f64,
        end: f64,
        words: Vec<crispasr::SessionWord>,
    ) -> crispasr::SessionSegment {
        crispasr::SessionSegment {
            text: text.into(),
            start,
            end,
            words,
            no_speech_prob: -1.0,
            speaker: String::new(),
            tokens: Vec::new(),
        }
    }

    #[test]
    fn splits_a_segment_into_cues_on_a_silence_gap() {
        let segments = segments_from_backend(&[segment(
            "مرحبا بالعالم مرحبا",
            0.0,
            2.5,
            vec![
                word("مرحبا", 0.0, 0.5),
                word("بالعالم", 0.6, 1.0),
                word("مرحبا", 2.0, 2.5),
            ],
        )]);

        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].text, "مرحبا بالعالم");
        assert_eq!((segments[0].start, segments[0].end), (0.0, 1.0));
        assert_eq!(segments[1].text, "مرحبا");
        assert_eq!((segments[1].start, segments[1].end), (2.0, 2.5));
    }

    #[test]
    fn splits_a_segment_into_cues_after_punctuation() {
        let segments = segments_from_backend(&[segment(
            "أهلا وسهلا بالعالم. كيف",
            0.0,
            1.9,
            vec![
                word("أهلا", 0.0, 0.4),
                word("وسهلا", 0.5, 0.9),
                word("بالعالم.", 1.0, 1.4),
                word("كيف", 1.5, 1.9),
            ],
        )]);

        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].text, "أهلا وسهلا بالعالم.");
        assert_eq!((segments[0].start, segments[0].end), (0.0, 1.4));
        assert_eq!(segments[1].text, "كيف");
        assert_eq!((segments[1].start, segments[1].end), (1.5, 1.9));
    }

    #[test]
    fn splits_a_segment_into_cues_on_the_second_word_punctuation() {
        let segments = segments_from_backend(&[segment(
            "أهلا وسهلا. كيف",
            0.0,
            1.4,
            vec![
                word("أهلا", 0.0, 0.4),
                word("وسهلا.", 0.5, 0.9),
                word("كيف", 1.0, 1.4),
            ],
        )]);

        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].text, "أهلا وسهلا.");
        assert_eq!(segments[1].text, "كيف");
    }

    #[test]
    fn joins_word_texts_with_a_single_space() {
        let segments = segments_from_backend(&[segment(
            "مرحبا  بالعالم",
            0.0,
            1.0,
            vec![word(" مرحبا ", 0.0, 0.4), word("بالعالم ", 0.5, 1.0)],
        )]);

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "مرحبا بالعالم");
    }

    #[test]
    fn splits_a_segment_into_cues_when_a_cue_would_run_too_long() {
        let segments = segments_from_backend(&[segment(
            "أ ب ج د",
            0.0,
            8.0,
            vec![
                word("أ", 0.0, 2.0),
                word("ب", 2.0, 4.0),
                word("ج", 4.0, 6.0),
                word("د", 6.0, 8.0),
            ],
        )]);

        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].text, "أ ب ج");
        assert_eq!((segments[0].start, segments[0].end), (0.0, 6.0));
        assert_eq!(segments[1].text, "د");
    }

    #[test]
    fn splits_a_segment_into_cues_when_a_cue_would_hold_too_many_words() {
        let words: Vec<crispasr::SessionWord> = (0..13)
            .map(|index| {
                let start = f64::from(index) * 0.2;
                word(&format!("كلمة{index}"), start, start + 0.1)
            })
            .collect();
        let text = words
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let segments = segments_from_backend(&[segment(&text, 0.0, 2.5, words)]);

        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].text.split(' ').count(), 12);
        assert_eq!(segments[1].text, "كلمة12");
    }

    #[test]
    fn keeps_full_segment_text_when_the_word_list_is_incomplete() {
        let segments = segments_from_backend(&[segment(
            "مرحبا بالعالم تجميل",
            0.0,
            1.5,
            vec![
                word("مرحبا", -1.0, -1.0),
                word("", 0.2, 0.4),
                word("بالعالم", 0.5, 1.0),
                word("تجميل", 1.1, 1.5),
            ],
        )]);

        // Dropping the words that lack timestamps would silently lose
        // "مرحبا" from the transcript and every export, so the segment text is
        // kept as one cue instead of trusting partial word coverage.
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "مرحبا بالعالم تجميل");
        assert_eq!((segments[0].start, segments[0].end), (0.0, 1.5));
    }

    #[test]
    fn keeps_full_segment_text_when_words_cover_only_part_of_it() {
        let segments = segments_from_backend(&[segment(
            "أهلا وسهلا بالعالم",
            0.0,
            2.0,
            vec![word("أهلا", 0.0, 0.4), word("وسهلا", 0.5, 0.9)],
        )]);

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "أهلا وسهلا بالعالم");
        assert_eq!((segments[0].start, segments[0].end), (0.0, 2.0));
    }

    #[test]
    fn keeps_the_backend_segment_when_there_are_fewer_than_two_words() {
        let segments = segments_from_backend(&[segment(
            "  كلمة واحدة  ",
            3.0,
            4.0,
            vec![word("كلمة", 3.1, 3.4)],
        )]);

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "كلمة واحدة");
        assert_eq!((segments[0].start, segments[0].end), (3.0, 4.0));
    }

    #[test]
    fn drops_segments_with_empty_text() {
        let segments = segments_from_backend(&[
            segment("", 0.0, 1.0, Vec::new()),
            segment("   ", 1.0, 2.0, vec![word("نص", 1.0, 1.5)]),
            segment("نص", 2.0, 3.0, vec![word("نص", 2.0, 2.5)]),
        ]);

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "نص");
    }

    #[test]
    fn silent_audio_produces_no_segments() {
        let segments = segments_from_backend(&[segment("", 0.0, 12.0, Vec::new())]);
        assert!(segments.is_empty());
    }
}
