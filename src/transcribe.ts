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
/** Empty model = the first installed one; empty language = detect, or the model's usual ones; empty folder = Documents.
 *  For TinyASR the language is a list, "en,fa". Dictation can use its own model; empty = the same one.
 *  `tidy`: clean up dictated text before it's typed. */
export interface TranscribeSettings { model: string; language: string; folder: string; dictModel: string; dictLanguage: string; tidy: boolean }
export interface TranscribeData {
  status: TranscribeStatus;
  lines: Line[];
  /** The speech models as downloaded; TinyASR is one file per group of languages. */
  models: ModelInfo[];
  /** The model that cleans up dictated text. */
  writer: ModelInfo | undefined;
  defaultFolder: string;
  startedAt: number;
  settings: TranscribeSettings;
}

export const NO_TRANSCRIPT: Omit<TranscribeData, "settings"> = {
  status: { phase: "idle", elapsed: 0, warnings: [], error: null, file: null },
  lines: [],
  models: [],
  writer: undefined,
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
  return { model: text(v.model), language: text(v.language), folder: text(v.folder), dictModel: text(v.dictModel), dictLanguage: text(v.dictLanguage), tidy: v.tidy === true };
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

const baseOf = (code: string): string => code.split("-")[0];
const baseLanguages = (m: ModelInfo): string => [...new Set(m.languages.map((c) => languageName(baseOf(c))))].join(", ");

/** TinyASR comes as many files that differ only in their languages. Together they are used as one model, `TINY`. */
const isTiny = (m: ModelInfo): boolean => m.languages.length > 0;
const TINY = "tiny";
const packs = (d: TranscribeData): ModelInfo[] => d.models.filter((m) => m.installed && isTiny(m));

/** What can be chosen to listen with: the downloaded models, all of TinyASR as one. */
function ready(d: TranscribeData): ModelInfo[] {
  const tiny = packs(d);
  const one = tiny.length ? [{ ...tiny[0], id: TINY, languages: [...new Set(tiny.flatMap((m) => m.languages))] }] : [];
  return [...d.models.filter((m) => m.installed && !isTiny(m)), ...one];
}

/** `wanted` as far as the model can take it, else its usual language; for TinyASR the usual one of every file. */
export function languageFor(d: TranscribeData, m: ModelInfo | undefined, wanted: string): string {
  if (m?.id !== TINY) return m?.multilingual && LANGUAGES.some(([id]) => id === wanted) ? wanted : "";
  const known = wanted.split(",").filter((code) => m.languages.includes(code));
  return (known.length ? known : [...new Set(packs(d).map((p) => p.languages[0]))]).join(",");
}

/** Until 0.1.29 every TinyASR file was a model of its own. Keeps the language used with it, and adds the other files'. */
export function upgradeTiny(d: TranscribeData): void {
  const old = (id: string) => id.startsWith("tiny-");
  const join = (id: string, language: string) => {
    const usual = (m: ModelInfo) => (m.id === id && m.languages.includes(language) ? language : m.languages[0]);
    return packs(d).map(usual).join(",");
  };
  const s = d.settings;
  if (old(s.model)) Object.assign(s, { language: join(s.model, s.language), model: TINY });
  if (old(s.dictModel)) Object.assign(s, { dictLanguage: join(s.dictModel, s.dictLanguage), dictModel: TINY });
}

/** Adds or removes one of the languages in "en,fa", never the last. Two spellings of a language sound the same, so only one of them fits. */
export function toggleLanguage(list: string, code: string): string {
  const all = list.split(",");
  const next = all.includes(code) ? all.filter((c) => c !== code) : [...all.filter((c) => c && baseOf(c) !== baseOf(code)), code];
  return next.length ? next.join(",") : list;
}

/** TinyASR's languages once `code` is there too. */
export function withLanguage(d: TranscribeData, of: "language" | "dictLanguage", code: string): string {
  const now = languageFor(d, ready(d).find((m) => m.id === TINY), d.settings[of]);
  return now.split(",").includes(code) ? now : toggleLanguage(now, code);
}

export const chosenModel = (d: TranscribeData): ModelInfo | undefined => ready(d).find((m) => m.id === d.settings.model) ?? ready(d)[0];

/** The model for dictation and its language. */
export function dictation(d: TranscribeData): { model: ModelInfo | undefined; language: string } {
  const own = ready(d).find((m) => m.id === d.settings.dictModel);
  const model = own ?? chosenModel(d);
  return { model, language: languageFor(d, model, own ? d.settings.dictLanguage : d.settings.language) };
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
  const head = `<h2>Transcribe <small>${esc(model?.name ?? "")}</small></h2>`;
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

/** `using`: null for a model that isn't chosen here. */
function modelRow(m: ModelInfo, using: boolean | null): string {
  const act = (what: string, label: string) => `<button class="perm-action" data-model="${m.id}" data-model-do="${what}">${label}</button>`;
  const busy = m.downloading !== null || m.unpacking;
  let meta = `${esc(isTiny(m) ? baseLanguages(m) : m.about)} · ${bytes(m.bytes)}`;
  let actions = act("download", "Download");
  if (busy) {
    meta = progress(m)[0];
    actions = act("cancel", "Cancel");
  } else if (m.installed) {
    actions = `${using === null ? "" : using ? `<span class="perm-action">✓ In use</span>` : act("use", "Use")}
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

/** One language from a list, or for TinyASR any of those downloaded. `of`: the setting it changes. */
function languagePicker(m: ModelInfo | undefined, chosen: string, of: "language" | "dictLanguage"): string {
  if (m?.multilingual) return pick("Spoken language", `data-language="${of}"`, LANGUAGES, chosen);
  if (m?.id !== TINY || m.languages.length < 2) return "";
  const on = chosen.split(",");
  const chips = m.languages.map((c) => `<button class="chip" data-speak="${esc(c)}" data-speak-of="${of}" aria-pressed="${on.includes(c)}">${esc(languageName(c))}</button>`);
  return `<div class="chips"><span class="hint">You speak:</span>${chips.join("")}</div>
    ${on.length > 1 ? `<p class="hint">${of === "dictLanguage" ? "Ledge hears which one it is, each time you hold the key." : "Ledge hears which one it is, sentence by sentence."}</p>` : ""}`;
}

/** The switch for cleaning up dictated text, and its model. */
function tidySection(d: TranscribeData): string {
  const m = d.writer;
  if (!m) return "";
  const on = d.settings.tidy;
  const why = m.installed || on ? "" : `<p class="hint">Needs a download of ${bytes(m.bytes)} once, and about 3 GB of memory while you dictate.</p>`;
  const row = on || m.installed || m.downloading !== null || m.unpacking || m.error ? `<div class="list models">${modelRow(m, null)}</div>` : "";
  return `<div class="list"><button class="row toggle" role="switch" aria-checked="${on}" data-tidy>
      <span class="name">Clean up the text<small>${on ? "Fixes grammar, makes lists" : "Off: typed as spoken, fastest"}</small></span><span class="knob"></span></button></div>
    ${row}${why}`;
}

/** Hold to talk: the key, and the model that listens. */
function dictationSection(d: TranscribeData, keys: Shortcuts, recording: ActionId | null): string {
  const accel = keys.dictate;
  const rec = recording === "dictate";
  const held = heldKey(accel);
  const chips = HOLD_KEYS.map(([k, label]) => `<button class="chip" data-hold-key="${k}" aria-pressed="${held === k}">${label}</button>`).join("");
  const all = ready(d);
  const { model, language } = dictation(d);
  const own = all.some((m) => m.id === d.settings.dictModel) ? d.settings.dictModel : "";
  const choices: [string, string][] = [["", "Same as transcripts"], ...all.map((m): [string, string] => [m.id, m.name])];
  const fn = held === "Fn" ? `<p class="hint">If Fn also opens emoji or Apple's dictation: System Settings → Keyboard → “Press 🌐 key to” → Do Nothing.</p>` : "";
  return `<h3>Hold to talk</h3>
    <div class="list"><button class="row shortcut${rec ? " recording" : ""}" data-shortcut="dictate" aria-pressed="${rec}">
      <span class="name">Key<small>${rec ? "Esc cancels · Delete removes it" : "Hold it, speak, let go"}</small></span>
      <kbd class="${accel || rec ? "" : "empty"}">${esc(rec ? "Press keys…" : accel ? pretty(accel) : "Record")}</kbd></button></div>
    <div class="chips"><span class="hint">or one key:</span>${chips}</div>${fn}
    ${all.length > 1 ? pick("Model", "data-dict-model", choices, own) : ""}
    ${own ? languagePicker(model, language, "dictLanguage") : ""}
    ${all.length ? tidySection(d) : ""}
    <p class="hint">${all.length ? "Types what you say where your cursor is. With no text field there, it's copied instead. If a key does nothing, another app may be using it." : "Download a model below first."}</p>`;
}

export function transcribeTab(d: TranscribeData, keys: Shortcuts, recording: ActionId | null): string {
  const using = chosenModel(d);
  const inUse = (m: ModelInfo) => (isTiny(m) ? using?.id === TINY : m.id === using?.id);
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
    ${languagePicker(using, languageFor(d, using, d.settings.language), "language")}
    <h3>Models</h3><div class="list models">${d.models.filter(shown).map((m) => modelRow(m, inUse(m))).join("")}
      ${more.length ? `<div class="model"><span class="xfer-body"><span class="name">TinyASR <small class="meta">Telegram</small></span>
        <span class="meta">Very small (about 35 MB) and instant. Pick your language</span></span>
        <select data-tiny aria-label="Download TinyASR for a language"><option value="">Add…</option>${options(more, "")}</select></div>` : ""}</div>
    <p class="hint">Models run on this computer. No sound or text leaves it.</p>`;
}
