// SPDX-License-Identifier: GPL-3.0-or-later
// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import type { FloorModel, MapNode } from "../src/model";
import {
  floorGraphData,
  mountFocusedFloor,
  quartzVarsFrom,
  type FocusGraph,
  type FocusGraphOptions,
  type GraphData,
} from "../src/stack/focus-graph";
import { example } from "./fixture";

/** What the graph accepts unchanged: two [a-z0-9-] segments, neither "index". */
const SLUG = /^[a-z0-9]+(?:-[a-z0-9]+)*\/[a-z0-9]+(?:-[a-z0-9]+)*$/;

function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Labels chosen to collide, vanish or break a slug once normalised. */
const HOSTILE = [
  "",
  "a",
  "A",
  "a-2",
  "a 2",
  "a--2",
  "Ünïcødé",
  "unicode",
  "UNICODE",
  "日本",
  "日本語",
  "Москва",
  "a/b",
  "a-b",
  "a/b/c",
  "/",
  "-",
  "  ",
  "index",
  "Index",
  "index/index",
  "İstanbul",
  "ﬁle",
  "１２",
  "12",
  "🙂",
  "x".repeat(60),
  "x".repeat(60) + "y",
  "#frag",
  "?q=1",
];

function synthetic(seed: number, n: number): FloorModel {
  const rnd = mulberry32(seed);
  const pick = <T>(xs: readonly T[]): T => xs[Math.floor(rnd() * xs.length)]!;
  const floors = ["f:0", "f:1", "f:2"];
  const nodes: MapNode[] = Array.from({ length: n }, (_, i) => ({
    id: `n:${i}`,
    kind: pick(["service", "vm", "Ünïcødé", "unicode", "日本", "index", "a/b"]),
    label: pick(HOSTILE),
    floor: pick(floors),
  }));
  const anchors: Record<string, string[]> = {};
  for (const x of nodes) {
    const r = rnd();
    if (r < 0.6) anchors[x.id] = [pick(nodes).id, pick(nodes).id];
    else if (r < 0.7) anchors[x.id] = [pick(floors)];
  }
  const links = Array.from({ length: n * 2 }, () => ({
    from: pick(nodes).id,
    to: pick(nodes).id,
    rel: "uses",
  }));
  return {
    schema: "floor_model/1",
    kb: "test",
    floors: floors.map((id, order) => ({ id, label: pick(HOSTILE) || "F", order })),
    nodes,
    anchors,
    regions: [],
    columns: [],
    links,
    aspects: [],
    unanchored: [],
    tied: [],
    tie_links: [],
    some_hidden: false,
    ports: {},
    port_links: [],
    port_conflicts: [],
  };
}

function shuffled<T>(xs: T[], rnd: () => number): T[] {
  const out = [...xs];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(rnd() * (i + 1));
    [out[i], out[j]] = [out[j]!, out[i]!];
  }
  return out;
}

const groupKey = (m: FloorModel, id: string): string => {
  const a = m.anchors[id]?.[0];
  return a !== undefined ? `a:${a}` : `k:${m.nodes.find((x) => x.id === id)!.kind}`;
};

/** Every invariant floorGraphData promises, for one floor. */
function checkFloor(m: FloorModel, floor: string): void {
  const g = floorGraphData(m, floor);
  const onFloor = m.nodes.filter((x) => x.floor === floor).map((x) => x.id);
  // every node of the floor exactly once, none from another floor
  expect([...g.slugOf.keys()].sort()).toEqual([...onFloor].sort());
  expect(Object.keys(g.data).length).toBe(onFloor.length);
  // unique, URL-safe, and inverse
  const slugs = [...g.slugOf.values()];
  expect(new Set(slugs).size).toBe(slugs.length);
  for (const [id, s] of g.slugOf) {
    expect(s).toMatch(SLUG);
    expect(s.split("/")).not.toContain("index");
    expect(g.idOf.get(s)).toBe(id);
    expect(g.data[s]!.slug).toBe(s);
    expect(g.data[s]!.title).toBe(m.nodes.find((x) => x.id === id)!.label);
  }
  expect(g.idOf.size).toBe(g.slugOf.size);
  // folders are the stack's groups: same folder iff same group key
  for (const a of onFloor)
    for (const b of onFloor) {
      const sameFolder = g.slugOf.get(a)!.split("/")[0] === g.slugOf.get(b)!.split("/")[0];
      expect(sameFolder, `${a} ${b}`).toBe(groupKey(m, a) === groupKey(m, b));
    }
  // links: exactly the on-floor, non-self model links, on their source
  const want = new Set<string>();
  for (const l of m.links) {
    const f = g.slugOf.get(l.from);
    const t = g.slugOf.get(l.to);
    if (f && t && f !== t) want.add(`${f} ${t}`);
  }
  const got = new Set<string>();
  for (const e of Object.values(g.data))
    for (const t of e.links) {
      expect(g.data[t], `dangling ${t}`).toBeDefined();
      got.add(`${e.slug} ${t}`);
    }
  expect([...got].sort()).toEqual([...want].sort());
}

