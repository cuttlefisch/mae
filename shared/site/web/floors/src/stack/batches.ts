// SPDX-License-Identifier: GPL-3.0-or-later
// What the solid floors view draws, as data (ADR-122 Amendment 1, A1, A3, A5).
// Pure: no three.js, no DOM. The renderer (three-renderer.ts) only copies these
// numbers into GPU buffers, so every decision about where a solid stands, how a
// link curves, which colour a role takes and how the camera is fitted is tested
// here, without WebGL (principle #8).
//
// Draw calls are O(shapes + floors), never O(links): one instance list per
// shape, one line batch per floor (rims and circle decos), one band mesh per
// floor (arc decos), and exactly two link batches, "lit" and "rest".

import {
  NODE_FOOTPRINT,
  SHAPES,
  SLAB_RADIUS,
  SLAB_THICKNESS,
  type Deco,
  type P3,
  type Paint,
  type Role,
  type Scene,
  type ShapeName,
  type StackCamera,
  type StackTheme,
} from "./contract";

// ---- the solids (A1) --------------------------------------------------------

/**
 * A shape's solid at scale 1, centred on its own origin (three.js's primitive
 * geometries are). `radius` is the circumradius of a round or prismatic solid;
 * `width`/`depth` the sides of a box; `sides` the radial segments (6 for the
 * hexagonal prism, 4 for the pyramid, many for a round solid).
 */
export type ShapeDims =
  | { solid: "cylinder"; radius: number; height: number; sides: number }
  | { solid: "box"; width: number; depth: number; height: number }
  | { solid: "sphere"; radius: number; height: number }
  | { solid: "cone"; radius: number; height: number; sides: number };

/**
 * The six shapes (A1). Each one's widest horizontal diameter is within
 * NODE_FOOTPRINT, so solids at scale 1 and NODE_SPACING never touch; their
 * heights differ so the silhouette, not only the outline, tells the kind.
 */
export const SHAPE_DIMS: Readonly<Record<ShapeName, ShapeDims>> = {
  // a service or data store: a drum
  service: { solid: "cylinder", radius: 0.42, height: 0.8, sides: 28 },
  // a component: a flat hexagonal prism
  component: { solid: "cylinder", radius: 0.46, height: 0.5, sides: 6 },
  // a machine: a squat box
  machine: { solid: "box", width: 0.62, depth: 0.62, height: 0.56 },
  // network or physical gear: a tall rack
  rack: { solid: "box", width: 0.44, depth: 0.62, height: 1.25 },
  // a person, role or team
  person: { solid: "sphere", radius: 0.42, height: 0.84 },
  // a site: a four-sided pyramid
  site: { solid: "cone", radius: 0.5, height: 0.9, sides: 4 },
};

/** A shape's widest horizontal diameter at scale 1 (its footprint). */
export function footprint(shape: ShapeName): number {
  const d = SHAPE_DIMS[shape];
  switch (d.solid) {
    case "box":
      return Math.hypot(d.width, d.depth);
    default:
      return 2 * d.radius;
  }
}

/** The height of a node's solid, in world units, at the scale it is drawn. */
export function solidHeight(shape: ShapeName, scale: number): number {
  return SHAPE_DIMS[shape].height * scale;
}

// sanity at load: a shape wider than the footprint would overlap its neighbours
for (const s of SHAPES) {
  if (footprint(s) > NODE_FOOTPRINT + 1e-9) throw new Error(`shape ${s} exceeds NODE_FOOTPRINT`);
}

// ---- instances --------------------------------------------------------------

/** One solid, ready for a matrix: its centre and its uniform scale. */
export interface Instance {
  id: string;
  /** The solid's centre: its base raised by half its drawn height. */
  position: P3;
  scale: number;
}

/** Where every node's solid stands, per shape, and where each id lives in those lists. */
export interface Placement {
  shapes: Map<ShapeName, Instance[]>;
  /** id → its shape and index in that shape's list. */
  index: Map<string, { shape: ShapeName; i: number }>;
  /** id → its floor, base and the height of its drawn solid (for curves, stairs and labels). */
  ends: Map<string, End>;
}

