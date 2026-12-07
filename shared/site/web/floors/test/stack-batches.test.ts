// SPDX-License-Identifier: GPL-3.0-or-later
// The renderer's draw list as data (ADR-122 Amendment 1, A1, A3, A5;
// Amendment 2, B3, B4, B7).
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  ARC_RISE,
  CORNER_SEGMENTS,
  CURVE_LIFT,
  CURVE_SEGMENTS,
  DOT_GAP_PX,
  dotSpacing,
  FADED_MIX,
  FILTERED_MIX,
  SHAPE_DIMS,
  buildBatches,
  cameraPose,
  floorCurve,
  floorLines,
  footprint,
  lineBatches,
  mix,
  orthoFrustum,
  parseColour,
  placeInstances,
  projectOrtho,
  roleColour,
  slabOutline,
  slabTop,
  solidHeight,
  stackBounds,
  stairCurve,
  regionBlocks,
  regionTint,
  unitOpacity,
} from "../src/stack/batches";
import { BLOCK_HEIGHT, MARK_HEIGHT } from "../src/stack/contract";
import { pixelsPerUnit } from "../src/stack/camera-step";
import {
  FLOOR_GAP,
  NODE_FOOTPRINT,
  SHAPES,
  SLAB_CORNER,
  SLAB_THICKNESS,
  type DrawnLink,
  type P3,
  type Paint,
  type Role,
  type Scene,
  type SceneNode,
  type SceneRegion,
  type StackTheme,
} from "../src/stack/contract";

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

/** A seeded scene: `floors` slabs of varied sizes, `n` nodes of every shape on them. */
function scene(seed: number, floors = 4, n = 120): Scene {
  const r = rng(seed);
  const fl = Array.from({ length: floors }, (_, i) => ({
    id: `f${i}`,
    label: `F${i}`,
    y: i * FLOOR_GAP,
    width: 8 + r() * 20,
    depth: 6 + r() * 14,
  }));
  const nodes: SceneNode[] = [];
  for (let i = 0; i < n; i++) {
    const f = fl[Math.floor(r() * floors)] as (typeof fl)[number];
    nodes.push({
      id: `n${i}`,
      floor: f.id,
      shape: SHAPES[i % SHAPES.length] as SceneNode["shape"],
      base: [(r() - 0.5) * f.width * 0.9, slabTop(f.y), (r() - 0.5) * f.depth * 0.9],
      scale: r() < 0.2 ? 1.3 : 1,
    });
  }
  return { floors: fl, nodes, regions: [], regionEnds: new Map(), rackColumns: [], rackRows: [] };
}

function paint(links: DrawnLink[], roles = new Map<string, Role>()): Paint {
  return { roles, links, focus: null };
}

function at(arr: Float32Array, i: number): P3 {
  return [arr[i * 3] as number, arr[i * 3 + 1] as number, arr[i * 3 + 2] as number];
}

const close = (a: P3, b: P3, eps = 1e-4) => {
  for (let i = 0; i < 3; i++) expect(a[i]).toBeCloseTo(b[i] as number, -Math.log10(eps));
};

describe("solids", () => {
  it("every shape's footprint fits NODE_FOOTPRINT, and heights scale linearly", () => {
    for (const s of SHAPES) {
      expect(footprint(s)).toBeGreaterThan(0.3);
      expect(footprint(s)).toBeLessThanOrEqual(NODE_FOOTPRINT);
      for (const k of [0.25, 0.5, 1, 1.3, 2])
        expect(solidHeight(s, k)).toBeCloseTo(SHAPE_DIMS[s].height * k, 9);
    }
    // the silhouette tells the kind: the rack is the tallest, the component the flattest
    const h = SHAPES.map((s) => SHAPE_DIMS[s].height);
    expect(SHAPE_DIMS.rack.height).toBe(Math.max(...h));
    expect(SHAPE_DIMS.component.height).toBe(Math.min(...h));
  });

  it("puts each node in exactly one shape list, its own, at its own scale, half its height up", () => {
    for (const seed of [1, 2, 3]) {
      const sc = scene(seed);
      const pl = placeInstances(sc);
      const seen = new Map<string, number>();
      for (const [shape, list] of pl.shapes)
        for (const inst of list) {
          seen.set(inst.id, (seen.get(inst.id) ?? 0) + 1);
          const n = sc.nodes.find((x) => x.id === inst.id) as SceneNode;
          expect(n.shape).toBe(shape);
          expect(inst.scale).toBe(n.scale);
          close(inst.position, [n.base[0], n.base[1] + solidHeight(shape, n.scale) / 2, n.base[2]]);
        }
      expect(seen.size).toBe(sc.nodes.length);
      expect([...seen.values()].every((c) => c === 1)).toBe(true);
      // the index agrees with the lists
      for (const [id, { shape, i }] of pl.index) expect(pl.shapes.get(shape)?.[i]?.id).toBe(id);
    }
  });

  it("a region is no solid: its end is its centre at height 0, and a solid of the same id wins", () => {
    const sc = scene(9, 2, 6);
    const n0 = sc.nodes[0] as SceneNode;
    sc.regionEnds.set("room", { floor: "f1", base: [1, slabTop(FLOOR_GAP), -2] });
    sc.regionEnds.set(n0.id, { floor: "f1", base: [9, 9, 9] });
    const pl = placeInstances(sc);
    expect(pl.ends.get("room")).toEqual({
      floor: "f1",
      base: [1, slabTop(FLOOR_GAP), -2],
      height: 0,
    });
    expect(pl.ends.get(n0.id)?.base).toEqual(n0.base);
    expect(pl.index.has("room")).toBe(false);
  });
});

