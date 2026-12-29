import type { Terminal } from "@xterm/xterm";

/** Finger movement before a touch counts as scrolling rather than a tap. */
const SLOP = 10;
const FRICTION = 0.95;
/** A swipe sideways is at least this long, clearly flatter than it is high, and quick. */
const SWIPE = 70;
const SWIPE_WITHIN = 500;
/** Phones go back a page when a swipe starts at the edge of the screen. */
const EDGE = 24;

/** Whole rows to scroll for a movement in pixels, and the part of a row left over. */
export function rowsOf(pixels: number, rowHeight: number): { rows: number; rest: number } {
  const rows = Math.trunc(pixels / rowHeight);
  return { rows, rest: pixels - rows * rowHeight };
}

/** Which window a touch asks for, if it was a swipe. A swipe to the left brings what is on the right. */
export function swipeOf(from: { x: number; y: number }, to: { x: number; y: number }, took: number, width: number) {
  const [across, down] = [to.x - from.x, to.y - from.y];
  if (took > SWIPE_WITHIN || Math.abs(across) < SWIPE || Math.abs(across) < 2.5 * Math.abs(down)) return null;
  if (from.x < EDGE || from.x > width - EDGE) return null;
  return across < 0 ? "next" : "previous";
}

/**
 * Scrolls full-screen programs by touch. xterm.js only scrolls its own history that way, which
 * tmux does not use, so the movement is turned into mouse wheel events.
 */
export function scrollByTouch(
  element: HTMLElement,
  terminal: Terminal,
  onUnavailable: () => void,
  onSwipe: (to: "next" | "previous") => void,
): () => void {
  let from: { x: number; y: number } | null = null;
  let since = 0;
  let last = { y: 0, at: 0 };
  let moving = false;
  let speed = 0;
  let rest = 0;
  let frame = 0;

  const scroll = (pixels: number) => {
    const rowHeight = Math.max(element.clientHeight / terminal.rows, 1);
    const step = rowsOf(rest + pixels, rowHeight);
    rest = step.rest;
    const at = { clientX: from?.x ?? 0, clientY: from?.y ?? 0, bubbles: true, cancelable: true };
    for (let i = 0; i < Math.abs(step.rows); i += 1) {
      const wheel = new WheelEvent("wheel", { ...at, deltaMode: 1, deltaY: Math.sign(step.rows) });
      (terminal.element?.querySelector(".xterm-screen") ?? element).dispatchEvent(wheel);
    }
  };
  const coast = () => {
    speed *= FRICTION;
    if (Math.abs(speed) < 0.05) return;
    scroll(speed * 16);
    frame = requestAnimationFrame(coast);
  };

  const halt = () => cancelAnimationFrame(frame);

  const start = (event: TouchEvent) => {
    halt();
    const touch = event.touches.length === 1 ? event.touches[0] : undefined;
    from = touch ? { x: touch.clientX, y: touch.clientY } : null;
    last = { y: from?.y ?? 0, at: event.timeStamp };
    since = event.timeStamp;
    moving = false;
    speed = rest = 0;
  };
  const move = (event: TouchEvent) => {
    const touch = event.touches[0];
    if (!from || !touch || terminal.options.disableStdin || terminal.buffer.active.type === "normal") return;
    if (!moving && Math.abs(touch.clientY - from.y) < SLOP) return;
    if (terminal.modes.mouseTrackingMode === "none") {
      if (!moving) onUnavailable();
      moving = true;
      return;
    }
    event.preventDefault();
    const pixels = last.y - touch.clientY;
    if (moving) speed = pixels / Math.max(event.timeStamp - last.at, 1);
    moving = true;
    last = { y: touch.clientY, at: event.timeStamp };
    scroll(pixels);
  };
  const end = (event: TouchEvent) => {
    const touch = event.changedTouches[0];
    const swipe =
      !moving && from && touch && event.touches.length === 0
        ? swipeOf(from, { x: touch.clientX, y: touch.clientY }, event.timeStamp - since, innerWidth)
        : null;
    if (swipe) return onSwipe(swipe);
    // A finger that rested before lifting does not flick.
    if (moving && event.timeStamp - last.at < 60) frame = requestAnimationFrame(coast);
  };

  element.addEventListener("touchstart", start, { passive: true });
  element.addEventListener("touchmove", move, { passive: false });
  element.addEventListener("touchend", end, { passive: true });
  // Anything pressed is meant for the program as it looks now.
  addEventListener("pointerdown", halt, true);
  addEventListener("keydown", halt, true);
  return () => {
    halt();
    removeEventListener("pointerdown", halt, true);
    removeEventListener("keydown", halt, true);
    element.removeEventListener("touchstart", start);
    element.removeEventListener("touchmove", move);
    element.removeEventListener("touchend", end);
  };
}
