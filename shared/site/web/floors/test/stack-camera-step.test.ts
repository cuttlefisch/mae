// SPDX-License-Identifier: GPL-3.0-or-later
// The camera reducer (ADR-122 Amendment 2, B6), checked against the
// renderer's own projection (batches.ts: cameraPose, orthoFrustum,
// projectOrtho), so zoom-to-pointer and pan are exact where it is drawn.
import { describe, expect, it } from "vitest";
import {
  cameraPose,
  orthoFrustum,
  projectOrtho,
  stackBounds,
  type Bounds,
} from "../src/stack/batches";
import {
  DRAG_SLOP,
  HOME_ANGLES,
  HOME_MARGIN,
  KEY_ORBIT_DEG,
  KEY_PAN_PX,
  ORBIT_TILT_PER_PX,
  ORBIT_YAW_PER_PX,
  TILT_MAX,
  TILT_MIN,
  ZOOM_MAX,
  ZOOM_MIN,
  ZOOM_STEP,
  clampCamera,
  dragMode,
  homeCamera,
  isDrag,
  step,
  type CameraView,
  type Gesture,
  type StackCamera,
} from "../src/stack/camera-step";
import type { P3 } from "../src/stack/contract";
import { groupTree } from "../src/stack/group-tree";
import { sceneFor } from "../src/stack/mount";
import { inventory, rng } from "./inventory";

const BOUNDS: Bounds = { centre: [0, 14.3, 0], radius: 19.5 };
const VIEW: CameraView = { width: 960, height: 600, bounds: BOUNDS };
const TALL: CameraView = { width: 420, height: 800, bounds: BOUNDS };

/** Where the renderer draws a world point for this camera, through batches.ts's functions. */
function project(cam: StackCamera, p: P3, view: CameraView = VIEW) {
  const pose = cameraPose(cam, { centre: cam.target, radius: view.bounds.radius });
  const f = orthoFrustum(view.bounds.radius, cam.zoom, view.width, view.height);
  return projectOrtho(p, pose, f, view.width, view.height);
}

/** A seeded point inside the stack's sphere. */
function pointIn(r: () => number, bounds: Bounds = BOUNDS): P3 {
  for (;;) {
    const v = [r() * 2 - 1, r() * 2 - 1, r() * 2 - 1];
    if (Math.hypot(...v) <= 0.98)
      return v.map((x, i) => bounds.centre[i]! + x * bounds.radius) as P3;
  }
}

/** A seeded camera, settled, so the reducer starts from a camera it could have made. */
function camera(r: () => number): StackCamera {
  return clampCamera(
    { yaw: r() * 360, tilt: r() * 90, zoom: 0.6 + r() * 6, target: pointIn(r) },
    BOUNDS,
  );
}

const close = (a: { x: number; y: number } | null, b: { x: number; y: number } | null) => {
  expect(a).not.toBeNull();
  expect(b).not.toBeNull();
  expect(a!.x).toBeCloseTo(b!.x, 6);
  expect(a!.y).toBeCloseTo(b!.y, 6);
};

