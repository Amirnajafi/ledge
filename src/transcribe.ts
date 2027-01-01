// The T panel (live transcript) and Settings → Transcribe (models, language, folder). State → markup, like
// panels.ts, except that lines are painted in place: they change every second while someone talks.
import { icons } from "./icons";
import { bytes, esc } from "./panels";
import { HOLD_KEYS, heldKey, pretty, type ActionId, type Shortcuts } from "./shortcuts";

export interface Line { id: number; speaker: string; at: number; text: string; live: boolean }
export interface TranscribeStatus {
  phase: "idle" | "loading" | "live" | "finishing";
  elapsed: number;
  warnings: string[];
  error: string | null;
  file: string | null;
}
export interface ModelInfo {
  id: string;
  name: string;
  maker: string;
  about: string;
  bytes: number;
  multilingual: boolean;
  /** The languages of a model that must be told which one is spoken, e.g. "uz-Latn"; else empty. */
  languages: string[];
  installed: boolean;
  downloading: number | null;
  unpacking: boolean;
  error: string | null;
}
export interface TranscribeSnapshot { status: TranscribeStatus; lines: Line[]; models: ModelInfo[]; default_folder: string }
/** Empty model = the first installed one; empty language = detect, or the model's first; empty folder = Documents.
 *  Dictation can use its own model; empty = the same one. */
export interface TranscribeSettings { model: string; language: string; folder: string; dictModel: string; dictLanguage: string }
export interface TranscribeData {
  status: TranscribeStatus;
  lines: Line[];
  models: ModelInfo[];
  defaultFolder: string;
  startedAt: number;
  settings: TranscribeSettings;
}

export const NO_TRANSCRIPT: Omit<TranscribeData, "settings"> = {
  status: { phase: "idle", elapsed: 0, warnings: [], error: null, file: null },
  lines: [],
  models: [],
  defaultFolder: "",
  startedAt: 0,
};

const LANGUAGES: [string, string][] = [
  ["", "Detect"], ["ar", "Arabic"], ["zh", "Chinese"], ["nl", "Dutch"], ["en", "English"], ["fr", "French"], ["de", "German"],
  ["he", "Hebrew"], ["hi", "Hindi"], ["id", "Indonesian"], ["it", "Italian"], ["ja", "Japanese"], ["ko", "Korean"], ["fa", "Persian"],
  ["pl", "Polish"], ["pt", "Portuguese"], ["ru", "Russian"], ["es", "Spanish"], ["sv", "Swedish"], ["tr", "Turkish"], ["uk", "Ukrainian"],
  ["ur", "Urdu"], ["vi", "Vietnamese"],
];

export function parseTranscribe(raw: string): TranscribeSettings {
  let v: Partial<TranscribeSettings> = {};
  try {
    v = (JSON.parse(raw || "{}") as Partial<TranscribeSettings> | null) ?? {};
  } catch {
    /* corrupt: defaults */
  }
  const text = (x: unknown) => (typeof x === "string" ? x : "");
  return { model: text(v.model), language: text(v.language), folder: text(v.folder), dictModel: text(v.dictModel), dictLanguage: text(v.dictLanguage) };
}

// ---------- languages ----------

const VARIANTS: Record<string, string> = {
  Latn: "Latin", Cyrl: "Cyrillic", "Latin-Russian": "Latin, Russian words", Hans: "Simplified", Hant: "Traditional", Hira: "Hiragana", Kana: "Katakana",
  Deva: "Devanagari", EG: "Egypt", IQ: "Iraq", MA: "Morocco", DZ: "Algeria", TN: "Tunisia", LY: "Libya", SD: "Sudan", YE: "Yemen", MR: "Mauritania",
};
const names = new Intl.DisplayNames(["en"], { type: "language", fallback: "code" });

/** "uz-Latn" → "Uzbek (Latin)" */
function languageName(code: string): string {
  const [base, ...rest] = code.split("-");
  const variant = rest.join("-");
  return `${names.of(base) ?? base}${variant ? ` (${VARIANTS[variant] ?? variant})` : ""}`;
}

/** What can be picked for `m`; nothing when it always finds out by itself. */
const languagesOf = (m: ModelInfo | undefined): [string, string][] =>
  m?.multilingual ? LANGUAGES : (m?.languages ?? []).map((code) => [code, languageName(code)]);

