// SPDX-License-Identifier: GPL-3.0-or-later
// The renderer's draw list as data (ADR-122 Amendment 1, A1, A3, A5).
import { describe, expect, it } from "vitest";
import {
  CURVE_LIFT,
  CURVE_SEGMENTS,
  FADED_MIX,
  FILTERED_MIX,
  SHAPE_DIMS,
  buildBatches,
  cameraPose,
  floorBands,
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
  slabTop,
  solidHeight,
  stackBounds,
  stairCurve,
} from "../src/stack/batches";
import {
  FLOOR_GAP,
  NODE_FOOTPRINT,
  SHAPES,
  SLAB_RADIUS,
  type Deco,
  type DrawnLink,
  type P3,
  type Paint,
  type Role,
  type Scene,
  type SceneNode,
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

/** A seeded scene: `floors` floors, `n` nodes of every shape, varied scales and plan scales. */
function scene(seed: number, floors = 4, n = 120): Scene {
  const r = rng(seed);
  const fl = Array.from({ length: floors }, (_, i) => ({
    id: `f${i}`,
    label: `F${i}`,
    y: i * FLOOR_GAP,
  }));
  const plans = new Map(
    fl.map((f) => [f.id, { decos: [] as Deco[], bend: r(), nodeScale: 0.3 + 0.7 * r() }]),
  );
  const nodes: SceneNode[] = [];
  for (let i = 0; i < n; i++) {
    const f = fl[Math.floor(r() * floors)] as (typeof fl)[number];
    const a = r() * Math.PI * 2;
    const d = r() * SLAB_RADIUS * 0.95;
    nodes.push({
      id: `n${i}`,
      floor: f.id,
      shape: SHAPES[i % SHAPES.length] as SceneNode["shape"],
      base: [d * Math.cos(a), slabTop(f.y), d * Math.sin(a)],
      scale: r() < 0.2 ? 1.3 : 1,
    });
  }
  return { floors: fl, nodes, plans };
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

  it("puts each node in exactly one shape list, its own, centred half its height up", () => {
    for (const seed of [1, 2, 3]) {
      const sc = scene(seed);
      const pl = placeInstances(sc);
      const seen = new Map<string, number>();
      for (const [shape, list] of pl.shapes)
        for (const inst of list) {
          seen.set(inst.id, (seen.get(inst.id) ?? 0) + 1);
          const n = sc.nodes.find((x) => x.id === inst.id) as SceneNode;
          expect(n.shape).toBe(shape);
          const k = n.scale * (sc.plans.get(n.floor)?.nodeScale as number);
          expect(inst.scale).toBeCloseTo(k, 9);
          close(inst.position, [n.base[0], n.base[1] + solidHeight(shape, k) / 2, n.base[2]]);
        }
      expect(seen.size).toBe(sc.nodes.length);
      expect([...seen.values()].every((c) => c === 1)).toBe(true);
      // the index agrees with the lists
      for (const [id, { shape, i }] of pl.index) expect(pl.shapes.get(shape)?.[i]?.id).toBe(id);
    }
  });

  it("a node whose floor has no plan keeps its own scale", () => {
    const sc = scene(9, 2, 6);
    sc.plans.delete("f0");
    const pl = placeInstances(sc);
    for (const n of sc.nodes.filter((x) => x.floor === "f0"))
      expect(pl.shapes.get(n.shape)?.find((i) => i.id === n.id)?.scale).toBe(n.scale);
  });
});