describe("rack elevations (B9)", () => {
  it("draws a block node as its blocks, never as its shape, and ghosts and conflicts as marks", () => {
    const sc = scene(4, 2, 3);
    const top = slabTop(sc.floors[0]!.y);
    const f = sc.floors[0]!.id;
    sc.nodes.push({
      id: "dev:set",
      floor: f,
      shape: "machine",
      base: [1, top, 2],
      scale: 1,
      blocks: [
        { floor: f, x: 0, z: 1.5, w: 2, d: 1 },
        { floor: f, x: 0, z: 4, w: 2, d: 0.5 },
      ],
    });
    sc.rackRows.push(
      { floor: f, x: 0, z: 0, w: 2, d: 0.2, kind: "ghost", u: [12, 12], ids: ["sw:1"] },
      { floor: f, x: 0, z: 3, w: 2, d: 0.4, kind: "conflict", u: [4, 5], ids: ["a", "b"] },
    );
    const pl = placeInstances(sc);
    for (const list of pl.shapes.values()) expect(list.some((i) => i.id === "dev:set")).toBe(false);
    expect(pl.blocks.filter((b) => b.id === "dev:set")).toEqual([
      { id: "dev:set", position: [1, top + BLOCK_HEIGHT / 2, 2], size: [2, BLOCK_HEIGHT, 1] },
      { id: "dev:set", position: [1, top + BLOCK_HEIGHT / 2, 4.25], size: [2, BLOCK_HEIGHT, 0.5] },
    ]);
    expect(pl.ends.get("dev:set")).toEqual({ floor: f, base: [1, top, 2], height: BLOCK_HEIGHT });
    expect(pl.marks.ghost.map((m) => m.size)).toEqual([[2, MARK_HEIGHT, 0.2]]);
    expect(pl.marks.conflict.map((m) => m.position)).toEqual([[1, top + MARK_HEIGHT / 2, 3.2]]);
  });
});

