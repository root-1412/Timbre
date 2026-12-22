//! Timbre speech recognition.
//!
//! Wraps CrispASR's Cohere backend (`cohere_v2`) behind a small serializable
//! API: load a model and transcribe mono audio into timestamped segments.
//!
//! Display and subtitle export formatting live in the desktop frontend
//! (`apps/desktop/src/app/transcript.js`), which owns the single implementation
//! of TXT/SRT/VTT rendering.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use timbre_engine::error::EngineError;
use timbre_engine::wav::Audio;

/// Error type returned by all fallible `timbre-asr` operations.
#[derive(Debug, thiserror::Error)]
pub enum AsrError {
    /// The audio does not use the backend's required sample rate.
    #[error("transcription requires {expected} Hz audio, got {actual} Hz")]
    UnsupportedSampleRate { expected: u32, actual: u32 },
    /// The audio has no channels to transcribe.
    #[error("audio has no channels to transcribe")]
    EmptyAudio,
    /// Audio processing needed before transcription failed.
    #[error(transparent)]
    Audio(#[from] EngineError),
    /// The model path cannot be passed to the native backend.
    #[error("model path is not valid UTF-8: {}", .path.display())]
    InvalidModelPath { path: PathBuf },
    /// The backend could not open the model file.
    #[error("could not open the transcription model {}: {source}", .path.display())]
    ModelLoad {
        path: PathBuf,
        #[source]
        source: BackendError,
    },
    /// The backend failed while transcribing.
    #[error("transcription failed: {source}")]
    Transcription {
        #[source]
        source: BackendError,
    },
    /// A requested language is not a valid ISO 639-1 code.
    #[error("invalid language code {value:?}: expected an ISO 639-1 code like \"ar\" or \"en\"")]
    InvalidLanguage { value: String },
}

/// An error message reported by the CrispASR backend.
///
/// The native wrapper only exposes backend failures as strings; this newtype
/// preserves that message as the [`AsrError`] source instead of flattening it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct BackendError(String);

impl BackendError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// Result alias used by the ASR crate.
pub type Result<T> = std::result::Result<T, AsrError>;

/// Backend name CrispASR uses for the Cohere Transcribe GGUF models.
const BACKEND: &str = "cohere_v2";

/// Sample rate required by the transcription backend.
pub const SAMPLE_RATE: u32 = 16_000;

/// Channel count the transcription backend is prepared to receive (mono).
pub const CHANNELS: u32 = 1;

/// Silence, in seconds, between two words that starts a new subtitle cue.
const CUE_MAX_GAP_SECONDS: f64 = 0.8;

/// Longest duration, in seconds, of a single subtitle cue.
const CUE_MAX_DURATION_SECONDS: f64 = 6.0;

/// Most words a single subtitle cue may hold.
const CUE_MAX_WORDS: usize = 12;

/// Punctuation that ends a cue once the cue holds at least two words.
const CUE_BREAK_PUNCTUATION: [char; 6] = ['.', '?', '!', '؟', '،', ','];

/// A validated ISO 639-1 language code, normalized to lowercase.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LanguageCode(String);

impl LanguageCode {
    /// Parse an ISO 639-1 code (two ASCII letters) and normalize it.
    ///
    /// # Errors
    /// Returns [`AsrError::InvalidLanguage`] when `value` is not a two-letter
    /// ASCII code.
    pub fn parse(value: &str) -> Result<Self> {
        let trimmed = value.trim();
        if trimmed.len() == 2 && trimmed.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            Ok(Self(trimmed.to_ascii_lowercase()))
        } else {
            Err(AsrError::InvalidLanguage {
                value: value.to_string(),
            })
        }
    }

    /// The normalized lowercase language code.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LanguageCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::str::FromStr for LanguageCode {
    type Err = AsrError;

    fn from_str(value: &str) -> Result<Self> {
        Self::parse(value)
    }
}

/// Requested language for a transcription run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LanguageHint {
    /// Let the model detect the spoken language.
    #[default]
    Auto,
    /// Force a specific language.
    Code(LanguageCode),
}

impl LanguageHint {
    /// Parse a language selection from a user-facing value.
    ///
    /// Blank values and `"auto"` (case-insensitive) select [`LanguageHint::Auto`];
    /// any other value must be an ISO 639-1 code.
    ///
    /// # Errors
    /// Returns [`AsrError::InvalidLanguage`] for a non-empty value that is not
    /// `"auto"` or a valid ISO 639-1 code.
    pub fn parse(value: &str) -> Result<Self> {
        let trimmed = value.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            return Ok(Self::Auto);
        }
        LanguageCode::parse(trimmed).map(Self::Code)
    }

    fn backend_code(&self) -> Option<&str> {
        match self {
            Self::Auto => None,
            Self::Code(code) => Some(code.as_str()),
        }
    }
}

impl std::str::FromStr for LanguageHint {
    type Err = AsrError;

    fn from_str(value: &str) -> Result<Self> {
        Self::parse(value)
    }
}

/// Language attached to a finished [`Transcript`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptLanguage {
    /// No usable language was reported and none was requested.
    Auto,
    /// The backend's detector reported this language.
    Detected(LanguageCode),
    /// The backend reported no usable detection, so the requested language is kept.
    Requested(LanguageCode),
}

impl TranscriptLanguage {
    /// The language code string exposed to clients (`"auto"` for the fallback).
    pub fn as_str(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Detected(code) | Self::Requested(code) => code.as_str(),
        }
    }
}

impl fmt::Display for TranscriptLanguage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for TranscriptLanguage {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for TranscriptLanguage {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        match LanguageHint::parse(&value) {
            Ok(LanguageHint::Auto) => Ok(Self::Auto),
            Ok(LanguageHint::Code(code)) => Ok(Self::Requested(code)),
            Err(_) => Ok(Self::Auto),
        }
    }
}

