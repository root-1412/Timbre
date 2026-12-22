export function formatMb(mb) {
  if (mb === null || mb === undefined) return "—";
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${Math.round(mb)} MB`;
}

export function estimateTranscriptionMinutes(rtf, clipSeconds = 240) {
  if (!rtf) return null;
  if (!Number.isFinite(clipSeconds) || clipSeconds <= 0) return null;
  return `${Math.max(0.1, (clipSeconds * rtf) / 60).toFixed(1)} min`;
}

export function modelSizeMb(model) {
  const bytes = (model.files ?? []).reduce((sum, file) => sum + (file.size_bytes || 0), 0);
  return bytes / (1024 * 1024);
}

export function baseName(path) {
  const parts = String(path ?? "").split(/[\\/]/);
  return parts[parts.length - 1] || String(path ?? "");
}
