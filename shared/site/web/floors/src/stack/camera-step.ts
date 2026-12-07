// SPDX-License-Identifier: GPL-3.0-or-later
// The camera reducer (ADR-122 Amendment 2, B6): one pure function,
// `step(camera, gesture, view) → camera`, for the standard 3D mapping
// (three.js OrbitControls'), with clamps on tilt and zoom, and `clampCamera`
// for a stored camera that may be stale, edited or hostile.
//
// The camera is orthographic (Amendment 1, A3), exactly as batches.ts draws
// it: `cameraPose` stands 3·radius back from the target along the yaw/tilt
// direction, and `orthoFrustum` fits the bounding sphere to the canvas's
// shorter side at zoom 1. So on screen:
//
//   pixel = canvas centre + s · (dot(p − target, right), −dot(p − target, up))
//   s     = min(width, height) · zoom / (2 · radius)      (CSS px per world unit)
//
// Moving the target along the view direction changes nothing on screen, so
// the reducer keeps the target on the plane through the stack's centre that
// faces the camera, and within the stack's sphere. Every point of the stack
// then stays inside the frustum's near and far planes (depth 2r…4r of r…5r),
// and zooming toward any point of the stack never needs the clamp, so the
// world point under the pointer stays exactly put.
//
// For the renderer: the pose for a camera is
// `cameraPose(camera, { centre: camera.target, radius: bounds.radius })`
// with today's signature; only the bounds' radius is the fit, the target
// replaces its centre.

import { cameraPose, type Bounds } from "./batches";
import type { P3 } from "./contract";

/** The orthographic camera with a pan target (B6): degrees, a zoom (1 = fit), a world point. */
export interface StackCamera {
  yaw: number;
  /** 0 = top-down, 90 = side-on. */
  tilt: number;
  zoom: number;
  target: P3;
}

/**
 * What the reducer needs of the view: the canvas's CSS size, and the stack's
 * bounding sphere, whose radius is the fitted scale and whose centre is the
 * default target and the centre of the reachable targets.
 */
export interface CameraView {
  width: number;
  height: number;
  bounds: Bounds;
  /** CSS px Home keeps clear at each edge, beyond HOME_MARGIN (the floor labels, at the left). */
  inset?: Inset;
}