describe("links", () => {
  it("draws every link in Paint.links into its style's batch, and nothing else", () => {
    const sc = scene(4);
    const empty = buildBatches(sc, paint([]));
    expect(empty.lines.selected.length).toBe(0);
    expect(empty.lines.rest.length).toBe(0);

    const r = rng(5);
    const links: DrawnLink[] = [];
    for (let i = 0; i < 50; i++) {
      const a = sc.nodes[Math.floor(r() * sc.nodes.length)] as SceneNode;
      const b = sc.nodes[Math.floor(r() * sc.nodes.length)] as SceneNode;
      if (a.id === b.id) continue;
      links.push({
        from: a.id,
        to: b.id,
        rel: "x",
        sameFloor: a.floor === b.floor,
        style: r() < 0.5 ? "selected" : "rest",
      });
    }
    // a link to an id the scene does not hold is skipped, never drawn to the origin
    links.push({ from: "n0", to: "ghost", rel: "x", sameFloor: true, style: "selected" });
    const b = buildBatches(sc, paint(links));
    const per = CURVE_SEGMENTS * 6;
    const sel = links.filter((l) => l.style === "selected" && l.to !== "ghost").length;
    const rest = links.filter((l) => l.style === "rest").length;
    expect(b.lines.selected.length).toBe(sel * per);
    expect(b.lines.rest.length).toBe(rest * per);
    expect(sel).toBeGreaterThan(0);
    expect(rest).toBeGreaterThan(0);
  });

  it("a logical link is dotted: dots a fixed spacing apart on its curve, however long it is", () => {
    const sc = scene(9, 2, 30);
    const pl = placeInstances(sc);
    const [a, b] = [
      sc.nodes.find((n) => n.floor === "f0")!,
      sc.nodes.find((n) => n.floor === "f1")!,
    ];
    const c = sc.nodes.filter((n) => n.floor === "f0")[1]!;
    const pts = (f: Float32Array, k: number): [P3, P3] => [
      [f[6 * k]!, f[6 * k + 1]!, f[6 * k + 2]!],
      [f[6 * k + 3]!, f[6 * k + 4]!, f[6 * k + 5]!],
    ];
    const dist = (p: P3, q: P3) => Math.hypot(p[0] - q[0], p[1] - q[1], p[2] - q[2]);
    /** Distance from p to segment [a, b]. */
    const toSeg = (p: P3, [a, b]: [P3, P3]) => {
      const ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
      const l2 = ab[0]! ** 2 + ab[1]! ** 2 + ab[2]! ** 2;
      const t =
        l2 === 0
          ? 0
          : Math.max(
              0,
              Math.min(
                1,
                ((p[0] - a[0]) * ab[0]! + (p[1] - a[1]) * ab[1]! + (p[2] - a[2]) * ab[2]!) / l2,
              ),
            );
      return dist(p, [a[0] + t * ab[0]!, a[1] + t * ab[1]!, a[2] + t * ab[2]!]);
    };
    const counts: number[] = [];
    for (const [from, to, sameFloor] of [
      [a.id, b.id, false],
      [a.id, c.id, true],
    ] as const) {
      const link = (logical: boolean): DrawnLink => ({
        from,
        to,
        rel: "port",
        sameFloor,
        style: "rest",
        ports: 1,
        logical,
      });
      const solid = lineBatches(sc, paint([link(false)]), pl).rest;
      expect(solid.length).toBe(CURVE_SEGMENTS * 6);
      const curve = Array.from({ length: CURVE_SEGMENTS }, (_, k) => pts(solid, k));
      const arc = curve.reduce((n, [p, q]) => n + dist(p, q), 0);
      for (const spacing of [arc / 40.5, arc / 13.5, arc / 3.2]) {
        const dots = lineBatches(sc, paint([link(true)]), pl, spacing).rest;
        const n = dots.length / 6;
        // one dot per spacing of arc, the leftover shared by both ends
        expect(n).toBe(Math.floor(arc / spacing));
        for (let k = 0; k < n; k++) {
          const [p, q] = pts(dots, k);
          // a dot: a segment far shorter than the gap, on the curve
          expect(dist(p, q)).toBeLessThan(spacing / 100);
          expect(dist(p, q)).toBeGreaterThan(0);
          expect(Math.min(...curve.map((s) => toSeg(p, s)))).toBeLessThan(1e-4);
          // the next dot is a spacing further along: a chord no longer than that
          if (k + 1 < n) {
            const d = dist(p, pts(dots, k + 1)[0]);
            expect(d).toBeLessThanOrEqual(spacing + 1e-6);
            expect(d).toBeGreaterThan(spacing * 0.8);
          }
        }
      }
      counts.push(lineBatches(sc, paint([link(true)]), pl, 0.05).rest.length / 6);
      expect(Math.abs(counts.at(-1)! - arc / 0.05)).toBeLessThan(1);
    }
    // a mixed batch: the logical links' dots, the others' whole curves
    const mixed = [a, b, c].flatMap((x, i) =>
      [true, false].map((logical): DrawnLink => ({
        from: x.id,
        to: [a, b, c][(i + 1) % 3]!.id,
        rel: "port",
        sameFloor: false,
        style: logical ? "selected" : "rest",
        logical,
      })),
    );
    const got = lineBatches(sc, paint(mixed), pl, 0.05);
    expect(got.rest.length).toBe(3 * CURVE_SEGMENTS * 6);
    expect(got.selected.length % 6).toBe(0);
    for (let k = 0; k < got.selected.length / 6; k++)
      expect(dist(...pts(got.selected, k))).toBeLessThan(0.05 / 100);
  });

  it("dots are DOT_GAP_PX apart on screen at any zoom, canvas and stack size", () => {
    for (const radius of [3, 40, 900])
      for (const zoom of [0.5, 1, 2.7, 8])
        for (const [width, height] of [
          [640, 480],
          [1920, 1080],
          [500, 900],
        ] as const) {
          const view = { width, height, bounds: { centre: [0, 0, 0] as P3, radius } };
          const px = dotSpacing(radius, zoom, Math.min(width, height)) * pixelsPerUnit(zoom, view);
          expect(px).toBeCloseTo(DOT_GAP_PX, 9);
        }
  });

  it("a selected region's outline joins the selected batch, on its slab, and only it", () => {
    const sc = scene(21, 2, 4);
    const region = (key: string, id: string, floor: string): SceneRegion => ({
      key,
      floor,
      role: "region",
      id,
      label: id,
      x: -2,
      z: -1,
      w: 4,
      d: 3,
    });
    sc.regions.push(region("r:rack", "rack", "f0"), region("r:room", "room", "f1"));
    const roles = new Map<string, Role>([["rack", "selected"]]);
    const { selected, rest } = lineBatches(sc, paint([], roles), placeInstances(sc));
    expect(rest.length).toBe(0);
    // four sides, two points each
    expect(selected.length / 3).toBe(8);
    for (let i = 0; i < 8; i++) {
      const p = at(selected, i);
      expect(p[1]).toBeCloseTo(slabTop(0) + CURVE_LIFT, 5);
      expect([-2, 2]).toContain(Math.round(p[0]));
      expect([-1, 2]).toContain(Math.round(p[2]));
    }
    expect(lineBatches(sc, paint([]), placeInstances(sc)).selected.length).toBe(0);
  });

  it("a stair leaves the upper node's base and lands on the lower node's top, whichever way the link points", () => {
    const sc = scene(6, 3, 30);
    const pl = placeInstances(sc);
    const lower = sc.nodes.find((n) => n.floor === "f0") as SceneNode;
    const upper = sc.nodes.find((n) => n.floor === "f2") as SceneNode;
    const lowerH = pl.ends.get(lower.id)?.height as number;
    expect(lowerH).toBeGreaterThan(0);
    for (const [from, to] of [
      [lower.id, upper.id],
      [upper.id, lower.id],
    ] as const) {
      const { selected } = lineBatches(
        sc,
        paint([{ from, to, rel: "x", sameFloor: false, style: "selected" }]),
        pl,
      );
      const n = selected.length / 3;
      expect(n).toBe(CURVE_SEGMENTS * 2);
      close(at(selected, 0), upper.base);
      close(at(selected, n - 1), [lower.base[0], lower.base[1] + lowerH, lower.base[2]]);
      // it only ever goes down
      for (let i = 1; i < n; i++)
        expect(at(selected, i)[1]).toBeLessThanOrEqual(at(selected, i - 1)[1] + 1e-5);
    }
  });

  it("a same-floor link is an arc over the slab: ends lifted, never below, rising with its chord", () => {
    const r = rng(17);
    for (let k = 0; k < 20; k++) {
      const y = slabTop(r() * 10);
      const a: P3 = [(r() - 0.5) * 20, y, (r() - 0.5) * 20];
      const b: P3 = [(r() - 0.5) * 20, y, (r() - 0.5) * 20];
      const pts = floorCurve(a, b);
      expect(pts.length).toBe(CURVE_SEGMENTS + 1);
      close(pts[0] as P3, [a[0], y + CURVE_LIFT, a[2]]);
      close(pts[CURVE_SEGMENTS] as P3, [b[0], y + CURVE_LIFT, b[2]]);
      for (const p of pts) expect(p[1]).toBeGreaterThanOrEqual(y + CURVE_LIFT - 1e-9);
      // a quadratic's midpoint is (A + 2C + B) / 4: ARC_RISE per unit of chord above the ends
      const chord = Math.hypot(b[0] - a[0], b[2] - a[2]);
      const m = pts[CURVE_SEGMENTS / 2] as P3;
      expect(m[1]).toBeCloseTo(y + CURVE_LIFT + ARC_RISE * chord, 6);
      expect(m[0]).toBeCloseTo((a[0] + b[0]) / 2, 6);
      expect(m[2]).toBeCloseTo((a[2] + b[2]) / 2, 6);
    }
  });

  it("the number of batches does not grow with the number of links", () => {
    const sc = scene(8, 5, 300);
    const r = rng(8);
    for (const count of [0, 10, 1000, 5000]) {
      const links: DrawnLink[] = [];
      for (let i = 0; i < count; i++) {
        const a = sc.nodes[Math.floor(r() * 300)] as SceneNode;
        const b = sc.nodes[Math.floor(r() * 300)] as SceneNode;
        if (a.id !== b.id)
          links.push({ from: a.id, to: b.id, rel: "x", sameFloor: false, style: "selected" });
      }
      const bt = buildBatches(sc, paint(links));
      expect(bt.shapes.size).toBe(SHAPES.length);
      // "away": rest links on no focused floor, drawn fainter (the floor focus)
      expect(Object.keys(bt.lines).sort()).toEqual(["away", "rest", "selected"]);
      expect(bt.lines.selected).toBeInstanceOf(Float32Array);
    }
  });
});