/** Where a link may start or end: a node's floor, the base of its solid and its drawn height. */
export interface End {
  floor: string;
  base: P3;
  height: number;
}

/**
 * The instance lists of a scene. A node's drawn scale is its own (a team, a
 * quantity) times its floor plan's `nodeScale`, so a dense floor shrinks its
 * solids rather than overlapping them. A node whose floor has no plan keeps
 * its own scale. A repeated id is drawn once (the first).
 */
export function placeInstances(scene: Scene): Placement {
  const shapes = new Map<ShapeName, Instance[]>();
  for (const s of SHAPES) shapes.set(s, []);
  const index = new Map<string, { shape: ShapeName; i: number }>();
  const ends = new Map<string, End>();
  for (const n of scene.nodes) {
    if (index.has(n.id)) continue;
    const scale = n.scale * (scene.plans.get(n.floor)?.nodeScale ?? 1);
    const height = solidHeight(n.shape, scale);
    const list = shapes.get(n.shape) as Instance[];
    index.set(n.id, { shape: n.shape, i: list.length });
    list.push({ id: n.id, position: [n.base[0], n.base[1] + height / 2, n.base[2]], scale });
    ends.set(n.id, { floor: n.floor, base: n.base, height });
  }
  return { shapes, index, ends };
}

// ---- links (A5) -------------------------------------------------------------

/** Segments per sampled curve. Constant, so a batch's size is 6 · N floats per link. */
export const CURVE_SEGMENTS = 24;
/** How far a same-floor curve floats above the slab top, so it never z-fights it. */
export const CURVE_LIFT = 0.04;

/** Quadratic Bézier at t. */
function quad(a: P3, c: P3, b: P3, t: number): P3 {
  const u = 1 - t;
  return [
    u * u * a[0] + 2 * u * t * c[0] + t * t * b[0],
    u * u * a[1] + 2 * u * t * c[1] + t * t * b[1],
    u * u * a[2] + 2 * u * t * c[2] + t * t * b[2],
  ];
}

/** Cubic Bézier at t. */
function cubic(a: P3, c1: P3, c2: P3, b: P3, t: number): P3 {
  const u = 1 - t;
  const k0 = u * u * u;
  const k1 = 3 * u * u * t;
  const k2 = 3 * u * t * t;
  const k3 = t * t * t;
  return [
    k0 * a[0] + k1 * c1[0] + k2 * c2[0] + k3 * b[0],
    k0 * a[1] + k1 * c1[1] + k2 * c2[1] + k3 * b[1],
    k0 * a[2] + k1 * c1[2] + k2 * c2[2] + k3 * b[2],
  ];
}

/**
 * A same-floor link: a quadratic curve on the slab top, lifted CURVE_LIFT,
 * whose control point is the chord's midpoint pulled toward the slab centre
 * (the Y axis) by `bend`: 0 straight, 1 through the centre.
 */
export function floorCurve(a: P3, b: P3, bend: number): P3[] {
  const y = Math.max(a[1], b[1]) + CURVE_LIFT;
  const A: P3 = [a[0], y, a[2]];
  const B: P3 = [b[0], y, b[2]];
  const k = 1 - Math.min(1, Math.max(0, bend));
  const C: P3 = [((a[0] + b[0]) / 2) * k, y, ((a[2] + b[2]) / 2) * k];
  const out: P3[] = [];
  for (let i = 0; i <= CURVE_SEGMENTS; i++) out.push(quad(A, C, B, i / CURVE_SEGMENTS));
  return out;
}

/**
 * A link between floors: a cubic "stair" that leaves the upper node's base
 * going down and arrives at the lower node's top going down, so it reads as a
 * drop from one floor onto the other.
 */
