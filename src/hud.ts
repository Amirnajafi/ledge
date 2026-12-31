// The level bar shown while a trackpad slide changes the volume, brightness or blue light. hud.rs opens and hides its window.
import { listen } from "@tauri-apps/api/event";
import { icons } from "./icons";

type Kind = "volume" | "brightness" | "warmth";
const NAMES: Record<Kind, string> = { volume: "Volume", brightness: "Brightness", warmth: "Blue light" };

const hud = document.querySelector<HTMLElement>("#hud")!;
const part = (sel: string) => hud.querySelector<HTMLElement>(sel)!;
const [percent, fill, icon, name] = ["output", ".fill", ".icon", ".name"].map(part);

const iconFor = (kind: Kind, pct: number): string =>
  kind === "brightness" ? icons.sun : kind === "warmth" ? icons.moon : pct === 0 ? icons.speakerOff : icons.speaker;

void listen<{ kind: Kind; level: number }>("hud-level", ({ payload: { kind, level } }) => {
  const pct = Math.round(level * 100);
  hud.dataset.kind = kind;
  percent.textContent = `${pct}%`;
  fill.style.height = `${pct}%`;
  icon.innerHTML = iconFor(kind, pct);
  name.textContent = NAMES[kind];
  hud.classList.add("on");
});
void listen("hud-hide", () => hud.classList.remove("on"));