describe("roles", () => {
  const themes: StackTheme[] = [
    {
      background: "#f7f7f5",
      ink: "#56606e",
      accent: "#d9480f",
      neighbour: "#1c7ed6",
      slab: "#e9ebef",
      rim: "#9aa3b0",
      linkRest: "#56606e",
      linkRestOpacity: "0.35",
      linkSelected: "#d9480f",
      conflict: "#c2255c",
      regionOpacity: "0.3",
      regionPlace: "#7f93a8",
      regionRoom: "#2f9e94",
      regionRack: "#a88c5c",
      regionGroup: "#8467c4",
    },
    {
      background: "#16181c",
      ink: "#c8ced8",
      accent: "#ff8a4c",
      neighbour: "#5aa9ff",
      slab: "#2a2e35",
      rim: "rgb(110, 118, 130)",
      linkRest: "#c8ced8",
      linkRestOpacity: "0.35",
      linkSelected: "#ff8a4c",
      conflict: "#f06595",
      regionOpacity: "0.3",
      regionPlace: "#7f93a8",
      regionRoom: "#2f9e94",
      regionRack: "#a88c5c",
      regionGroup: "#8467c4",
    },
  ];
  const d = (a: string, b: string) => {
    const x = parseColour(a);
    const y = parseColour(b);
    return Math.hypot(x[0] - y[0], x[1] - y[1], x[2] - y[2]);
  };

  it("maps each role to its colour, and faded and filtered differ from rest", () => {
    for (const t of themes) {
      expect(roleColour("selected", t)).toBe(t.accent);
      expect(roleColour("tied", t)).toBe(t.neighbour);
      expect(roleColour("rest", t)).toBe(t.ink);
      expect(roleColour("faded", t)).toBe(mix(t.ink, t.background, FADED_MIX));
      expect(roleColour("filtered", t)).toBe(mix(t.ink, t.background, FILTERED_MIX));
      const rest = roleColour("rest", t);
      const faded = roleColour("faded", t);
      const filtered = roleColour("filtered", t);
      expect(new Set([rest, faded, filtered]).size).toBe(3);
      // filtered sits nearer the background than faded, which sits nearer than rest
      expect(d(filtered, t.background)).toBeLessThan(d(faded, t.background));
      expect(d(faded, t.background)).toBeLessThan(d(rest, t.background));
    }
  });

  it("mixes by the stated amount, and reads only colours it understands", () => {
    expect(mix("#000000", "#ffffff", 0.78)).toBe("#c7c7c7");
    expect(mix("#fff", "#000", 0)).toBe("#ffffff");
    expect(parseColour(" #1C7ED6 ")).toEqual([0x1c, 0x7e, 0xd6]);
    expect(parseColour("rgba(1, 2, 3, 0.5)")).toEqual([1, 2, 3]);
    for (const bad of ["", "red", "#12", "#1234567", "oklch(0.5 0.1 200)"])
      expect(() => parseColour(bad)).toThrow();
  });

  it("an instance's role comes from the paint; one the paint does not name is at rest", () => {
    const sc = scene(10, 2, 12);
    const roles = new Map<string, Role>([
      ["n0", "selected"],
      ["n1", "tied"],
      ["n2", "faded"],
      ["n3", "filtered"],
    ]);
    const b = buildBatches(sc, paint([], roles));
    const all = [...b.shapes.values()].flat();
    for (const inst of all) expect(inst.role).toBe(roles.get(inst.id) ?? "rest");
  });
});