export function stairCurve(upperBase: P3, lowerTop: P3): P3[] {
  const dy = (upperBase[1] - lowerTop[1]) * 0.45;
  const c1: P3 = [upperBase[0], upperBase[1] - dy, upperBase[2]];
  const c2: P3 = [lowerTop[0], lowerTop[1] + dy, lowerTop[2]];
  const out: P3[] = [];
  for (let i = 0; i <= CURVE_SEGMENTS; i++)
    out.push(cubic(upperBase, c1, c2, lowerTop, i / CURVE_SEGMENTS));
  return out;
}

/** The two link batches: segment endpoint pairs, xyz each (6 floats per segment). */
export interface LineBatches {
  lit: Float32Array;
  rest: Float32Array;
}

/** Write a sampled curve's segments into `out` at `at`; returns the next offset. */
function writeSegments(out: Float32Array, at: number, pts: readonly P3[]): number {
  let o = at;
  for (let i = 0; i + 1 < pts.length; i++) {
    const p = pts[i] as P3;
    const q = pts[i + 1] as P3;
    out[o++] = p[0];
    out[o++] = p[1];
    out[o++] = p[2];
    out[o++] = q[0];
    out[o++] = q[1];
    out[o++] = q[2];
  }
  return o;
}

/**
 * The link batches for a paint. Only `paint.links` are drawn (A5); a link
 * with an end the scene does not hold is skipped. The drawing follows the
 * scene: two ends on one floor are a curve on that slab; otherwise a stair,
 * from whichever end stands higher.
 */
export function lineBatches(scene: Scene, paint: Paint, placement: Placement): LineBatches {
  const drawn = paint.links.filter(
    (l) => l.from !== l.to && placement.ends.has(l.from) && placement.ends.has(l.to),
  );
  // sized up front: a fixed number of floats per link
  const per = CURVE_SEGMENTS * 6;
  const nLit = drawn.reduce((k, l) => k + (l.style === "lit" ? 1 : 0), 0);
  const lit = new Float32Array(nLit * per);
  const rest = new Float32Array((drawn.length - nLit) * per);
  let oLit = 0;
  let oRest = 0;
  for (const l of drawn) {
    const a = placement.ends.get(l.from) as End;
    const b = placement.ends.get(l.to) as End;
    let pts: P3[];
    if (a.floor === b.floor) {
      pts = floorCurve(a.base, b.base, scene.plans.get(a.floor)?.bend ?? 0);
    } else {
      const [up, low] = a.base[1] >= b.base[1] ? [a, b] : [b, a];
      pts = stairCurve(up.base, [low.base[0], low.base[1] + low.height, low.base[2]]);
    }
    if (l.style === "lit") oLit = writeSegments(lit, oLit, pts);
    else oRest = writeSegments(rest, oRest, pts);
  }
  return { lit, rest };
}

/** Everything a paint draws: the scene's instances with their roles, and the two link batches. */
export interface Batches {
  shapes: Map<ShapeName, (Instance & { role: Role })[]>;
  lines: LineBatches;
}

/** A node the paint does not mention is at rest. */
export function roleOf(paint: Paint, id: string): Role {
  return paint.roles.get(id) ?? "rest";
}

/** The whole draw list of a scene under a paint. */
export function buildBatches(scene: Scene, paint: Paint): Batches {
  const placement = placeInstances(scene);
  const shapes = new Map<ShapeName, (Instance & { role: Role })[]>();
  for (const [s, list] of placement.shapes)
    shapes.set(
      s,
      list.map((inst) => ({ ...inst, role: roleOf(paint, inst.id) })),
    );
  return { shapes, lines: lineBatches(scene, paint, placement) };
}

// ---- slabs and decos --------------------------------------------------------

/** Segments in a full circle (rims and circle decos). */
export const CIRCLE_SEGMENTS = 96;
/** Segments in an arc band, per full turn. */
export const ARC_SEGMENTS_PER_TURN = 96;

