// Settings → Trackpad: a drawn trackpad whose 4 edges (slide) and 4 corners (double-tap) are each configurable.
import { icons } from "./icons";
import type { ActionId } from "./shortcuts";

export type PadSlide = "off" | "volume" | "brightness" | "warmth" | "tracks";
export type PadSide = "left" | "right" | "top" | "bottom";
export type PadZone = PadSide | "c0" | "c1" | "c2" | "c3"; // corners: top-left, top-right, bottom-left, bottom-right
/** The separate on and off keys, and the one you hold, are for the keyboard: a corner toggles. */
type CornerAction = Exclude<ActionId, "dictate" | `${string}-${"on" | "off" | "open" | "close"}`>;
export type PadCorner = CornerAction | "";
export interface PadSettings { left: PadSlide; right: PadSlide; top: PadSlide; bottom: PadSlide; corners: PadCorner[]; hold: number }

export const PAD_DEFAULTS: PadSettings = { left: "off", right: "off", top: "off", bottom: "off", corners: ["", "", "", ""], hold: 0 };

// Keys that must be held for gestures to run, as the bits Rust's TrackpadSettings::hold expects.
const HOLD_KEYS: [string, number, string][] = [["Control", 1, "⌃"], ["Alt", 2, "⌥"], ["Shift", 4, "⇧"], ["Meta", 8, "⌘"]];
export const holdBit = (key: string): number => HOLD_KEYS.find(([k]) => k === key)?.[1] ?? 0;
export const holdLabel = (hold: number): string => HOLD_KEYS.filter(([, bit]) => hold & bit).map(([, , sym]) => sym).join("");

const SIDES: PadSide[] = ["left", "right", "top", "bottom"];
const CORNERS = ["c0", "c1", "c2", "c3"] as const;
const CORNER_NAMES = ["Top-left corner", "Top-right corner", "Bottom-left corner", "Bottom-right corner"];

const SLIDES: Record<PadSlide, { label: string; icon: string }> = {
  off: { label: "Off", icon: "" },
  volume: { label: "Volume", icon: icons.speaker },
  brightness: { label: "Brightness", icon: icons.sun },
  warmth: { label: "Blue light", icon: icons.moon },
  tracks: { label: "Skip tracks", icon: icons.next },
};

const CORNER_ACTIONS: Record<CornerAction, { label: string; icon: string }> = {
  dock: { label: "Open / close Ledge", icon: icons.chevron },
  speaker: { label: "Mute sound", icon: icons.speakerOff },
  mic: { label: "Mute mic", icon: icons.micOff },
  play: { label: "Play / pause", icon: icons.playPause },
  next: { label: "Next track", icon: icons.next },
  prev: { label: "Previous", icon: icons.prev },
  meet: { label: "Meet camera", icon: icons.camera },
  mirror: { label: "Mirror", icon: icons.enlarge },
  mouse: { label: "Mouse taps", icon: icons.mouse },
  draw: { label: "Pen", icon: icons.pen },
  monitors: { label: "Monitors off", icon: icons.monitorOff },
};

const isCornerAction = (x: unknown): x is CornerAction => Object.keys(CORNER_ACTIONS).includes(String(x));
const isSide = (z: PadZone): z is PadSide => (SIDES as string[]).includes(z);
const cornerIndex = (z: PadZone): number => CORNERS.indexOf(z as (typeof CORNERS)[number]);

/** Accepts stored JSON, keeping only values this version knows. */
export function parsePad(raw: string): PadSettings {
  try {
    const v = JSON.parse(raw) as Partial<Record<string, unknown>>;
    const slide = (x: unknown): PadSlide => (typeof x === "string" && x in SLIDES ? (x as PadSlide) : "off");
    const corner = (x: unknown): PadCorner => (isCornerAction(x) ? x : "");
    const corners = Array.isArray(v.corners) ? v.corners : [];
    return {
      left: slide(v.left),
      right: slide(v.right),
      top: slide(v.top),
      bottom: slide(v.bottom),
      corners: [0, 1, 2, 3].map((i) => corner(corners[i])),
      hold: typeof v.hold === "number" ? v.hold & 15 : 0,
    };
  } catch {
    return PAD_DEFAULTS;
  }
}

/** The shape Rust's TrackpadSettings expects. */
export function padForRust(p: PadSettings) {
  return { left: p.left, right: p.right, top: p.top, bottom: p.bottom, corners: p.corners.map((c) => c !== ""), hold: p.hold };
}

