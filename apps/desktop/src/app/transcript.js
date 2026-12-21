// Pure helpers for turning a transcript into timestamps and subtitle files.
//
// Nothing here touches the DOM or Tauri, so the helpers stay testable and the
// view can stay small. The cue timestamps mirror the Rust wrapper in
// `crates/tafseel-asr`, so an exported subtitle file is byte-identical to the
// one the backend would have written.

const LANGUAGE_LABELS = {
  auto: "Auto detect",
  ar: "Arabic",
  en: "English",
};

function pad(value, size = 2) {
  return String(value).padStart(size, "0");
}

function secondsOf(value) {
  const number = Number(value);
  return Number.isFinite(number) ? number : 0;
}

/**
 * Format a cue timestamp as `HH:MM:SS<separator>mmm`.
 *
 * `separator` is `,` for SubRip and `.` for WebVTT, matching the Rust
 * wrapper.
 */
export function cueTimestamp(seconds, separator = ",") {
  const totalMillis = Math.round(Math.max(0, secondsOf(seconds)) * 1000);
  const millis = totalMillis % 1000;
  const totalSeconds = Math.floor(totalMillis / 1000);
  const secs = totalSeconds % 60;
  const mins = Math.floor(totalSeconds / 60) % 60;
  const hours = Math.floor(totalSeconds / 3600);
  return `${pad(hours)}:${pad(mins)}:${pad(secs)}${separator}${pad(millis, 3)}`;
}

/**
 * Format a duration for the segment list, as `MM:SS.d`.
 *
 * Hours are only added once the audio is longer than an hour, so the common
 * case stays short.
 */
export function formatTimestamp(seconds) {
  const tenths = Math.round(Math.max(0, secondsOf(seconds)) * 10);
  const totalSeconds = Math.floor(tenths / 10);
  const fraction = tenths % 10;
  const secs = totalSeconds % 60;
  const mins = Math.floor(totalSeconds / 60) % 60;
  const hours = Math.floor(totalSeconds / 3600);
  const tail = `${pad(secs)}.${fraction}`;
  return hours > 0 ? `${pad(hours)}:${pad(mins)}:${tail}` : `${pad(mins)}:${tail}`;
}

/**
 * The segments of a transcript, as a list.
 *
 * A missing or malformed result yields an empty list instead of throwing.
 */
export function segmentsOf(result) {
  const segments = result?.segments;
  return Array.isArray(segments) ? segments : [];
}

/**
 * Render segments as SubRip (`.srt`) subtitles.
 */
export function toSrt(segments) {
  let out = "";
  segmentsOf({ segments }).forEach((segment, index) => {
    if (index > 0) out += "\n";
    out += `${index + 1}\n${cueTimestamp(segment.start, ",")} --> ${cueTimestamp(segment.end, ",")}\n${segmentText(segment)}\n`;
  });
  return out;
}

/**
 * Render segments as WebVTT (`.vtt`) subtitles.
 */
export function toVtt(segments) {
  let out = "WEBVTT\n\n";
  for (const segment of segmentsOf({ segments })) {
    out += `${cueTimestamp(segment.start, ".")} --> ${cueTimestamp(segment.end, ".")}\n${segmentText(segment)}\n\n`;
  }
  return out;
}

/**
 * Join the segment text into a plain transcript, one line per segment.
 */
export function plainText(segments) {
  return segmentsOf({ segments })
    .map((segment) => segmentText(segment))
    .join("\n");
}

/**
 * The display name of a language code.
 */
export function languageLabel(code) {
  const value = String(code ?? "").trim();
  if (!value) return "Unknown";
  return LANGUAGE_LABELS[value.toLowerCase()] ?? value;
}

/**
 * The text of one segment, on a single line.
 *
 * Line breaks and repeated spaces are collapsed, so a cue can never break
 * the structure of an exported subtitle file.
 */
function segmentText(segment) {
  return String(segment?.text ?? "")
    .replace(/\s+/g, " ")
    .trim();
}