function pushCircle(out: number[], cx: number, cz: number, r: number, y: number): void {
  for (let i = 0; i < CIRCLE_SEGMENTS; i++) {
    const a0 = (i / CIRCLE_SEGMENTS) * Math.PI * 2;
    const a1 = ((i + 1) / CIRCLE_SEGMENTS) * Math.PI * 2;
    out.push(cx + r * Math.cos(a0), y, cz + r * Math.sin(a0));
    out.push(cx + r * Math.cos(a1), y, cz + r * Math.sin(a1));
  }
}

/** The slab's top face height for a floor whose slab is centred at `y`. */
export function slabTop(y: number): number {
  return y + SLAB_THICKNESS / 2;
}

/**
 * One floor's line work, as segment pairs: the rim at the top and bottom
 * faces and every circle deco on the top (lifted a hair). One draw call.
 */
export function floorLines(y: number, decos: readonly Deco[]): Float32Array {
  const out: number[] = [];
  pushCircle(out, 0, 0, SLAB_RADIUS, y + SLAB_THICKNESS / 2);
  pushCircle(out, 0, 0, SLAB_RADIUS, y - SLAB_THICKNESS / 2);
  const top = slabTop(y) + CURVE_LIFT / 2;
  for (const d of decos) if (d.type === "circle") pushCircle(out, d.centre.x, d.centre.z, d.r, top);
  return new Float32Array(out);
}

/**
 * One floor's arc bands as triangles (xyz per vertex, three vertices each),
 * flat on the slab top: a band from r0 to r1 between angles a0 and a1
 * (radians, in the slab's x–z plane: x = r cos a, z = r sin a). One draw call.
 */
export function floorBands(y: number, decos: readonly Deco[]): Float32Array {
  const out: number[] = [];
  const top = slabTop(y) + CURVE_LIFT / 4;
  for (const d of decos) {
    if (d.type === "ribbon") {
      ribbon(out, top, d.r, d.a, d.b);
      continue;
    }
    if (d.type !== "arc") continue;
    const span = d.a1 - d.a0;
    const n = Math.max(1, Math.ceil((Math.abs(span) / (Math.PI * 2)) * ARC_SEGMENTS_PER_TURN));
    for (let i = 0; i < n; i++) {
      const t0 = d.a0 + (span * i) / n;
      const t1 = d.a0 + (span * (i + 1)) / n;
      const p = (r: number, a: number) => [r * Math.cos(a), top, r * Math.sin(a)];
      out.push(...p(d.r0, t0), ...p(d.r1, t0), ...p(d.r1, t1));
      out.push(...p(d.r0, t0), ...p(d.r1, t1), ...p(d.r0, t1));
    }
  }
  return new Float32Array(out);
}

/**
 * A Cuerdas ribbon as triangles: a strip between two curves through the
 * slab's middle, one from each end of slice `a` to the far end of slice `b`,
 * so the ribbon's width at each group is that group's slice of its arc.
 * Lifted with the bands; drawn double-sided, so a twist reads.
 */
function ribbon(
  out: number[],
  top: number,
  r: number,
  a: readonly [number, number],
  b: readonly [number, number],
): void {
  const at = (ang: number) => [r * Math.cos(ang), r * Math.sin(ang)] as const;
  const [a0, a1, b0, b1] = [at(a[0]), at(a[1]), at(b[0]), at(b[1])];
  // control points pulled toward the centre: the ribbon bows through the middle
  const pull = RIBBON_PULL;
  const ctl = (p: readonly [number, number], q: readonly [number, number]) =>
    [((p[0] + q[0]) / 2) * (1 - pull), ((p[1] + q[1]) / 2) * (1 - pull)] as const;
  const quad = (
    p: readonly [number, number],
    c: readonly [number, number],
    q: readonly [number, number],
    t: number,
  ) =>
    [
      (1 - t) * (1 - t) * p[0] + 2 * (1 - t) * t * c[0] + t * t * q[0],
      (1 - t) * (1 - t) * p[1] + 2 * (1 - t) * t * c[1] + t * t * q[1],
    ] as const;
  const left = ctl(a0, b1);
  const right = ctl(a1, b0);
  for (let i = 0; i < CURVE_SEGMENTS; i++) {
    const t0 = i / CURVE_SEGMENTS;
    const t1 = (i + 1) / CURVE_SEGMENTS;
    const l0 = quad(a0, left, b1, t0);
    const l1 = quad(a0, left, b1, t1);
    const r0 = quad(a1, right, b0, t0);
    const r1 = quad(a1, right, b0, t1);
    out.push(l0[0], top, l0[1], r0[0], top, r0[1], r1[0], top, r1[1]);
    out.push(l0[0], top, l0[1], r1[0], top, r1[1], l1[0], top, l1[1]);
  }
}

