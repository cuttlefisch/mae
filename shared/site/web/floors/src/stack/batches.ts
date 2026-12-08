// SPDX-License-Identifier: GPL-3.0-or-later
// What the solid floors view draws, as data (ADR-122 Amendment 1, A1, A3, A5).
// Pure: no three.js, no DOM. The renderer (three-renderer.ts) only copies these
// numbers into GPU buffers, so every decision about where a solid stands, how a
// link curves, which colour a role takes and how the camera is fitted is tested
// here, without WebGL (principle #8).
//
// Draw calls are O(shapes + floors), never O(links): one instance list per
// shape, one line batch per floor (its rim and its region outlines), and
// exactly two link batches, "selected" and "rest" (Amendment 2, B7).

import {
  BLOCK_HEIGHT,
  MARK_HEIGHT,
  NODE_FOOTPRINT,
  SHAPES,
  SLAB_CORNER,
  SLAB_THICKNESS,
  type DrawnLink,
  type P3,
  type Paint,
  type Role,
  type Scene,
  type SceneFloor,
  type SceneRegion,
  type SlabRect,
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
 * NODE_FOOTPRINT, so solids up to scale 1.3 a LEAF_PITCH apart never touch; their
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

/** A box of its own size: a rack elevation's block or mark (B9). */
export interface BoxInstance {
  id: string;
  /** The box's centre. */
  position: P3;
  /** Width, height, depth. */
  size: P3;
}

/** Where every node's solid stands, per shape, and where each id lives in those lists. */
export interface Placement {
  shapes: Map<ShapeName, Instance[]>;
  /** Rack elevation items' blocks: one per block, several for an item on several Us. */
  blocks: BoxInstance[];
  /** Ghost and conflict marks, by kind. */
  marks: { ghost: BoxInstance[]; conflict: BoxInstance[] };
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
 * The instance lists of a scene. The packing keeps leaves a pitch apart, so a
 * node's drawn scale is its own (a team, a quantity). A repeated id is drawn
 * once (the first). A region is no solid: its end is the centre of its
 * rectangle, at height 0, so a link to a rack lands on the rack's outline.
 */
export function placeInstances(scene: Scene): Placement {
  const shapes = new Map<ShapeName, Instance[]>();
  for (const s of SHAPES) shapes.set(s, []);
  const index = new Map<string, { shape: ShapeName; i: number }>();
  const ends = new Map<string, End>();
  const blocks: BoxInstance[] = [];
  const box = (id: string, r: SlabRect, y: number, h: number): BoxInstance => ({
    id,
    position: [r.x + r.w / 2, y + h / 2, r.z + r.d / 2],
    size: [r.w, h, r.d],
  });
  for (const n of scene.nodes) {
    if (index.has(n.id) || ends.has(n.id)) continue;
    if (n.blocks && n.blocks.length > 0) {
      for (const r of n.blocks) blocks.push(box(n.id, r, n.base[1], BLOCK_HEIGHT));
      ends.set(n.id, { floor: n.floor, base: n.base, height: BLOCK_HEIGHT });
      continue;
    }
    const scale = n.scale;
    const height = solidHeight(n.shape, scale);
    const list = shapes.get(n.shape) as Instance[];
    index.set(n.id, { shape: n.shape, i: list.length });
    list.push({ id: n.id, position: [n.base[0], n.base[1] + height / 2, n.base[2]], scale });
    ends.set(n.id, { floor: n.floor, base: n.base, height });
  }
  for (const [id, e] of scene.regionEnds)
    if (!ends.has(id)) ends.set(id, { floor: e.floor, base: e.base, height: 0 });
  const tops = new Map(scene.floors.map((f) => [f.id, slabTop(f.y)]));
  const marks: Placement["marks"] = { ghost: [], conflict: [] };
  for (const r of scene.rackRows)
    marks[r.kind].push(box(r.ids.join(" "), r, tops.get(r.floor) ?? 0, MARK_HEIGHT));
  return { shapes, index, ends, blocks, marks };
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

/** How high a same-floor arc rises, per world unit of its chord. */
export const ARC_RISE = 0.18;

/**
 * A same-floor link: a quadratic arc rising over the slab, so it clears the
 * solids it passes and never runs under a region's outline. It starts and
 * ends on the slab top, lifted CURVE_LIFT, and peaks ARC_RISE per unit of
 * its chord above it.
 */
export function floorCurve(a: P3, b: P3): P3[] {
  const y = Math.max(a[1], b[1]) + CURVE_LIFT;
  const A: P3 = [a[0], y, a[2]];
  const B: P3 = [b[0], y, b[2]];
  const chord = Math.hypot(b[0] - a[0], b[2] - a[2]);
  const C: P3 = [(a[0] + b[0]) / 2, y + 2 * ARC_RISE * chord, (a[2] + b[2]) / 2];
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
  selected: Float32Array;
  rest: Float32Array;
  /**
   * With a focused floor, the rest links with neither end on it: drawn
   * fainter than `rest`, so they do not veil the floor read through them.
   * Empty when no floor is focused.
   */
  away: Float32Array;
}

/**
 * A logical link (E7) is drawn dotted (B10), so it is never read as a cable:
 * a dot every DOT_GAP_PX along its curve. Dashes, every other segment of the
 * curve, were as long as the link was ("a bit off", the owner, 2026-12-07):
 * a long link's read as broken cable, a short one's as specks. The dots stay
 * in their batch: no material and no draw call of their own.
 */
export const DOT_GAP_PX = 7;
/** A dot's segment, as a share of the gap: long enough to have a direction, drawn as its round caps. */
const DOT_LENGTH_SHARE = 1e-3;

/**
 * The world distance between two dots: DOT_GAP_PX at `zoom`, on a canvas
 * whose short side is `short` px, for a stack of radius `radius` (the
 * orthographic frustum's scale, `orthoFrustum`).
 */
export function dotSpacing(radius: number, zoom: number, short: number): number {
  const z = zoom > 0 && Number.isFinite(zoom) ? zoom : 1;
  return (DOT_GAP_PX * 2 * radius) / (z * Math.max(1, short));
}

/** Push a sampled curve's segments onto `out`. */
function pushSegments(out: number[], pts: readonly P3[]): void {
  for (let i = 0; i + 1 < pts.length; i++) out.push(...(pts[i] as P3), ...(pts[i + 1] as P3));
}

/**
 * Push a sampled curve as dots `spacing` apart along it, the first half a
 * gap in: each a segment DOT_LENGTH_SHARE of a gap long, along the curve.
 * At least one dot, at the middle, however short the curve.
 */
export function pushDots(out: number[], pts: readonly P3[], spacing: number): void {
  const lengths: number[] = [];
  let total = 0;
  for (let i = 0; i + 1 < pts.length; i++) {
    const [p, q] = [pts[i] as P3, pts[i + 1] as P3];
    const d = Math.hypot(q[0] - p[0], q[1] - p[1], q[2] - p[2]);
    lengths.push(d);
    total += d;
  }
  if (!(total > 0) || !(spacing > 0)) return;
  const count = Math.max(1, Math.floor(total / spacing));
  // centred: the leftover length is shared by both ends
  const first = (total - (count - 1) * spacing) / 2;
  const eps = spacing * DOT_LENGTH_SHARE;
  let seg = 0;
  let start = 0;
  for (let k = 0; k < count; k++) {
    const at = first + k * spacing;
    while (seg < lengths.length - 1 && start + lengths[seg]! < at) start += lengths[seg++]!;
    const [p, q] = [pts[seg] as P3, pts[seg + 1] as P3];
    const len = lengths[seg]!;
    if (!(len > 0)) continue;
    const t = Math.min(1, (at - start) / len);
    const dir = [(q[0] - p[0]) / len, (q[1] - p[1]) / len, (q[2] - p[2]) / len];
    const c = [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1]), p[2] + t * (q[2] - p[2])];
    out.push(...c, c[0]! + eps * dir[0]!, c[1]! + eps * dir[1]!, c[2]! + eps * dir[2]!);
  }
}

/** A link's sampled curve between two ends: an arc on one slab, else a stair. */
function linkCurve(a: End, b: End): P3[] {
  if (a.floor === b.floor) return floorCurve(a.base, b.base);
  const [up, low] = a.base[1] >= b.base[1] ? [a, b] : [b, a];
  return stairCurve(up.base, [low.base[0], low.base[1] + low.height, low.base[2]]);
}

/**
 * The link batches for a paint. Every link in `paint.links` is drawn (B7); a
 * link with an end the scene does not hold is skipped. A selected region's
 * outline joins the selected batch, so selecting a rack outlines it in the
 * accent on its own floor and on every floor that groups by it. A logical
 * link's dots are `spacing` apart (`dotSpacing`), by default as they are at
 * zoom 1 on a 1000 px canvas.
 */
export function lineBatches(
  scene: Scene,
  paint: Paint,
  placement: Placement,
  spacing = dotSpacing(stackBounds(scene).radius, 1, 1000),
): LineBatches {
  const drawn = paint.links.filter(
    (l) => l.from !== l.to && placement.ends.has(l.from) && placement.ends.has(l.to),
  );
  const outlines = scene.regions.filter((r) => paint.roles.get(r.id) === "selected");
  const floorY = new Map(scene.floors.map((f) => [f.id, f.y]));
  const outline: number[] = [];
  for (const r of outlines) {
    const y = floorY.get(r.floor);
    if (y !== undefined) pushRect(outline, r, slabTop(y) + CURVE_LIFT);
  }
  const floorOf = new Map<string, string>(scene.nodes.map((n) => [n.id, n.floor]));
  for (const [id, e] of scene.regionEnds) if (!floorOf.has(id)) floorOf.set(id, e.floor);
  const focus = paint.focus;
  const batchOf = (l: DrawnLink): keyof LineBatches =>
    l.style === "selected"
      ? "selected"
      : focus !== null && floorOf.get(l.from) !== focus && floorOf.get(l.to) !== focus
        ? "away"
        : "rest";
  const out: Record<keyof LineBatches, number[]> = { selected: [], rest: [], away: [] };
  for (const l of drawn) {
    const pts = linkCurve(placement.ends.get(l.from) as End, placement.ends.get(l.to) as End);
    if (l.logical === true) pushDots(out[batchOf(l)], pts, spacing);
    else pushSegments(out[batchOf(l)], pts);
  }
  out.selected.push(...outline);
  return {
    selected: new Float32Array(out.selected),
    rest: new Float32Array(out.rest),
    away: new Float32Array(out.away),
  };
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

/** Segments per rounded corner of a slab's rim. */
export const CORNER_SEGMENTS = 8;

/** A rectangle's outline at height y, as segment pairs: four sides. */
function pushRect(out: number[], r: { x: number; z: number; w: number; d: number }, y: number) {
  const [x0, z0, x1, z1] = [r.x, r.z, r.x + r.w, r.z + r.d];
  out.push(x0, y, z0, x1, y, z0, x1, y, z0, x1, y, z1);
  out.push(x1, y, z1, x0, y, z1, x0, y, z1, x0, y, z0);
}

/**
 * A slab's outline: a rectangle of `width` × `depth` centred on the origin,
 * with corners rounded by SLAB_CORNER (or less, for a small slab), as a
 * closed polygon in the x–z plane. The renderer extrudes the same polygon.
 */
export function slabOutline(width: number, depth: number): [number, number][] {
  const r = Math.max(0, Math.min(SLAB_CORNER, width / 2, depth / 2));
  const hw = width / 2;
  const hd = depth / 2;
  const corners: [number, number, number][] = [
    [hw - r, hd - r, 0],
    [-hw + r, hd - r, Math.PI / 2],
    [-hw + r, -hd + r, Math.PI],
    [hw - r, -hd + r, (3 * Math.PI) / 2],
  ];
  const out: [number, number][] = [];
  for (const [cx, cz, a0] of corners)
    for (let i = 0; i <= CORNER_SEGMENTS; i++) {
      const a = a0 + (i / CORNER_SEGMENTS) * (Math.PI / 2);
      out.push([cx + r * Math.cos(a), cz + r * Math.sin(a)]);
    }
  return out;
}

function pushPolygon(out: number[], pts: readonly [number, number][], y: number): void {
  for (let i = 0; i < pts.length; i++) {
    const [x0, z0] = pts[i] as [number, number];
    const [x1, z1] = pts[(i + 1) % pts.length] as [number, number];
    out.push(x0, y, z0, x1, y, z1);
  }
}

/** A rectangle's centre in world x and z: its x and z are its corner. */
export function rectCentre(r: { x: number; z: number; w: number; d: number }): [number, number] {
  return [r.x + r.w / 2, r.z + r.d / 2];
}

/** The slab's top face height for a floor whose slab is centred at `y`. */
export function slabTop(y: number): number {
  return y + SLAB_THICKNESS / 2;
}

/**
 * One floor's line work, as segment pairs: the rim of the top face, every
 * flat region's outline on the top (lifted a hair), and each block's top
 * outline and its four upright edges. One draw call. No rim at the bottom
 * face: the top's helps a floor read, the bottom's was clutter (the owner,
 * 2026-12-07).
 */
export function floorLines(
  floor: SceneFloor,
  regions: readonly SlabRect[],
  blocks: readonly RegionBlock[] = [],
): Float32Array {
  const out: number[] = [];
  const rim = slabOutline(floor.width, floor.depth);
  pushPolygon(out, rim, floor.y + SLAB_THICKNESS / 2);
  const top = slabTop(floor.y) + CURVE_LIFT / 2;
  // the away pad: an outline where a slab would be, for what is not the estate
  if (floor.away) pushRect(out, floor.away, slabTop(floor.y));
  for (const r of regions) if (r.floor === floor.id) pushRect(out, r, top);
  for (const b of blocks) {
    if (b.floor !== floor.id) continue;
    const y = slabTop(floor.y) + b.h;
    pushRect(out, b, y);
    for (const [x, z] of [
      [b.x, b.z],
      [b.x + b.w, b.z],
      [b.x + b.w, b.z + b.d],
      [b.x, b.z + b.d],
    ] as const)
      out.push(x, top, z, x, y, z);
  }
  return new Float32Array(out);
}

// ---- regions as volumes (ADR-122 Amendment 5) --------------------------------

/**
 * How high a region's block stands on its slab, and how much higher for each
 * region it sits inside, so a room steps up from its site and a rack's
 * region from its room. The tallest stays under the lowest solid (a
 * component, 0.5), so what a region holds stands out of it.
 */
export const REGION_RISE = 0.08;
export const REGION_STEP = 0.05;
export const REGION_RISE_MAX = 0.25;

/** What a block is tinted as (Amendment 5): a place, a room, a rack, or a group named after a parent elsewhere. */
export type RegionTint = "place" | "room" | "rack" | "group";

/** A region's tint: a group's is "group"; else by its kind, a place for any kind but a room or a rack. */
export function regionTint(r: Pick<SceneRegion, "role" | "kind">): RegionTint {
  if (r.role === "group") return "group";
  if (r.kind === "room") return "room";
  if (r.kind === "rack") return "rack";
  return "place";
}

/** A region drawn as a block: its rectangle, how high it stands, how deep it is nested, and its tint. */
export interface RegionBlock extends SlabRect {
  key: string;
  h: number;
  depth: number;
  tint: RegionTint;
}

const within = (r: SlabRect, o: SlabRect, eps = 1e-9) =>
  r.x >= o.x - eps &&
  r.z >= o.z - eps &&
  r.x + r.w <= o.x + o.w + eps &&
  r.z + r.d <= o.z + o.d + eps;

/**
 * The blocks a scene's regions stand as: a place (`region`) or a group named
 * after a parent on another floor (`group`), never an unplaced bucket, which
 * names a kind rather than a place and stays an outline. A region's depth is
 * how many other blocks on its floor hold it; equal rectangles hold each
 * other, so each counts the other once and the later one steps up.
 */
export function regionBlocks(regions: readonly SceneRegion[]): RegionBlock[] {
  const placed = regions.filter((r) => r.role !== "unplaced");
  const byFloor = new Map<string, SceneRegion[]>();
  for (const r of placed) {
    const list = byFloor.get(r.floor);
    if (list) list.push(r);
    else byFloor.set(r.floor, [r]);
  }
  return placed.map((r) => {
    const same = byFloor.get(r.floor) ?? [];
    const i = same.indexOf(r);
    let depth = 0;
    same.forEach((o, j) => {
      if (j === i || !within(r, o)) return;
      // two equal rectangles: only the earlier one holds the later
      if (within(o, r) && j > i) return;
      depth++;
    });
    const h = Math.min(REGION_RISE_MAX, REGION_RISE + REGION_STEP * depth);
    return {
      floor: r.floor,
      key: r.key,
      x: r.x,
      z: r.z,
      w: r.w,
      d: r.d,
      h,
      depth,
      tint: regionTint(r),
    };
  });
}

// ---- colour by role (A5) ----------------------------------------------------

/** How far a faded solid's ink is mixed toward the background. */
export const FADED_MIX = 0.78;
/** How far a filtered solid's ink is mixed toward the background: nearly gone, still drawn. */
export const FILTERED_MIX = 0.94;

/** An opacity a CSS variable holds: a number above 0 and at most 1, else `fallback`. */
export function unitOpacity(css: string, fallback: number): number {
  const v = Number.parseFloat(css);
  return Number.isFinite(v) && v > 0 && v <= 1 ? v : fallback;
}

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
  /**
   * The corners of every slab, at its underside and at the top of its tallest
   * solid: what Home frames (camera-step.ts). Absent, Home is the sphere fit.
   */
  hull?: P3[];
}

/** The tallest solid, so the top floor's solids stay inside the fitted sphere. */
const TALLEST = Math.max(...SHAPES.map((s) => SHAPE_DIMS[s].height));

/**
 * A rectangle's eight corners on a slab at height `y`: from the slab's
 * underside to the top of the tallest solid, as slabCorners spans its floor.
 * What `reveal` frames for a region (reveal.ts).
 */
export function rectCorners(y: number, r: { x: number; z: number; w: number; d: number }): P3[] {
  const out: P3[] = [];
  for (const h of [y - SLAB_THICKNESS / 2, y + SLAB_THICKNESS / 2 + TALLEST])
    for (const [x, z] of [
      [r.x, r.z],
      [r.x + r.w, r.z],
      [r.x + r.w, r.z + r.d],
      [r.x, r.z + r.d],
    ] as const)
      out.push([x, h, z]);
  return out;
}

/**
 * A floor's eight corners: its slab's underside, and the top of the tallest
 * solid that can stand on it. What Home frames, and what a floor's label
 * keeps clear of.
 */
export function slabCorners(f: {
  y: number;
  width: number;
  depth: number;
  away?: { x: number; z: number; w: number; d: number } | undefined;
}): P3[] {
  const out: P3[] = [];
  for (const y of [f.y - SLAB_THICKNESS / 2, f.y + SLAB_THICKNESS / 2 + TALLEST]) {
    for (const [x, z] of [
      [-1, -1],
      [1, -1],
      [1, 1],
      [-1, 1],
    ] as const)
      out.push([(x * f.width) / 2, y, (z * f.depth) / 2]);
    // the away pad (Amendment 5) is framed with its floor
    const a = f.away;
    if (a)
      for (const [x, z] of [
        [a.x, a.z],
        [a.x + a.w, a.z],
        [a.x + a.w, a.z + a.d],
        [a.x, a.z + a.d],
      ] as const)
        out.push([x, y, z]);
  }
  return out;
}

/** The radius an empty scene is fitted to. */
const EMPTY_RADIUS = 6;

/**
 * The stack's bounding sphere, from the floors' heights and slab sizes only,
 * so it never depends on the camera: a sphere around the stack's middle whose
 * radius covers the widest slab's half-diagonal and half the stack's height,
 * with a small margin. An empty scene gets EMPTY_RADIUS.
 */
export function stackBounds(scene: Scene): Bounds {
  if (scene.floors.length === 0) return { centre: [0, 0, 0], radius: EMPTY_RADIUS };
  let lo = Infinity;
  let hi = -Infinity;
  let half = 0;
  const hull: P3[] = [];
  for (const f of scene.floors) {
    lo = Math.min(lo, f.y - SLAB_THICKNESS / 2);
    hi = Math.max(hi, f.y + SLAB_THICKNESS / 2 + TALLEST);
    const corners = slabCorners(f);
    for (const [x, , z] of corners) half = Math.max(half, Math.hypot(x, z));
    hull.push(...corners);
  }
  return {
    centre: [0, (lo + hi) / 2, 0],
    radius: Math.hypot(half, (hi - lo) / 2) * 1.04,
    hull,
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
 * The camera's pose for a yaw and tilt (degrees) around its target (the
 * bounds' centre when it has none), standing `3 · radius` away. Tilt 0 looks
 * straight down, 90 side-on; up is the direction of rising elevation, so it
 * is defined at every tilt, top-down included. Tilt is clamped to [0, 90].
 * The reducer keeps the target within the sphere, so the stack stays between
 * the near and far planes (camera-step.ts).
 */
export function cameraPose(
  cam: Pick<StackCamera, "yaw" | "tilt"> & { zoom?: number; target?: P3 },
  b: Bounds,
): Pose {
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
  const c = cam.target ?? b.centre;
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

/** The middle of a link's drawn curve: where its count is written (B10). */
export function linkMidpoint(a: End, b: End): P3 {
  return linkCurve(a, b)[CURVE_SEGMENTS / 2] as P3;
}
