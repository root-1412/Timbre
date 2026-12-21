// Local project shelf backed by localStorage. Projects are plain data so a
// saved mixer/editor session can be re-opened by re-decoding its source paths.

export const PROJECTS_KEY = "tafseel.projects";
export const PROJECT_KINDS = ["mixer", "editor", "clean", "music"];

const KIND_LABEL = {
  mixer: "Mixer",
  editor: "Editor",
  clean: "Clean",
  music: "Music stems",
};

export function kindLabel(kind) {
  return KIND_LABEL[kind] ?? "Project";
}

function storage() {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

export function createId() {
  try {
    if (globalThis.crypto?.randomUUID) return `proj-${globalThis.crypto.randomUUID()}`;
  } catch {
    // Fall through to the timestamp form.
  }
  return `proj-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

function cleanName(value, fallback) {
  const name = typeof value === "string" ? value.trim() : "";
  return name || fallback;
}

function normalize(entry) {
  if (!entry || typeof entry !== "object") return null;
  if (!PROJECT_KINDS.includes(entry.kind)) return null;
  if (typeof entry.id !== "string" || !entry.id) return null;
  return {
    id: entry.id,
    name: cleanName(entry.name, kindLabel(entry.kind)),
    kind: entry.kind,
    updated_at: Number.isFinite(entry.updated_at) ? entry.updated_at : 0,
    data: entry.data && typeof entry.data === "object" ? entry.data : {},
  };
}

function readAll() {
  const store = storage();
  if (!store) return [];
  let raw = null;
  try {
    raw = store.getItem(PROJECTS_KEY);
  } catch {
    return [];
  }
  if (!raw) return [];
  let parsed = null;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return [];
  }
  if (!Array.isArray(parsed)) return [];
  return parsed.map(normalize).filter(Boolean);
}

function writeAll(projects) {
  const store = storage();
  if (!store) return;
  try {
    store.setItem(PROJECTS_KEY, JSON.stringify(projects));
  } catch {
    // Storage may be full or locked down; the session still works.
  }
}

export function listProjects() {
  return readAll().sort((left, right) => right.updated_at - left.updated_at);
}

export function getProject(id) {
  return readAll().find((project) => project.id === id);
}

export function saveProject(input = {}) {
  const kind = PROJECT_KINDS.includes(input.kind) ? input.kind : "mixer";
  const existing = input.id ? readAll().find((project) => project.id === input.id) : null;
  const project = {
    id: existing?.id ?? (typeof input.id === "string" && input.id ? input.id : createId()),
    name: cleanName(input.name, existing?.name ?? kindLabel(kind)),
    kind,
    updated_at: Number.isFinite(input.updated_at)
      ? input.updated_at
      : Math.max(Date.now(), (existing?.updated_at ?? 0) + 1),
    data: input.data && typeof input.data === "object" ? input.data : {},
  };

  const projects = readAll().filter((entry) => entry.id !== project.id);
  projects.push(project);
  writeAll(projects);
  return project;
}

export function removeProject(id) {
  const projects = readAll();
  const remaining = projects.filter((project) => project.id !== id);
  writeAll(remaining);
  return remaining.length !== projects.length;
}