/** How far a ribbon's curves bow toward the slab's centre: 0 straight, 1 through it. */
export const RIBBON_PULL = 0.85;

// ---- colour by role (A5) ----------------------------------------------------

/** How far a faded solid's ink is mixed toward the background. */
export const FADED_MIX = 0.78;
/** How far a filtered solid's ink is mixed toward the background: nearly gone, still drawn. */
export const FILTERED_MIX = 0.94;

/** A CSS colour as [r, g, b] in 0..255. Accepts #rgb, #rrggbb and rgb()/rgba(); refuses the rest. */
export function parseColour(css: string): [number, number, number] {
  const s = css.trim().toLowerCase();
  let m = /^#([0-9a-f]{3})$/.exec(s);
  if (m) {
    const h = m[1] as string;
    return [0, 1, 2].map((i) => parseInt((h[i] as string) + (h[i] as string), 16)) as [
      number,
      number,
      number,
    ];
  }
  m = /^#([0-9a-f]{6})$/.exec(s);
  if (m) {
    const h = m[1] as string;
    return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as [number, number, number];
  }
  m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/.exec(s);
  if (m) {
    const c = [m[1], m[2], m[3]].map((v) => Math.min(255, Math.max(0, Number(v))));
    if (c.every((v) => Number.isFinite(v))) return c as [number, number, number];
  }
  throw new Error(`floors: not a colour the renderer reads: ${JSON.stringify(css)}`);
}

function hex([r, g, b]: readonly number[]): string {
  return (
    "#" +
    [r, g, b]
      .map((v) =>
        Math.round(v as number)
          .toString(16)
          .padStart(2, "0"),
      )
      .join("")
  );
}

/** A CSS colour the renderer reads, normalised to #rrggbb. */
export function toHex(css: string): string {
  return hex(parseColour(css));
}

/** `a` mixed toward `b` by `t` (0 = a, 1 = b), as #rrggbb. */
export function mix(a: string, b: string, t: number): string {
  const ca = parseColour(a);
  const cb = parseColour(b);
  return hex(ca.map((v, i) => v + ((cb[i] as number) - v) * t));
}

/** A role's colour from the theme (A5). Nothing else decides a solid's colour. */
export function roleColour(role: Role, theme: StackTheme): string {
  switch (role) {
    case "selected":
      return toHex(theme.accent);
    case "tied":
      return toHex(theme.neighbour);
    case "rest":
      return toHex(theme.ink);
    case "faded":
      return mix(theme.ink, theme.background, FADED_MIX);
    case "filtered":
      return mix(theme.ink, theme.background, FILTERED_MIX);
  }
}

// ---- the orthographic camera (A3) -------------------------------------------

/** The stack's bounding sphere: the camera's target and its fitted half-extent. */
export interface Bounds {
  centre: P3;
  radius: number;
}

/** The tallest solid, so the top floor's solids stay inside the fitted sphere. */
const TALLEST = Math.max(...SHAPES.map((s) => SHAPE_DIMS[s].height));

/**
 * The stack's bounding sphere, from the floors' heights and SLAB_RADIUS only,
 * so it depends on the floor count and never on the camera: a sphere of
 * radius hypot(SLAB_RADIUS, half the stack's height) around its middle, with
 * a small margin. An empty scene gets one slab's sphere.
 */