describe("slabs and regions", () => {
  it("a slab's outline is its rectangle with rounded corners, centred on the origin", () => {
    for (const [w, d] of [
      [12, 8],
      [30, 6],
      [1, 0.8],
    ] as [number, number][]) {
      const pts = slabOutline(w, d);
      expect(pts.length).toBe(4 * (CORNER_SEGMENTS + 1));
      const xs = pts.map((p) => p[0]);
      const zs = pts.map((p) => p[1]);
      expect(Math.max(...xs)).toBeCloseTo(w / 2, 9);
      expect(Math.min(...xs)).toBeCloseTo(-w / 2, 9);
      expect(Math.max(...zs)).toBeCloseTo(d / 2, 9);
      expect(Math.min(...zs)).toBeCloseTo(-d / 2, 9);
      // no corner point of the rectangle itself: the corners are rounded
      const r = Math.min(SLAB_CORNER, w / 2, d / 2);
      for (const [x, z] of pts) {
        expect(Math.abs(x)).toBeLessThanOrEqual(w / 2 + 1e-9);
        expect(Math.abs(z)).toBeLessThanOrEqual(d / 2 + 1e-9);
        const cx = Math.sign(x) * (w / 2 - r);
        const cz = Math.sign(z) * (d / 2 - r);
        if (Math.abs(x) > w / 2 - r + 1e-9 && Math.abs(z) > d / 2 - r + 1e-9)
          expect(Math.hypot(x - cx, z - cz)).toBeCloseTo(r, 9);
      }
    }
  });

  it("a floor's lines are its top face's rim, none at the bottom, and its own regions' outlines, on top", () => {
    const floor = { id: "f1", label: "F1", y: 2 * FLOOR_GAP, width: 14, depth: 9 };
    const reg = (key: string, fl: string): SceneRegion => ({
      key,
      floor: fl,
      role: "region",
      id: key,
      label: key,
      x: -3,
      z: -2,
      w: 5,
      d: 4,
    });
    const lines = floorLines(floor, [reg("a", "f1"), reg("b", "f1"), reg("c", "f0")]);
    const n = lines.length / 3;
    const rimPts = 2 * slabOutline(14, 9).length;
    // the top face's rim only, a closed polygon: one segment (two points) per vertex
    expect(n).toBe(rimPts + 2 * 8);
    const top = floor.y + SLAB_THICKNESS / 2;
    let above = 0;
    for (let i = 0; i < n; i++) {
      const p = at(lines, i);
      if (p[1] > top + 1e-4) {
        above++;
        expect([-3, 2]).toContain(Math.round(p[0]));
        expect([-2, 2]).toContain(Math.round(p[2]));
      } else expect(Math.abs(p[1] - top)).toBeLessThan(1e-4);
    }
    expect(above).toBe(2 * 8);
  });
});

