// SPDX-License-Identifier: GPL-3.0-or-later
// Nested-rectangle packing for one floor's group tree (ADR-122 Amendment 2,
// B4). Pure and deterministic: a FloorTree in, rectangles out.
//
// - A region's leaves form a regular grid at its top: LEAF_COLUMNS columns at
//   an even LEAF_PITCH, filled row by row in the tree's order. The column
//   count never depends on how many leaves there are, so appending a leaf
//   moves no other leaf.
// - Below the grid, the region's child regions sit in shelves of
//   REGIONS_PER_SHELF, in the tree's order, never by size. The floor's
//   top-level regions and unplaced buckets are packed the same way.
// - A slab's width and depth are its packed extent plus SLAB_MARGIN on each
//   side, independently.
//
// Why a fixed count per shelf rather than a width budget: a region that
// grows then moves only what follows it in its shelf (along x, by its growth
// in width) and the shelves below (along z, by at most its growth in depth).
// A width budget would let one growing region push a neighbour onto the next
// shelf, a jump far larger than the growth.
//
// Coordinates are the slab's own plane, in world units: x across, z down,
// with the origin at the slab's min corner, so growth moves nothing before it.
// A renderer that centres the slab shifts every rect by half the growth.

import { NODE_FOOTPRINT } from "./contract";
import type { FloorTree, TreeRegion } from "./group-tree";

/** The distance between two leaf centres in a grid: a footprint plus room for its label. */
export const LEAF_PITCH = NODE_FOOTPRINT * 1.8;
/** Leaves per grid row. Fixed, so a new leaf appends and moves no other. */
export const LEAF_COLUMNS = 4;
/** Sibling regions per shelf. Fixed, for the same reason (see the header). */
export const REGIONS_PER_SHELF = 4;
/** Between a region's outline and its contents. */
export const REGION_PADDING = 0.4;
/** Above a region's contents: where its outline label is anchored. */
export const REGION_HEADER = 0.6;
/** Between two siblings, and between a region's leaf grid and its child shelves. */
export const REGION_GAP = 0.5;
/** Between the slab's rim and its contents. */
export const SLAB_MARGIN = 1.0;

/** An axis-aligned rectangle on the slab: min corner and size. */
export interface Rect {
  x: number;
  z: number;
  w: number;
  d: number;
}

/** One floor packed. */
export interface FloorPack {
  floor: string;
  /** The slab's size; its min corner is the origin. */
  width: number;
  depth: number;
  /** Every region, group and unplaced bucket, by its tree key. */
  regions: Map<string, Rect>;
  /** Every leaf's centre. */
  leaves: Map<string, { x: number; z: number }>;
  /** Every leaf's grid cell (its centre is the leaf's), for hit-testing and tests. */
  cells: Map<string, Rect>;
}

/** A packed subtree with its rects relative to its own min corner. */
interface Box {
  w: number;
  d: number;
  place(dx: number, dz: number, out: FloorPack): void;
}

function leafGrid(ids: readonly string[]): Box {
  const cols = Math.min(LEAF_COLUMNS, ids.length);
  const rows = Math.ceil(ids.length / LEAF_COLUMNS);
  return {
    w: cols * LEAF_PITCH,
    d: rows * LEAF_PITCH,
    place(dx, dz, out) {
      ids.forEach((id, i) => {
        const x = dx + (i % LEAF_COLUMNS) * LEAF_PITCH;
        const z = dz + Math.floor(i / LEAF_COLUMNS) * LEAF_PITCH;
        out.cells.set(id, { x, z, w: LEAF_PITCH, d: LEAF_PITCH });
        out.leaves.set(id, { x: x + LEAF_PITCH / 2, z: z + LEAF_PITCH / 2 });
      });
    },
  };
}

/** Boxes in shelves of REGIONS_PER_SHELF, each shelf as deep as its deepest box. */
function shelves(boxes: readonly Box[]): Box {
  const rows: Box[][] = [];
  for (let i = 0; i < boxes.length; i += REGIONS_PER_SHELF)
    rows.push(boxes.slice(i, i + REGIONS_PER_SHELF));
  const rowW = (r: Box[]) => r.reduce((s, b) => s + b.w, 0) + REGION_GAP * (r.length - 1);
  const rowD = (r: Box[]) => Math.max(...r.map((b) => b.d));
  return {
    w: Math.max(0, ...rows.map(rowW)),
    d: rows.reduce((s, r) => s + rowD(r), 0) + REGION_GAP * Math.max(0, rows.length - 1),
    place(dx, dz, out) {
      let z = dz;
      for (const r of rows) {
        let x = dx;
        for (const b of r) {
          b.place(x, z, out);
          x += b.w + REGION_GAP;
        }
        z += rowD(r) + REGION_GAP;
      }
    },
  };
}

/** A region: header, padding, its leaf grid, then its child shelves. */
function regionBox(r: TreeRegion): Box {
  const grid = r.members.length > 0 ? leafGrid(r.members) : null;
  const kids = r.children.length > 0 ? shelves(r.children.map(regionBox)) : null;
  const between = grid && kids ? REGION_GAP : 0;
  const innerW = Math.max(grid?.w ?? 0, kids?.w ?? 0, LEAF_PITCH);
  const innerD = Math.max((grid?.d ?? 0) + between + (kids?.d ?? 0), LEAF_PITCH);
  const w = innerW + 2 * REGION_PADDING;
  const d = innerD + 2 * REGION_PADDING + REGION_HEADER;
  return {
    w,
    d,
    place(dx, dz, out) {
      out.regions.set(r.key, { x: dx, z: dz, w, d });
      const x = dx + REGION_PADDING;
      const z = dz + REGION_PADDING + REGION_HEADER;
      grid?.place(x, z, out);
      kids?.place(x, z + (grid?.d ?? 0) + between, out);
    },
  };
}

/** Pack one floor: its regions and groups, then its unplaced buckets, in shelves. */
export function packFloor(tree: FloorTree): FloorPack {
  const out: FloorPack = {
    floor: tree.floor,
    width: 0,
    depth: 0,
    regions: new Map(),
    leaves: new Map(),
    cells: new Map(),
  };
  const all = shelves([...tree.regions, ...tree.unplaced].map(regionBox));
  all.place(SLAB_MARGIN, SLAB_MARGIN, out);
  out.width = all.w + 2 * SLAB_MARGIN;
  out.depth = all.d + 2 * SLAB_MARGIN;
  return out;
}

/** Pack every floor of a group tree, by floor id. */
export function packFloors(trees: readonly FloorTree[]): Map<string, FloorPack> {
  return new Map(trees.map((t) => [t.floor, packFloor(t)]));
}