describe("links", () => {
  it("draws nothing without links, and only Paint.links when there are some", () => {
    const sc = scene(4);
    const empty = buildBatches(sc, paint([]));
    expect(empty.lines.lit.length).toBe(0);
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
        style: r() < 0.5 ? "lit" : "rest",
      });
    }
    // a link to an id the scene does not hold is skipped, never drawn to the origin
    links.push({ from: "n0", to: "ghost", rel: "x", sameFloor: true, style: "lit" });
    const b = buildBatches(sc, paint(links));
    const per = CURVE_SEGMENTS * 6;
    const lit = links.filter((l) => l.style === "lit" && l.to !== "ghost").length;
    const rest = links.filter((l) => l.style === "rest").length;
    expect(b.lines.lit.length).toBe(lit * per);
    expect(b.lines.rest.length).toBe(rest * per);
    expect(lit).toBeGreaterThan(0);
    expect(rest).toBeGreaterThan(0);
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
      const { lit } = lineBatches(
        sc,
        paint([{ from, to, rel: "x", sameFloor: false, style: "lit" }]),
        pl,
      );
      const n = lit.length / 3;
      expect(n).toBe(CURVE_SEGMENTS * 2);
      close(at(lit, 0), upper.base);
      close(at(lit, n - 1), [lower.base[0], lower.base[1] + lowerH, lower.base[2]]);
      // it only ever goes down
      for (let i = 1; i < n; i++)
        expect(at(lit, i)[1]).toBeLessThanOrEqual(at(lit, i - 1)[1] + 1e-5);
    }
  });

  it("a same-floor curve stays at slab-top height and bows toward the centre by `bend`", () => {
    const a: P3 = [6, 3.35, 2];
    const b: P3 = [-1, 3.35, 7];
    const mid: P3 = [(a[0] + b[0]) / 2, 0, (a[2] + b[2]) / 2];
    const dist = (p: P3) => Math.hypot(p[0], p[2]);
    let last = Infinity;
    for (const bend of [0, 0.25, 0.5, 0.85, 1]) {
      const pts = floorCurve(a, b, bend);
      expect(pts.length).toBe(CURVE_SEGMENTS + 1);
      for (const p of pts) expect(p[1]).toBeCloseTo(a[1] + CURVE_LIFT, 9);
      close(pts[0] as P3, [a[0], a[1] + CURVE_LIFT, a[2]]);
      close(pts[CURVE_SEGMENTS] as P3, [b[0], b[1] + CURVE_LIFT, b[2]]);
      // a quadratic's midpoint is (A + 2C + B) / 4, with C = M · (1 - bend): M · (1 - bend / 2)
      const m = pts[CURVE_SEGMENTS / 2] as P3;
      expect(m[0]).toBeCloseTo(mid[0] * (1 - bend / 2), 6);
      expect(m[2]).toBeCloseTo(mid[2] * (1 - bend / 2), 6);
      expect(dist(m)).toBeLessThan(last);
      last = dist(m);
    }
    // the batch uses the floor's own bend
    const sc = scene(7, 1, 2);
    const plan = sc.plans.get("f0") as { bend: number };
    const [n0, n1] = sc.nodes as [SceneNode, SceneNode];
    const { rest } = lineBatches(
      sc,
      paint([{ from: n0.id, to: n1.id, rel: "x", sameFloor: true, style: "rest" }]),
      placeInstances(sc),
    );
    close(
      at(rest, CURVE_SEGMENTS),
      floorCurve(n0.base, n1.base, plan.bend)[CURVE_SEGMENTS / 2] as P3,
    );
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
          links.push({ from: a.id, to: b.id, rel: "x", sameFloor: false, style: "lit" });
      }
      const bt = buildBatches(sc, paint(links));
      expect(bt.shapes.size).toBe(SHAPES.length);
      expect(Object.keys(bt.lines).sort()).toEqual(["lit", "rest"]);
      expect(bt.lines.lit).toBeInstanceOf(Float32Array);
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
    },
    {
      background: "#16181c",
      ink: "#c8ced8",
      accent: "#ff8a4c",
      neighbour: "#5aa9ff",
      slab: "#2a2e35",
      rim: "rgb(110, 118, 130)",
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

describe("slabs and decos", () => {
  it("rims sit at the slab's radius; circle decos and arc bands sit on the top", () => {
    const decos: Deco[] = [
      { type: "circle", key: "a:x", label: "x", size: 3, centre: { x: 2, z: -3 }, r: 1.5 },
      { type: "arc", key: "k:y", label: "y", size: 4, r0: 6, r1: 8, a0: 0.3, a1: 2.1 },
    ];
    const y = 2 * FLOOR_GAP;
    const lines = floorLines(y, decos);
    const n = lines.length / 3;
    let rims = 0;
    let circle = 0;
    for (let i = 0; i < n; i++) {
      const p = at(lines, i);
      if (Math.abs(Math.hypot(p[0], p[2]) - SLAB_RADIUS) < 1e-4) rims++;
      else {
        expect(Math.hypot(p[0] - 2, p[2] + 3)).toBeCloseTo(1.5, 4);
        expect(p[1]).toBeGreaterThan(slabTop(y));
        circle++;
      }
    }
    expect(rims).toBeGreaterThan(0);
    expect(circle).toBeGreaterThan(0);
    const tri = floorBands(y, decos);
    expect(tri.length % 9).toBe(0);
    expect(tri.length).toBeGreaterThan(0);
    for (let i = 0; i < tri.length / 3; i++) {
      const p = at(tri, i);
      const r = Math.hypot(p[0], p[2]);
      expect(r).toBeGreaterThanOrEqual(6 - 1e-4);
      expect(r).toBeLessThanOrEqual(8 + 1e-4);
      const a = Math.atan2(p[2], p[0]);
      expect(a).toBeGreaterThanOrEqual(0.3 - 1e-4);
      expect(a).toBeLessThanOrEqual(2.1 + 1e-4);
      expect(p[1]).toBeGreaterThan(slabTop(y));
    }
    expect(floorBands(y, [decos[0] as Deco]).length).toBe(0);
  });
});

describe("the orthographic camera", () => {
  const W = 1200;
  const H = 800;

  it("the bounding sphere holds every slab edge and the tallest solid on the top floor", () => {
    for (const floors of [1, 3, 7]) {
      const sc = scene(11, floors, 0);
      const b = stackBounds(sc);
      const top = sc.floors[floors - 1] as { y: number };
      const tallest = Math.max(...SHAPES.map((s) => solidHeight(s, 1)));
      for (const f of sc.floors)
        for (const p of [
          [SLAB_RADIUS, f.y, 0],
          [0, f.y, -SLAB_RADIUS],
        ] as P3[])
          expect(
            Math.hypot(p[0] - b.centre[0], p[1] - b.centre[1], p[2] - b.centre[2]),
          ).toBeLessThanOrEqual(b.radius);
      const crown: P3 = [SLAB_RADIUS * 0.95, slabTop(top.y) + tallest, 0];
      expect(Math.hypot(crown[0], crown[1] - b.centre[1], crown[2])).toBeLessThanOrEqual(b.radius);
    }
    expect(stackBounds(scene(1, 7, 0)).radius).toBeGreaterThan(stackBounds(scene(1, 2, 0)).radius);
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

describe("Cuerdas ribbons", () => {
  it("are a strip from slice a to slice b on the slab top, CURVE_SEGMENTS quads long", () => {
    const y = 2;
    const tri = floorBands(y, [
      {
        type: "ribbon",
        key: "g\u0000h",
        label: "",
        size: 3,
        r: 8,
        a: [0, 0.4],
        b: [Math.PI, Math.PI + 0.4],
      },
    ]);
    expect(tri.length).toBe(CURVE_SEGMENTS * 2 * 3 * 3);
    const ys = new Set<number>();
    for (let i = 1; i < tri.length; i += 3) ys.add(tri[i]!);
    expect(ys.size).toBe(1); // flat on the slab
    // its first quad starts on slice a's two ends, its last ends on slice b's
    const pt = (k: number) => [tri[k * 3]!, tri[k * 3 + 2]!];
    const near = (p: number[], ang: number) =>
      Math.hypot(p[0]! - 8 * Math.cos(ang), p[1]! - 8 * Math.sin(ang)) < 1e-4; // Float32
    expect(near(pt(0), 0) && near(pt(1), 0.4)).toBe(true);
    const last = tri.length / 3 - 1;
    expect(near(pt(last), Math.PI + 0.4) || near(pt(last - 1), Math.PI)).toBe(true);
    // it bows through the middle: its midpoint is far nearer the centre than the ring
    const mid = pt(6 * (CURVE_SEGMENTS / 2)); // quad CURVE_SEGMENTS/2 starts at t = 0.5
    expect(Math.hypot(mid[0]!, mid[1]!)).toBeLessThan(4);
  });
});