/** `wanted` if the model can take it, else its usual one. */
export function languageFor(m: ModelInfo | undefined, wanted: string): string {
  const all = languagesOf(m);
  return (all.find(([id]) => id === wanted) ?? all[0])?.[0] ?? "";
}

const baseLanguages = (m: ModelInfo): string => [...new Set(m.languages.map((c) => languageName(c.split("-")[0])))].join(", ");

/** TinyASR comes as many files that differ only in their languages. */
const isTiny = (m: ModelInfo): boolean => m.languages.length > 0;
const fullName = (m: ModelInfo): string => (isTiny(m) ? `${m.name} · ${baseLanguages(m)}` : m.name);

export const chosenModel = (d: TranscribeData): ModelInfo | undefined => {
  const ready = d.models.filter((m) => m.installed);
  return ready.find((m) => m.id === d.settings.model) ?? ready[0];
};

/** The model for dictation and its language. */
export function dictation(d: TranscribeData): { model: ModelInfo | undefined; language: string } {
  const own = d.models.find((m) => m.installed && m.id === d.settings.dictModel);
  const model = own ?? chosenModel(d);
  return { model, language: languageFor(model, own ? d.settings.dictLanguage : d.settings.language) };
}

const two = (n: number): string => String(n).padStart(2, "0");

function clock(secs: number): string {
  const s = Math.max(0, Math.floor(secs));
  const rest = `${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`;
  return s >= 3600 ? `${Math.floor(s / 3600)}:${rest}` : rest;
}

export const timer = (d: TranscribeData): string => clock((Date.now() - d.startedAt) / 1000);

/** Local date and time for the file name, without characters Windows forbids. */
export const stamp = (d: Date): string =>
  `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}.${two(d.getMinutes())}`;

// ---------- the transcript ----------

/** Neighbouring speakers get clearly different hues; "Me" keeps the accent colour. */
const hue = (speaker: string): number => (255 + (Number(speaker.match(/\d+/)?.[0]) || 0) * 137) % 360;

const lineHtml = (l: Line, same: boolean): string =>
  `<div class="said${l.live ? " live" : ""}${same ? " same" : ""}" data-line="${l.id}" data-at="${l.at}" data-who="${esc(l.speaker)}" style="--hue:${hue(l.speaker)}">
    <header><b>${esc(l.speaker || "…")}</b><span>${clock(l.at)}</span></header><p>${esc(l.text)}</p></div>`;

const linesHtml = (lines: Line[]): string => lines.map((l, i) => lineHtml(l, i > 0 && lines[i - 1].speaker === l.speaker)).join("");

const find = (list: HTMLElement, id: number) => list.querySelector<HTMLElement>(`[data-line="${id}"]`);

/** Shows the name only where the speaker changes. */
function relabel(el: Element | null): void {
  if (!(el instanceof HTMLElement)) return;
  const before = el.previousElementSibling as HTMLElement | null;
  el.classList.toggle("same", !!before && before.dataset.who === el.dataset.who);
}

/** Adds or updates one line, keeping the list in time order. */
export function paintLine(list: HTMLElement, l: Line): void {
  removeLine(list, l.id);
  let before = list.lastElementChild as HTMLElement | null;
  while (before && Number(before.dataset.at) > l.at) before = before.previousElementSibling as HTMLElement | null;
  if (before) before.insertAdjacentHTML("afterend", lineHtml(l, false));
  else list.insertAdjacentHTML("afterbegin", lineHtml(l, false));
  const el = find(list, l.id);
  relabel(el);
  relabel(el?.nextElementSibling ?? null);
}

export function removeLine(list: HTMLElement, id: number): void {
  const el = find(list, id);
  const next = el?.nextElementSibling ?? null;
  el?.remove();
  relabel(next);
}

// ---------- the T panel ----------

const fileName = (path: string): string => path.split(/[\\/]/).pop() ?? path;