/** CSS px kept clear at each edge of the canvas. */
export interface Inset {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** One input, already read from the DOM. Pixels are CSS px of the canvas, y down. */
export type Gesture =
  | { kind: "orbit"; dx: number; dy: number }
  | { kind: "pan"; dx: number; dy: number }
  /** `deltaY` in pixels (a host converts line and page modes); x, y is the pointer. */
  | { kind: "wheel"; deltaY: number; x: number; y: number }
  /** Middle-drag: vertical movement since the last event. */
  | { kind: "drag-zoom"; dy: number }
  /** Two fingers: the scale since the last event, their midpoint, and its movement. */
  | { kind: "pinch"; scale: number; x: number; y: number; dx: number; dy: number }
  | { kind: "key"; key: string; shift: boolean }
  /**
   * Double-click on a node or region: centre on its world point. With `zoom`,
   * also zoom in to at least that (a rack whose items are too thin to click,
   * B9); never out.
   */
  | { kind: "centre"; point: P3; zoom?: number }
  | { kind: "reset" };

/** Top-down to side-on (B6). */
export const TILT_MIN = 0;
export const TILT_MAX = 90;
/** Half the fitted view to an eighth of it; as the existing mount. */
export const ZOOM_MIN = 0.5;
export const ZOOM_MAX = 8;
/**
 * SPIKE: the narrowest span, in world units, the canvas's shorter side may show.
 * A stack's zoom is relative to its radius, so a fixed ZOOM_MAX stops a large
 * stack short of its detail; past ZOOM_MAX, the limit is this span instead.
 */
export const MIN_VIEW_SPAN = 8;
/** The zoom limit for a stack: ZOOM_MAX, or MIN_VIEW_SPAN across the shorter side if that is closer. */
export const zoomMax = (bounds: Bounds) => Math.max(ZOOM_MAX, (2 * bounds.radius) / MIN_VIEW_SPAN);
/** One step of + / − or of one wheel notch, as the graph views use. */
export const ZOOM_STEP = 1.25;
/** The wheel delta, in px, of one notch in the main browsers (Chrome and Firefox report 100). */
export const WHEEL_PX_PER_STEP = 100;
/** Middle-drag distance, in px, for one ZOOM_STEP. */
export const DRAG_ZOOM_PX_PER_STEP = 100;
/** Orbit speed, degrees per px, as the existing mount: a full yaw turn is 900 px. */
export const ORBIT_YAW_PER_PX = 0.4;
export const ORBIT_TILT_PER_PX = 0.3;
/** One arrow press: the same turn as dragging 25 px. */
export const KEY_ORBIT_DEG = 10;
/** One Shift+arrow press, in CSS px of movement, so its speed does not change with zoom. */
export const KEY_PAN_PX = 48;
/** How far a press may move, in CSS px, and still be a click: a drag never selects. */
export const DRAG_SLOP = 4;
/** The opening angles: the existing ISO view. */
export const HOME_ANGLES = { yaw: 32, tilt: 66, zoom: 1 } as const;

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const add = (a: P3, b: P3, k: number): P3 => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
const dot = (a: P3, b: P3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

/** Between the framed stack and each edge of the canvas at Home, in CSS px. */
export const HOME_MARGIN = 16;

/**
 * The camera Home and Reset view return to: the ISO angles, framing the stack.
 * Given the canvas, the slabs' corners (`bounds.hull`) are projected at those
 * angles and fitted to it, less HOME_MARGIN and the view's inset at each edge:
 * as large as fits, and centred. The sphere fit (zoom 1, aimed at its centre)
 * leaves a flat stack small and low, since a stack wider than it is tall
 * projects well inside its sphere, and its middle is not its projection's.
 * Without the canvas, the hull, or room to fit, it is the sphere fit.
 */
export function homeCamera(bounds: Bounds, view?: Omit<CameraView, "bounds">): StackCamera {
  const sphere: StackCamera = { ...HOME_ANGLES, target: [...bounds.centre] };
  const hull = bounds.hull ?? [];
  if (!view || hull.length === 0) return sphere;
  const pose = axes(HOME_ANGLES, bounds);
  const c = bounds.centre;
  const us = hull.map((p) => dot([p[0] - c[0], p[1] - c[1], p[2] - c[2]], pose.right));
  const vs = hull.map((p) => dot([p[0] - c[0], p[1] - c[1], p[2] - c[2]], pose.up));
  const [u0, u1, v0, v1] = [Math.min(...us), Math.max(...us), Math.min(...vs), Math.max(...vs)];
  const i = view.inset ?? { left: 0, right: 0, top: 0, bottom: 0 };
  const w = view.width - i.left - i.right - 2 * HOME_MARGIN;
  const h = view.height - i.top - i.bottom - 2 * HOME_MARGIN;
  if (!(w > 0 && h > 0 && u1 > u0 && v1 > v0)) return sphere;
  // px per unit to fit; as a zoom, through pixelsPerUnit's own scale
  const fit = Math.min(w / (u1 - u0), h / (v1 - v0));
  const zoom = clamp(fit / pixelsPerUnit(1, { ...view, bounds }), ZOOM_MIN, zoomMax(bounds));
  const s = pixelsPerUnit(zoom, { ...view, bounds });
  // the inner rectangle's centre, from the canvas's, in px (y down)
  const dx = (i.left - i.right) / 2;
  const dy = (i.top - i.bottom) / 2;
  const tu = (u0 + u1) / 2 - dx / s;
  const tv = (v0 + v1) / 2 + dy / s;
  const target = add(add(c, pose.right, tu), pose.up, tv);
  return settle({ ...HOME_ANGLES, zoom, target }, bounds);
}

/** CSS px per world unit: the same at every yaw and tilt (A3). */
export function pixelsPerUnit(zoom: number, view: CameraView): number {
  const short = Math.min(Math.max(1, view.width), Math.max(1, view.height));
  return (short * zoom) / (2 * view.bounds.radius);
}

/** The screen's right, up and forward for a camera's angles. */
function axes(cam: Pick<StackCamera, "yaw" | "tilt">, bounds: Bounds) {
  return cameraPose({ yaw: cam.yaw, tilt: cam.tilt, zoom: 1 }, bounds);
}

/**
 * The target on the plane through the stack's centre facing the camera (the
 * same picture), then within the stack's sphere. A target that is not finite
 * after that is the centre.
 */
function settleTarget(t: P3, cam: Pick<StackCamera, "yaw" | "tilt">, bounds: Bounds): P3 {
  const c = bounds.centre;
  const fwd = axes(cam, bounds).forward;
  let off: P3 = [t[0] - c[0], t[1] - c[1], t[2] - c[2]];
  off = add(off, fwd, -dot(off, fwd));
  const len = Math.hypot(...off);
  if (len > bounds.radius) off = [0, 1, 2].map((i) => (off[i]! * bounds.radius) / len) as P3;
  const out = add(c, off, 1);
  return out.every(Number.isFinite) ? out : [...c];
}

/** Every value in range: yaw in [0, 360), tilt and zoom clamped, target settled. */
function settle(cam: StackCamera, bounds: Bounds): StackCamera {
  const yaw = ((cam.yaw % 360) + 360) % 360;
  const tilt = clamp(cam.tilt, TILT_MIN, TILT_MAX);
  const zoom = clamp(cam.zoom, ZOOM_MIN, zoomMax(bounds));
  return { yaw, tilt, zoom, target: settleTarget(cam.target, { yaw, tilt }, bounds) };
}

const finite = (v: unknown, fallback: number) =>
  typeof v === "number" && Number.isFinite(v) ? v : fallback;

/**
 * A camera from a stored JSON value, whatever it holds: a missing or
 * non-finite field takes Home's value (framed to `view` when given), a number
 * out of range is clamped, and a target that is not three finite numbers is
 * Home's.
 */
export function clampCamera(
  raw: unknown,
  bounds: Bounds,
  view?: Omit<CameraView, "bounds">,
): StackCamera {
  const home = homeCamera(bounds, view);
  const o = typeof raw === "object" && raw !== null ? (raw as Record<string, unknown>) : {};
  const t = o.target;
  const target: P3 =
    Array.isArray(t) && t.length === 3 && t.every((x) => typeof x === "number" && isFinite(x))
      ? [t[0], t[1], t[2]]
      : home.target;
  return settle(
    {
      yaw: finite(o.yaw, home.yaw),
      tilt: finite(o.tilt, home.tilt),
      zoom: finite(o.zoom, home.zoom),
      target,
    },
    bounds,
  );
}

/** Move the picture by (dx, dy) CSS px: the world point under the pointer follows it. */
function pan(cam: StackCamera, dx: number, dy: number, view: CameraView): StackCamera {
  const s = pixelsPerUnit(cam.zoom, view);
  const pose = axes(cam, view.bounds);
  const target = add(add(cam.target, pose.right, -dx / s), pose.up, dy / s);
  return settle({ ...cam, target }, view.bounds);
}

/** Zoom by `factor` about the pixel (x, y): the world point there stays there. */
function zoomAt(cam: StackCamera, factor: number, x: number, y: number, view: CameraView) {
  const zoom = clamp(cam.zoom * factor, ZOOM_MIN, zoomMax(view.bounds));
  const k = 1 / pixelsPerUnit(cam.zoom, view) - 1 / pixelsPerUnit(zoom, view);
  const pose = axes(cam, view.bounds);
  const ox = x - view.width / 2;
  const oy = y - view.height / 2;
  const target = add(add(cam.target, pose.right, ox * k), pose.up, -oy * k);
  return settle({ ...cam, zoom, target }, view.bounds);
}

const zoomAtCentre = (cam: StackCamera, factor: number, view: CameraView) =>
  zoomAt(cam, factor, view.width / 2, view.height / 2, view);

function orbit(cam: StackCamera, dYaw: number, dTilt: number, bounds: Bounds): StackCamera {
  return settle({ ...cam, yaw: cam.yaw + dYaw, tilt: cam.tilt + dTilt }, bounds);
}

/** Arrows orbit, Shift+arrows pan (content moves as OrbitControls' keys), +/− zoom, Home resets. */
function key(cam: StackCamera, k: string, shift: boolean, view: CameraView): StackCamera {
  const arrows: Record<string, [number, number]> = {
    ArrowLeft: [-1, 0],
    ArrowRight: [1, 0],
    ArrowUp: [0, -1],
    ArrowDown: [0, 1],
  };
  const a = arrows[k];
  if (a && shift) return pan(cam, -a[0] * KEY_PAN_PX, -a[1] * KEY_PAN_PX, view);
  if (a) return orbit(cam, a[0] * KEY_ORBIT_DEG, a[1] * KEY_ORBIT_DEG, view.bounds);
  if (k === "+" || k === "=") return zoomAtCentre(cam, ZOOM_STEP, view);
  if (k === "-" || k === "_") return zoomAtCentre(cam, 1 / ZOOM_STEP, view);
  if (k === "Home") return homeCamera(view.bounds, view);
  return cam;
}

/** A gesture carrying NaN or Infinity (a broken event) moves nothing. */
function numbersFinite(g: Gesture): boolean {
  const vals = Object.values(g).flatMap((v) => (Array.isArray(v) ? v : [v]));
  return vals.every((v) => typeof v !== "number" || Number.isFinite(v));
}

/**
 * The next camera after one gesture (B6). Pure: the same inputs give the same
 * camera. A key the mapping does not use returns the camera unchanged (the
 * same object), so the host can let the key through; so does a gesture
 * holding a number that is not finite.
 */
export function step(cam: StackCamera, g: Gesture, view: CameraView): StackCamera {
  if (!numbersFinite(g)) return cam;
  switch (g.kind) {
    case "orbit":
      return orbit(cam, g.dx * ORBIT_YAW_PER_PX, g.dy * ORBIT_TILT_PER_PX, view.bounds);
    case "pan":
      return pan(cam, g.dx, g.dy, view);
    case "wheel":
      return zoomAt(cam, ZOOM_STEP ** (-g.deltaY / WHEEL_PX_PER_STEP), g.x, g.y, view);
    case "drag-zoom":
      return zoomAtCentre(cam, ZOOM_STEP ** (-g.dy / DRAG_ZOOM_PX_PER_STEP), view);
    case "pinch":
      return pan(zoomAt(cam, g.scale > 0 ? g.scale : 1, g.x, g.y, view), g.dx, g.dy, view);
    case "key":
      return key(cam, g.key, g.shift, view);
    case "centre": {
      const zoom = g.zoom !== undefined && g.zoom > cam.zoom ? g.zoom : cam.zoom;
      return settle({ ...cam, zoom, target: g.point }, view.bounds);
    }
    case "reset":
      return homeCamera(view.bounds, view);
  }
}

/** What a mouse drag does (B6): left orbits; right, Shift+left and Ctrl+left pan; middle zooms. */
export function dragMode(
  button: number,
  mods: { shift: boolean; ctrl: boolean },
): "orbit" | "pan" | "zoom" | null {
  if (button === 0) return mods.shift || mods.ctrl ? "pan" : "orbit";
  if (button === 1) return "zoom";
  if (button === 2) return "pan";
  return null;
}

/** Whether a press has moved far enough to be a drag rather than a click. */
export function isDrag(dx: number, dy: number): boolean {
  return Math.hypot(dx, dy) > DRAG_SLOP;
}