/** New settings with `zone` set to `value` (a PadSlide for edges, an ActionId or "" for corners). */
export function setZone(p: PadSettings, zone: PadZone, value: string): PadSettings {
  if (isSide(zone)) return value in SLIDES ? { ...p, [zone]: value as PadSlide } : p;
  const i = cornerIndex(zone);
  const v: PadCorner = isCornerAction(value) ? value : "";
  return { ...p, corners: p.corners.map((c, j) => (j === i ? v : c)) };
}

function zoneButton(p: PadSettings, zone: PadZone, selected: PadZone): string {
  const on = isSide(zone) ? p[zone] !== "off" : p.corners[cornerIndex(zone)] !== "";
  const icon = isSide(zone) ? SLIDES[p[zone]].icon : on ? CORNER_ACTIONS[p.corners[cornerIndex(zone)] as CornerAction].icon : "";
  const name = isSide(zone) ? `${zone[0].toUpperCase()}${zone.slice(1)} edge` : CORNER_NAMES[cornerIndex(zone)];
  const kind = isSide(zone) ? `pad-edge ${zone}` : `pad-corner ${zone}`;
  return `<button class="${kind}${on ? " on" : ""}" data-zone="${zone}" aria-pressed="${zone === selected}" aria-label="${name}">${icon}</button>`;
}

function editor(p: PadSettings, zone: PadZone): string {
  if (isSide(zone)) {
    const dir = zone === "left" || zone === "right" ? "slide up / down" : "slide left / right";
    const where = p.hold ? `hold ${holdLabel(p.hold)} and ${dir} anywhere in the ${zone} half` : dir;
    const chips = (Object.keys(SLIDES) as PadSlide[])
      .map((s) => `<button class="chip" data-pad-value="${s}" aria-pressed="${p[zone] === s}">${SLIDES[s].icon}${SLIDES[s].label}</button>`)
      .join("");
    return `<p class="pad-title"><b>${zone[0].toUpperCase()}${zone.slice(1)} edge</b> · ${where}</p><div class="chips">${chips}</div>`;
  }
  const cur = p.corners[cornerIndex(zone)];
  const chips = [`<button class="chip" data-pad-value="" aria-pressed="${cur === ""}">Off</button>`]
    .concat(
      (Object.keys(CORNER_ACTIONS) as CornerAction[]).map((id) => `<button class="chip" data-pad-value="${id}" aria-pressed="${cur === id}">${CORNER_ACTIONS[id].icon}${CORNER_ACTIONS[id].label}</button>`),
    )
    .join("");
  return `<p class="pad-title"><b>${CORNER_NAMES[cornerIndex(zone)]}</b> · ${p.hold ? `hold ${holdLabel(p.hold)} and ` : ""}double-tap</p><div class="chips">${chips}</div>`;
}

function holdRow(hold: number, recording: boolean): string {
  const keys = recording ? "Press keys…" : hold ? holdLabel(hold) : "Record";
  const sub = recording ? "Press ⌃ ⌥ ⇧ or ⌘, then let go · Esc cancels · Delete removes" : "Gestures only work while you hold it";
  return `<div class="list"><button class="row shortcut${recording ? " recording" : ""}" data-pad-hold aria-pressed="${recording}">
    <span class="name">Hold key<small>${sub}</small></span><kbd class="${hold || recording ? "" : "empty"}">${keys}</kbd></button></div>`;
}

export function trackpadTab(p: PadSettings, zone: PadZone, pads: number | null, recording: boolean, blocked: boolean): string {
  const zones = [...SIDES, ...CORNERS].map((z) => zoneButton(p, z, zone)).join("");
  const status = pads === 0 ? `<p class="hint">No trackpad found.</p>` : "";
  const access = blocked
    ? `<div class="list"><button class="row perm denied" data-perm="accessibility" data-status="denied"><span class="dot perm-dot"></span>
        <span class="xfer-body"><span class="name">Allow Accessibility</span><span class="meta">Gestures may not work without it. Already on? That was saved for an older Ledge: click, then switch it on once more</span></span></button></div>`
    : "";
  return `${access}${holdRow(p.hold, recording)}<div class="pad"><div class="pad-surface">${zones}<span class="pad-mark">Pick an edge or a corner</span></div></div>
    ${editor(p, zone)}${status}
    <p class="hint">${p.hold ? "Without the hold key the trackpad works as usual." : "Slides only start when you move along the edge, so moving the pointer still works."} Brightness and blue light change the screen the pointer is on; slide up or right for brighter or warmer.</p>`;
}
