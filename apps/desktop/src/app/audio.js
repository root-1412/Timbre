// Small, framework-free audio helpers shared by the Mixer and Editor views.
// Kept pure so they can be unit-tested without a browser or Web Audio, except
// `decodeFile`, which fetches and decodes audio through a supplied context.

import { convertFileSrc } from "@tauri-apps/api/core";

export const AUDIO_EXTENSIONS = ["wav", "flac", "mp3", "m4a", "aac", "mp4", "mkv", "mov", "webm"];

export async function decodeFile(decodedPath, audioContext) {
  const response = await fetch(convertFileSrc(decodedPath));
  if (!response.ok) throw new Error(`could not read the decoded audio (${response.status})`);
  const data = await response.arrayBuffer();
  return audioContext.decodeAudioData(data);
}

export function clamp(value, min, max) {
  const number = Number(value);
  if (!Number.isFinite(number)) return min;
  return Math.min(max, Math.max(min, number));
}

export function dbToGain(db) {
  return 10 ** (clamp(db, -96, 24) / 20);
}

export function formatDuration(seconds) {
  const total = Math.max(0, Number(seconds) || 0);
  const minutes = Math.floor(total / 60);
  const remainder = total - minutes * 60;
  const secs = Math.floor(remainder);
  const centis = Math.floor((remainder - secs) * 100);
  return `${minutes}:${String(secs).padStart(2, "0")}.${String(centis).padStart(2, "0")}`;
}

export function effectiveMute(stem, anySolo) {
  return Boolean(stem?.mute) || (Boolean(anySolo) && !stem?.solo);
}

export const MIX_GAIN_MIN = -24;
export const MIX_GAIN_MAX = 24;
export const MIX_PAN_MIN = -1;
export const MIX_PAN_MAX = 1;
export const MIX_OFFSET_MIN = -500;
export const MIX_OFFSET_MAX = 500;

// Shape audible mixer stems for the Rust `render_mix` command.
export function buildMixExportStems(stems, anySolo) {
  return (stems ?? [])
    .filter((stem) => stem?.decodedPath && !effectiveMute(stem, anySolo))
    .map((stem) => ({
      path: stem.decodedPath,
      gain_db: clamp(stem.gainDb ?? 0, MIX_GAIN_MIN, MIX_GAIN_MAX),
      pan: clamp(stem.pan ?? 0, MIX_PAN_MIN, MIX_PAN_MAX),
      mute: false,
      offset_ms: clamp(stem.offsetMs ?? 0, MIX_OFFSET_MIN, MIX_OFFSET_MAX),
    }));
}

// Reduce a channel to at most `buckets` peak values in the 0..1 range.
export function computePeaks(channelData, buckets = 400) {
  const data = channelData ?? [];
  const count = Math.max(1, Math.floor(buckets));
  const peaks = new Float32Array(count);
  if (!data.length) return peaks;
  const size = data.length / count;
  for (let index = 0; index < count; index += 1) {
    const start = Math.floor(index * size);
    const end = Math.min(data.length, Math.max(start + 1, Math.floor((index + 1) * size)));
    let peak = 0;
    for (let sample = start; sample < end; sample += 1) {
      const value = Math.abs(data[sample]);
      if (value > peak) peak = value;
    }
    peaks[index] = Math.min(1, peak);
  }
  return peaks;
}

// Average a multichannel AudioBuffer down to mono for waveform drawing.
export function monoPeaks(buffer, buckets = 400) {
  if (!buffer || !buffer.numberOfChannels) return computePeaks([], buckets);
  const channels = buffer.numberOfChannels;
  const frames = buffer.length;
  const mono = new Float32Array(frames);
  for (let channel = 0; channel < channels; channel += 1) {
    const data = buffer.getChannelData(channel);
    for (let frame = 0; frame < frames; frame += 1) {
      mono[frame] += data[frame] / channels;
    }
  }
  return computePeaks(mono, buckets);
}

export function mixDurationSeconds(stems) {
  let longest = 0;
  for (const stem of stems ?? []) {
    const duration = stem?.buffer?.duration;
    if (!Number.isFinite(duration)) continue;
    const offsetSeconds = (Number(stem.offsetMs) || 0) / 1000;
    longest = Math.max(longest, Math.max(0, offsetSeconds + duration));
  }
  return longest;
}

export function mixLoopRegion(stems, loopStartMs = 0, loopEndMs = 0) {
  const totalMs = Math.max(0, mixDurationSeconds(stems) * 1000);
  if (totalMs <= 0) return { start: 0, end: 0, totalMs: 0 };
  const maxStart = Math.max(0, totalMs - 1);
  const start = clamp(loopStartMs, 0, maxStart);
  const end = loopEndMs > start ? clamp(loopEndMs, 0, totalMs) : totalMs;
  return { start, end: Math.max(end, Math.min(totalMs, start + 1)), totalMs };
}

export function trimRegion(startMs, endMs, durationMs) {
  const duration = Math.max(0, Number(durationMs) || 0);
  let start = clamp(startMs, 0, duration);
  let end = clamp(endMs, 0, duration);
  if (end < start) [start, end] = [end, start];
  if (end - start < 1 && duration >= 1) {
    if (start + 1 <= duration) end = start + 1;
    else start = Math.max(0, end - 1);
  }
  return { start, end };
}
