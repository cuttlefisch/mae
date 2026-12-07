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
// - A rack the model gives a height is an elevation (B9): one column at the
//   region's top, ELEVATION_WIDTH wide and U_PITCH deep per U, the top U at the
//   back (smallest z). Each item is a block as deep as its span; a shelf's
//   items share its span side by side. The list under the column (conflicts,
//   shelf, free-standing, unstated) is a leaf grid. The column's depth comes
//   from the rack's height alone, so filling a free U moves nothing.
//
// Coordinates are the slab's own plane, in world units: x across, z down,
// with the origin at the slab's min corner, so growth moves nothing before it.
// A renderer that centres the slab shifts every rect by half the growth.

import { NODE_FOOTPRINT } from "./contract";
import type { USpan } from "../model";
import { belowColumn, type RackElevation } from "./elevation";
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
/** A rack elevation's width: two leaf pitches, room for a label at rest. */
export const ELEVATION_WIDTH = 2 * LEAF_PITCH;
/** One U's depth in a rack elevation. A 42U rack is 6.3 deep, about three and a half leaf pitches. */
export const U_PITCH = 0.15;
/** Trimmed from each end of a block, so two items in adjacent Us read as two. */
export const BLOCK_INSET = 0.012;
/**
 * Above a rack's column: half a leaf pitch, so an item in the top U stands as
 * far below the rack's label as a grid's first leaf stands below its region's,
 * and the label's button never covers that item's hit target (seen in the
 * browser test: a click on a switch in the top U selected its rack).
 */
export const ELEVATION_TOP = LEAF_PITCH / 2;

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
  /** An elevation item's blocks, one per row it holds, top first (B9). */
  blocks: Map<string, Rect[]>;
  /** Each elevation's column, by its region's tree key. */
  columns: Map<string, Rect>;
  /** The Us an elevation draws that no item on this floor holds: ghosts and conflicts. */
  rackRows: RackRow[];
}

/** A run of Us drawn as a mark, not a solid. */
export interface RackRow {
  /** The elevation's region key. */
  region: string;
  kind: "ghost" | "conflict";
  u: USpan;
  ids: string[];
  rect: Rect;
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

/**
 * SPIKE: boxes per shelf for `n` siblings: REGIONS_PER_SHELF doubled until it
 * is at least sqrt(n), so the shelves stay near square. It depends on the
 * count alone and changes only when the count crosses 16, 64, 256, ...: within
 * a step, an appended sibling still moves nothing before it.
 */
export function shelfWidth(n: number): number {
  let w = REGIONS_PER_SHELF;
  while (w * w < n) w *= 2;
  return w;
}

/** Boxes in shelves of shelfWidth(count), each shelf as deep as its deepest box. */
function shelves(boxes: readonly Box[]): Box {
  const rows: Box[][] = [];
  const per = shelfWidth(boxes.length);
  for (let i = 0; i < boxes.length; i += per) rows.push(boxes.slice(i, i + per));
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

/** A rack's column: every row at its U, top U at the back. */
function column(key: string, e: RackElevation): Box {
  const d = e.units * U_PITCH;
  const block = (x: number, z: number, w: number, depth: number): Rect => ({
    x: x + BLOCK_INSET,
    z: z + BLOCK_INSET,
    w: w - 2 * BLOCK_INSET,
    d: depth - 2 * BLOCK_INSET,
  });
  const put = (out: FloorPack, id: string, r: Rect) => {
    out.blocks.set(id, [...(out.blocks.get(id) ?? []), r]);
    if (!out.leaves.has(id)) {
      out.cells.set(id, r);
      out.leaves.set(id, { x: r.x + r.w / 2, z: r.z + r.d / 2 });
    }
  };
  return {
    w: ELEVATION_WIDTH,
    d: ELEVATION_TOP + d,
    place(dx, top, out) {
      const dz = top + ELEVATION_TOP;
      out.columns.set(key, { x: dx, z: dz, w: ELEVATION_WIDTH, d });
      for (const row of e.rows) {
        const z = dz + (e.units - row.u[1]) * U_PITCH;
        const depth = (row.u[1] - row.u[0] + 1) * U_PITCH;
        switch (row.kind) {
          case "item":
            put(out, row.id, block(dx, z, ELEVATION_WIDTH, depth));
            break;
          case "shelf": {
            const w = ELEVATION_WIDTH / row.ids.length;
            row.ids.forEach((id, i) => put(out, id, block(dx + i * w, z, w, depth)));
            break;
          }
          case "ghost":
          case "conflict":
            out.rackRows.push({
              region: key,
              kind: row.kind,
              u: row.u,
              ids: row.ids,
              rect: block(dx, z, ELEVATION_WIDTH, depth),
            });
            break;
          case "free":
            break;
        }
      }
    },
  };
}

/** Boxes one under another, REGION_GAP apart. */
function stack(boxes: readonly (Box | null)[]): Box | null {
  const bs = boxes.filter((b): b is Box => b !== null);
  if (bs.length === 0) return null;
  return {
    w: Math.max(...bs.map((b) => b.w)),
    d: bs.reduce((sum, b) => sum + b.d, 0) + REGION_GAP * (bs.length - 1),
    place(dx, dz, out) {
      let z = dz;
      for (const b of bs) {
        b.place(dx, z, out);
        z += b.d + REGION_GAP;
      }
    },
  };
}

/** A rack's leaves: its column, then the list under it as a grid. */
function elevationBox(key: string, e: RackElevation): Box {
  const below = belowColumn(e);
  return stack([column(key, e), below.length > 0 ? leafGrid(below) : null])!;
}

/** A region: header, padding, its leaves (a grid, or a rack's elevation), then its child shelves. */
function regionBox(r: TreeRegion): Box {
  const grid = r.elevation
    ? elevationBox(r.key, r.elevation)
    : r.members.length > 0
      ? leafGrid(r.members)
      : null;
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
    blocks: new Map(),
    columns: new Map(),
    rackRows: [],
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
