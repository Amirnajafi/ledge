// The drawing overlay, one window per monitor: strokes live until the pen is switched off (the windows close).
// Every window keeps every stroke, in desktop coordinates, and paints the part that falls on its own
// screen, so one stroke can run across all of them. Right-click undoes the last stroke, on any screen.
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";

export interface DrawStyle { color: string; width: number; highlighter: boolean }
type Point = [number, number];
interface Stroke { id: string; style: DrawStyle; points: Point[] }
/** What the window under the pen tells the others. A stroke's first message carries its style. */
type Ink = { from: string } & ({ type: "points"; id: string; style: DrawStyle; points: Point[] } | { type: "undo"; id: string });

// set by draw.rs: desktop = origin + page × unit
const origin = (window as unknown as { __ledgeOrigin?: { x: number; y: number; unit: number } }).__ledgeOrigin ?? { x: 0, y: 0, unit: 1 };
const toDesktop = (e: MouseEvent): Point => [origin.x + e.clientX * origin.unit, origin.y + e.clientY * origin.unit];
const toPage = ([x, y]: Point): Point => [(x - origin.x) / origin.unit, (y - origin.y) / origin.unit];

const me = crypto.randomUUID();
const logLine = (msg: string) => void invoke("log_line", { msg: `draw: ${msg}` }).catch(() => {});
const canvas = document.querySelector<HTMLCanvasElement>("#ink")!;
const ctx = canvas.getContext("2d")!;
const strokes: Stroke[] = [];
let style: DrawStyle = { color: "#ff3b30", width: 4, highlighter: false };
let live: Stroke | null = null; // the stroke being drawn from this window
let count = 0;

function resize(): void {
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.round(innerWidth * dpr);
  canvas.height = Math.round(innerHeight * dpr);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  redraw();
}

function paint(s: Stroke): void {
  const pts = s.points.map(toPage);
  if (!pts.length) return;
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.strokeStyle = s.style.color;
  ctx.fillStyle = s.style.color;
  // highlighter: wide and see-through; multiply keeps text under it readable
  ctx.globalAlpha = s.style.highlighter ? 0.35 : 1;
  ctx.globalCompositeOperation = s.style.highlighter ? "multiply" : "source-over";
  ctx.lineWidth = s.style.highlighter ? s.style.width * 4 : s.style.width;
  if (pts.length === 1) {
    ctx.beginPath();
    ctx.arc(pts[0][0], pts[0][1], ctx.lineWidth / 2, 0, Math.PI * 2);
    ctx.fill();
  } else {
    // midpoint quadratic curves: smooth lines without lag
    ctx.beginPath();
    ctx.moveTo(pts[0][0], pts[0][1]);
    for (let i = 1; i < pts.length - 1; i++) {
      const [x, y] = pts[i];
      const [nx, ny] = pts[i + 1];
      ctx.quadraticCurveTo(x, y, (x + nx) / 2, (y + ny) / 2);
    }
    const [lx, ly] = pts[pts.length - 1];
    ctx.lineTo(lx, ly);
    ctx.stroke();
  }
  ctx.restore();
}

function redraw(): void {
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  strokes.forEach(paint);
}

// Points go to the other windows once per frame, not once per event.
let unsent: Point[] = [];
let flushQueued = false;
function send(ink: Ink): void {
  void emit("draw-ink", ink).catch((e) => logLine(`send ${e}`));
}
function flush(): void {
  flushQueued = false;
  if (!live || !unsent.length) return;
  send({ from: me, type: "points", id: live.id, style: live.style, points: unsent });
  unsent = [];
}
function extend(points: Point[]): void {
  live!.points.push(...points);
  unsent.push(...points);
  redraw();
  if (flushQueued) return;
  flushQueued = true;
  requestAnimationFrame(flush);
}

function undo(id: string): void {
  const i = strokes.findIndex((s) => s.id === id);
  if (i >= 0) strokes.splice(i, 1);
  redraw();
}

void listen<Ink>("draw-ink", ({ payload: ink }) => {
  if (ink.from === me) return;
  if (ink.type === "undo") return undo(ink.id);
  const known = strokes.find((s) => s.id === ink.id);
  if (known) known.points.push(...ink.points);
  else strokes.push({ id: ink.id, style: ink.style, points: ink.points });
  redraw();
});

canvas.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  canvas.setPointerCapture(e.pointerId); // moves keep coming here after the pointer leaves this screen
  live = { id: `${me}:${count++}`, style: { ...style }, points: [] };
  strokes.push(live);
  extend([toDesktop(e)]);
});
canvas.addEventListener("pointermove", (e) => {
  if (!live) return;
  // coalesced events keep fast strokes from turning into polygons
  const events = e.getCoalescedEvents?.() ?? [];
  extend((events.length ? events : [e]).map(toDesktop));
});
const end = () => {
  flush();
  live = null;
};
canvas.addEventListener("pointerup", end);
canvas.addEventListener("pointercancel", end);
document.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  const last = strokes[strokes.length - 1];
  if (!last || live) return;
  undo(last.id);
  send({ from: me, type: "undo", id: last.id });
});

addEventListener("resize", resize);
void listen<DrawStyle>("draw-style", ({ payload }) => (style = payload));
void invoke<DrawStyle>("draw_style").then((s) => (style = s), (e) => console.error("[draw] style", e));
resize();

window.addEventListener("error", (e) => logLine(`uncaught ${e.message}`));
logLine(`ready ${innerWidth}x${innerHeight} dpr=${devicePixelRatio}`);
