import { type Bounds } from "./batches";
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
export type Gesture = {
    kind: "orbit";
    dx: number;
    dy: number;
} | {
    kind: "pan";
    dx: number;
    dy: number;
}
/** `deltaY` in pixels (a host converts line and page modes); x, y is the pointer. */
 | {
    kind: "wheel";
    deltaY: number;
    x: number;
    y: number;
}
/** Middle-drag: vertical movement since the last event. */
 | {
    kind: "drag-zoom";
    dy: number;
}
/** Two fingers: the scale since the last event, their midpoint, and its movement. */
 | {
    kind: "pinch";
    scale: number;
    x: number;
    y: number;
    dx: number;
    dy: number;
} | {
    kind: "key";
    key: string;
    shift: boolean;
}
/**
 * Double-click on a node or region: centre on its world point. With `zoom`,
 * also zoom in to at least that (a rack whose items are too thin to click,
 * B9); never out.
 */
 | {
    kind: "centre";
    point: P3;
    zoom?: number;
} | {
    kind: "reset";
};
/** Top-down to side-on (B6). */
export declare const TILT_MIN = 0;
export declare const TILT_MAX = 90;
/** Half the fitted view to an eighth of it; as the existing mount. */
export declare const ZOOM_MIN = 0.5;
export declare const ZOOM_MAX = 8;
/**
 * SPIKE: the narrowest span, in world units, the canvas's shorter side may show.
 * A stack's zoom is relative to its radius, so a fixed ZOOM_MAX stops a large
 * stack short of its detail; past ZOOM_MAX, the limit is this span instead.
 */
export declare const MIN_VIEW_SPAN = 8;
/** The zoom limit for a stack: ZOOM_MAX, or MIN_VIEW_SPAN across the shorter side if that is closer. */
export declare const zoomMax: (bounds: Bounds) => number;
/** One step of + / − or of one wheel notch, as the graph views use. */
export declare const ZOOM_STEP = 1.25;
/** The wheel delta, in px, of one notch in the main browsers (Chrome and Firefox report 100). */
export declare const WHEEL_PX_PER_STEP = 100;
/** Middle-drag distance, in px, for one ZOOM_STEP. */
export declare const DRAG_ZOOM_PX_PER_STEP = 100;
/** Orbit speed, degrees per px, as the existing mount: a full yaw turn is 900 px. */
export declare const ORBIT_YAW_PER_PX = 0.4;
export declare const ORBIT_TILT_PER_PX = 0.3;
/** One arrow press: the same turn as dragging 25 px. */
export declare const KEY_ORBIT_DEG = 10;
/** One Shift+arrow press, in CSS px of movement, so its speed does not change with zoom. */
export declare const KEY_PAN_PX = 48;
/** How far a press may move, in CSS px, and still be a click: a drag never selects. */
export declare const DRAG_SLOP = 4;
/** The opening angles: the existing ISO view. */
export declare const HOME_ANGLES: {
    readonly yaw: 32;
    readonly tilt: 66;
    readonly zoom: 1;
};
/** Between the framed stack and each edge of the canvas at Home, in CSS px. */
export declare const HOME_MARGIN = 16;
/**
 * The camera Home and Reset view return to: the ISO angles, framing the stack.
 * Given the canvas, the slabs' corners (`bounds.hull`) are projected at those
 * angles and fitted to it, less HOME_MARGIN and the view's inset at each edge:
 * as large as fits, and centred. The sphere fit (zoom 1, aimed at its centre)
 * leaves a flat stack small and low, since a stack wider than it is tall
 * projects well inside its sphere, and its middle is not its projection's.
 * Without the canvas, the hull, or room to fit, it is the sphere fit.
 */
export declare function homeCamera(bounds: Bounds, view?: Omit<CameraView, "bounds">): StackCamera;
/** CSS px per world unit: the same at every yaw and tilt (A3). */
export declare function pixelsPerUnit(zoom: number, view: CameraView): number;
/**
 * A camera from a stored JSON value, whatever it holds: a missing or
 * non-finite field takes Home's value (framed to `view` when given), a number
 * out of range is clamped, and a target that is not three finite numbers is
 * Home's.
 */
export declare function clampCamera(raw: unknown, bounds: Bounds, view?: Omit<CameraView, "bounds">): StackCamera;
/**
 * The next camera after one gesture (B6). Pure: the same inputs give the same
 * camera. A key the mapping does not use returns the camera unchanged (the
 * same object), so the host can let the key through; so does a gesture
 * holding a number that is not finite.
 */
export declare function step(cam: StackCamera, g: Gesture, view: CameraView): StackCamera;
/** What a mouse drag does (B6): left orbits; right, Shift+left and Ctrl+left pan; middle zooms. */
export declare function dragMode(button: number, mods: {
    shift: boolean;
    ctrl: boolean;
}): "orbit" | "pan" | "zoom" | null;
/** Whether a press has moved far enough to be a drag rather than a click. */
export declare function isDrag(dx: number, dy: number): boolean;