describe("step: each gesture, against the renderer's projection", () => {
  it("zooms toward the pointer: the world point under it stays exactly put", () => {
    const r = rng(11);
    for (let i = 0; i < 300; i++) {
      const view = i % 2 ? VIEW : TALL;
      const cam = camera(r);
      const q = pointIn(r);
      const at = project(cam, q, view)!;
      const deltaY = (r() * 2 - 1) * 300;
      const next = step(cam, { kind: "wheel", deltaY, x: at.x, y: at.y }, view);
      // zooming in toward a point of the stack never needs the target clamp
      if (deltaY < 0) close(project(next, q, view), at);
      else if (next.zoom !== ZOOM_MIN) {
        const off = next.target.map((x, k) => x - BOUNDS.centre[k]!);
        if (Math.hypot(...off) < BOUNDS.radius * (1 - 1e-9)) close(project(next, q, view), at);
      }
    }
  });

  it("zooms in and back out at one pixel to the same camera", () => {
    const r = rng(12);
    for (let i = 0; i < 100; i++) {
      const cam = clampCamera({ ...camera(r), zoom: 1 + r() * 3 }, BOUNDS);
      const q = pointIn(r);
      const at = project(cam, q)!;
      const g = (deltaY: number): Gesture => ({ kind: "wheel", deltaY, x: at.x, y: at.y });
      const back = step(step(cam, g(-100), VIEW), g(100), VIEW);
      expect(back.zoom).toBeCloseTo(cam.zoom, 9);
      back.target.forEach((x, k) => expect(x).toBeCloseTo(cam.target[k]!, 6));
    }
  });

  it("makes one wheel notch (100 px) one ZOOM_STEP", () => {
    const cam = homeCamera(BOUNDS);
    const z = step(cam, { kind: "wheel", deltaY: -100, x: 480, y: 300 }, VIEW).zoom;
    expect(z).toBeCloseTo(ZOOM_STEP, 12);
  });

  it("pans: every world point moves by exactly the drag", () => {
    const r = rng(13);
    for (let i = 0; i < 200; i++) {
      const cam = clampCamera({ ...camera(r), target: BOUNDS.centre }, BOUNDS);
      const q = pointIn(r);
      const dx = (r() * 2 - 1) * 60;
      const dy = (r() * 2 - 1) * 60;
      const a = project(cam, q)!;
      const b = project(step(cam, { kind: "pan", dx, dy }, VIEW), q)!;
      close(b, { x: a.x + dx, y: a.y + dy });
    }
  });

  it("orbits by the drag's degrees, and never changes the scale", () => {
    const cam = homeCamera(BOUNDS);
    const next = step(cam, { kind: "orbit", dx: 25, dy: -10 }, VIEW);
    expect(next.yaw).toBeCloseTo(HOME_ANGLES.yaw + 25 * ORBIT_YAW_PER_PX, 9);
    expect(next.tilt).toBeCloseTo(HOME_ANGLES.tilt - 10 * ORBIT_TILT_PER_PX, 9);
    expect(next.zoom).toBe(cam.zoom);
    // one world unit is the same pixels after the orbit
    const len = (c: StackCamera) => {
      const a = project(c, BOUNDS.centre)!;
      const right = cameraPose(c, { centre: c.target, radius: BOUNDS.radius }).right;
      const b = project(c, BOUNDS.centre.map((x, k) => x + right[k]!) as P3)!;
      return Math.hypot(b.x - a.x, b.y - a.y);
    };
    expect(len(next)).toBeCloseTo(len(cam), 9);
  });

  it("middle-drag zooms about the canvas centre: down zooms out, up zooms in", () => {
    const cam = homeCamera(BOUNDS);
    const out = step(cam, { kind: "drag-zoom", dy: 100 }, VIEW);
    const inn = step(cam, { kind: "drag-zoom", dy: -100 }, VIEW);
    expect(out.zoom).toBeCloseTo(1 / ZOOM_STEP, 12);
    expect(inn.zoom).toBeCloseTo(ZOOM_STEP, 12);
    expect(inn.target).toEqual(cam.target);
  });

  it("pinches: zooms about the fingers' midpoint, then follows its movement", () => {
    const r = rng(14);
    for (let i = 0; i < 100; i++) {
      const cam = clampCamera({ ...camera(r), zoom: 1 }, BOUNDS);
      const q = pointIn(r);
      const at = project(cam, q)!;
      const g: Gesture = { kind: "pinch", scale: 1.5, x: at.x, y: at.y, dx: 7, dy: -4 };
      close(project(step(cam, g, VIEW), q), { x: at.x + 7, y: at.y - 4 });
    }
  });

  it("maps the keyboard: arrows orbit, Shift+arrows pan, + and − zoom, Home resets", () => {
    const cam = homeCamera(BOUNDS);
    const k = (key: string, shift = false) => step(cam, { kind: "key", key, shift }, VIEW);
    expect(k("ArrowRight").yaw).toBeCloseTo(HOME_ANGLES.yaw + KEY_ORBIT_DEG, 9);
    expect(k("ArrowUp").tilt).toBeCloseTo(HOME_ANGLES.tilt - KEY_ORBIT_DEG, 9);
    const a = project(cam, BOUNDS.centre)!;
    close(project(k("ArrowLeft", true), BOUNDS.centre), { x: a.x + KEY_PAN_PX, y: a.y });
    close(project(k("ArrowUp", true), BOUNDS.centre), { x: a.x, y: a.y + KEY_PAN_PX });
    expect(k("+").zoom).toBeCloseTo(ZOOM_STEP, 12);
    expect(k("-").zoom).toBeCloseTo(1 / ZOOM_STEP, 12);
    const moved = step(
      step(cam, { kind: "pan", dx: 80, dy: 0 }, VIEW),
      { kind: "orbit", dx: 50, dy: 30 },
      VIEW,
    );
    expect(step(moved, { kind: "key", key: "Home", shift: false }, VIEW)).toEqual(cam);
    expect(step(moved, { kind: "reset" }, VIEW)).toEqual(cam);
    // a key it does not use is the same camera, so the host lets it through
    expect(k("PageUp")).toBe(cam);
    expect(k("a")).toBe(cam);
  });

  it("centres on a point: double-click brings it to the canvas centre", () => {
    const r = rng(15);
    for (let i = 0; i < 100; i++) {
      const cam = camera(r);
      const q = pointIn(r);
      close(project(step(cam, { kind: "centre", point: q }, VIEW), q), { x: 480, y: 300 });
    }
  });

  it("centring with a zoom zooms in to it, never out, and no further than the maximum", () => {
    const r = rng(17);
    for (let i = 0; i < 100; i++) {
      const cam = camera(r);
      const q = pointIn(r);
      const want = 0.5 + r() * 9;
      const next = step(cam, { kind: "centre", point: q, zoom: want }, VIEW);
      expect(next.zoom).toBeCloseTo(Math.min(ZOOM_MAX, Math.max(cam.zoom, want)), 9);
      // and it still centres
      close(project(next, q), { x: 480, y: 300 });
    }
  });

  it("ignores a gesture holding NaN or Infinity", () => {
    const cam = homeCamera(BOUNDS);
    const bad: Gesture[] = [
      { kind: "pan", dx: NaN, dy: 0 },
      { kind: "orbit", dx: Infinity, dy: 0 },
      { kind: "wheel", deltaY: -100, x: NaN, y: 0 },
      { kind: "pinch", scale: Infinity, x: 0, y: 0, dx: 0, dy: 0 },
      { kind: "centre", point: [NaN, 0, 0] },
      { kind: "centre", point: [0, 0, 0], zoom: Infinity },
    ];
    for (const g of bad) expect(step(cam, g, VIEW)).toBe(cam);
  });
});