describe("the orthographic camera", () => {
  const W = 1200;
  const H = 800;

  it("the bounding sphere holds every slab corner and the tallest solid on the top floor", () => {
    for (const floors of [1, 3, 7]) {
      const sc = scene(11, floors, 0);
      const b = stackBounds(sc);
      const top = sc.floors[floors - 1]!;
      const tallest = Math.max(...SHAPES.map((s) => solidHeight(s, 1)));
      const inside = (p: P3) =>
        expect(
          Math.hypot(p[0] - b.centre[0], p[1] - b.centre[1], p[2] - b.centre[2]),
        ).toBeLessThanOrEqual(b.radius);
      for (const f of sc.floors)
        for (const sx of [-1, 1])
          for (const sz of [-1, 1])
            for (const y of [f.y - SLAB_THICKNESS / 2, f.y + SLAB_THICKNESS / 2])
              inside([(sx * f.width) / 2, y, (sz * f.depth) / 2]);
      for (const sx of [-1, 1])
        for (const sz of [-1, 1])
          inside([(sx * top.width) / 2, slabTop(top.y) + tallest, (sz * top.depth) / 2]);
    }
    expect(stackBounds(scene(1, 7, 0)).radius).toBeGreaterThan(stackBounds(scene(1, 2, 0)).radius);
    // a wider slab widens the sphere
    const narrow = scene(2, 2, 0);
    const wide = scene(2, 2, 0);
    wide.floors[0]!.width *= 3;
    expect(stackBounds(wide).radius).toBeGreaterThan(stackBounds(narrow).radius);
    expect(
      stackBounds({
        floors: [],
        nodes: [],
        regions: [],
        regionEnds: new Map(),
        rackColumns: [],
        rackRows: [],
      }).radius,
    ).toBe(6);
  });

  it("the pose looks at the camera's target when it has one, else the centre", () => {
    const b = stackBounds(scene(15, 3, 0));
    const target: P3 = [2, -1, 3];
    const p = cameraPose({ yaw: 40, tilt: 50, target }, b);
    expect(p.target).toEqual(target);
    const back = [0, 1, 2].map((i) => (p.position[i]! - target[i]!) / (3 * b.radius));
    for (let i = 0; i < 3; i++) expect(back[i]).toBeCloseTo(-p.forward[i]!, 9);
    expect(cameraPose({ yaw: 40, tilt: 50 }, b).target).toEqual(b.centre);
  });

  it("orbiting never changes the scale; only zoom does", () => {
    const b = stackBounds(scene(12, 5, 0));
    const scaleAt = (yaw: number, tilt: number, zoom: number) => {
      const pose = cameraPose({ yaw, tilt, zoom }, b);
      const f = orthoFrustum(b.radius, zoom, W, H);
      const c = projectOrtho(b.centre, pose, f, W, H) as { x: number; y: number };
      const q: P3 = [
        b.centre[0] + pose.right[0] * 3,
        b.centre[1] + pose.right[1] * 3,
        b.centre[2] + pose.right[2] * 3,
      ];
      const p = projectOrtho(q, pose, f, W, H) as { x: number; y: number };
      // the centre is the canvas's centre, and the step is along screen x only
      expect(c.x).toBeCloseTo(W / 2, 6);
      expect(c.y).toBeCloseTo(H / 2, 6);
      expect(p.y).toBeCloseTo(c.y, 6);
      return (p.x - c.x) / 3;
    };
    const base = scaleAt(0, 0, 1);
    expect(base).toBeGreaterThan(0);
    for (const yaw of [0, 32, 90, 181, -45])
      for (const tilt of [0, 10, 45, 66, 90]) expect(scaleAt(yaw, tilt, 1)).toBeCloseTo(base, 6);
    expect(scaleAt(32, 66, 2)).toBeCloseTo(base * 2, 6);
    // at zoom 1 the whole sphere fits the shorter side
    expect(base * 2 * b.radius).toBeCloseTo(Math.min(W, H), 6);
  });

  it("the pose is well defined at every tilt, top-down included", () => {
    const b = stackBounds(scene(13, 3, 0));
    for (const tilt of [-10, 0, 0.001, 45, 90, 120]) {
      const p = cameraPose({ yaw: 30, tilt, zoom: 1 }, b);
      const dot = (u: P3, v: P3) => u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
      for (const v of [p.up, p.right, p.forward]) expect(Math.hypot(...v)).toBeCloseTo(1, 9);
      expect(dot(p.up, p.forward)).toBeCloseTo(0, 9);
      expect(dot(p.right, p.forward)).toBeCloseTo(0, 9);
      expect(dot(p.right, p.up)).toBeCloseTo(0, 9);
    }
    // tilt 0 looks straight down
    expect(cameraPose({ yaw: 30, tilt: 0, zoom: 1 }, b).forward[1]).toBeCloseTo(-1, 9);
    expect(cameraPose({ yaw: 30, tilt: 90, zoom: 1 }, b).forward[1]).toBeCloseTo(0, 9);
  });

  it("a point outside the near and far planes does not project", () => {
    const b = stackBounds(scene(14, 3, 0));
    const pose = cameraPose({ yaw: 0, tilt: 45, zoom: 1 }, b);
    const f = orthoFrustum(b.radius, 1, W, H);
    const behind: P3 = [
      pose.position[0] - pose.forward[0],
      pose.position[1] - pose.forward[1],
      pose.position[2] - pose.forward[2],
    ];
    expect(projectOrtho(behind, pose, f, W, H)).toBeNull();
    expect(projectOrtho(b.centre, pose, f, W, H)).not.toBeNull();
  });
});

