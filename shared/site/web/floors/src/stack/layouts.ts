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
  one: (groups: Group[], floorId: string) => Omit<FloorPlan, "floor" | "nodeScale">,
): Map<string, FloorPlan> {
  const out = new Map<string, FloorPlan>();
  for (const f of model.floors) {
    const plan = one(groupsOf(model, f.id), f.id);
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

/** The region a node is in on its floor, if any (the model's declared grouping, D3). */
function regionsOf(model: FloorModel, floorId: string): Map<string, { id: string; label: string }> {
  const out = new Map<string, { id: string; label: string }>();
  for (const r of model.regions) {
    if (r.floor !== floorId) continue;
    for (const m of r.members) if (!out.has(m)) out.set(m, { id: r.id, label: r.label });
  }
  return out;
}

const byKey = (a: { key: string }, b: { key: string }) =>
  a.key < b.key ? -1 : a.key > b.key ? 1 : 0;

/**
 * Cuerdas' groups: by region when the model declares one, else by what the
 * node rests on, else by kind. Ordered by key, so one added node shifts the
 * ring by at most one slot.
 */
export function chordGroups(model: FloorModel, floorId: string): Group[] {
  const region = regionsOf(model, floorId);
  const labels = new Map(model.nodes.map((n) => [n.id, n.label]));
  const groups = new Map<string, Group>();
  for (const n of model.nodes) {
    if (n.floor !== floorId) continue;
    const r = region.get(n.id);
    const anchor = model.anchors[n.id]?.[0];
    const [key, label] = r
      ? [`r:${r.id}`, r.label]
      : anchor !== undefined
        ? [`a:${anchor}`, labels.get(anchor) ?? anchor]
        : [`k:${n.kind}`, n.kind];
    let g = groups.get(key);
    if (!g) groups.set(key, (g = { key, label, members: [] }));
    g.members.push(n);
  }
  const out = [...groups.values()].sort(byKey);
  for (const g of out) g.members.sort(byLabel);
  return out;
}

const CHORD_ARC: [number, number] = [0.88 * SLAB_RADIUS, 0.93 * SLAB_RADIUS];
/** Ribbons run inside the node ring, from this radius through the middle. */
const RIBBON_R = 0.74 * SLAB_RADIUS;

/**
 * Cuerdas: a chord diagram of the floor's groups. Each group is an arc of the
 * ring with its nodes; the same-floor links between two groups are one ribbon
 * whose width is their count, each group's arc shared among its ribbons in
 * proportion. Links inside one group make no ribbon. A node's own chords are
 * drawn only for the selection (A5), bowed by `bend`.
 */
export const chords: LayoutFn = (model) =>
  perFloor(model, (_, floorId) => {
    const groups = chordGroups(model, floorId);
    const { positions, decos } = ring(groups, CHORD_RING, CHORD_ARC);
    const groupOf = new Map<string, string>();
    for (const g of groups) for (const n of g.members) groupOf.set(n.id, g.key);
    const weight = new Map<string, number>();
    for (const l of model.links) {
      const a = groupOf.get(l.from);
      const b = groupOf.get(l.to);
      if (a === undefined || b === undefined || a === b) continue;
      const k = a < b ? `${a}\u0000${b}` : `${b}\u0000${a}`;
      weight.set(k, (weight.get(k) ?? 0) + 1);
    }
    const arcOf = new Map(decos.map((d) => [d.key, d]));
    const total = new Map<string, number>();
    for (const [k, w] of weight)
      for (const g of k.split("\u0000")) total.set(g, (total.get(g) ?? 0) + w);
    const used = new Map<string, number>();
    const slice = (g: string, w: number): [number, number] => {
      const d = arcOf.get(g);
      if (!d || d.type !== "arc") return [0, 0];
      const span = d.a1 - d.a0;
      const from = d.a0 + (span * (used.get(g) ?? 0)) / (total.get(g) ?? 1);
      used.set(g, (used.get(g) ?? 0) + w);
      return [from, from + (span * w) / (total.get(g) ?? 1)];
    };
    const ribbons: Deco[] = [...weight]
      .sort(([x], [y]) => (x < y ? -1 : x > y ? 1 : 0))
      .map(([k, w]) => {
        const [g, h] = k.split("\u0000") as [string, string];
        return {
          type: "ribbon",
          key: k,
          label: "",
          size: w,
          r: RIBBON_R,
          a: slice(g, w),
          b: slice(h, w),
        };
      });
    return { positions, decos: [...decos, ...ribbons], bend: 0.85 };
  });

const RINGS_L1: [number, number] = [0.4 * SLAB_RADIUS, 0.52 * SLAB_RADIUS];
const RINGS_L2: [number, number] = [0.56 * SLAB_RADIUS, 0.68 * SLAB_RADIUS];

/**
 * Anillos: a sunburst of the floor's hierarchy. The inner ring is the
 * region (or, without one, the kind), the middle ring what the nodes rest on
 * (absent for a node that rests on nothing), and the nodes sit on the outer
 * ring, every node one equal slot. Ordered by keys then label, so one added
 * node shifts the ring by at most one slot.
 */
export const rings: LayoutFn = (model) =>
  perFloor(model, (_, floorId) => {
    const region = regionsOf(model, floorId);
    const labels = new Map(model.nodes.map((n) => [n.id, n.label]));
    const leaves = model.nodes
      .filter((n) => n.floor === floorId)
      .map((n) => {
        const r = region.get(n.id);
        const anchor = model.anchors[n.id]?.[0];
        return {
          n,
          l1: r ? `r:${r.id}` : `k:${n.kind}`,
          l1label: r ? r.label : n.kind,
          l2: anchor !== undefined ? `a:${anchor}` : "",
          l2label: anchor !== undefined ? (labels.get(anchor) ?? anchor) : "",
        };
      })
      .sort(
        (x, y) =>
          (x.l1 < y.l1 ? -1 : x.l1 > y.l1 ? 1 : 0) ||
          (x.l2 < y.l2 ? -1 : x.l2 > y.l2 ? 1 : 0) ||
          byLabel(x.n, y.n),
      );
    const N = leaves.length;
    const step = N > 0 ? (2 * Math.PI) / N : 0;
    const positions = new Map<string, P2>();
    leaves.forEach(({ n }, i) => {
      const a = step * (i + 0.5);
      positions.set(n.id, { x: RINGS_OUTER * Math.cos(a), z: RINGS_OUTER * Math.sin(a) });
    });
    const decos: Deco[] = [];
    const band = (key: string, label: string, from: number, to: number, r: [number, number]) => {
      const gap = Math.min(ARC_GAP, (step * (to - from)) / 4);
      decos.push({
        type: "arc",
        key,
        label,
        size: to - from,
        r0: r[0],
        r1: r[1],
        a0: step * from + gap,
        a1: step * to - gap,
      });
    };
    for (let i = 0; i < N;) {
      let j = i;
      while (j < N && leaves[j]!.l1 === leaves[i]!.l1) j++;
      band(leaves[i]!.l1, leaves[i]!.l1label, i, j, RINGS_L1);
      for (let k = i; k < j;) {
        let m = k;
        while (m < j && leaves[m]!.l2 === leaves[k]!.l2) m++;
        if (leaves[k]!.l2 !== "")
          band(`${leaves[i]!.l1}/${leaves[k]!.l2}`, leaves[k]!.l2label, k, m, RINGS_L2);
        k = m;
      }
      i = j;
    }
    return { positions, decos, bend: 0.55 };
  });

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
