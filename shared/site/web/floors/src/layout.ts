// SPDX-License-Identifier: GPL-3.0-or-later
// ADR-122 D4: each floor laid out over the one below, a pure and deterministic
// function of the model. Coordinates are grid cells, shared by every floor, so a
// node sits straight over what it rests on whatever the camera does: the camera
// turns the stack, never moves a node.
//
// Floors are laid out bottom-up in their `order`. A node with anchors (its
// placement links one hop down) goes to the free cell nearest the centroid of the
// anchors already placed; a node with none, or whose anchors are not placed yet,
// is "unanchored" here and fills the free cells in id order, after the anchored
// nodes of its floor. Same model, same cells, every run.
//
// Within a floor, a node anchored on another node of the same floor (a stack
// on its members, B10; a rack on its room) is placed after those that are not,
// so its anchors are placed before it whatever their ids.

import type { FloorModel } from "./model";

export interface Cell {
  x: number;
  y: number;
}

export interface FloorLayout {
  /** Cell of every node, by id. */
  cells: Map<string, Cell>;
  /** Nodes placed without an anchor (a model gap the view lists). */
  unanchored: string[];
  /** The grid every floor shares: columns and rows. */
  width: number;
  height: number;
}

const key = (c: Cell) => `${c.x},${c.y}`;

/** Cells around `c` ring by ring, in a fixed order: the nearest free one wins. */
function* around(c: Cell): Generator<Cell> {
  yield c;
  for (let r = 1; r < 1000; r++) {
    for (let dy = -r; dy <= r; dy++) {
      for (let dx = -r; dx <= r; dx++) {
        if (Math.max(Math.abs(dx), Math.abs(dy)) === r) yield { x: c.x + dx, y: c.y + dy };
      }
    }
  }
}

function nearestFree(want: Cell, taken: Set<string>): Cell {
  for (const c of around(want)) {
    if (c.x >= 0 && c.y >= 0 && !taken.has(key(c))) return c;
  }
  throw new Error("no free cell");
}

/** The side of the square grid a floor of `n` nodes fills. */
function side(n: number): number {
  return Math.max(1, Math.ceil(Math.sqrt(n)));
}

export function layoutFloors(model: FloorModel): FloorLayout {
  const cells = new Map<string, Cell>();
  const unanchored: string[] = [];
  const floors = [...model.floors].sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1));
  const byFloor = new Map<string, string[]>();
  for (const n of model.nodes) byFloor.set(n.floor, [...(byFloor.get(n.floor) ?? []), n.id]);
  for (const f of floors) {
    const onFloor = new Set(byFloor.get(f.id) ?? []);
    const late = (id: string) => (model.anchors[id] ?? []).some((t) => onFloor.has(t));
    const sorted = [...onFloor].sort();
    const ids = [...sorted.filter((id) => !late(id)), ...sorted.filter(late)];
    const taken = new Set<string>();
    const free: string[] = [];
    for (const id of ids) {
      const placed = (model.anchors[id] ?? [])
        .map((t) => cells.get(t))
        .filter((c): c is Cell => !!c);
      if (placed.length === 0) {
        free.push(id);
        continue;
      }
      const want = {
        x: Math.round(placed.reduce((s, c) => s + c.x, 0) / placed.length),
        y: Math.round(placed.reduce((s, c) => s + c.y, 0) / placed.length),
      };
      const c = nearestFree(want, taken);
      taken.add(key(c));
      cells.set(id, c);
    }
    const w = side(ids.length);
    let i = 0;
    for (const id of free) {
      let c: Cell;
      do {
        c = { x: i % w, y: Math.floor(i / w) };
        i++;
      } while (taken.has(key(c)));
      taken.add(key(c));
      cells.set(id, c);
      // A gap is a node that should rest on something and does not. The lowest
      // floor's nodes have nothing below them, and a "placement": "none" floor
      // (an organisation) declares that its nodes rest on nothing.
      const rests = f !== floors[0] && f.placement !== "none";
      if (rests && (model.anchors[id] ?? []).length === 0) unanchored.push(id);
    }
  }
  let width = 1;
  let height = 1;
  for (const c of cells.values()) {
    width = Math.max(width, c.x + 1);
    height = Math.max(height, c.y + 1);
  }
  return { cells, unanchored: unanchored.sort(), width, height };
}