export function transcribePanel(d: TranscribeData): string {
  const { phase, warnings, error, file } = d.status;
  const model = chosenModel(d);
  const head = `<h2>Transcribe <small>${esc(model ? fullName(model) : "")}</small></h2>`;
  if (!model && phase === "idle") {
    const busy = d.models.some((m) => m.downloading !== null || m.unpacking);
    return `${head}<p class="hint">Turns a meeting into text, live: everything your computer plays, plus your own voice. It all happens on this computer.</p>
      <button class="primary" data-transcribe="settings">${busy ? "Downloading a model…" : "Download a speech model first"}</button>`;
  }
  const button = {
    idle: `<button class="primary" data-transcribe="start">Start transcribe</button>`,
    loading: `<button class="primary" disabled>Getting ready…</button>`,
    live: `<button class="primary" disabled><span class="rec"></span>Live… <span data-timer>${timer(d)}</span></button>`,
    finishing: `<button class="primary" disabled>Finishing the last words…</button>`,
  }[phase];
  const notes = [...warnings.map((w) => `<p class="warn">${esc(w)}</p>`), error ? `<p class="warn error">${esc(error)}</p>` : ""].join("");
  const empty = phase === "live" ? "Listening…" : phase === "loading" ? "Loading the model. Allow the microphone and system audio if macOS asks." : "";
  const list = phase !== "idle" || d.lines.length ? `<div class="transcript" data-empty="${empty}">${linesHtml(d.lines)}</div>` : "";
  let foot = `<p class="hint">Saves to ${esc(d.settings.folder || d.defaultFolder)} when you end it.</p>`;
  if (phase === "live" || phase === "loading") foot = `<button class="danger-btn" data-transcribe="stop">End and save</button>`;
  else if (phase === "finishing") foot = "";
  else if (error && d.lines.length) foot = `<button class="danger-btn" data-transcribe="save">Save again</button>`;
  else if (file) foot = `<div class="list"><button class="row" data-transcribe="reveal" title="Show the file"><span class="ico-sm">${icons.folder}</span>
      <span class="xfer-body"><span class="name">Saved</span><span class="meta">${esc(fileName(file))}</span></span></button></div>`;
  return `${head}${button}${notes}${list}${foot}`;
}

// ---------- Settings → Transcribe ----------

const progress = (m: ModelInfo): [string, string] =>
  m.unpacking ? ["Unpacking…", "scaleX(1)"] : [`${bytes(m.downloading ?? 0)} of ${bytes(m.bytes)}`, `scaleX(${(m.downloading ?? 0) / m.bytes})`];

/** Moves the progress bars when nothing else changed. A redraw several times a second would swallow clicks. */
export function paintProgress(root: HTMLElement, before: ModelInfo[], now: ModelInfo[]): boolean {
  const shape = (ms: ModelInfo[]) => JSON.stringify(ms.map((m) => [m.id, m.installed, m.downloading !== null, m.unpacking, m.error]));
  if (shape(before) !== shape(now)) return false;
  for (const m of now.filter((x) => x.downloading !== null)) {
    const row = root.querySelector(`[data-model-row="${m.id}"]`);
    const [text, fill] = progress(m);
    row?.querySelector("[data-model-meta]")?.replaceChildren(text);
    row?.querySelector<HTMLElement>(".fill")?.style.setProperty("transform", fill);
  }
  return true;
}

function modelRow(m: ModelInfo, using: boolean): string {
  const act = (what: string, label: string) => `<button class="perm-action" data-model="${m.id}" data-model-do="${what}">${label}</button>`;
  const busy = m.downloading !== null || m.unpacking;
  let meta = `${esc(isTiny(m) ? baseLanguages(m) : m.about)} · ${bytes(m.bytes)}`;
  let actions = act("download", "Download");
  if (busy) {
    meta = progress(m)[0];
    actions = act("cancel", "Cancel");
  } else if (m.installed) {
    actions = `${using ? `<span class="perm-action">✓ In use</span>` : act("use", "Use")}
      <button class="icon-btn" data-model="${m.id}" data-model-do="delete" title="Delete ${esc(m.name)}" aria-label="Delete ${esc(m.name)}">${icons.trash}</button>`;
  }
  const bar = busy ? `<span class="track"><span class="fill" style="transform:${progress(m)[1]}"></span></span>` : "";
  const failed = m.error && !busy ? `<span class="meta failed">${esc(m.error)}</span>` : "";
  return `<div class="model" data-model-row="${m.id}"><span class="xfer-body"><span class="name">${esc(m.name)} <small class="meta">${esc(busy && isTiny(m) ? baseLanguages(m) : m.maker)}</small></span>
    <span class="meta" data-model-meta>${meta}</span>${bar}${failed}</span>${actions}</div>`;
}

