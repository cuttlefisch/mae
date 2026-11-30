// SPDX-License-Identifier: GPL-3.0-or-later
// The 1,500-node tripwire for the solid floors view (ADR-122 Amendment 1, A4):
// times the pure passes a frame or a selection runs — the layouts, paintFor,
// the renderer's batches and the label grid — on a seeded synthetic model,
// and prints JSON. Non-gating: it never asserts a time; the performance job
// compares runs.
//
// Run from shared/site/web/floors:  npx vite-node bench/stack-bench.ts [nodes]
// (vite-node, because src/ imports omit the .ts extension that plain Node's
// type stripping needs.) No real map data: every name is invented.

import { parseModel, type FloorModel } from "../src/model";
import { buildBatches, slabTop, solidHeight } from "../src/stack/batches";
import {
  FLOOR_GAP,
  shapeOf,
  type FloorPlan,
  type LayoutFn,
  type LayoutName,
  type Scene,
} from "../src/stack/contract";
import { placeLabels, type LabelCandidate } from "../src/stack/labels-grid";
import { paintFor } from "../src/stack/lit";

const NODES = Number(process.argv[2] ?? 1500);
const FLOORS = 7;
const LINKS_PER_NODE = 1.5;
const RUNS = 15;
const KINDS = [
  "service",
  "database",
  "component",
  "host",
  "vm",
  "switch",
  "team",
  "person",
  "site",
];

function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** A seeded model: NODES nodes over FLOORS floors, each above the ground anchored to one below. */
function model(): FloorModel {
  const r = rng(1500);
  const floors = Array.from({ length: FLOORS }, (_, i) => ({
    id: `f:${i}`,
    label: `Floor ${i}`,
    order: i,
  }));
  const nodes: { id: string; kind: string; label: string; floor: string }[] = [];
  const byFloor: string[][] = floors.map(() => []);
  const anchors: Record<string, string[]> = {};
  for (let i = 0; i < NODES; i++) {
    // the ground floor small, the middle floors dense
    const f = i < FLOORS ? i : 1 + (Math.floor(r() * r() * (FLOORS - 1) * 2) % (FLOORS - 1));
    const id = `n:${i}`;
    nodes.push({
      id,
      kind: KINDS[Math.floor(r() * KINDS.length)] as string,
      label: `node ${i} ${"x".repeat(Math.floor(r() * 18))}`,
      floor: `f:${f}`,
    });
    const below = f > 0 ? byFloor[f - 1] : undefined;
    if (below && below.length > 0) anchors[id] = [below[Math.floor(r() * below.length)] as string];
    (byFloor[f] as string[]).push(id);
  }
  const links: { from: string; to: string; rel: string }[] = [];
  for (let i = 0; i < NODES * LINKS_PER_NODE; i++) {
    const a = nodes[Math.floor(r() * NODES)] as { id: string; floor: string };
    // two links in three stay on their floor
    const pool =
      r() < 0.66 ? (byFloor[Number(a.floor.slice(2))] as string[]) : nodes.map((n) => n.id);
    const b = pool[Math.floor(r() * pool.length)] as string;
    if (a.id !== b) links.push({ from: a.id, to: b, rel: "uses" });
  }
  return parseModel({ schema: "floor_model/1", kb: "bench", floors, nodes, anchors, links });
}

/** The scene a mount would build from a model and its plans. */
function sceneOf(m: FloorModel, plans: Map<string, FloorPlan>): Scene {
  const ys = new Map(
    [...m.floors].sort((a, b) => a.order - b.order).map((f, i) => [f.id, i * FLOOR_GAP]),
  );
  const r = rng(7);
  return {
    floors: m.floors.map((f) => ({ id: f.id, label: f.label, y: ys.get(f.id) as number })),
    nodes: m.nodes.map((n) => {
      const p = plans.get(n.floor)?.positions.get(n.id) ?? {
        x: (r() - 0.5) * 18,
        z: (r() - 0.5) * 18,
      };
      return {
        id: n.id,
        floor: n.floor,
        shape: shapeOf(n.kind),
        base: [p.x, slabTop(ys.get(n.floor) as number), p.z] as [number, number, number],
        scale: n.kind === "team" ? 1.3 : 1,
      };
    }),
    plans: new Map(
      [...plans].map(([k, v]) => [k, { decos: v.decos, bend: v.bend, nodeScale: v.nodeScale }]),
    ),
  };
}

/** Median and min of RUNS timed calls, after two warm-ups, in ms. */
function time(f: () => unknown): { median_ms: number; min_ms: number } {
  f();
  f();
  const t: number[] = [];
  for (let i = 0; i < RUNS; i++) {
    const s = performance.now();
    f();
    t.push(performance.now() - s);
  }
  t.sort((a, b) => a - b);
  const round = (x: number) => Math.round(x * 1000) / 1000;
  return { median_ms: round(t[Math.floor(RUNS / 2)] as number), min_ms: round(t[0] as number) };
}

async function main(): Promise<void> {
  const m = model();
  const out: Record<string, unknown> = {
    nodes: m.nodes.length,
    floors: m.floors.length,
    links: m.links.length,
    runs: RUNS,
  };

  let plans = new Map<string, FloorPlan>();
  const layouts: { layoutFor?: (n: LayoutName) => LayoutFn } | null =
    await import("../src/stack/layouts").catch(() => null);
  if (layouts?.layoutFor) {
    const lf = layouts.layoutFor;
    for (const name of ["chords", "rings", "bubbles"] as const)
      out[`layout_${name}`] = time(() => lf(name)(m));
    plans = lf("chords")(m);
  } else {
    out.layouts = "skipped: src/stack/layouts.ts not found";
  }

  const scene = sceneOf(m, plans);
  const selected = (m.nodes[Math.floor(m.nodes.length / 2)] as { id: string }).id;
  out.paint_rest = time(() => paintFor(m, null, null));
  out.paint_selected = time(() => paintFor(m, selected, null));
  const rest = paintFor(m, null, null);
  const lit = paintFor(m, selected, null);
  out.drawn_links = { rest: rest.links.length, lit: lit.links.length };
  out.batches_rest = time(() => buildBatches(scene, rest));
  out.batches_selected = time(() => buildBatches(scene, lit));

  // one label per node, projected crudely to a 1600×900 canvas, top-down
  const W = 1600;
  const H = 900;
  const rr = rng(3);
  const cands: LabelCandidate[] = scene.nodes.map((n) => {
    const w = 40 + rr() * 120;
    return {
      id: n.id,
      x: W / 2 + n.base[0] * 38 - w / 2,
      y: H / 2 + n.base[2] * 38 - n.base[1] * 4 - solidHeight(n.shape, 1) * 20,
      w,
      h: 16,
      priority: lit.roles.get(n.id) === "tied" ? 10 : rr() * 5,
      ...(n.id === selected ? { force: true } : {}),
    };
  });
  out.labels = time(() => placeLabels(cands, W, H));
  out.labels_placed = placeLabels(cands, W, H).length;

  process.stdout.write(JSON.stringify(out, null, 2) + "\n");
}

void main();