describe("floorGraphData", () => {
  it("holds every node of each example floor once, its groups as folders, and its links", () => {
    const m = example();
    for (const f of m.floors) checkFloor(m, f.id);
    // the example's platform floor has on-floor links: the check is not vacuous
    const g = floorGraphData(m, "f:platform");
    expect(Object.values(g.data).some((e) => e.links.length > 0)).toBe(true);
  });

  it("names a folder by its anchor parent's label, or by the kind", () => {
    const m = example();
    const g = floorGraphData(m, "f:platform");
    const anchored = m.nodes.find((x) => x.floor === "f:platform" && m.anchors[x.id]?.length)!;
    const parent = m.nodes.find((x) => x.id === m.anchors[anchored.id]![0])!;
    expect(g.slugOf.get(anchored.id)!.split("/")[0]).toBe(
      parent.label.toLowerCase().replace(/[^a-z0-9]+/g, "-"),
    );
  });

  it("drops links that leave the floor", () => {
    const m = example();
    const cross = m.links.filter(
      (l) =>
        m.nodes.find((x) => x.id === l.from)!.floor !== m.nodes.find((x) => x.id === l.to)!.floor,
    );
    expect(cross.length).toBeGreaterThan(0);
    for (const f of m.floors) {
      const g = floorGraphData(m, f.id);
      for (const l of cross) {
        const s = g.slugOf.get(l.from);
        if (s) expect(g.data[s]!.links).not.toContain(g.slugOf.get(l.to));
      }
    }
  });

  it("gives unique, stable, URL-safe slugs over hostile labels (property, seeded)", () => {
    for (let seed = 1; seed <= 60; seed++) {
      const m = synthetic(seed, 10 + (seed % 25));
      const rnd = mulberry32(seed * 7919);
      const again: FloorModel = {
        ...m,
        nodes: shuffled(m.nodes, rnd),
        links: shuffled(m.links, rnd),
      };
      for (const f of m.floors) {
        checkFloor(m, f.id);
        // the same model, in any array order, gives the same slugs and data
        const a = floorGraphData(m, f.id);
        const b = floorGraphData(again, f.id);
        expect([...b.slugOf].sort()).toEqual([...a.slugOf].sort());
        expect(b.data).toEqual(a.data);
      }
    }
  });

  it("keeps two labels apart that normalise alike, and one already shaped like a suffix", () => {
    const m = synthetic(1, 0);
    const labels = ["a", "A", "a-2", "", "日本", "Index", "a/b", "a-b"];
    m.nodes = labels.map((label, i) => ({ id: `n:${i}`, kind: "vm", label, floor: "f:0" }));
    m.links = [];
    m.anchors = {};
    checkFloor(m, "f:0");
    const g = floorGraphData(m, "f:0");
    expect(g.slugOf.get("n:0")).toBe("vm/a");
    expect(new Set(g.slugOf.values()).size).toBe(labels.length);
  });

  it("is empty for a floor with no nodes, or no such floor", () => {
    const m = example();
    expect(floorGraphData(m, "nowhere").data).toEqual({});
  });
});

describe("quartzVarsFrom", () => {
  it("maps the floors theme onto Quartz's variables, and leaves missing ones unset", () => {
    const v = quartzVarsFrom({
      "--floors-background": "#fff",
      "--floors-ink": "#123",
      "--floors-accent": "#d9822b",
      "--floors-neighbour": "#2f7aa8",
    });
    expect(v["--light"]).toBe("#fff");
    expect(v["--darkgray"]).toBe("#123");
    expect(v["--dark"]).toBe("#123");
    expect(v["--lightgray"]).toContain("#123");
    expect(v["--gray"]).toContain("#fff");
    expect(v["--highlight"]).toContain("#d9822b");
    expect(v["--bodyFont"]).toBe("inherit");
    const bare = quartzVarsFrom({ "--floors-ink": " ", "--floors-font": "serif" });
    expect(Object.keys(bare)).toEqual(["--bodyFont"]);
    expect(bare["--bodyFont"]).toBe("serif");
  });
});

/**
 * A stand-in for the host's graph (quartz-chord-graph's mount(), which MAE
 * does not carry): one button per note that navigates, and a record of every
 * mount, its options and its current note. The real package is exercised by
 * the host's own browser flow.
 */
