// SPDX-License-Identifier: GPL-3.0-or-later
// The camera (ADR-122 D4): it turns the stack and never moves a node. `fit` is
// the one piece of geometry the browser would otherwise have to be asked for:
// where the stack's floor corners land on screen under the camera's rotations,
// and the scale and offset that put all of them inside the stage. It is pure, so
// it is tested as numbers; perspective is ignored here and absorbed by `margin`.

export interface Camera {
  /** Degrees around the vertical axis. */
  yaw: number;
  /** Degrees from top-down (0) towards a side view (75 at most). */
  tilt: number;
}

/** The default view: a moderate tilt, so the floors stay legible and the stack is not too tall. */
export const ISOMETRIC: Camera = { yaw: -45, tilt: 45 };

export function clampCamera(c: Camera): Camera {
  return { yaw: ((c.yaw % 360) + 360) % 360, tilt: Math.min(75, Math.max(0, c.tilt)) };
}

export interface Bounds {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

const rad = (d: number) => (d * Math.PI) / 180;

/**
 * Where a point of the stack (x, y on a floor, z its depth) lands on screen
 * under CSS `rotateX(tilt) rotateZ(yaw)` (rotateZ applies first), without
 * perspective, relative to the stack's centre.
 */
export function project(camera: Camera, x: number, y: number, z: number): { x: number; y: number } {
  const [cy, sy] = [Math.cos(rad(camera.yaw)), Math.sin(rad(camera.yaw))];
  const [ct, st] = [Math.cos(rad(camera.tilt)), Math.sin(rad(camera.tilt))];
  const yz = x * sy + y * cy;
  return { x: x * cy - y * sy, y: yz * ct - z * st };
}

/** Screen bounds of floors `w` × `h` centred on the origin at depths `zs`. */
export function projectedBounds(camera: Camera, w: number, h: number, zs: number[]): Bounds {
  const b: Bounds = { left: Infinity, top: Infinity, right: -Infinity, bottom: -Infinity };
  for (const z of zs.length > 0 ? zs : [0]) {
    for (const [x, y] of [
      [-w / 2, -h / 2],
      [w / 2, -h / 2],
      [-w / 2, h / 2],
      [w / 2, h / 2],
    ] as const) {
      const p = project(camera, x, y, z);
      b.left = Math.min(b.left, p.x);
      b.right = Math.max(b.right, p.x);
      b.top = Math.min(b.top, p.y);
      b.bottom = Math.max(b.bottom, p.y);
    }
  }
  return b;
}

export interface Fit {
  /** Scale applied to the stack (never above 1: a small map is not blown up). */
  scale: number;
  /** Offset, in stage pixels, that centres the scaled bounds on the stage centre. */
  dx: number;
  dy: number;
}

/** The scale and offset that fit `bounds` inside a stage of `sw` × `sh`. */
export function fit(bounds: Bounds, sw: number, sh: number, margin = 0.9): Fit {
  const bw = bounds.right - bounds.left;
  const bh = bounds.bottom - bounds.top;
  if (!(sw > 0 && sh > 0 && bw > 0 && bh > 0)) return { scale: 1, dx: 0, dy: 0 };
  const scale = Math.min(1, (sw * margin) / bw, (sh * margin) / bh);
  return {
    scale,
    dx: (-(bounds.left + bounds.right) / 2) * scale,
    dy: (-(bounds.top + bounds.bottom) / 2) * scale,
  };
}
