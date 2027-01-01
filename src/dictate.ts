// The floating line shown while the dictation key is held. dictate/pill.rs opens and hides its window.
import { listen } from "@tauri-apps/api/event";
import { icons } from "./icons";

type Show = { state: "listening" | "working" | "done" | "hidden"; text?: undefined } | { state: "text" | "note" | "problem"; text: string };

const BARS = `<span class="bars">${"<i></i>".repeat(4)}</span>`;
const SHAPE = [0.6, 1, 0.8, 0.5]; // how strongly each bar follows the voice
const SHOWN = 400; // characters kept on the line: far more than fit
const SLIDE_MS = 220;

const pill = document.querySelector<HTMLElement>("#pill")!;
const mark = pill.querySelector<HTMLElement>(".mark")!;
const line = pill.querySelector<HTMLElement>(".line")!;
const words = line.querySelector<HTMLElement>("span")!;
const calm = matchMedia("(prefers-reduced-motion: reduce)");

/** The first letter with a direction decides, as browsers do for dir="auto". */
const direction = (s: string): "rtl" | "ltr" => (/^[^\p{L}]*[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufeff]/u.test(s) ? "rtl" : "ltr");

/** New words push the line along; its end always stays in view. */
function write(text: string, slide: boolean): void {
  const before = words.offsetWidth;
  const wasFull = line.classList.contains("full");
  line.dir = direction(text);
  words.textContent = [...text].slice(-SHOWN).join("");
  const now = words.offsetWidth;
  const full = now > line.clientWidth;
  line.classList.toggle("full", full);
  const added = now - (wasFull ? before : line.clientWidth);
  if (!slide || !full || added <= 0 || added > line.clientWidth || calm.matches) return;
  const from = line.dir === "rtl" ? -added : added;
  words.animate([{ transform: `translateX(${from}px)` }, { transform: "none" }], { duration: SLIDE_MS, easing: "ease-out" });
}

function show({ state, text }: Show): void {
  if (state === "hidden") return pill.classList.remove("on");
  const live = state === "listening" || state === "text" || state === "working";
  // text that arrives after the key came up must not bring the moving bars back
  if (!(state === "text" && pill.dataset.state === "working")) pill.dataset.state = state;
  if (live && !mark.querySelector(".bars")) mark.innerHTML = BARS;
  if (state === "done") mark.innerHTML = icons.check;
  if (state === "note") mark.innerHTML = icons.clipboard;
  if (state === "problem") mark.innerHTML = icons.info;
  if (state === "listening") write("Listening…", false);
  else if (text !== undefined && text !== "") write(text, state === "text" && !line.classList.contains("quiet"));
  if (state !== "done" && state !== "working") line.classList.toggle("quiet", state === "listening");
  pill.classList.add("on");
}

void listen<Show>("dictate", ({ payload }) => show(payload));
void listen<number>("dictate-level", ({ payload }) => {
  if (pill.dataset.state === "working") return;
  mark.querySelectorAll<HTMLElement>(".bars i").forEach((bar, i) => (bar.style.transform = `scaleY(${0.16 + 0.84 * payload * SHAPE[i]})`));
});