function fakeGraph() {
  const mounts: { opts: FocusGraphOptions; current: string[]; alive: boolean }[] = [];
  const graph: FocusGraph = (el, o) => {
    const rec = { opts: o, current: [o.current], alive: true };
    mounts.push(rec);
    const root = document.createElement("div");
    root.className = "fake-graph";
    for (const slug of Object.keys(o.data as GraphData)) {
      const b = document.createElement("button");
      b.dataset.slug = slug;
      b.addEventListener("click", () => o.navigate(slug));
      root.append(b);
    }
    el.append(root);
    return {
      update: (c) => void rec.current.push(c),
      destroy: () => {
        rec.alive = false;
        root.remove();
      },
    };
  };
  const live = () => mounts.filter((m) => m.alive);
  return { graph, mounts, live };
}

describe("mountFocusedFloor", () => {
  const floor = "f:platform";

  it("hands the graph every node of the floor, and opening one selects that node", () => {
    const m = example();
    const g = floorGraphData(m, floor);
    const el = document.createElement("div");
    const fake = fakeGraph();
    const seen: string[] = [];
    const h = mountFocusedFloor(el, m, floor, {
      graph: fake.graph,
      layout: "chords",
      selected: null,
      onSelect: (id) => seen.push(id),
    });
    expect(Object.keys(fake.mounts[0]!.opts.data as GraphData).sort()).toEqual(
      Object.keys(g.data).sort(),
    );
    const want: string[] = [];
    for (const b of el.querySelectorAll<HTMLButtonElement>("[data-slug]")) {
      want.push(g.idOf.get(b.dataset.slug!)!);
      b.click();
    }
    expect(seen).toEqual(want);
    expect(new Set(seen).size).toBe(g.slugOf.size);
    h.destroy();
  });

  it("follows the shared selection, pinning only a node on this floor", () => {
    const m = example();
    const g = floorGraphData(m, floor);
    const el = document.createElement("div");
    const fake = fakeGraph();
    const h = mountFocusedFloor(el, m, floor, {
      graph: fake.graph,
      layout: "chords",
      selected: null,
      onSelect() {},
    });
    const cur = () => fake.live()[0]!;
    // nothing selected: no current note, no pin, so every link shows
    expect(cur().opts.current).toBe("");
    expect(cur().opts.options?.hereMarker).toBe("none");

    const target = [...g.slugOf.keys()][2]!;
    h.select(target);
    expect(fake.live()).toHaveLength(1);
    expect(cur().current.at(-1)).toBe(g.slugOf.get(target));
    expect(cur().opts.options?.hereMarker).toBe("pin");

    const target2 = [...g.slugOf.keys()][4]!;
    const mountsBefore = fake.mounts.length;
    h.select(target2); // pinned to pinned: the graph's own update, no re-mount
    expect(fake.mounts.length).toBe(mountsBefore);
    expect(cur().current.at(-1)).toBe(g.slugOf.get(target2));

    const other = m.nodes.find((x) => x.floor !== floor)!.id;
    h.select(other);
    expect(cur().opts.current).toBe("");
    expect(cur().opts.options?.hereMarker).toBe("none");
    expect(fake.live()).toHaveLength(1);
    h.destroy();
    expect(fake.live()).toHaveLength(0);
  });

  it("offers no layout switch of its own, and re-mounts on setLayout keeping the current", () => {
    const m = example();
    const g = floorGraphData(m, floor);
    const el = document.createElement("div");
    const fake = fakeGraph();
    const target = [...g.slugOf.keys()][3]!;
    const h = mountFocusedFloor(el, m, floor, {
      graph: fake.graph,
      layout: "bubbles",
      selected: target,
      onSelect() {},
    });
    expect(fake.live()[0]!.opts.options?.layout).toBe("balloon");
    expect(fake.live()[0]!.opts.options?.layouts).toBeUndefined();
    for (const [ours, theirs] of [
      ["rings", "sunburst"],
      ["chords", "chord"],
    ] as const) {
      h.setLayout(ours);
      expect(fake.live()).toHaveLength(1);
      expect(fake.live()[0]!.opts.options?.layout).toBe(theirs);
      expect(fake.live()[0]!.opts.current).toBe(g.slugOf.get(target));
    }
    h.destroy();
  });

  it("sets the theme through the CSSOM, and destroy removes its markup and variables", () => {
    const el = document.createElement("div");
    el.style.setProperty("--keep", "1");
    const fake = fakeGraph();
    const h = mountFocusedFloor(el, example(), floor, {
      graph: fake.graph,
      layout: "chords",
      selected: null,
      theme: { "--floors-background": "#ffffff", "--floors-ink": "#1d2733" },
      onSelect() {},
    });
    expect(el.style.getPropertyValue("--light")).toBe("#ffffff");
    expect(el.children.length).toBeGreaterThan(0);
    h.destroy();
    expect(el.children.length).toBe(0);
    expect(el.style.getPropertyValue("--light")).toBe("");
    expect(el.style.getPropertyValue("--keep")).toBe("1");
    h.select(null); // a destroyed handle stays inert
    h.setLayout("rings");
    expect(fake.live()).toHaveLength(0);
  });
});
