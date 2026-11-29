// SPDX-License-Identifier: GPL-3.0-or-later
// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import type { FloorModel, MapNode } from "../src/model";
import {
  defaultCurrent,
  floorGraphData,
  mountFocusedFloor,
  quartzVarsFrom,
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
    expect(defaultCurrent(floorGraphData(m, "nowhere"))).toBe("");
  });
});

describe("defaultCurrent", () => {
  const star = (ids: string[], links: [string, string][]): FloorModel => {
    const m = synthetic(1, 0);
    m.nodes = ids.map((id) => ({ id, kind: "vm", label: id, floor: "f:0" }));
    m.anchors = {};
    m.links = links.map(([from, to]) => ({ from, to, rel: "uses" }));
    return m;
  };

  it("is the node with the most distinct on-floor neighbours, either direction", () => {
    // n:z is linked TO by three; n:a links out twice, once repeated
    const m = star(
      ["n:a", "n:b", "n:c", "n:z"],
      [
        ["n:a", "n:b"],
        ["n:a", "n:b"],
        ["n:a", "n:c"],
        ["n:b", "n:z"],
        ["n:c", "n:z"],
        ["n:a", "n:z"],
      ],
    );
    // a: b,c,z (3); z: b,c,a (3); tie broken by the smaller id
    const g = floorGraphData(m, "f:0");
    expect(g.idOf.get(defaultCurrent(g))).toBe("n:a");
    m.links.push({ from: "n:z", to: "n:z", rel: "uses" }); // a self-link is no neighbour
    m.nodes.push({ id: "n:y", kind: "vm", label: "y", floor: "f:0" });
    m.links.push({ from: "n:y", to: "n:z", rel: "uses" });
    const h = floorGraphData(m, "f:0");
    expect(h.idOf.get(defaultCurrent(h))).toBe("n:z");
  });

  it("breaks ties by id, not by array order", () => {
    const m = star(["n:q", "n:p"], []);
    const g = floorGraphData(m, "f:0");
    expect(g.idOf.get(defaultCurrent(g))).toBe("n:p");
    m.nodes.reverse();
    const h = floorGraphData(m, "f:0");
    expect(h.idOf.get(defaultCurrent(h))).toBe("n:p");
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

/** The graph draws after a microtask; wait for it. */
const settle = () => new Promise((r) => setTimeout(r, 0));
/** The current note's slug: the ring's wedges carry data-slug; the hierarchical views only an href. */
const currentSlugs = (el: HTMLElement) =>
  [...el.querySelectorAll("a.chord-graph-wedge.current")].map(
    (x) => x.getAttribute("data-slug") ?? (x.getAttribute("href") ?? "").replace(/^\//, ""),
  );
const here = (el: HTMLElement) =>
  el.querySelector(".chord-graph-view")?.getAttribute("data-here") ?? null;

describe("mountFocusedFloor", () => {
  const floor = "f:platform";

  it("draws every node of the floor, and opening one selects that node", async () => {
    const m = example();
    const g = floorGraphData(m, floor);
    const el = document.createElement("div");
    document.body.append(el);
    const seen: string[] = [];
    const h = mountFocusedFloor(el, m, floor, {
      layout: "chords",
      selected: null,
      onSelect: (id) => seen.push(id),
    });
    await settle();
    const wedges = [...el.querySelectorAll<SVGElement>("[data-slug]")];
    expect(wedges.map((w) => w.getAttribute("data-slug")).sort()).toEqual(
      Object.keys(g.data).sort(),
    );
    const want: string[] = [];
    for (const w of wedges) {
      want.push(g.idOf.get(w.getAttribute("data-slug")!)!);
      w.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
    }
    expect(seen).toEqual(want);
    expect(new Set(seen).size).toBe(g.slugOf.size);
    h.destroy();
    el.remove();
  });

  it("follows the shared selection, pinning only a node on this floor", async () => {
    const m = example();
    const g = floorGraphData(m, floor);
    const el = document.createElement("div");
    const h = mountFocusedFloor(el, m, floor, { layout: "chords", selected: null, onSelect() {} });
    await settle();
    const fallback = defaultCurrent(g);
    expect(currentSlugs(el)).toEqual([fallback]);
    expect(here(el)).toBe("hidden");

    const target = [...g.slugOf.keys()].find((id) => g.slugOf.get(id) !== fallback)!;
    h.select(target);
    await settle();
    expect(currentSlugs(el)).toEqual([g.slugOf.get(target)]);
    expect(here(el)).not.toBe("hidden");

    const other = m.nodes.find((x) => x.floor !== floor)!.id;
    h.select(other);
    await settle();
    expect(currentSlugs(el)).toEqual([fallback]);
    expect(here(el)).toBe("hidden");

    h.select(target);
    h.select(null);
    await settle();
    expect(currentSlugs(el)).toEqual([fallback]);
    h.destroy();
  });

  it("offers no layout switch of its own, and re-mounts on setLayout keeping the current", async () => {
    const m = example();
    const g = floorGraphData(m, floor);
    const el = document.createElement("div");
    const target = [...g.slugOf.keys()][3]!;
    const h = mountFocusedFloor(el, m, floor, {
      layout: "bubbles",
      selected: target,
      onSelect() {},
    });
    await settle();
    const view = () => el.querySelector(".chord-graph-view")!.getAttribute("data-layout");
    const cfg = () =>
      JSON.parse(el.querySelector(".chord-graph")!.getAttribute("data-cfg")!) as {
        layouts: string[];
      };
    expect(view()).toBe("balloon");
    expect(cfg().layouts.length).toBeLessThanOrEqual(1);
    for (const [ours, theirs] of [
      ["rings", "sunburst"],
      ["chords", "chord"],
    ] as const) {
      h.setLayout(ours);
      await settle();
      expect(el.querySelectorAll(".chord-graph").length).toBe(1);
      expect(view()).toBe(theirs);
      expect(currentSlugs(el)).toEqual([g.slugOf.get(target)]);
    }
    h.destroy();
  });

  it("keeps every hostile-labelled node through the graph's own slug handling", async () => {
    const m = synthetic(3, 30);
    for (const f of m.floors) {
      const g = floorGraphData(m, f.id);
      const el = document.createElement("div");
      const h = mountFocusedFloor(el, m, f.id, { layout: "chords", selected: null, onSelect() {} });
      await settle();
      const drawn = [...el.querySelectorAll("[data-slug]")].map((x) => x.getAttribute("data-slug"));
      expect(drawn.sort()).toEqual(Object.keys(g.data).sort());
      h.destroy();
    }
  });

  it("sets the theme through the CSSOM, and destroy removes its markup and variables", async () => {
    const el = document.createElement("div");
    el.style.setProperty("--keep", "1");
    const h = mountFocusedFloor(el, example(), floor, {
      layout: "chords",
      selected: null,
      theme: { "--floors-background": "#ffffff", "--floors-ink": "#1d2733" },
      onSelect() {},
    });
    await settle();
    expect(el.style.getPropertyValue("--light")).toBe("#ffffff");
    expect(el.children.length).toBeGreaterThan(0);
    h.destroy();
    expect(el.children.length).toBe(0);
    expect(el.style.getPropertyValue("--light")).toBe("");
    expect(el.style.getPropertyValue("--keep")).toBe("1");
    h.select(null); // a destroyed handle stays inert
    h.setLayout("rings");
    expect(el.children.length).toBe(0);
  });

  it("mounts an empty floor without throwing", () => {
    const el = document.createElement("div");
    const h = mountFocusedFloor(el, example(), "nowhere", {
      layout: "rings",
      selected: null,
      onSelect() {},
    });
    h.destroy();
    expect(el.children.length).toBe(0);
  });
});