describe("stairs as curves", () => {
  it("stairCurve's endpoints are its arguments", () => {
    const up: P3 = [3, 9, -2];
    const low: P3 = [-4, 1.2, 5];
    const pts = stairCurve(up, low);
    close(pts[0] as P3, up);
    close(pts[pts.length - 1] as P3, low);
  });
});

describe("regions as volumes (Amendment 5)", () => {
  const reg = (
    key: string,
    x: number,
    z: number,
    w: number,
    d: number,
    role: SceneRegion["role"] = "region",
    floor = "f",
  ): SceneRegion => ({ key, floor, role, id: key, label: key, x, z, w, d });

  it("steps each block up by how many blocks on its floor hold it", () => {
    const site = reg("site", 0, 0, 20, 20);
    const room = reg("room", 1, 1, 10, 10);
    const rack = reg("rack", 2, 2, 2, 3);
    const other = reg("other", 12, 1, 5, 5);
    const elsewhere = reg("up", 0, 0, 30, 30, "region", "g");
    const blocks = regionBlocks([rack, other, site, room, elsewhere]);
    const by = new Map(blocks.map((b) => [b.key, b]));
    expect([...by.keys()].sort()).toEqual(["other", "rack", "room", "site", "up"]);
    expect(by.get("site")!.depth).toBe(0);
    expect(by.get("room")!.depth).toBe(1);
    expect(by.get("rack")!.depth).toBe(2);
    expect(by.get("other")!.depth).toBe(1);
    // another floor's region holds nothing here, however large
    expect(by.get("up")!.depth).toBe(0);
    expect(by.get("room")!.h).toBeGreaterThan(by.get("site")!.h);
    expect(by.get("rack")!.h).toBeGreaterThan(by.get("room")!.h);
  });

  it("keeps an unplaced bucket an outline, and two equal rectangles a step apart", () => {
    const a = reg("a", 0, 0, 4, 4, "group");
    const b = reg("b", 0, 0, 4, 4, "region");
    const u = reg("u", 0, 0, 4, 4, "unplaced");
    const blocks = regionBlocks([a, b, u]);
    expect(blocks.map((x) => x.key)).toEqual(["a", "b"]);
    expect(blocks.map((x) => x.depth)).toEqual([0, 1]);
  });

  it("never stands as high as the lowest solid, however deep it is nested", () => {
    const nest = Array.from({ length: 12 }, (_, i) => reg(`n${i}`, i, i, 40 - 2 * i, 40 - 2 * i));
    const lowest = Math.min(...SHAPES.map((s) => SHAPE_DIMS[s].height));
    for (const b of regionBlocks(nest)) {
      expect(b.h).toBeGreaterThan(0);
      expect(b.h).toBeLessThan(lowest);
    }
  });

  it("draws a block's top outline and its four upright edges, from the slab's top", () => {
    const floor = { id: "f", label: "F", y: 3, width: 14, depth: 9 };
    const [b] = regionBlocks([reg("r", -3, -2, 5, 4)]);
    const flat = floorLines(floor, []);
    const lines = floorLines(floor, [], [b!]);
    const extra = (lines.length - flat.length) / 3;
    // a rectangle is four segments, the uprights four more: two points each
    expect(extra).toBe(16);
    const top = floor.y + SLAB_THICKNESS / 2;
    const ys = new Set<number>();
    for (let i = flat.length / 3; i < lines.length / 3; i++)
      ys.add(Number(at(lines, i)[1].toFixed(4)));
    expect([...ys].sort()).toEqual(
      [Number((top + CURVE_LIFT / 2).toFixed(4)), Number((top + b!.h).toFixed(4))].sort(),
    );
  });
});