/// Options for a single transcription run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TranscribeOptions {
    /// Requested language, defaulting to automatic detection.
    pub language: LanguageHint,
}

impl TranscribeOptions {
    /// Options that let the model detect the spoken language.
    pub fn auto() -> Self {
        Self::default()
    }

    /// Options that request a specific language hint.
    pub fn with_language(language: LanguageHint) -> Self {
        Self { language }
    }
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
    /// does not report a detection. Serializes to the ISO 639-1 code or
    /// `"auto"` for the automatic fallback.
    pub language: TranscriptLanguage,
    /// The segments, in the order the backend produced them.
    pub segments: Vec<TranscriptSegment>,
    /// All segment text, joined with newlines.
    pub text: String,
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
    ///
    /// # Errors
    /// Returns [`AsrError::InvalidModelPath`] when the path is not valid UTF-8
    /// or [`AsrError::ModelLoad`] when the backend cannot open the model.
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

    /// Transcribe audio into a [`Transcript`].
    ///
    /// The audio must be 16 kHz float PCM. Multi-channel input is mixed down to
    /// mono inside this boundary.
    ///
    /// # Errors
    /// Returns [`AsrError::UnsupportedSampleRate`] or [`AsrError::EmptyAudio`]
    /// when the audio format is not supported, [`AsrError::Audio`] when
    /// downmixing fails, and [`AsrError::Transcription`] when the backend
    /// fails.
    pub fn transcribe(&self, audio: &Audio, options: &TranscribeOptions) -> Result<Transcript> {
        validate_audio_format(audio)?;
        let mono;
        let pcm = if audio.channels().len() == 1 {
            &audio.channels()[0]
        } else {
            mono = audio.to_mono()?;
            &mono.channels()[0]
        };

        let hint = options.language.backend_code();
        let segments = self
            .session
            .transcribe_with_language(pcm, hint)
            .map_err(|message| AsrError::Transcription {
                source: BackendError::new(message),
            })?;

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
        let language = match LanguageCode::parse(&detected) {
            Ok(code) => TranscriptLanguage::Detected(code),
            Err(_) => match &options.language {
                LanguageHint::Code(code) => TranscriptLanguage::Requested(code.clone()),
                LanguageHint::Auto => TranscriptLanguage::Auto,
            },
        };

        Ok(Transcript {
            language,
            segments,
            text,
        })
    }
}

fn validate_audio_format(audio: &Audio) -> Result<()> {
    if audio.sample_rate() != SAMPLE_RATE {
        return Err(AsrError::UnsupportedSampleRate {
            expected: SAMPLE_RATE,
            actual: audio.sample_rate(),
        });
    }
    if audio.channels().is_empty() {
        return Err(AsrError::EmptyAudio);
    }
    Ok(())
}

fn clamp_thread_count(threads: usize) -> usize {
    threads.clamp(1, i32::MAX as usize)
}

fn open_session(path: &Path, threads: usize) -> Result<crispasr::Session> {
    let model_path = path.to_str().ok_or_else(|| AsrError::InvalidModelPath {
        path: path.to_path_buf(),
    })?;
    let threads = threads as i32;
    crispasr::Session::open_with_backend(model_path, BACKEND, threads).map_err(|message| {
        AsrError::ModelLoad {
            path: path.to_path_buf(),
            source: BackendError::new(message),
        }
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
    fn transcribe_boundary_requires_the_backend_sample_rate() {
        let wrong = Audio::from_channels(48_000, vec![vec![0.0; 10]]).unwrap();
        let error = validate_audio_format(&wrong).unwrap_err();
        assert!(matches!(
            &error,
            AsrError::UnsupportedSampleRate {
                expected,
                actual
            } if *expected == SAMPLE_RATE && *actual == 48_000
        ));
        assert!(error.to_string().contains("16000"), "{error}");
        assert!(error.to_string().contains("48000"), "{error}");

        let valid = Audio::from_channels(SAMPLE_RATE, vec![vec![0.0; 10]]).unwrap();
        assert!(validate_audio_format(&valid).is_ok());
    }

    #[test]
    fn language_hints_parse_once_and_reject_invalid_codes() {
        assert_eq!(LanguageHint::parse("").unwrap(), LanguageHint::Auto);
        assert_eq!(LanguageHint::parse(" auto ").unwrap(), LanguageHint::Auto);
        assert_eq!(
            LanguageHint::parse(" AR ").unwrap(),
            LanguageHint::Code(LanguageCode::parse("ar").unwrap())
        );
        assert_eq!(
            LanguageHint::parse("ar").unwrap().backend_code(),
            Some("ar")
        );
        assert_eq!(LanguageHint::Auto.backend_code(), None);
        assert!(matches!(
            LanguageHint::parse("english"),
            Err(AsrError::InvalidLanguage { .. })
        ));
        assert!(matches!(
            LanguageCode::parse("a1"),
            Err(AsrError::InvalidLanguage { .. })
        ));
    }

    #[test]
    fn transcript_language_uses_codes_without_backend_sentinels() {
        let arabic = LanguageCode::parse("ar").unwrap();
        assert_eq!(TranscriptLanguage::Detected(arabic.clone()).as_str(), "ar");
        assert_eq!(TranscriptLanguage::Requested(arabic).as_str(), "ar");
        assert_eq!(TranscriptLanguage::Auto.as_str(), "auto");
        assert_eq!(TranscriptLanguage::Auto.to_string(), "auto");
    }

    #[test]
    fn asr_error_is_a_typed_send_sync_error() {
        fn assert_error<T: std::error::Error + Send + Sync + 'static>() {}
        assert_error::<AsrError>();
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