const options = (all: [string, string][], chosen: string): string =>
  all.map(([id, name]) => `<option value="${esc(id)}"${id === chosen ? " selected" : ""}>${esc(name)}</option>`).join("");

const pick = (label: string, attribute: string, all: [string, string][], chosen: string): string =>
  `<label class="pick-row"><span>${label}</span><select ${attribute}>${options(all, chosen)}</select></label>`;

/** Hold to talk: the key, and the model that listens. */
function dictationSection(d: TranscribeData, keys: Shortcuts, recording: ActionId | null): string {
  const accel = keys.dictate;
  const rec = recording === "dictate";
  const held = heldKey(accel);
  const chips = HOLD_KEYS.map(([k, label]) => `<button class="chip" data-hold-key="${k}" aria-pressed="${held === k}">${label}</button>`).join("");
  const ready = d.models.filter((m) => m.installed);
  const { model, language } = dictation(d);
  const own = ready.some((m) => m.id === d.settings.dictModel) ? d.settings.dictModel : "";
  const choices: [string, string][] = [["", "Same as transcripts"], ...ready.map((m): [string, string] => [m.id, fullName(m)])];
  const languages = own ? languagesOf(model) : [];
  const fn = held === "Fn" ? `<p class="hint">If Fn also opens emoji or Apple's dictation: System Settings → Keyboard → “Press 🌐 key to” → Do Nothing.</p>` : "";
  return `<h3>Hold to talk</h3>
    <div class="list"><button class="row shortcut${rec ? " recording" : ""}" data-shortcut="dictate" aria-pressed="${rec}">
      <span class="name">Key<small>${rec ? "Esc cancels · Delete removes it" : "Hold it, speak, let go"}</small></span>
      <kbd class="${accel || rec ? "" : "empty"}">${esc(rec ? "Press keys…" : accel ? pretty(accel) : "Record")}</kbd></button></div>
    <div class="chips"><span class="hint">or one key:</span>${chips}</div>${fn}
    ${ready.length > 1 ? pick("Model", "data-dict-model", choices, own) : ""}
    ${languages.length > 1 ? pick("Spoken language", "data-dict-language", languages, language) : ""}
    <p class="hint">${ready.length ? "Types what you say where your cursor is. With no text field there, it's copied instead. If a key does nothing, another app may be using it." : "Download a model below first."}</p>`;
}

export function transcribeTab(d: TranscribeData, keys: Shortcuts, recording: ActionId | null): string {
  const using = chosenModel(d);
  const languages = languagesOf(using);
  const shown = (m: ModelInfo) => !isTiny(m) || m.installed || m.downloading !== null || m.unpacking || m.error;
  const tiny = d.models.filter((m) => !shown(m));
  const more = tiny
    .flatMap((m) => [...new Set(m.languages.map((c) => c.split("-")[0]))].map((base): [string, string] => [`${m.id}:${base}`, languageName(base)]))
    .sort((a, b) => a[1].localeCompare(b[1]));
  const folder = esc(d.settings.folder || d.defaultFolder);
  return `${dictationSection(d, keys, recording)}
    <h3>Transcripts</h3>
    <div class="list"><button class="row" data-transcribe="folder"><span class="ico-sm">${icons.folder}</span>
      <span class="xfer-body"><span class="name" title="${folder}">${folder}</span></span><span class="perm-action">Choose…</span></button></div>
    ${languages.length > 1 ? pick("Spoken language", "data-language", languages, languageFor(using, d.settings.language)) : ""}
    <h3>Models</h3><div class="list models">${d.models.filter(shown).map((m) => modelRow(m, m.id === using?.id)).join("")}
      ${more.length ? `<div class="model"><span class="xfer-body"><span class="name">TinyASR <small class="meta">Telegram</small></span>
        <span class="meta">Very small (about 35 MB) and instant. Pick your language</span></span>
        <select data-tiny aria-label="Download TinyASR for a language"><option value="">Add…</option>${options(more, "")}</select></div>` : ""}</div>
    <p class="hint">Models run on this computer. No sound or text leaves it.</p>`;
}
