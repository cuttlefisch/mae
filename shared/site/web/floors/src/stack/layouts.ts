// SPDX-License-Identifier: GPL-3.0-or-later
// The three per-floor layouts (ADR-122 Amendment 1, A2): Cuerdas, Anillos and
// Globos. Each is pure and deterministic; each floor is laid out on its own, so
// a change on one floor never moves a node on another.

import type { FloorModel, MapNode } from "../model";
import {
  NODE_SPACING,
  SLAB_RADIUS,
  type Deco,
  type FloorPlan,
  type LayoutFn,
  type LayoutName,
  type P2,
} from "./contract";

/** A floor's nodes that rest on one thing (or share a kind, resting on nothing). */
export interface Group {
  /** "a:<anchor id>" or "k:<kind>". */
  key: string;
  label: string;
  members: MapNode[];
}

const byLabel = (a: MapNode, b: MapNode) =>
  a.label < b.label ? -1 : a.label > b.label ? 1 : a.id < b.id ? -1 : a.id > b.id ? 1 : 0;

/**
 * A floor's groups: by each node's first anchor (what it rests on), else by
 * kind. Largest first, then by key; members by label, then id. Plain code-unit
 * comparison, never the locale's, so every browser orders alike.
 */
export function groupsOf(model: FloorModel, floorId: string): Group[] {
  const labels = new Map(model.nodes.map((n) => [n.id, n.label]));
  const groups = new Map<string, Group>();
  for (const n of model.nodes) {
    if (n.floor !== floorId) continue;
    const anchor = model.anchors[n.id]?.[0];
    const key = anchor !== undefined ? `a:${anchor}` : `k:${n.kind}`;
    const label = anchor !== undefined ? (labels.get(anchor) ?? anchor) : n.kind;
    let g = groups.get(key);
    if (!g) {
      g = { key, label, members: [] };
      groups.set(key, g);
    }
    g.members.push(n);
  }
  const out = [...groups.values()];
  for (const g of out) g.members.sort(byLabel);
  out.sort((a, b) =>
    b.members.length !== a.members.length
      ? b.members.length - a.members.length
      : a.key < b.key
        ? -1
        : a.key > b.key
          ? 1
          : 0,
  );
  return out;
}

/** The largest scale at which every pair of `pts` is at least NODE_SPACING × scale apart, capped at 1. */
export function nodeScaleFor(pts: readonly P2[]): number {
  if (pts.length < 2) return 1;
  // A uniform grid of NODE_SPACING cells: only neighbouring cells can hold a
  // closer pair than NODE_SPACING, so the scan is linear in practice.
  const cell = NODE_SPACING;
  const grid = new Map<string, number[]>();
  pts.forEach((p, i) => {
    const k = `${Math.floor(p.x / cell)},${Math.floor(p.z / cell)}`;
    const list = grid.get(k);
    if (list) list.push(i);
    else grid.set(k, [i]);
  });
  let min = Infinity;
  pts.forEach((p, i) => {
    const cx = Math.floor(p.x / cell);
    const cz = Math.floor(p.z / cell);
    for (let dx = -1; dx <= 1; dx++)
      for (let dz = -1; dz <= 1; dz++)
        for (const j of grid.get(`${cx + dx},${cz + dz}`) ?? []) {
          if (j <= i) continue;
          const q = pts[j]!;
          min = Math.min(min, Math.hypot(p.x - q.x, p.z - q.z));
        }
  });
  return min >= NODE_SPACING ? 1 : Math.max(min / NODE_SPACING, 1e-3);
}

/** Every floor of the model, in order, each through `one`. */
function perFloor(
  model: FloorModel,
  one: (groups: Group[]) => Omit<FloorPlan, "floor" | "nodeScale">,
): Map<string, FloorPlan> {
  const out = new Map<string, FloorPlan>();
  for (const f of model.floors) {
    const plan = one(groupsOf(model, f.id));
    out.set(f.id, { floor: f.id, ...plan, nodeScale: nodeScaleFor([...plan.positions.values()]) });
  }
  return out;
}

/** The radius of the ring a ring layout puts its nodes on. */
const CHORD_RING = 0.8 * SLAB_RADIUS;
const RINGS_OUTER = 0.83 * SLAB_RADIUS;
/** A gap between two groups' arcs, in radians, so each group reads as its own arc. */
const ARC_GAP = 0.02;

function ring(bySize: Group[], radius: number, band: [number, number]) {
  // Round the ring by key, not by size: a size order lets one added node swap
  // two groups and swing whole arcs across the slab. By key, a new node only
  // shifts the nodes after it by one slot.
  const groups = [...bySize].sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  const order = groups.flatMap((g) => g.members);
  const n = order.length;
  const step = n > 0 ? (2 * Math.PI) / n : 0;
  const positions = new Map<string, P2>();
  order.forEach((node, i) => {
    const a = step * (i + 0.5);
    positions.set(node.id, { x: radius * Math.cos(a), z: radius * Math.sin(a) });
  });
  const decos: Deco[] = [];
  let i0 = 0;
  for (const g of groups) {
    const a0 = step * i0;
    const a1 = step * (i0 + g.members.length);
    const gap = Math.min(ARC_GAP, (a1 - a0) / 4);
    decos.push({
      type: "arc",
      key: g.key,
      label: g.label,
      size: g.members.length,
      r0: band[0],
      r1: band[1],
      a0: a0 + gap,
      a1: a1 - gap,
    });
    i0 += g.members.length;
  }
  return { positions, decos };
}