describe("block tints and opacity (Amendment 5)", () => {
  const r = (role: SceneRegion["role"], kind?: string) => ({ role, ...(kind ? { kind } : {}) });

  it("tints a group as a group whatever it is named after, a room and a rack by kind, the rest as places", () => {
    expect(regionTint(r("group", "room"))).toBe("group");
    expect(regionTint(r("group", "device"))).toBe("group");
    expect(regionTint(r("region", "room"))).toBe("room");
    expect(regionTint(r("region", "rack"))).toBe("rack");
    for (const k of ["site", "building", "area", "external-site", undefined])
      expect(regionTint(r("region", k)), String(k)).toBe("place");
    // a switch is drawn as a rack, but holds no place: not a rack's tint
    expect(regionTint(r("region", "switch"))).toBe("place");
  });

  it("carries each block's tint", () => {
    const reg = (key: string, kind: string, x: number): SceneRegion => ({
      key,
      floor: "f",
      role: "region",
      id: key,
      label: key,
      kind,
      x,
      z: 0,
      w: 2,
      d: 2,
    });
    expect(regionBlocks([reg("a", "room", 0), reg("b", "rack", 5)]).map((b) => b.tint)).toEqual([
      "room",
      "rack",
    ]);
  });

  it("reads an opacity from its variable, and falls back on anything but a number in (0, 1]", () => {
    expect(unitOpacity("0.3", 0.5)).toBe(0.3);
    expect(unitOpacity(" 1 ", 0.5)).toBe(1);
    for (const bad of ["0", "-0.2", "1.5", "", "abc", "NaN"])
      expect(unitOpacity(bad, 0.5), bad).toBe(0.5);
  });

  it("keeps every tint off the accent and the neighbour colour, in both themes", () => {
    const css = readFileSync(resolve(process.cwd(), "src/stack/floors3d.css"), "utf8");
    const blocks = [...css.matchAll(/\{([^{}]*--floors-region-place[^{}]*)\}/g)].map((m) => m[1]!);
    expect(blocks.length).toBe(3);
    for (const b of blocks) {
      const v = (name: string) => b.match(new RegExp(`--floors-${name}:\\s*([^;]+);`))?.[1]?.trim();
      const tints = ["place", "room", "rack", "group"].map((t) => v(`region-${t}`));
      for (const t of tints) expect(t).toMatch(/^#[0-9a-f]{6}$/);
      expect(new Set(tints).size).toBe(4);
      for (const t of tints) expect([v("accent"), v("neighbour")]).not.toContain(t);
    }
  });
});