describe("step: the clamps", () => {
  it("keeps tilt top-down to side-on, zoom in range, and the whole stack inside the frustum", () => {
    const r = rng(16);
    const gestures: (() => Gesture)[] = [
      () => ({ kind: "orbit", dx: (r() * 2 - 1) * 900, dy: (r() * 2 - 1) * 900 }),
      () => ({ kind: "pan", dx: (r() * 2 - 1) * 5000, dy: (r() * 2 - 1) * 5000 }),
      () => ({ kind: "wheel", deltaY: (r() * 2 - 1) * 3000, x: r() * 960, y: r() * 600 }),
      () => ({ kind: "drag-zoom", dy: (r() * 2 - 1) * 3000 }),
    ];
    let cam = homeCamera(BOUNDS);
    for (let i = 0; i < 2000; i++) {
      cam = step(cam, gestures[Math.floor(r() * gestures.length)]!(), VIEW);
      expect(cam.tilt).toBeGreaterThanOrEqual(TILT_MIN);
      expect(cam.tilt).toBeLessThanOrEqual(TILT_MAX);
      expect(cam.zoom).toBeGreaterThanOrEqual(ZOOM_MIN);
      expect(cam.zoom).toBeLessThanOrEqual(ZOOM_MAX);
      const off = cam.target.map((x, k) => x - BOUNDS.centre[k]!);
      expect(Math.hypot(...off)).toBeLessThanOrEqual(BOUNDS.radius * (1 + 1e-9));
      // a point on the sphere's surface, toward and away from the camera, still projects
      const fwd = cameraPose(cam, { centre: cam.target, radius: BOUNDS.radius }).forward;
      for (const s of [-1, 1]) {
        const p = BOUNDS.centre.map((x, k) => x + s * fwd[k]! * BOUNDS.radius) as P3;
        expect(project(cam, p)).not.toBeNull();
      }
    }
  });
});