/** Cuerdas: one ring, groups as arcs just outside it, same-floor links as deep chords. */
export const chords: LayoutFn = (model) =>
  perFloor(model, (groups) => ({
    ...ring(groups, CHORD_RING, [0.88 * SLAB_RADIUS, 0.93 * SLAB_RADIUS]),
    bend: 0.85,
  }));

/** Anillos: a sunburst, the groups an inner band, the nodes on the outer ring. */
export const rings: LayoutFn = (model) =>
  perFloor(model, (groups) => ({
    ...ring(groups, RINGS_OUTER, [0.6 * SLAB_RADIUS, 0.7 * SLAB_RADIUS]),
    bend: 0.55,
  }));

const GOLDEN = Math.PI * (3 - Math.sqrt(5));
/** Sunflower spacing within a group, at full size: neighbours land about NODE_SPACING apart. */
const SUNFLOWER = 0.62 * NODE_SPACING;
/** Room between two groups' discs, and between a disc and its members' outer ring. */
const DISC_GAP = 0.3;
const DISC_PAD = 0.6;
/** The packed discs fill this share of the slab's radius. */
const BUBBLES_FILL = 0.88;
/** The packing spiral's spacing: r = SPIRAL · t. */
const SPIRAL = 0.22;

/** Globos: one packed disc per group, its members in a sunflower. */
export const bubbles: LayoutFn = (model) =>
  perFloor(model, (groups) => {
    const discs = groups.map((g) => ({
      g,
      r: SUNFLOWER * Math.sqrt(g.members.length) + DISC_PAD,
      x: 0,
      z: 0,
    }));
    const placed: typeof discs = [];
    // Collisions are checked through a grid of cells as wide as the largest
    // disc's diameter plus the gap, so a candidate meets only its neighbours.
    const maxR = discs.reduce((m, d) => Math.max(m, d.r), 0);
    const cell = 2 * maxR + DISC_GAP;
    const grid = new Map<string, typeof discs>();
    const cellOf = (x: number, z: number) => [Math.floor(x / cell), Math.floor(z / cell)] as const;
    const clear = (x: number, z: number, r: number) => {
      const [cx, cz] = cellOf(x, z);
      for (let dx = -1; dx <= 1; dx++)
        for (let dz = -1; dz <= 1; dz++)
          for (const p of grid.get(`${cx + dx},${cz + dz}`) ?? [])
            if (Math.hypot(p.x - x, p.z - z) < p.r + r + DISC_GAP) return false;
      return true;
    };
    // The spiral walk resumes one turn behind the last placement rather than
    // at the centre (discs come largest first, so inner turns fill early), and
    // steps by arc length, about half the disc's radius. Deterministic: the
    // walk, its steps and the order are fixed.
    let lastT = 0;
    for (const d of discs) {
      let t = Math.max(0, lastT - 2 * Math.PI);
      for (;;) {
        const x = SPIRAL * t * Math.cos(t);
        const z = SPIRAL * t * Math.sin(t);
        if (clear(x, z, d.r)) {
          d.x = x;
          d.z = z;
          placed.push(d);
          const [cx, cz] = cellOf(x, z);
          const key = `${cx},${cz}`;
          const list = grid.get(key);
          if (list) list.push(d);
          else grid.set(key, [d]);
          lastT = t;
          break;
        }
        t += Math.max(0.5 * d.r, 0.05) / Math.max(SPIRAL * t, SPIRAL);
      }
    }
    const positions = new Map<string, P2>();
    const decos: Deco[] = [];
    if (placed.length === 0) return { positions, decos, bend: 0.08 };
    const cx = placed.reduce((s, d) => s + d.x, 0) / placed.length;
    const cz = placed.reduce((s, d) => s + d.z, 0) / placed.length;
    const extent = Math.max(...placed.map((d) => Math.hypot(d.x - cx, d.z - cz) + d.r));
    const k = (BUBBLES_FILL * SLAB_RADIUS) / extent;
    for (const d of placed) {
      const ox = (d.x - cx) * k;
      const oz = (d.z - cz) * k;
      d.g.members.forEach((n, i) => {
        const r = SUNFLOWER * Math.sqrt(i + 0.5) * k;
        const a = i * GOLDEN;
        positions.set(n.id, { x: ox + r * Math.cos(a), z: oz + r * Math.sin(a) });
      });
      decos.push({
        type: "circle",
        key: d.g.key,
        label: d.g.label,
        size: d.g.members.length,
        centre: { x: ox, z: oz },
        r: d.r * k,
      });
    }
    return { positions, decos, bend: 0.08 };
  });

export function layoutFor(name: LayoutName): LayoutFn {
  return name === "rings" ? rings : name === "bubbles" ? bubbles : chords;
}
