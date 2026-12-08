// SPDX-License-Identifier: GPL-3.0-or-later
// The inventory estate (shared/kb/tests/fixtures/floor-inventory, ADR-121
// Amendment 1), and a seeded generator of random floor models, for the
// group tree, the packing and the link paint.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { parseModel, type FloorModel, type MapNode } from "../src/model";

// vitest runs in the package directory (shared/site/web/floors).
const path = resolve(
  process.cwd(),
  "../../../kb/tests/fixtures/floor-inventory/expected/floor_model.json",
);

/** The inventory golden as the producer wrote it: raw JSON, as a host passes it. */
export function inventoryDoc(): Record<string, unknown> {
  return JSON.parse(readFileSync(path, "utf8")) as Record<string, unknown>;
}

export function inventory(): FloorModel {
  return parseModel(inventoryDoc());
}

/** mulberry32: a small seeded PRNG, so a failing case is reproducible from its seed. */
export function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const KINDS = ["room", "rack", "device", "vm", "service", "vlan"];
/** Duplicates, non-ASCII and near-equal labels on purpose: the order must still be total. */
const LABELS = ["Rack A", "rack a", "Sala Órion", "Ω", "Rack A", "Zeta", "ÅB", "数据", "a", "A"];

/**
 * A random model: mostly trees of placement within and across floors, with
 * some two-parent nodes, some cycles (and self-anchors), some unplaced nodes
 * and random links.
 */
export function randomModel(seed: number): FloorModel {
  const r = rng(seed);
  const pick = <T>(xs: readonly T[]): T => xs[Math.floor(r() * xs.length)]!;
  const floors = Array.from({ length: 1 + Math.floor(r() * 4) }, (_, i) => `f${i}`);
  const n = 5 + Math.floor(r() * 50);
  const nodes: MapNode[] = Array.from({ length: n }, (_, i) => ({
    id: `n${i}`,
    kind: pick(KINDS),
    label: pick(LABELS),
    floor: pick(floors),
  }));
  const anchors: Record<string, string[]> = {};
  nodes.forEach((x, i) => {
    const c = r();
    const earlier = () => nodes[Math.floor(r() * i)]!.id;
    if (i > 0 && c < 0.65) anchors[x.id] = [earlier()];
    else if (i > 1 && c < 0.72) anchors[x.id] = [earlier(), earlier()];
    else if (c < 0.77) anchors[x.id] = [pick(nodes).id]; // may close a cycle
  });
  const links = Array.from({ length: n }, () => ({
    from: pick(nodes).id,
    to: pick(nodes).id,
    rel: "uses",
  }));
  return parseModel({
    schema: "floor_model/1",
    kb: "test",
    floors: floors.map((id, order) => ({ id, label: id, order })),
    nodes,
    anchors,
    links,
  });
}

/** A minimal model document from nodes `[id, floor, kind?, label?]` and anchors. */
export function tiny(
  nodes: [string, string, string?, string?][],
  anchors: Record<string, string[]> = {},
  links: [string, string][] = [],
): FloorModel {
  const floors = [...new Set(nodes.map((n) => n[1]))].sort();
  return parseModel({
    schema: "floor_model/1",
    kb: "test",
    floors: floors.map((id, order) => ({ id, label: id, order })),
    nodes: nodes.map(([id, floor, kind, label]) => ({
      id,
      floor,
      kind: kind ?? "device",
      label: label ?? id,
    })),
    anchors,
    links: links.map(([from, to]) => ({ from, to, rel: "uses" })),
  });
}

/**
 * `doc` without the nodes `gone`: every array entry that names one (a node,
 * a link, a port link, a member) and every key that is one (an anchor) is
 * dropped, so the model still parses.
 */
export function withoutNodes(doc: unknown, gone: readonly string[]): unknown {
  const names = (x: unknown) => gone.some((id) => JSON.stringify(x).includes(JSON.stringify(id)));
  const walk = (v: unknown): unknown => {
    if (Array.isArray(v)) return v.filter((x) => !names(x)).map(walk);
    if (v && typeof v === "object")
      return Object.fromEntries(
        Object.entries(v)
          .filter(([k]) => !gone.includes(k))
          .map(([k, x]) => [k, walk(x)]),
      );
    return v;
  };
  return walk(doc);
}