describe("clampCamera: a stored camera, whatever it holds", () => {
  const home = homeCamera(BOUNDS);
  const hostile: unknown[] = [
    null,
    undefined,
    42,
    "camera",
    [],
    {},
    { yaw: NaN, tilt: NaN, zoom: NaN },
    { yaw: Infinity, tilt: -Infinity, zoom: Infinity },
    { yaw: 1e308, tilt: 1e308, zoom: 1e308 },
    { zoom: 1e9 },
    { zoom: -3 },
    { zoom: 0 },
    { tilt: 135 },
    { tilt: -20 },
    { yaw: "32", tilt: "66", zoom: "2" },
    { target: [1, 2] },
    { target: [1, 2, NaN] },
    { target: [1e308, -1e308, 1e308] },
    { target: [Number.MAX_VALUE, Number.MAX_VALUE, Number.MAX_VALUE] },
    { target: "0,0,0" },
    { target: { x: 0, y: 0, z: 0 } },
    { target: [1e6, 0, 0] },
  ];

  it("gives a camera in range for every hostile value", () => {
    for (const v of hostile) {
      const c = clampCamera(v, BOUNDS);
      const nums = [c.yaw, c.tilt, c.zoom, ...c.target];
      expect(nums.every(Number.isFinite), JSON.stringify(v)).toBe(true);
      expect(c.yaw >= 0 && c.yaw < 360).toBe(true);
      expect(c.tilt >= TILT_MIN && c.tilt <= TILT_MAX).toBe(true);
      expect(c.zoom >= ZOOM_MIN && c.zoom <= ZOOM_MAX).toBe(true);
      const off = c.target.map((x, k) => x - BOUNDS.centre[k]!);
      expect(Math.hypot(...off)).toBeLessThanOrEqual(BOUNDS.radius * (1 + 1e-9));
    }
  });

  it("takes Home's value for what is missing or not finite, and clamps what is out of range", () => {
    expect(clampCamera(null, BOUNDS)).toEqual(home);
    expect(clampCamera({ yaw: NaN, tilt: "x" }, BOUNDS)).toEqual(home);
    expect(clampCamera({ zoom: 1e9 }, BOUNDS).zoom).toBe(ZOOM_MAX);
    expect(clampCamera({ zoom: -3 }, BOUNDS).zoom).toBe(ZOOM_MIN);
    expect(clampCamera({ tilt: 135 }, BOUNDS).tilt).toBe(TILT_MAX);
    expect(clampCamera({ tilt: -20 }, BOUNDS).tilt).toBe(TILT_MIN);
    expect(clampCamera({ yaw: -30 }, BOUNDS).yaw).toBe(330);
    expect(clampCamera({ target: [1, 2] }, BOUNDS).target).toEqual(BOUNDS.centre);
  });

  it("round-trips through JSON: a camera the reducer made comes back the same", () => {
    const r = rng(17);
    for (let i = 0; i < 200; i++) {
      let cam = camera(r);
      cam = step(cam, { kind: "pan", dx: r() * 40, dy: r() * 40 }, VIEW);
      const back = clampCamera(JSON.parse(JSON.stringify(cam)), BOUNDS);
      expect(back.yaw).toBeCloseTo(cam.yaw, 9);
      expect(back.tilt).toBeCloseTo(cam.tilt, 9);
      expect(back.zoom).toBe(cam.zoom);
      back.target.forEach((x, k) => expect(x).toBeCloseTo(cam.target[k]!, 9));
    }
  });

  it("keeps the picture when it moves a stored target along the view direction", () => {
    const cam = homeCamera(BOUNDS);
    const fwd = cameraPose(cam, { centre: cam.target, radius: BOUNDS.radius }).forward;
    const deep = { ...cam, target: cam.target.map((x, k) => x + fwd[k]! * 5) as P3 };
    const q: P3 = [3, 10, -2];
    close(project(clampCamera(deep, BOUNDS), q), project(cam, q));
  });
});