export function stackBounds(scene: Scene): Bounds {
  if (scene.floors.length === 0) return { centre: [0, 0, 0], radius: SLAB_RADIUS * 1.04 };
  let lo = Infinity;
  let hi = -Infinity;
  for (const f of scene.floors) {
    lo = Math.min(lo, f.y - SLAB_THICKNESS / 2);
    hi = Math.max(hi, f.y + SLAB_THICKNESS / 2 + TALLEST);
  }
  return {
    centre: [0, (lo + hi) / 2, 0],
    radius: Math.hypot(SLAB_RADIUS, (hi - lo) / 2) * 1.04,
  };
}

/** A camera pose: where it stands, where it looks and which way is up on screen. */
export interface Pose {
  position: P3;
  target: P3;
  up: P3;
  /** Unit vectors of the screen's right and up, and of the view direction (into the screen). */
  right: P3;
  forward: P3;
}

const RAD = Math.PI / 180;

/**
 * The camera's pose for a yaw and tilt (degrees) around the bounds' centre,
 * standing `3 · radius` away. Tilt 0 looks straight down, 90 side-on; up is
 * the direction of rising elevation, so it is defined at every tilt,
 * top-down included. Tilt is clamped to [0, 90].
 */
export function cameraPose(cam: StackCamera, b: Bounds): Pose {
  const el = (90 - Math.min(90, Math.max(0, cam.tilt))) * RAD;
  const yaw = cam.yaw * RAD;
  const ce = Math.cos(el);
  const se = Math.sin(el);
  // from the target toward the camera
  const back: P3 = [ce * Math.sin(yaw), se, ce * Math.cos(yaw)];
  const up: P3 = [-se * Math.sin(yaw), ce, -se * Math.cos(yaw)];
  const forward: P3 = [-back[0], -back[1], -back[2]];
  // right = forward × up
  const right: P3 = [
    forward[1] * up[2] - forward[2] * up[1],
    forward[2] * up[0] - forward[0] * up[2],
    forward[0] * up[1] - forward[1] * up[0],
  ];
  const d = 3 * b.radius;
  const c = b.centre;
  return {
    position: [c[0] + back[0] * d, c[1] + back[1] * d, c[2] + back[2] * d],
    target: c,
    up,
    right,
    forward,
  };
}

/** An orthographic frustum, in camera space. */
export interface Frustum {
  left: number;
  right: number;
  top: number;
  bottom: number;
  near: number;
  far: number;
}

/**
 * The frustum for the fitted radius, the reader's zoom and the canvas size.
 * The sphere fits the shorter side at zoom 1; zoom 2 shows half as much. It
 * reads no angle, so orbiting can never change the scale (A3).
 */
export function orthoFrustum(radius: number, zoom: number, width: number, height: number): Frustum {
  const z = zoom > 0 && Number.isFinite(zoom) ? zoom : 1;
  const w = Math.max(1, width);
  const h = Math.max(1, height);
  const aspect = w / h;
  const half = (aspect >= 1 ? radius : radius / aspect) / z;
  return {
    left: -half * aspect,
    right: half * aspect,
    top: half,
    bottom: -half,
    near: radius,
    far: 5 * radius,
  };
}

/**
 * A world point in CSS pixels of a canvas, through a pose and frustum; null
 * when it lies outside the near and far planes (behind the camera included).
 */
export function projectOrtho(
  p: P3,
  pose: Pose,
  f: Frustum,
  width: number,
  height: number,
): { x: number; y: number } | null {
  const v: P3 = [p[0] - pose.position[0], p[1] - pose.position[1], p[2] - pose.position[2]];
  const dot = (a: P3) => v[0] * a[0] + v[1] * a[1] + v[2] * a[2];
  const depth = dot(pose.forward);
  if (!(depth >= f.near && depth <= f.far)) return null;
  const sx = (dot(pose.right) - f.left) / (f.right - f.left);
  const sy = (f.top - dot(pose.up)) / (f.top - f.bottom);
  return { x: sx * width, y: sy * height };
}