describe("the drag rule and the button map", () => {
  it("treats a press that moves at most DRAG_SLOP px as a click", () => {
    expect(DRAG_SLOP).toBe(4);
    expect(isDrag(0, 0)).toBe(false);
    expect(isDrag(4, 0)).toBe(false);
    expect(isDrag(0, -4)).toBe(false);
    expect(isDrag(4.01, 0)).toBe(true);
    // the distance, not each axis: 3 and 3 is 4.24 px
    expect(isDrag(3, 3)).toBe(true);
    expect(isDrag(2.8, 2.8)).toBe(false);
  });

  it("maps buttons as OrbitControls: left orbits, right and modified left pan, middle zooms", () => {
    const none = { shift: false, ctrl: false };
    expect(dragMode(0, none)).toBe("orbit");
    expect(dragMode(0, { shift: true, ctrl: false })).toBe("pan");
    expect(dragMode(0, { shift: false, ctrl: true })).toBe("pan");
    expect(dragMode(2, none)).toBe("pan");
    expect(dragMode(1, none)).toBe("zoom");
    expect(dragMode(3, none)).toBeNull();
  });
});

describe("homeCamera: the stack framed in the canvas (a)", () => {
  /** A random stack's hull: floors of random size, centred on the axis, stacked up. */
  function stackHull(r: () => number): Bounds {
    const hull: P3[] = [];
    let y = 0;
    let far = 0;
    const n = 1 + Math.floor(r() * 6);
    for (let i = 0; i < n; i++) {
      const [w, d] = [2 + r() * 40, 2 + r() * 30];
      for (const yy of [y, y + 0.4 + r() * 1.5])
        for (const [sx, sz] of [
          [-1, -1],
          [1, -1],
          [1, 1],
          [-1, 1],
        ])
          hull.push([(sx! * w) / 2, yy, (sz! * d) / 2]);
      y += 2 + r() * 6;
    }
    const centre: P3 = [0, y / 2, 0];
    for (const p of hull) far = Math.max(far, Math.hypot(p[0], p[1] - centre[1], p[2]));
    return { centre, radius: far * 1.04, hull };
  }

  it("fits the hull's projection inside the canvas less the margin and inset, centred and as large as fits", () => {
    const r = rng(41);
    let bound = 0;
    for (let k = 0; k < 400; k++) {
      const bounds = stackHull(r);
      const inset = {
        left: Math.floor(r() * 200),
        right: Math.floor(r() * 40),
        top: Math.floor(r() * 60),
        bottom: Math.floor(r() * 40),
      };
      const view: CameraView = {
        width: 360 + Math.floor(r() * 1600),
        height: 300 + Math.floor(r() * 900),
        bounds,
        inset,
      };
      const cam = homeCamera(bounds, view);
      expect(cam).toMatchObject({ yaw: HOME_ANGLES.yaw, tilt: HOME_ANGLES.tilt });
      const px = bounds.hull!.map((p) => project(cam, p, view)!);
      const [x0, x1] = [Math.min(...px.map((p) => p.x)), Math.max(...px.map((p) => p.x))];
      const [y0, y1] = [Math.min(...px.map((p) => p.y)), Math.max(...px.map((p) => p.y))];
      // the inner rectangle
      const [L, R] = [inset.left + HOME_MARGIN, view.width - inset.right - HOME_MARGIN];
      const [T, B] = [inset.top + HOME_MARGIN, view.height - inset.bottom - HOME_MARGIN];
      const eps = 1e-6 * view.width;
      // inside it, unless the canvas is too small to fit it at ZOOM_MIN
      if (cam.zoom > ZOOM_MIN) {
        expect(x0).toBeGreaterThanOrEqual(L - eps);
        expect(x1).toBeLessThanOrEqual(R + eps);
        expect(y0).toBeGreaterThanOrEqual(T - eps);
        expect(y1).toBeLessThanOrEqual(B + eps);
      }
      // centred in it
      expect(x0 - L).toBeCloseTo(R - x1, 6);
      expect(y0 - T).toBeCloseTo(B - y1, 6);
      // as large as fits: it reaches the inner rectangle on one axis, unless
      // the zoom is at a clamp
      if (cam.zoom > ZOOM_MIN && cam.zoom < ZOOM_MAX) {
        bound++;
        expect(Math.max((x1 - x0) / (R - L), (y1 - y0) / (B - T))).toBeCloseTo(1, 6);
      }
    }
    expect(bound).toBeGreaterThan(300);
  });

  it("is the sphere fit without a canvas, a hull, or room to fit", () => {
    const sphere = { ...HOME_ANGLES, target: BOUNDS.centre };
    const hulled = stackHull(rng(5));
    expect(homeCamera(BOUNDS, VIEW)).toEqual(sphere);
    expect(homeCamera(hulled)).toEqual({ ...HOME_ANGLES, target: hulled.centre });
    for (const v of [
      { width: 0, height: 600 },
      { width: 800, height: 0 },
      { width: 100, height: 600, inset: { left: 80, right: 0, top: 0, bottom: 0 } },
    ])
      expect(homeCamera(hulled, v)).toEqual({ ...HOME_ANGLES, target: hulled.centre });
  });

  it("frames the inventory estate larger than the sphere fit at the browser test's size", () => {
    // mae-web saw the stack in the lower 60% of the stage at Home, with an
    // empty band above: the sphere fit leaves a flat, wide stack small and low
    const scene = sceneFor(inventory(), groupTree(inventory()));
    const bounds = stackBounds(scene);
    const view: CameraView = { width: 1200, height: 800, bounds };
    const cam = homeCamera(bounds, view);
    expect(cam.zoom).toBeGreaterThan(1.2);
    const ys = bounds.hull!.map((p) => project(cam, p, view)!.y);
    const mid = (Math.min(...ys) + Math.max(...ys)) / 2;
    expect(mid).toBeCloseTo(view.height / 2, 6);
    const sphereYs = bounds.hull!.map((p) => project(homeCamera(bounds), p, view)!.y);
    const sphereMid = (Math.min(...sphereYs) + Math.max(...sphereYs)) / 2;
    expect(Math.abs(sphereMid - view.height / 2)).toBeGreaterThan(20);
  });

  it("gives stackBounds a hull of each slab's eight corners, inside its sphere", () => {
    const scene = sceneFor(inventory(), groupTree(inventory()));
    const b = stackBounds(scene);
    expect(b.hull).toHaveLength(8 * scene.floors.length);
    for (const p of b.hull!)
      expect(Math.hypot(p[0] - b.centre[0], p[1] - b.centre[1], p[2] - b.centre[2])).toBeLessThan(
        b.radius,
      );
  });
});
