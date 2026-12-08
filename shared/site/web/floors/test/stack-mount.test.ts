// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The solid view joined (ADR-122 Amendments 1 and 2), with a fake renderer:
// WebGL is not in happy-dom, and every word and hit target is DOM, which is
// what is tested here. The renderer's own batching is tested in
// stack-batches, the camera's arithmetic in stack-camera-step.
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  BLOCK_HEIGHT,
  FloorsWebGLUnavailable,
  type P3,
  type Picked,
  type Renderer,
  type Scene,
  type Paint,
  type ShapeName,
  type StackCamera,
} from "../src/stack/contract";
import {
  PRIORITY,
  clickSelects,
  mount,
  nodePriority,
  regionPriority,
  sceneFor,
  stringsFor,
  type StackOptions,
} from "../src/stack/mount";
import { placeLabels } from "../src/stack/labels-grid";
import type { FocusGraph } from "../src/stack/focus-graph";
import {
  cameraPose,
  orthoFrustum,
  projectOrtho,
  rectCorners,
  stackBounds,
} from "../src/stack/batches";

type XY = { x: number; y: number };
import { groupTree } from "../src/stack/group-tree";
import { FOLD_ALIKE } from "../src/stack/collapse";
import { turnedBox } from "../src/stack/edge-label";
import { parseModel } from "../src/model";
import { DEFAULT_MERGE, mergeLayers } from "../src/stack/l2merge";
import { portPath } from "../src/faceplate";
import { exampleDoc } from "./fixture";
import { inventory, withoutNodes } from "./inventory";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const W = 1200;
const H = 800;

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => W });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => H,
  });
});

interface Fake extends Renderer {
  scenes: Scene[];
  paints: Paint[];
  cameras: StackCamera[];
  renders: number;
  destroys: number;
  /** What `pick` answers, per point; null everywhere when unset. */
  picks?: (x: number, y: number) => Picked | null;
  picked: Array<[number, number]>;
}

/**
 * An orthographic projection anyone can check by hand: x → right, y → up, z →
 * down the page a little, at 30 px a unit. With `fit`, the scale is set so the
 * widest slab's left rim lands 5 px inside the stage, whatever the fixture's sizes.
 */
/** `zooms`: the projection scales with the last camera's zoom, as an orthographic camera's does. */
function fake(fit = false, zooms = false): Fake {
  let px = 30;
  const f: Fake = {
    scenes: [],
    paints: [],
    cameras: [],
    renders: 0,
    destroys: 0,
    picked: [],
    pick: (x, y) => {
      f.picked.push([x, y]);
      return f.picks?.(x, y) ?? null;
    },
    setScene: (s) => {
      f.scenes.push(s);
      if (fit) px = (W / 2 - 5) / Math.max(...s.floors.map((x) => x.width / 2));
    },
    paint: (p) => void f.paints.push(p),
    setCamera: (c) => void f.cameras.push(c),
    setTheme: () => {},
    resize: () => {},
    project: (p: P3) => {
      const z = zooms ? (f.cameras.at(-1)?.zoom ?? 1) : 1;
      return { x: W / 2 + p[0] * px * z, y: H / 2 + (-p[1] * px + p[2] * 8) * z };
    },
    solidHeight: (_s, scale) => 0.6 * scale,
    render: () => void f.renders++,
    destroy: () => void f.destroys++,
  };
  return f;
}

const frame = () => new Promise<void>((r) => requestAnimationFrame(() => r()));
let root: HTMLElement;
let views: { destroy(): void }[] = [];

/** The inventory estate as the producer wrote it (JSON, as a host passes it). */
const inventoryDoc = (): unknown =>
  JSON.parse(
    readFileSync(
      resolve(
        process.cwd(),
        "../../../kb/tests/fixtures/floor-inventory/expected/floor_model.json",
      ),
      "utf8",
    ),
  );

/**
 * Mount a view on a fake renderer. Crowded rooms are not folded at Home here
 * (`foldAlike: 0`) unless `opts` says otherwise: these tests hold the grid
 * rule (B11) and the overlay on every node; the fold has its own tests.
 */
/**
 * A fake that projects as the WebGL renderer does (its pose and frustum, for
 * the last camera), for what depends on where things land on a real stage.
 */
function ortho(w: number, h: number): Fake {
  const f = fake();
  let bounds = { centre: [0, 0, 0] as P3, radius: 6 };
  f.setScene = (s) => {
    f.scenes.push(s);
    bounds = stackBounds(s);
  };
  f.project = (p: P3) => {
    const c = f.cameras.at(-1);
    if (!c) return null;
    return projectOrtho(p, cameraPose(c, bounds), orthoFrustum(bounds.radius, c.zoom, w, h), w, h);
  };
  return f;
}

function open(opts: StackOptions = {}, doc: unknown = exampleDoc(), fit = false, zooms = false) {
  root = document.createElement("div");
  document.body.append(root);
  const r = fake(fit, zooms);
  const v = mount(root, doc, { renderer: () => r, locale: "es", foldAlike: 0, ...opts });
  views.push(v);
  return { v, r };
}

afterEach(() => {
  views.forEach((v) => v.destroy());
  views = [];
  document.body.textContent = "";
  try {
    localStorage.clear();
  } catch {
    /* no storage */
  }
});

const nodeButtons = () => [...root.querySelectorAll<HTMLButtonElement>(".mae-floors3d-node")];
const shown = () => nodeButtons().filter((b) => !b.hidden);
const button = (id: string) => nodeButtons().find((b) => b.dataset.id === id)!;
const canvasOf = () => root.querySelector("canvas")!;
/** The keyboard's double-click (WCAG 2.1.1). */
const shiftEnter = (e: Element, more: KeyboardEventInit = {}) =>
  e.dispatchEvent(
    new KeyboardEvent("keydown", { key: "Enter", shiftKey: true, bubbles: true, ...more }),
  );
const viewOf = () => root.querySelector(".mae-floors3d")!;
/** A label's box as the mount sizes it in happy-dom (no canvas text metrics: 6.8 px a character). */
/** A label's box on screen: a region's label turned along its block's edge covers its turned box. */
const boxOf = (e: HTMLElement) => {
  const turn = /rotate\((-?[\d.e+-]+)rad\)/.exec(e.style.transform)?.[1];
  return turnedBox(
    parseFloat(e.style.left),
    parseFloat(e.style.top),
    (e.textContent ?? "").length * 6.8 + 16,
    16,
    turn === undefined ? 0 : Number(turn),
  );
};
const overlap = (a: ReturnType<typeof boxOf>, b: ReturnType<typeof boxOf>) =>
  a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

describe("the solid view's overlay", () => {
  // A selector re-finds a region's label by its floor and its region, plain
  // strings: an accessibility tool could not re-find one keyed by a NUL,
  // which CSS reads as U+FFFD.
  it("re-finds every region label by its floor and region, with no control character", async () => {
    const quote = (v: string) => `"${v.replace(/["\\]/g, "\\$&")}"`;
    for (const doc of [exampleDoc(), inventoryDoc()]) {
      open({}, doc);
      await frame();
      const labels = [...root.querySelectorAll<HTMLElement>(".mae-floors3d-region")];
      expect(labels.length).toBeGreaterThan(3);
      for (const e of [...root.querySelectorAll<HTMLElement>("*")])
        for (const a of e.getAttributeNames().filter((n) => n.startsWith("data-")))
          // eslint-disable-next-line no-control-regex
          expect(/[\u0000-\u001f\u007f]/.test(e.getAttribute(a)!), `${a} on ${e.className}`).toBe(
            false,
          );
      for (const e of labels) {
        const { floor, region } = e.dataset;
        expect(floor && region, e.textContent ?? "").toBeTruthy();
        const found = root.querySelectorAll(
          `.mae-floors3d-region[data-floor=${quote(floor!)}][data-region=${quote(region!)}]`,
        );
        expect([...found]).toEqual([e]);
      }
      views.forEach((x) => x.destroy());
      views = [];
    }
  });

  // B10: the port links between two nodes are one link, marked ×N. Oracles
  // from the inventory seeds: the branch router to the core stack (2: its LAG
  // and SVI; its cable lands on a member, E8), and two links each from the
  // cabling seeds' switch pair. host-1's bond is on two members: two links.
  it("marks a link standing for several port links with its count, decoration only", async () => {
    const { v } = open({}, inventoryDoc());
    await frame();
    const counts = () =>
      [...root.querySelectorAll<HTMLElement>(".mae-floors3d-count")].map((e) => e.textContent);
    const all = counts();
    expect(all.length).toBeGreaterThanOrEqual(2);
    expect(all).not.toContain("×3"); // rt:branch–stk:core, before its cable went to its member
    expect(all).toContain("×2");
    expect(all.every((t) => /^×[2-9]\d*$/.test(t ?? ""))).toBe(true);
    for (const e of root.querySelectorAll<HTMLElement>(".mae-floors3d-count")) {
      expect(e.getAttribute("aria-hidden")).toBe("true");
      expect(e.tagName).toBe("SPAN");
    }
    const shown = () =>
      [...root.querySelectorAll<HTMLElement>(".mae-floors3d-count")].filter((e) => !e.hidden)
        .length;
    expect(shown()).toBeGreaterThan(0);
    // the organisation floor holds neither end of any of them
    v.focus("layer:organisation");
    await frame();
    expect(shown()).toBe(0);
    v.focus(null);
    await frame();
    expect(shown()).toBeGreaterThan(0);
  });

  it("folds data link into network by default; merge: null keeps every floor", async () => {
    const floors = (opts: StackOptions) => {
      const { r } = open(opts, inventoryDoc());
      return r.scenes.at(-1)!.floors.map((f) => f.id);
    };
    const all = parseModel(inventoryDoc()).floors.map((f) => f.id);
    expect(floors({})).toEqual(all.filter((f) => f !== "layer:datalink"));
    expect(floors({ merge: null })).toEqual(all);
  });

  it("has a named target for every element: a leaf's button or its region's label", async () => {
    for (const doc of [exampleDoc(), inventoryDoc()]) {
      // what the view draws: data link folded into network by default
      const m = mergeLayers(parseModel(doc), DEFAULT_MERGE);
      open({}, doc);
      await frame();
      const leaves = nodeButtons().map((b) => b.dataset.id!);
      const regions = [
        ...root.querySelectorAll<HTMLButtonElement>(
          'button.mae-floors3d-region[data-role="region"]',
        ),
      ].map((b) => b.dataset.id!);
      // a leaf button per leaf, no element twice
      expect(new Set(leaves).size).toBe(leaves.length);
      expect(leaves.filter((id) => regions.includes(id))).toEqual([]);
      expect([...new Set([...leaves, ...regions])].sort()).toEqual(m.nodes.map((n) => n.id).sort());
      for (const b of nodeButtons()) {
        const n = m.nodes.find((x) => x.id === b.dataset.id)!;
        expect(b.dataset.floor).toBe(n.floor);
        expect(b.getAttribute("aria-label")).toContain(n.label);
      }
      views.forEach((x) => x.destroy());
      views = [];
    }
  });

  it("keeps every drawn node's hit target whatever the selection (B6)", async () => {
    const { v } = open();
    await frame();
    const before = shown().map((b) => b.dataset.id);
    expect(before.length).toBe(nodeButtons().length);
    v.select("m:svc-web");
    await frame();
    expect(shown().map((b) => b.dataset.id)).toEqual(before);
  });

  it("with A selected, one click on B selects B: one onSelect(B), no onSelect(null) first", async () => {
    const onSelect = vi.fn();
    const { v, r } = open({ onSelect });
    await frame();
    const [a, b] = nodeButtons().map((x) => x.dataset.id!);
    v.select(a!);
    await frame();
    onSelect.mockClear();
    button(b!).click();
    expect(onSelect.mock.calls).toEqual([[b]]);
    expect(r.paints.at(-1)!.roles.get(b!)).toBe("selected");
    await frame();
    expect(button(b!).dataset.selected).toBe("true");
    expect(button(a!).dataset.selected).toBe("false");
    // clicking the selection clears it; clicking empty space clears too
    onSelect.mockClear();
    button(b!).click();
    expect(onSelect.mock.calls).toEqual([[null]]);
    button(a!).click();
    canvasOf().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(onSelect.mock.calls).toEqual([[null], [a], [null]]);
  });

  it("a click on the canvas selects what the renderer picks there, wherever on the solid", async () => {
    const onSelect = vi.fn();
    const { v, r } = open({ onSelect });
    await frame();
    const [a, b] = nodeButtons().map((x) => x.dataset.id!);
    // a point far from any target's circle: the renderer says B is drawn there
    r.picks = (x, y) => (x === 7 && y === 9 ? { id: b!, on: "node" } : null);
    const at = (x: number, y: number, more: MouseEventInit = {}) =>
      canvasOf().dispatchEvent(
        new MouseEvent("click", { bubbles: true, detail: 1, clientX: x, clientY: y, ...more }),
      );
    at(7, 9);
    expect(r.picked.at(-1)).toEqual([7, 9]);
    expect(onSelect.mock.calls).toEqual([[b]]);
    // the selection again clears it, as a target's click does
    at(7, 9);
    expect(onSelect.mock.calls).toEqual([[b], [null]]);
    // a double click's second click selects nothing, and centres on what it hits
    const centred = vi.spyOn(v, "centreOn");
    v.select(a!);
    onSelect.mockClear();
    at(7, 9, { detail: 2 });
    canvasOf().dispatchEvent(new MouseEvent("dblclick", { bubbles: true, clientX: 7, clientY: 9 }));
    expect(onSelect).not.toHaveBeenCalled();
    expect(centred).toHaveBeenCalledWith(b);
    // nothing drawn there: the selection clears
    at(400, 400);
    expect(onSelect.mock.calls).toEqual([[null]]);
  });

  it("leaves the pointer to the canvas: the node targets are for the keyboard", () => {
    const css = readFileSync(resolve(process.cwd(), "src/stack/floors3d.css"), "utf8");
    const rule = /\.mae-floors3d-node \{([^}]*)\}/.exec(css)![1]!;
    expect(rule).toMatch(/pointer-events:\s*none/);
  });

  it("colours the selection's links, keeps the rest drawn, and never draws containment", async () => {
    const { v, r } = open({}, inventoryDoc());
    const atRest = r.paints.at(-1)!.links;
    expect(atRest.length).toBeGreaterThan(0);
    expect(atRest.every((l) => l.style === "rest")).toBe(true);
    const id = "sw:s1";
    v.select(id);
    const p = r.paints.at(-1)!;
    expect(p.links.length).toBe(atRest.length);
    for (const l of p.links)
      expect(l.style, `${l.from}-${l.to}`).toBe(
        l.from === id || l.to === id ? "selected" : l.style === "selected" ? "selected" : "rest",
      );
    expect(p.links.some((l) => l.style === "selected")).toBe(true);
    // containment: no drawn link joins a region and anything inside it, at any depth
    const m = inventory();
    const trees = groupTree(m);
    const inside = new Map<string, Set<string>>();
    const walk = (reg: (typeof trees)[number]["regions"][number], outer: string[]) => {
      const here = reg.role === "region" ? [...outer, reg.id] : outer;
      for (const x of [...reg.members, ...reg.children.map((c) => c.id)])
        inside.set(x, new Set([...(inside.get(x) ?? []), ...here.filter((o) => o !== x)]));
      reg.children.forEach((c) => walk(c, here));
    };
    trees.forEach((t) => [...t.regions, ...t.unplaced].forEach((x) => walk(x, [])));
    for (const l of p.links) {
      expect(inside.get(l.from)?.has(l.to) ?? false, `${l.from} in ${l.to}`).toBe(false);
      expect(inside.get(l.to)?.has(l.from) ?? false, `${l.to} in ${l.from}`).toBe(false);
    }
  });

  it("never shows two overlapping labels", async () => {
    for (const doc of [exampleDoc(), inventoryDoc()]) {
      open({}, doc);
      await frame();
      const boxes = [
        ...root.querySelectorAll<HTMLElement>(".mae-floors3d-label, .mae-floors3d-region"),
      ]
        .filter((l) => !l.hidden)
        .map(boxOf);
      expect(boxes.length).toBeGreaterThan(0);
      for (let i = 0; i < boxes.length; i++)
        for (let j = i + 1; j < boxes.length; j++)
          expect(overlap(boxes[i]!, boxes[j]!)).toBe(false);
      views.forEach((x) => x.destroy());
      views = [];
    }
  });

  it("shows every floor's name at Home on a real stage, over a node's target if it must", async () => {
    // the names yield to nothing but the screen's edge (Amendment 4: no floor
    // label is lost); on the front edge alone they lost to the dense floors'
    // targets: Services at 1366 px, four of five at 600
    const size = (v: number) => ({ configurable: true, get: () => v });
    try {
      for (const [w, h] of [
        [1366, 768],
        [900, 600],
        [600, 500],
      ] as const) {
        Object.defineProperty(HTMLElement.prototype, "clientWidth", size(w));
        Object.defineProperty(HTMLElement.prototype, "clientHeight", size(h));
        root = document.createElement("div");
        document.body.append(root);
        const r = ortho(w, h);
        views.push(mount(root, inventoryDoc(), { renderer: () => r, locale: "es" }));
        await frame();
        const ls = [...root.querySelectorAll<HTMLButtonElement>(".mae-floors3d-layer")];
        expect(ls.length).toBe(5);
        expect(
          ls.filter((b) => b.hidden).map((b) => b.dataset.floor),
          `${w}x${h}`,
        ).toEqual([]);
        views.forEach((x) => x.destroy());
        views = [];
        document.body.textContent = "";
      }
    } finally {
      Object.defineProperty(HTMLElement.prototype, "clientWidth", size(W));
      Object.defineProperty(HTMLElement.prototype, "clientHeight", size(H));
    }
  });

  it("writes a layer label on each slab along its edge, under either controls; a click focuses its floor", async () => {
    for (const controls of ["own", "host"] as const) {
      const onFocus = vi.fn();
      const { r } = open({ controls, onFocus }, inventoryDoc(), true);
      await frame();
      const scene = r.scenes[0]!;
      const layers = [...root.querySelectorAll<HTMLButtonElement>(".mae-floors3d-layer")];
      expect(layers.map((b) => b.dataset.floor)).toEqual(scene.floors.map((f) => f.id));
      let on = 0;
      for (const f of scene.floors) {
        const b = layers.find((x) => x.dataset.floor === f.id)!;
        expect(b.textContent).toBe(f.label);
        if (b.hidden) continue;
        on++;
        // on its slab's edge, not beside the stack ("way detached", the
        // owner, 2026-12-07): the label runs along one edge of the slab's
        // projected top face, within its ends, and either sits on the face
        // (its bottom-left corner inside, a few px from the edge) or hangs
        // from the edge (its top-left corner on it)
        const face = (
          [
            [-1, -1],
            [1, -1],
            [1, 1],
            [-1, 1],
          ] as const
        ).map(([sx, sz]) => r.project([(sx * f.width) / 2, f.y + 0.35, (sz * f.depth) / 2])!);
        const angle = Number(/rotate\((-?[\d.e-]+)rad\)/.exec(b.style.transform)?.[1] ?? 0);
        const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
        const top = { x: parseFloat(b.style.left), y: parseFloat(b.style.top) };
        const bottom = { x: top.x - 16 * sin, y: top.y + 16 * cos };
        const cross = (a: XY, c: XY, p: XY) =>
          (c.x - a.x) * (p.y - a.y) - (c.y - a.y) * (p.x - a.x);
        const onFace = (p: XY) => {
          const sides = face.map((a, k) => cross(a, face[(k + 1) % 4]!, p));
          return sides.every((v) => v > 0) || sides.every((v) => v < 0);
        };
        const fromEdge = (p: XY) =>
          Math.min(
            ...face.map((a, k) => {
              const c = face[(k + 1) % 4]!;
              const len = Math.hypot(c.x - a.x, c.y - a.y);
              const along = Math.abs(((c.x - a.x) * sin - (c.y - a.y) * cos) / len) < 1e-6;
              const t = ((p.x - a.x) * (c.x - a.x) + (p.y - a.y) * (c.y - a.y)) / len ** 2;
              return along && t >= 0 && t <= 1 ? Math.abs(cross(a, c, p)) / len : Infinity;
            }),
          );
        const sits = onFace(bottom) && fromEdge(bottom) <= 5;
        const hangs = !onFace(bottom) && fromEdge(top) < 1e-6;
        expect(sits || hangs, `${f.id}'s label is not on its slab's edge`).toBe(true);
      }
      // every floor's name, over a node's target if it must (Amendment 4)
      expect(on).toBe(scene.floors.length);
      const second = layers.find((x) => !x.hidden && x !== layers.find((y) => !y.hidden))!;
      second.click();
      expect(onFocus).toHaveBeenLastCalledWith(second.dataset.floor);
      second.click();
      expect(onFocus).toHaveBeenLastCalledWith(null);
      views.forEach((x) => x.destroy());
      views = [];
    }
  });

  it("has no layout switch and no floor list; Reset view only with its own controls", () => {
    open();
    expect(root.querySelectorAll('[role="radiogroup"], [role="radio"]').length).toBe(0);
    expect(root.querySelector(".mae-floors3d-reset")?.textContent).toBe("Restablecer vista");
    views.forEach((x) => x.destroy());
    views = [];
    open({ controls: "host" });
    expect(root.querySelectorAll('[role="radiogroup"], [role="radio"]').length).toBe(0);
    expect(root.querySelector(".mae-floors3d-reset")).toBeNull();
  });

  it("deselects on Escape and walks the floors with PageUp", async () => {
    const onSelect = vi.fn();
    const onFocus = vi.fn();
    const { v } = open({ onSelect, onFocus });
    v.select("m:svc-web");
    viewOf().dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(onSelect).toHaveBeenLastCalledWith(null);
    viewOf().dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }));
    const lowest = (exampleDoc() as { floors: { id: string; order: number }[] }).floors.sort(
      (a, b) => a.order - b.order,
    )[0]!.id;
    expect(onFocus).toHaveBeenLastCalledWith(lowest);
  });

  it("throws FloorsWebGLUnavailable and leaves the host untouched without WebGL", () => {
    const host = document.createElement("div");
    expect(() =>
      mount(host, exampleDoc(), {
        renderer: () => {
          throw new FloorsWebGLUnavailable();
        },
      }),
    ).toThrow(FloorsWebGLUnavailable);
    expect(host.childElementCount).toBe(0);
  });

  it("pins «Estás aquí» on the page's element, and hides it on request", async () => {
    const { v } = open({ here: ["m:svc-web"] });
    await frame();
    expect(root.textContent).toContain("Estás aquí");
    v.showHere(false);
    await frame();
    const pins = [...root.querySelectorAll<HTMLElement>("[data-floors-here]")].filter(
      (e) => e.closest("[hidden]") === null,
    );
    expect(pins.length).toBe(0);
  });

  it("hides the pin's switch while nothing is here", () => {
    const { v } = open({ here: [] });
    const toggle = () => root.querySelector<HTMLElement>("[data-floors-here-toggle]")!;
    expect(toggle().hidden).toBe(true);
    v.setHere(["m:svc-web"]);
    expect(toggle().hidden).toBe(false);
    v.setHere(null);
    expect(toggle().hidden).toBe(true);
  });

  it("draws a selected document's tie lines toward the host's anchor", async () => {
    const doc = exampleDoc() as { tie_links: { src: string; dst: string }[] };
    const docId = doc.tie_links[0]!.src;
    const { v } = open({ controls: "host", anchorFor: () => new DOMRect(0, 100, 40, 20) });
    v.select(docId);
    await frame();
    const lines = root.querySelectorAll(".mae-floors3d-tie");
    expect(lines.length).toBeGreaterThan(0);
    for (const l of lines) expect(Number(l.getAttribute("x1"))).toBeLessThanOrEqual(40);
  });
});

describe("one click (pure)", () => {
  it("selects another element, clears the selected one, and ignores a double-click's second", () => {
    expect(clickSelects("b", "a", 1)).toBe("b");
    expect(clickSelects("b", null, 1)).toBe("b");
    expect(clickSelects("b", "b", 1)).toBeNull();
    // Enter on a focused button reports detail 0: one activation
    expect(clickSelects("b", "a", 0)).toBe("b");
    for (const d of [2, 3]) {
      expect(clickSelects("b", "b", d)).toBeUndefined();
      expect(clickSelects("b", "a", d)).toBeUndefined();
    }
  });
});

describe("the scene", () => {
  it("centres every slab and stands every leaf on its slab, inside its region", () => {
    const m = inventory();
    const sc = sceneFor(m);
    expect(sc.floors.map((f) => f.id)).toEqual(
      [...m.floors].sort((a, b) => a.order - b.order).map((f) => f.id),
    );
    const floor = new Map(sc.floors.map((f) => [f.id, f]));
    for (const n of sc.nodes) {
      const f = floor.get(n.floor)!;
      expect(Math.abs(n.base[0])).toBeLessThan(f.width / 2);
      expect(Math.abs(n.base[2])).toBeLessThan(f.depth / 2);
      expect(n.base[1]).toBeCloseTo(f.y + 0.35, 9);
    }
    for (const r of sc.regions) {
      const f = floor.get(r.floor)!;
      expect(r.x).toBeGreaterThanOrEqual(-f.width / 2);
      expect(r.x + r.w).toBeLessThanOrEqual(f.width / 2 + 1e-9);
      expect(r.z).toBeGreaterThanOrEqual(-f.depth / 2);
      expect(r.z + r.d).toBeLessThanOrEqual(f.depth / 2 + 1e-9);
    }
    // a region's members stand inside its rectangle
    const trees = groupTree(m);
    const node = new Map(sc.nodes.map((n) => [n.id, n]));
    for (const t of trees)
      for (const top of [...t.regions, ...t.unplaced]) {
        const walk = (reg: typeof top) => {
          const rect = sc.regions.find((x) => x.floor === t.floor && x.key === reg.key)!;
          for (const id of reg.members) {
            const b = node.get(id)!.base;
            expect(b[0]).toBeGreaterThan(rect.x);
            expect(b[0]).toBeLessThan(rect.x + rect.w);
            expect(b[2]).toBeGreaterThan(rect.z);
            expect(b[2]).toBeLessThan(rect.z + rect.d);
          }
          reg.children.forEach(walk);
        };
        walk(top);
      }
    // a link to a region ends at the region's centre
    for (const [id, e] of sc.regionEnds) {
      const rect = sc.regions.find((x) => x.role === "region" && x.id === id)!;
      expect(e.base[0]).toBeCloseTo(rect.x + rect.w / 2, 9);
      expect(e.base[2]).toBeCloseTo(rect.z + rect.d / 2, 9);
    }
  });
});

describe("the camera (B6)", () => {
  const pointer = (type: string, x: number, y: number, init: PointerEventInit = {}) =>
    canvasOf().dispatchEvent(
      new PointerEvent(type, { clientX: x, clientY: y, bubbles: true, pointerId: 1, ...init }),
    );

  it("a left-drag orbits and does not select; a plain click clears", () => {
    const onSelect = vi.fn();
    const onCamera = vi.fn();
    const { v, r } = open({ onSelect, onCamera });
    v.select("m:svc-web");
    const before = r.cameras.at(-1)!;
    pointer("pointerdown", 100, 100);
    pointer("pointermove", 160, 130);
    expect(onCamera).not.toHaveBeenCalled(); // a drag's moves do not settle
    pointer("pointerup", 160, 130);
    canvasOf().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(onSelect).toHaveBeenLastCalledWith("m:svc-web");
    const after = r.cameras.at(-1)!;
    expect(after.yaw).not.toBe(before.yaw);
    expect(after.zoom).toBe(before.zoom);
    // it orbited and did not pan: the pivot moved, if at all, along the new
    // view direction only, so it stays at the same pixel
    const fwd = cameraPose(after, { centre: [0, 0, 0], radius: 1 }).forward;
    const d = after.target.map((x, i) => x - before.target[i]!);
    const along = d[0]! * fwd[0] + d[1]! * fwd[1] + d[2]! * fwd[2];
    d.forEach((x, i) => expect(x - along * fwd[i]!).toBeCloseTo(0, 9));
    expect(onCamera).toHaveBeenCalledTimes(1);
    pointer("pointerdown", 100, 100);
    pointer("pointerup", 101, 100);
    canvasOf().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(onSelect).toHaveBeenLastCalledWith(null);
  });

  it("a right-drag pans and keeps the angles; the context menu is not shown", () => {
    const { r } = open();
    const before = r.cameras.at(-1)!;
    pointer("pointerdown", 300, 300, { button: 2 });
    pointer("pointermove", 360, 340, { button: 2 });
    pointer("pointerup", 360, 340, { button: 2 });
    const after = r.cameras.at(-1)!;
    expect([after.yaw, after.tilt, after.zoom]).toEqual([before.yaw, before.tilt, before.zoom]);
    expect(after.target).not.toEqual(before.target);
    const menu = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    canvasOf().dispatchEvent(menu);
    expect(menu.defaultPrevented).toBe(true);
  });

  it("the wheel zooms, toward the pointer, and settles", () => {
    const onCamera = vi.fn();
    const { r } = open({ onCamera });
    const before = r.cameras.at(-1)!;
    const stage = root.querySelector(".mae-floors3d-stage")!;
    const wheel = new WheelEvent("wheel", { deltaY: -100, bubbles: true, cancelable: true });
    // happy-dom's WheelEvent carries no pointer position; a browser's does
    Object.defineProperty(wheel, "clientX", { value: 900 });
    Object.defineProperty(wheel, "clientY", { value: 200 });
    stage.dispatchEvent(wheel);
    const centred = new WheelEvent("wheel", { deltaY: 100, bubbles: true, cancelable: true });
    stage.dispatchEvent(centred);
    // without a position it zooms about the centre: the target stays
    expect(r.cameras.at(-1)!.zoom).toBeCloseTo(before.zoom, 9);
    expect(wheel.defaultPrevented).toBe(true);
    const after = r.cameras.at(-2)!;
    expect(after.zoom).toBeCloseTo(before.zoom * 1.25, 9);
    expect(after.target).not.toEqual(before.target); // off-centre: the target follows the pointer
    for (let i = 0; i < 3; i++)
      expect(r.cameras.at(-1)!.target[i]).toBeCloseTo(after.target[i]!, 9);
    expect(onCamera).toHaveBeenCalledTimes(2);
  });

  it("the camera's keys work while the canvas has focus, and only then", () => {
    const { r } = open();
    const canvas = canvasOf();
    expect(canvas.tabIndex).toBe(0);
    const key = (el: Element, k: string, shift = false) => {
      const e = new KeyboardEvent("keydown", {
        key: k,
        shiftKey: shift,
        bubbles: true,
        cancelable: true,
      });
      el.dispatchEvent(e);
      return e.defaultPrevented;
    };
    const home = r.cameras.at(-1)!.zoom;
    expect(key(canvas, "+")).toBe(true);
    expect(r.cameras.at(-1)!.zoom).toBeCloseTo(home * 1.25);
    expect(key(canvas, "ArrowLeft")).toBe(true);
    expect(r.cameras.at(-1)!.yaw).toBeCloseTo(22);
    const target = r.cameras.at(-1)!.target;
    expect(key(canvas, "ArrowUp", true)).toBe(true);
    expect(r.cameras.at(-1)!.target).not.toEqual(target);
    expect(key(canvas, "Home")).toBe(true);
    // Home is the opening camera, framed at the ISO angles
    expect(r.cameras.at(-1)).toEqual(r.cameras[0]);
    expect(r.cameras[0]).toMatchObject({ yaw: 32, tilt: 66 });
    // the same keys on the view, not the canvas, move nothing
    const n = r.cameras.length;
    expect(key(viewOf(), "+")).toBe(false);
    expect(key(viewOf(), "ArrowLeft")).toBe(false);
    expect(r.cameras.length).toBe(n);
    // a key the camera does not use is let through
    expect(key(canvas, "x")).toBe(false);
  });

  it("frames Home again when the stage resizes, until the reader moves the camera (a)", () => {
    let fire = () => {};
    const RO = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      constructor(cb: ResizeObserverCallback) {
        fire = () => cb([], this as unknown as ResizeObserver);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    const width = (w: number) =>
      Object.defineProperty(HTMLElement.prototype, "clientWidth", {
        configurable: true,
        get: () => w,
      });
    const press = (k: string) =>
      canvasOf().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
    try {
      const { v, r } = open();
      const first = r.cameras.at(-1)!;
      // a host's panel takes half the stage
      width(W / 2);
      fire();
      const half = r.cameras.at(-1)!;
      expect(half).not.toEqual(first);
      // what the resize framed is Home at that size
      press("Home");
      expect(r.cameras.at(-1)).toEqual(half);
      // once the reader moves the camera, a resize keeps it
      press("+");
      const moved = r.cameras.at(-1)!;
      const n = r.cameras.length;
      width(W);
      fire();
      expect(r.cameras.length).toBe(n);
      expect(r.cameras.at(-1)).toEqual(moved);
      // and Home frames again after it
      press("Home");
      expect(r.cameras.at(-1)).toEqual(first);
      // a host's camera counts as moving it too
      v.setCamera({ yaw: 50 });
      const set = r.cameras.at(-1)!;
      width(W / 2);
      fire();
      expect(r.cameras.at(-1)).toEqual(set);
    } finally {
      globalThis.ResizeObserver = RO;
      width(W);
    }
  });

  it("names the canvas and describes its keys, in the locale or the host's words", () => {
    open();
    const c = canvasOf();
    expect(c.getAttribute("aria-label")).toBe(stringsFor("es").canvas);
    const hint = root.querySelector(`#${c.getAttribute("aria-describedby")}`)!;
    expect(hint.textContent).toBe(stringsFor("es").hint);
    views.forEach((x) => x.destroy());
    views = [];
    open({ locale: "en", strings: { canvas: "Plant", hint: " " } });
    expect(canvasOf().getAttribute("aria-label")).toBe("Plant");
    // a blank override keeps the locale's words
    expect(root.querySelector(`#${canvasOf().getAttribute("aria-describedby")}`)!.textContent).toBe(
      stringsFor("en").hint,
    );
  });

  it("clamps a stored camera, a hostile one included, and round-trips onCamera's", () => {
    const onCamera = vi.fn();
    const { v, r } = open({
      camera: { yaw: NaN, tilt: 500, zoom: 1e9, target: ["x", 1, 2] },
      onCamera,
    });
    const c = r.cameras.at(-1)!;
    expect(c.tilt).toBe(90);
    expect(c.zoom).toBe(8);
    expect(c.yaw).toBe(32);
    expect(c.target.every(Number.isFinite)).toBe(true);
    v.setCamera({ yaw: 70, tilt: 40, zoom: 2 });
    const kept = JSON.parse(JSON.stringify(onCamera.mock.calls.at(-1)![0])) as unknown;
    views.forEach((x) => x.destroy());
    views = [];
    const again = open({ camera: kept });
    // the same picture: settling the target onto the stack's plane again is
    // not bitwise idempotent (a last-digit difference), so to 9 digits
    const back = again.r.cameras.at(-1)!;
    const k = kept as typeof back;
    expect({ ...back, target: [] }).toEqual({ ...k, target: [] });
    back.target.forEach((t, i) => expect(t).toBeCloseTo(k.target[i]!, 9));
  });

  it("Reset view and 0 go Home; double-click centres without toggling the selection", async () => {
    const onSelect = vi.fn();
    const { r } = open({ onSelect });
    await frame();
    const id = nodeButtons()[2]!.dataset.id!;
    const b = button(id);
    b.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    b.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 2 }));
    b.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, detail: 2 }));
    expect(onSelect.mock.calls).toEqual([[id]]);
    const centred = r.cameras.at(-1)!;
    expect(centred.target).not.toEqual(r.cameras[0]!.target);
    root.querySelector<HTMLButtonElement>(".mae-floors3d-reset")!.click();
    expect(r.cameras.at(-1)).toEqual(r.cameras[0]);
    b.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, detail: 2 }));
    viewOf().dispatchEvent(new KeyboardEvent("keydown", { key: "0", bubbles: true }));
    expect(r.cameras.at(-1)).toEqual(r.cameras[0]);
  });
});

describe("the solid view's lifecycle", () => {
  it("draws again while the renderer says a fade is running, and stops when it ends", async () => {
    const { v, r } = open();
    await frame();
    let fading = 3;
    const draw = r.render;
    r.render = () => {
      draw();
      return fading-- > 0;
    };
    const before = r.renders;
    v.focus("f:service");
    for (let i = 0; i < 8; i++) await frame();
    // the frame the focus asked for, then one per frame while it fades: 4 in all
    expect(r.renders - before).toBe(4);
  });

  it("is inert after destroy, and destroys its renderer once", async () => {
    const { v, r } = open();
    await frame();
    v.destroy();
    const renders = r.renders;
    v.select("m:svc-web");
    v.setCamera({ yaw: 10 });
    v.highlight(["m:svc-web"]);
    await frame();
    await frame();
    expect(r.renders).toBe(renders);
    v.destroy();
    expect(r.destroys).toBe(1);
    expect(root.childElementCount).toBe(0);
  });

  it("leaves keys typed into a field inside the view alone", () => {
    const onFocus = vi.fn();
    const { v, r } = open({ onFocus });
    const input = document.createElement("input");
    viewOf().append(input);
    v.setCamera({ zoom: 2 });
    for (const key of ["0", "-", "+", "PageUp", "Escape"]) {
      const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
      input.dispatchEvent(e);
      expect(e.defaultPrevented).toBe(false);
    }
    expect(r.cameras.at(-1)!.zoom).toBe(2);
    expect(onFocus).not.toHaveBeenCalled();
  });

  it("without a host graph, focuses the floor in the stack only", async () => {
    const onFocus = vi.fn();
    const { v } = open({ onFocus });
    v.focus("f:service");
    expect(onFocus).toHaveBeenLastCalledWith("f:service");
    expect(root.querySelector<HTMLElement>(".mae-floors3d-focus")!.hidden).toBe(true);
    await frame();
    expect(shown().every((b) => b.dataset.floor === "f:service")).toBe(true);
  });

  it("opens the focused floor as the host's graph view, and closes it", async () => {
    const onFocus = vi.fn();
    const mounted: string[] = [];
    const focusGraph: FocusGraph = (el, o) => {
      const d = document.createElement("div");
      d.className = "host-graph";
      el.append(d);
      mounted.push(o.current);
      return { update: () => {}, destroy: () => d.remove() };
    };
    const { v } = open({ onFocus, focusGraph });
    v.focus("m:none-such");
    expect(onFocus).not.toHaveBeenCalled();
    v.focus("f:service");
    expect(onFocus).toHaveBeenLastCalledWith("f:service");
    const panel = root.querySelector<HTMLElement>(".mae-floors3d-focus")!;
    expect(panel.hidden).toBe(false);
    expect(panel.querySelector(".mae-floors3d-graph .host-graph")).not.toBeNull();
    expect(mounted).toHaveLength(1);
    await frame();
    expect(shown().length).toBeGreaterThan(0);
    expect(shown().every((b) => b.dataset.floor === "f:service")).toBe(true);
    v.focus(null);
    expect(panel.hidden).toBe(true);
    expect(root.querySelector(".host-graph")).toBeNull();
    expect(onFocus).toHaveBeenLastCalledWith(null);
  });

  it("marks highlighted elements without selecting them", async () => {
    const onSelect = vi.fn();
    const { v } = open({ onSelect });
    const ids = nodeButtons()
      .slice(0, 2)
      .map((b) => b.dataset.id!)
      .sort();
    v.highlight(ids);
    await frame();
    const marked = nodeButtons()
      .filter((b) => b.dataset.highlighted === "true")
      .map((b) => b.dataset.id)
      .sort();
    expect(marked).toEqual(ids);
    expect(onSelect).not.toHaveBeenCalled();
    v.highlight(null);
    await frame();
    expect(nodeButtons().some((b) => b.dataset.highlighted === "true")).toBe(false);
  });

  it("moves the pin with setHere", async () => {
    const { v } = open({ here: ["m:svc-web"] });
    await frame();
    expect(root.textContent).toContain("Web application");
    v.setHere(null);
    await frame();
    const pins = [...root.querySelectorAll("[data-floors-here]")].filter(
      (e) => e.closest("[hidden]") === null,
    );
    expect(pins.length).toBe(0);
  });
});

describe("rack elevations in the view (B9)", () => {
  it("draws rack items as blocks and names a conflicted item's contested Us", async () => {
    const { r } = open({}, inventoryDoc());
    await frame();
    const scene = r.scenes[0]!;
    const panels = scene.nodes.find((n) => n.id === "dev:panels-l4")!;
    expect(panels.blocks).toHaveLength(4);
    // the top block first, and the solid's base at its centre
    const [top] = panels.blocks!;
    expect(panels.base[0]).toBeCloseTo(top!.x + top!.w / 2, 9);
    expect(panels.base[2]).toBeCloseTo(top!.z + top!.d / 2, 9);
    expect(scene.rackRows.some((x) => x.kind === "conflict" && x.u.join() === "4,5")).toBe(true);
    expect(scene.rackColumns.length).toBeGreaterThanOrEqual(6);
    for (const id of ["dev:array-l4", "ups:l4"]) {
      const b = button(id);
      expect(b.dataset.conflict).toBe("true");
      expect(b.getAttribute("aria-label")).toMatch(/\(conflicto de posición: U5\u20134\)$/);
      expect(scene.nodes.find((n) => n.id === id)!.blocks).toBeUndefined();
    }
    expect(button("dev:panels-l4").dataset.conflict).toBeUndefined();
  });
});

describe("a rack whose devices are too small to click (B9)", () => {
  const rackLabel = (id: string) =>
    root.querySelector<HTMLButtonElement>(
      `button.mae-floors3d-region[data-id="${id}"][data-role="region"]`,
    )!;
  const s1 = ["dev:s1-1", "dev:s1-2", "ups:s1"];

  it("puts a rack item's target on its top face, the part a reader sees", async () => {
    const { r } = open({}, inventoryDoc(), true, true);
    await frame();
    const sn = r.scenes.at(-1)!.nodes.find((n) => n.id === "dev:s1-1")!;
    const top = r.project([sn.base[0], sn.base[1] + BLOCK_HEIGHT, sn.base[2]])!;
    const b = button("dev:s1-1");
    expect(parseFloat(b.style.left)).toBeCloseTo(top.x, 6);
    expect(parseFloat(b.style.top)).toBeCloseTo(top.y, 6);
  });

  it("says so, and centring on it zooms in until they are clickable", async () => {
    const { v, r } = open({}, inventoryDoc(), true, true);
    await frame();
    // 2U blocks are about 2 px deep in this projection at zoom 1
    expect(v.thinIn("rack:s1")).toBe(true);
    expect(s1.map((id) => button(id).dataset.thin)).toEqual(["true", "true", "true"]);
    expect(rackLabel("rack:s1").getAttribute("aria-description")).toBe(
      "doble clic o Mayús+Intro para ver sus equipos",
    );
    expect(rackLabel("rack:s1").title).toContain("doble clic o Mayús+Intro para ver sus equipos");
    // not a rack, or no such id: never thin
    expect(v.thinIn("dev:s1-1")).toBe(false);
    expect(v.thinIn("room:lab")).toBe(false);
    expect(v.thinIn("nope")).toBe(false);

    const before = r.cameras.at(-1)!.zoom;
    v.centreOn("rack:s1");
    await frame();
    const after = r.cameras.at(-1)!.zoom;
    expect(after).toBeGreaterThan(before);
    expect(v.thinIn("rack:s1")).toBe(false);
    expect(s1.map((id) => button(id).dataset.thin)).toEqual(["false", "false", "false"]);
    expect(rackLabel("rack:s1").hasAttribute("aria-description")).toBe(false);
    expect(rackLabel("rack:s1").title).toBe(rackLabel("rack:s1").textContent);

    // centring on it again, or on a node, zooms no further
    v.centreOn("rack:s1");
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBe(after);
    v.centreOn("dev:s1-1");
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBe(after);
  });

  it("lands on its devices when they stand on another floor than the rack", async () => {
    // a rack holding only its switch, which the stack view draws in the
    // rack's group on Network: centring on the rack's own place zoomed in
    // on nothing (a host's "Show its devices")
    const doc = withoutNodes(inventoryDoc(), ["dev:s1-1", "dev:s1-2", "ups:s1"]);
    const { v, r } = open({}, doc, true, true);
    await frame();
    const sw = r.scenes.at(-1)!.nodes.find((n) => n.id === "sw:s1")!;
    expect(sw.blocks).toBeDefined();
    expect(sw.floor).toBe("layer:network");
    expect(v.thinIn("rack:s1")).toBe(true);
    // on the line of sight, but for the clamp that keeps the camera's target
    // in the stack's sphere (this switch is at the estate's edge): a few
    // hundredths of a unit, where the rack's own place is units away
    v.centreOn("rack:s1");
    await frame();
    expect(acrossScreen(r.cameras.at(-1)!, sw.base)).toBeLessThan(0.1);
    expect(v.thinIn("rack:s1")).toBe(false);
    // again: it stays on them, never back to the rack's own place
    const cam = r.cameras.at(-1)!;
    v.centreOn("rack:s1");
    await frame();
    expect(r.cameras.at(-1)!.target).toEqual(cam.target);
  });

  it("double-clicking its label does what centreOn does; one click still selects it", async () => {
    const picked: (string | null)[] = [];
    const { v, r } = open({ onSelect: (id) => picked.push(id) }, inventoryDoc(), true, true);
    await frame();
    expect(v.thinIn("rack:s2")).toBe(true);
    const label = rackLabel("rack:s2");
    const home = r.cameras.at(-1)!.zoom;
    label.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    await frame();
    expect(picked).toEqual(["rack:s2"]);
    expect(r.cameras.at(-1)!.zoom).toBe(home);
    label.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBeGreaterThan(home);
    expect(v.thinIn("rack:s2")).toBe(false);
  });

  it("a pointer's click on a label takes a node drawn under it; the keyboard's takes the region", async () => {
    const picked: (string | null)[] = [];
    const { r } = open({ onSelect: (id) => picked.push(id) }, inventoryDoc(), true, true);
    await frame();
    const label = rackLabel("rack:s2");
    const click = (detail: number) =>
      label.dispatchEvent(
        new MouseEvent("click", { bubbles: true, detail, clientX: 20, clientY: 30 }),
      );
    r.picks = () => ({ id: "dev:s2-1", on: "node" });
    click(1);
    expect(picked).toEqual(["dev:s2-1"]);
    // its own block under it: the region
    r.picks = () => ({ id: "rack:s2", on: "region" });
    click(1);
    expect(picked).toEqual(["dev:s2-1", "rack:s2"]);
    // the keyboard's click asks nothing of the renderer
    const asked = r.picked.length;
    r.picks = () => ({ id: "dev:s2-1", on: "node" });
    click(0);
    expect(picked).toEqual(["dev:s2-1", "rack:s2", null]);
    expect(r.picked.length).toBe(asked);
  });
});

describe("a region label's place in the label pass (B8, B11)", () => {
  it("a chip hiding the tie outranks every other chip; one hiding the selection is forced", () => {
    const plainChip = regionPriority(false, undefined, true);
    const tiedChip = regionPriority(false, "tied", true);
    const openRegion = regionPriority(false, undefined, false);
    const sel = regionPriority(true, undefined, false);
    const selChip = regionPriority(false, "selected", true);
    expect(sel).toEqual({ priority: PRIORITY.selected, force: true });
    expect(selChip).toEqual(sel);
    expect(tiedChip.force).toBe(false);
    // the selection > a tied chip > a plain chip > an open region > a tied node's name
    expect(sel.priority).toBeGreaterThan(tiedChip.priority);
    expect(tiedChip.priority).toBeGreaterThan(plainChip.priority);
    expect(plainChip.priority).toBeGreaterThan(openRegion.priority);
    expect(openRegion.priority).toBeGreaterThan(PRIORITY.tied);
    // the layer labels stay first; a lit role that is neither lights nothing
    expect(PRIORITY.layer).toBeGreaterThan(sel.priority);
    for (const r of ["rest", "faded", "filtered"] as const)
      expect(regionPriority(false, r, true)).toEqual(plainChip);
    // only a chip is lit: an open region marked tied keeps its rank
    expect(regionPriority(false, "tied", false)).toEqual(openRegion);
    // through the label pass: a plain chip listed first, a tied chip on the same spot
    const at = { x: 100, y: 100, w: 80, h: 16, clickable: true };
    const placed = placeLabels(
      [
        { id: "plain", ...at, ...plainChip },
        { id: "tied", ...at, ...tiedChip },
        { id: "name", ...at, x: 150, priority: PRIORITY.tied },
      ],
      800,
      600,
    );
    expect(placed.map((b) => b.id)).toEqual(["tied"]);
  });
});

describe("region labels run one way (Amendment 5)", () => {
  // the fake projection ignores the yaw: x runs across the page and z down it,
  // so a label on a z edge stands upright. At each yaw the rule is the same.
  it("every shown open region's label runs at one angle, at any yaw", async () => {
    const { v } = open({}, inventoryDoc(), true, true);
    await frame();
    for (const yaw of [32, 45, 135, 200, 300]) {
      v.setCamera({ yaw });
      await frame();
      const turns = [
        ...root.querySelectorAll<HTMLElement>('.mae-floors3d-region:not([data-collapsed="true"])'),
      ]
        .filter((e) => !e.hidden && e.isConnected)
        .map((e) => e.style.transform || "level");
      expect(turns.length, `yaw ${yaw}`).toBeGreaterThan(1);
      expect(new Set(turns).size, `yaw ${yaw}: ${[...new Set(turns)].join(" | ")}`).toBe(1);
    }
  });
});

describe("crowded rooms fold at Home when the host asks", () => {
  const press = (k: string) =>
    canvasOf().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
  const [floor, room] = ["layer:physical", "r:room:open-plan"];

  it("folds the room of desks at Home and further out, and opens it zoomed in past Home", async () => {
    // a host asking for the fold (the default folds nothing so: see below)
    root = document.createElement("div");
    document.body.append(root);
    const r = fake(true, true);
    const v = mount(root, inventoryDoc(), {
      renderer: () => r,
      locale: "es",
      foldAlike: FOLD_ALIKE,
    });
    views.push(v);
    await frame();
    expect(v.regionFolded(floor, room)).toBe("self");
    const desks = inventory()
      .nodes.filter((x) => x.kind === "desk")
      .map((x) => x.id);
    expect(desks.length).toBeGreaterThanOrEqual(4);
    for (const d of desks) expect(v.collapsed(d), d).toBe("inside");
    // the server room's gear stays drawn
    expect(v.regionFolded(floor, "r:room:server")).toBe(false);
    const home = r.cameras.at(-1)!.zoom;
    press("+");
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBeGreaterThan(home);
    expect(v.regionFolded(floor, room)).toBe(false);
    for (const d of desks) expect(v.collapsed(d), d).toBe(false);
    press("-");
    press("-");
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBeLessThan(home);
    expect(v.regionFolded(floor, room)).not.toBe(false);
    press("Home");
    await frame();
    expect(v.regionFolded(floor, room)).toBe("self");
  });

  it("takes its count from foldAlike: 0 folds nothing so, and the room's four desks need four", async () => {
    const at = async (foldAlike: number) => {
      const { v } = open({ foldAlike }, inventoryDoc(), true, true);
      await frame();
      return v.regionFolded(floor, room);
    };
    expect(await at(0)).toBe(false);
    expect(await at(4)).toBe("self");
    expect(await at(5)).toBe(false);
    // a count that is not a whole number from 0 up folds nothing, as no count does
    expect(await at(4.5)).toBe(false);
    expect(await at(-1)).toBe(false);
  });

  it("folds no crowded room unless the host asks: what is clickable stays drawn at Home", async () => {
    // the shipped default, mounted directly: `open` passes foldAlike itself
    root = document.createElement("div");
    document.body.append(root);
    const r = fake(true, true);
    const v = mount(root, inventoryDoc(), { renderer: () => r, locale: "es" });
    views.push(v);
    await frame();
    expect(v.regionFolded(floor, room)).toBe(false);
  });
});

describe("a region's label over a dense floor (Amendment 5)", () => {
  it("may lie over a node's target, which it is drawn under", async () => {
    // Kept wholly off the targets, a dense floor's regions lost their labels
    // (the real map's physical floor showed 0 of 9 at Home). Only the centre
    // is kept clear now (labels-grid's "centre"), and the targets are drawn
    // over the labels (the browser test clicks them): so at Home some shown
    // region label overlaps a shown target, which the old rule never allowed.
    const { r } = open({}, inventoryDoc(), true, true);
    await frame();
    expect(r.cameras.length).toBeGreaterThan(0);
    const px = (e: HTMLElement, k: "left" | "top") => parseFloat(e.style.getPropertyValue(k));
    // a node's target, 22 px square (floors3d.css), placed by its corner; a
    // rack item's block target is placed by its centre and transformed: left out
    const [HIT, LABEL_H] = [22, 16];
    const targets = nodeButtons()
      .filter((b) => !b.hidden && b.dataset.block !== "true")
      .map((b) => ({ x: px(b, "left"), y: px(b, "top") }));
    const labels = [...root.querySelectorAll<HTMLElement>("button.mae-floors3d-region")].filter(
      (e) => !e.hidden && e.dataset.collapsed !== "true",
    );
    expect(labels.length).toBeGreaterThan(0);
    // a lower bound on the label's width: its padding (8 px a side) and 6 px
    // a character, under any 12 px font's average. The old rule kept the whole
    // box off every target, so no part of it could overlap one.
    const over = labels.filter((e) => {
      const [x, y] = [px(e, "left"), px(e, "top")];
      const w = 16 + 6 * (e.textContent ?? "").length;
      return targets.some(
        (t) => x < t.x + HIT && t.x < x + w && y < t.y + HIT && t.y < y + LABEL_H,
      );
    });
    expect(over.length).toBeGreaterThan(0);
  });
});

describe("a node name's place in the label pass", () => {
  it("orders names by shape within their tier, and never past the next tier", () => {
    const order: ShapeName[] = ["rack", "machine", "service", "site", "component", "person"];
    for (const role of ["rest", "tied"] as const) {
      const ranks = order.map((s) => nodePriority(role, s).priority);
      for (let i = 1; i < ranks.length; i++) expect(ranks[i - 1]).toBeGreaterThan(ranks[i]!);
    }
    // the lowest tied name outranks the highest plain one; the highest tied
    // name stays under an open region's label
    expect(nodePriority("tied", "person").priority).toBeGreaterThan(
      nodePriority("rest", "rack").priority,
    );
    expect(nodePriority("tied", "rack").priority).toBeLessThan(PRIORITY.region);
    for (const s of order) {
      expect(nodePriority("selected", s)).toEqual({ priority: PRIORITY.selected, force: true });
      expect(nodePriority("faded", s)).toEqual(nodePriority("rest", s));
      expect(nodePriority("rest", s).force).toBe(false);
    }
  });

  // Two names on one spot: a projection that drops x and z puts every name on
  // a floor in the same place, so the label pass keeps one. Either input order.
  it("keeps the switch's name over the desk's when they collide, whatever the order", async () => {
    const node = (id: string, kind: string, label: string) => ({ id, kind, label, floor: "f:1" });
    const desk = node("i:desk", "desk", "Desk 1");
    const sw = node("i:sw", "switch", "Switch 1");
    for (const nodes of [
      [desk, sw],
      [sw, desk],
    ]) {
      const doc = {
        schema: "floor_model/1",
        kb: "estate",
        generated_at: "2026-12-06T00:00:00Z",
        floors: [{ id: "f:1", label: "Floor", order: 0 }],
        nodes,
        anchors: {},
        regions: [],
        links: [],
      };
      const r = fake();
      const flat = { ...r, project: (p: P3) => r.project([0, p[1], 0]) };
      root = document.createElement("div");
      document.body.append(root);
      views.push(mount(root, doc, { renderer: () => flat, locale: "es" }));
      await frame();
      const name = (id: string) => button(id).nextElementSibling as HTMLElement;
      expect(name("i:sw").hidden, "switch name hidden").toBe(false);
      expect(name("i:desk").hidden, "desk name shown over the switch's").toBe(true);
      views.forEach((x) => x.destroy());
      views = [];
      document.body.textContent = "";
    }
  });
});

describe("regions too small to click collapse to a count (B11)", () => {
  const collapsedLabels = () => [
    ...root.querySelectorAll<HTMLButtonElement>(
      'button.mae-floors3d-region[data-collapsed="true"]',
    ),
  ];
  /** Out to a third of Home, where the estate's hosts close up (stack-collapse). */
  async function zoomedOut(more: StackOptions = {}) {
    const opened = open({ collapseSmall: true, ...more }, inventoryDoc(), true, true);
    await frame();
    const home = opened.r.cameras.at(-1)!.zoom;
    opened.v.setCamera({ zoom: home / 3 });
    await frame();
    return { ...opened, home };
  }

  it("by default never collapses: every element and region is drawn at any zoom", async () => {
    const { v, r } = open({}, inventoryDoc(), true, true);
    await frame();
    const home = r.cameras.at(-1)!.zoom;
    const drawn = (sc: Scene) => [sc.nodes.map((n) => n.id), sc.regions.map((x) => x.key)];
    const atHome = drawn(r.scenes.at(-1)!);
    for (const z of [home / 3, home / 8]) {
      v.setCamera({ zoom: z });
      await frame();
      expect(collapsedLabels()).toEqual([]);
      expect(drawn(r.scenes.at(-1)!)).toEqual(atHome);
      expect(nodeButtons().filter((b) => b.hidden)).toEqual([]);
    }
  });

  it("draws nothing collapsed at Home", async () => {
    const { v, r } = open({ collapseSmall: true }, inventoryDoc(), true, true);
    await frame();
    expect(collapsedLabels()).toEqual([]);
    expect(r.scenes).toHaveLength(1);
    expect(v.collapsed("vm:s1-1a")).toBe(false);
  });

  it("zoomed out, hides what a region holds, labels it with its count and ends its links at it", async () => {
    const { v, r } = await zoomedOut();
    const folded = collapsedLabels();
    expect(folded.length).toBeGreaterThan(0);
    const scene = r.scenes.at(-1)!;
    expect(r.scenes.length).toBe(2);
    const drawn = new Set(scene.nodes.map((n) => n.id));
    const hidden = nodeButtons().filter((b) => !drawn.has(b.dataset.id!));
    expect(hidden.length).toBeGreaterThan(0);
    // a region drawn as a chip is "self"; anything else not drawn is "inside" one
    const chips = new Set(
      folded.filter((e) => e.dataset.role === "region").map((e) => e.dataset.id!),
    );
    expect(chips.size).toBeGreaterThan(0);
    const floorOf = new Map(r.scenes[0]!.nodes.map((n) => [n.id, n.floor]));
    for (const b of hidden) {
      const id = b.dataset.id!;
      expect(b.hidden, id).toBe(true);
      // on its own floor it is folded; overall, only if nothing of it shows elsewhere
      expect(v.collapsed(id, floorOf.get(id)), id).toBe(chips.has(id) ? "self" : "inside");
      expect([false, "self", "inside"], id).toContain(v.collapsed(id));
    }
    expect(hidden.some((b) => v.collapsed(b.dataset.id!) === "inside")).toBe(true);
    for (const id of drawn) expect(v.collapsed(id), id).toBe(false);
    // a region inside a collapsed one is not drawn, nor is its label
    const regions = new Set(scene.regions.map((x) => `${x.floor} ${x.key}`));
    const inner = [...root.querySelectorAll<HTMLElement>(".mae-floors3d-region")].filter(
      (e) => !regions.has(`${e.dataset.floor} ${e.dataset.region}`),
    );
    expect(inner.length).toBeGreaterThan(0);
    for (const e of inner) expect(e.hidden, e.dataset.region).toBe(true);
    // a collapsed label the label pass drops (it collides) is not drawn; most are
    expect(folded.filter((e) => !e.hidden).length).toBeGreaterThan(folded.length / 2);
    for (const e of folded) {
      expect(e.textContent).toMatch(/ · \d+$/);
      expect(e.getAttribute("aria-description")).toBe(
        "doble clic o Mayús+Intro para ver lo que contiene",
      );
      expect(e.title).toContain(e.getAttribute("aria-label")!);
      // a region's own node is collapsed; a group's parent and a kind are not elements in it
      if (e.dataset.role === "region")
        expect(v.collapsed(e.dataset.id!, e.dataset.floor)).toBe("self");
    }
    // every link drawn ends at something drawn: a node, or a collapsed region's centre
    const paint = r.paints.at(-1)!;
    const ends = new Set([...drawn, ...scene.regionEnds.keys()]);
    for (const l of paint.links) expect(ends.has(l.from) && ends.has(l.to)).toBe(true);
    expect(paint.links.some((l) => l.from.startsWith("\u0000") || l.to.startsWith("\u0000"))).toBe(
      true,
    );
    // the counts follow the links drawn: one per link standing for two or more ports
    const counts = root.querySelectorAll(".mae-floors3d-count").length;
    expect(counts).toBe(paint.links.filter((l) => (l.ports ?? 0) >= 2).length);
  });

  it("lights a collapsed region when what it hides is selected", async () => {
    const { v, r, home } = await zoomedOut();
    const drawn = new Set(r.scenes.at(-1)!.nodes.map((n) => n.id));
    const member = nodeButtons().find((b) => !drawn.has(b.dataset.id!))!.dataset.id!;
    expect(collapsedLabels().some((e) => e.dataset.lit)).toBe(false);
    v.select(member);
    await frame();
    const lit = collapsedLabels().filter((e) => e.dataset.lit === "selected");
    expect(lit).toHaveLength(1);
    expect(lit[0]!.hidden).toBe(false);
    // the selection's paint is drawn re-ended too
    const ends = new Set([...drawn, ...r.scenes.at(-1)!.regionEnds.keys()]);
    for (const l of r.paints.at(-1)!.links) expect(ends.has(l.from) && ends.has(l.to)).toBe(true);
    // with another floor focused, the lit chip still shows; an unlit one there does not
    const floor = lit[0]!.dataset.floor!;
    const other = [...root.querySelectorAll<HTMLElement>(".mae-floors3d-layer")]
      .map((e) => e.dataset.floor!)
      .find((f) => f !== floor)!;
    v.focus(other);
    await frame();
    // focusing frames the floor (a new zoom); back out to where the chip is one
    v.setCamera({ zoom: home / 3 });
    await frame();
    expect(lit[0]!.hidden).toBe(false);
    const unlit = collapsedLabels().filter((e) => e.dataset.floor === floor && !e.dataset.lit);
    for (const e of unlit) expect(e.hidden, e.dataset.region).toBe(true);
    v.focus(null);
    await frame();
    v.select(null);
    await frame();
    expect(collapsedLabels().some((e) => e.dataset.lit)).toBe(false);
  });

  it("double-click zooms in until the region opens; zooming back out collapses it again", async () => {
    const { v, r, home } = await zoomedOut();
    const label = collapsedLabels().find((e) => e.dataset.role === "region")!;
    const id = label.dataset.id!;
    const before = r.cameras.at(-1)!.zoom;
    label.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await frame();
    const after = r.cameras.at(-1)!.zoom;
    expect(after).toBeGreaterThan(before);
    expect(after).toBeLessThanOrEqual(home);
    expect(v.collapsed(id)).toBe(false);
    expect(label.dataset.collapsed).toBe("false");
    // the least zoom that opens it: one step less does not
    v.setCamera({ zoom: after / 1.25 });
    await frame();
    expect(v.collapsed(id)).toBe("self");
    v.setCamera({ zoom: home });
    await frame();
    expect(collapsedLabels()).toEqual([]);
    expect(r.scenes.at(-1)!.nodes.length).toBe(r.scenes[0]!.nodes.length);
    expect(nodeButtons().every((b) => v.collapsed(b.dataset.id!) === false)).toBe(true);
  });

  it("a collapsed group opens where it stands, not at the parent it is named after", async () => {
    // at 0.6 of Home the server room collapses, and so does its group on another floor
    const a = open({ collapseSmall: true }, inventoryDoc(), true, true);
    await frame();
    const home = a.r.cameras.at(-1)!.zoom;
    a.v.setCamera({ zoom: home * 0.6 });
    await frame();
    const group = collapsedLabels().find((e) => e.dataset.region === "g:room:server")!;
    expect(group.dataset.role).toBe("group");
    group.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await frame();
    expect(group.dataset.collapsed).toBe("false");
    const mine = a.r.cameras.at(-1)!.target;
    // the parent's own centring, from the same camera, lands elsewhere
    const b = open({ collapseSmall: true }, inventoryDoc(), true, true);
    await frame();
    b.v.setCamera({ zoom: home * 0.6 });
    await frame();
    b.v.centreOn("room:server");
    await frame();
    expect(mine).not.toEqual(b.r.cameras.at(-1)!.target);
  });

  it("an unplaced bucket collapses to a chip that opens it; a single click does nothing", async () => {
    // the floors kept apart: merged, the VLANs are regions, not a bucket
    const { v, r } = await zoomedOut({ merge: null });
    const chip = collapsedLabels().find((e) => e.dataset.region === "u:vlan")!;
    expect(chip.dataset.role).toBe("unplaced");
    expect(chip.textContent).toMatch(/ · 3$/);
    // it stands in the text label's place: one element per region
    const at = `.mae-floors3d-region[data-region="u:vlan"][data-floor="${chip.dataset.floor}"]`;
    expect([...root.querySelectorAll(at)]).toEqual([chip]);
    const zoom = r.cameras.at(-1)!.zoom;
    chip.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBe(zoom);
    expect(r.paints.at(-1)!.roles.get("vlan:10")).not.toBe("selected");
    // the keyboard's press (detail 0) opens it, as does a double click's second click
    chip.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 }));
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBeGreaterThan(zoom);
    expect(chip.isConnected).toBe(false);
    v.setCamera({ zoom });
    await frame();
    expect(chip.isConnected).toBe(true);
    chip.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 2 }));
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBeGreaterThan(zoom);
    expect(chip.isConnected).toBe(false);
    const text = root.querySelectorAll<HTMLElement>(at);
    expect(text).toHaveLength(1);
    expect(text[0]!.tagName).toBe("SPAN");
    expect(button("vlan:10").hidden).toBe(false);
  });

  it("centring on an element hidden in a region opens it", async () => {
    const { v, r } = await zoomedOut();
    const drawn = new Set(r.scenes.at(-1)!.nodes.map((n) => n.id));
    const member = nodeButtons().find((b) => !drawn.has(b.dataset.id!))!.dataset.id!;
    v.centreOn(member);
    await frame();
    expect(v.collapsed(member)).toBe(false);
    expect(button(member).hidden).toBe(false);
    expect(v.collapsed("nope")).toBe(false);
  });

  it("answers for what the reader sees of an id drawn on two floors", async () => {
    // a rack's node inside a collapsed room, its group (B3) open on another floor
    const { v, r } = open({ collapseSmall: true }, inventoryDoc(), true, true);
    await frame();
    const home = r.cameras.at(-1)!.zoom;
    const floorOf = new Map(r.scenes[0]!.nodes.map((n) => [n.id, n.floor]));
    const groups = r.scenes[0]!.regions.filter((x) => x.role === "group" && floorOf.has(x.id));
    expect(groups.length).toBeGreaterThan(0);
    const isChip = (x: { floor: string; key: string }) =>
      root.querySelector<HTMLElement>(
        `.mae-floors3d-region[data-floor="${x.floor}"][data-region="${x.key}"]`,
      )?.dataset.collapsed === "true";
    let found: (typeof groups)[number] | undefined;
    for (const f of [1, 0.8, 0.6, 0.5, 0.4, 1 / 3]) {
      v.setCamera({ zoom: home * f });
      await frame();
      const drawn = new Set(r.scenes.at(-1)!.nodes.map((n) => n.id));
      const open = new Set(r.scenes.at(-1)!.regions.map((x) => `${x.floor} ${x.key}`));
      found = groups.find((x) => !drawn.has(x.id) && open.has(`${x.floor} ${x.key}`) && !isChip(x));
      if (found) break;
    }
    expect(found).toBeDefined();
    const id = found!.id;
    expect(v.collapsed(id)).toBe(false);
    expect(v.collapsed(id, floorOf.get(id))).toBe("inside");
    expect(v.collapsed(id, found!.floor)).toBe(false);
    expect(v.collapsed(id, "no-such-floor")).toBe(false);
  });

  it("Shift+Enter on a chip opens it as double-click does, and selects nothing", async () => {
    const opened = await zoomedOut();
    const { v } = opened;
    const chipOf = (role: string) => collapsedLabels().find((e) => e.dataset.role === role)!;
    // a region's own chip, a group's, and an unplaced bucket's
    for (const role of ["region", "group", "unplaced"]) {
      v.setCamera({ zoom: opened.home / 3 });
      await frame();
      const chip = chipOf(role);
      expect(chip, role).toBeDefined();
      const [id, floor, region] = [chip.dataset.id!, chip.dataset.floor!, chip.dataset.region!];
      // with another modifier it is not the keyboard's double-click
      shiftEnter(chip, { ctrlKey: true });
      await frame();
      expect(chip.dataset.collapsed, role).toBe("true");
      shiftEnter(chip);
      await frame();
      const now = root.querySelector<HTMLElement>(
        `.mae-floors3d-region[data-floor="${floor}"][data-region="${region}"]`,
      )!;
      expect(now.dataset.collapsed, role).toBe("false");
      if (role === "region") expect(v.collapsed(id, floor)).toBe(false);
    }
    expect(viewOf().getAttribute("data-selected")).toBe("");
  });

  it("regionFolded asks about one region; openRegion does what its double-click does", async () => {
    const { v, r, home } = await zoomedOut();
    const chips = collapsedLabels();
    for (const role of ["region", "group", "unplaced"])
      expect(
        chips.some((e) => e.dataset.role === role),
        role,
      ).toBe(true);
    for (const e of chips) expect(v.regionFolded(e.dataset.floor!, e.dataset.region!)).toBe("self");
    // a region inside a collapsed one, and one drawn open
    const drawn = new Set(r.scenes.at(-1)!.regions.map((x) => `${x.floor} ${x.key}`));
    const labels = [...root.querySelectorAll<HTMLElement>(".mae-floors3d-region")];
    const inner = labels.find((e) => !drawn.has(`${e.dataset.floor} ${e.dataset.region}`))!;
    expect(v.regionFolded(inner.dataset.floor!, inner.dataset.region!)).toBe("inside");
    const unfolded = labels.find(
      (e) => drawn.has(`${e.dataset.floor} ${e.dataset.region}`) && e.dataset.collapsed !== "true",
    );
    expect(unfolded).toBeDefined();
    expect(v.regionFolded(unfolded!.dataset.floor!, unfolded!.dataset.region!)).toBe(false);
    // unknown: false, and openRegion does nothing
    const cams = r.cameras.length;
    expect(v.regionFolded("nope", "r:x")).toBe(false);
    expect(v.openRegion("nope", "r:x")).toBe(false);
    expect(v.openRegion(chips[0]!.dataset.floor!, "r:no-such")).toBe(false);
    expect(r.cameras.length).toBe(cams);
    // a group's chip opens where it stands, landing where double-clicking it lands
    const group = chips.find((e) => e.dataset.role === "group")!;
    const [floor, region] = [group.dataset.floor!, group.dataset.region!];
    expect(v.openRegion(floor, region)).toBe(true);
    await frame();
    expect(v.regionFolded(floor, region)).toBe(false);
    const byHandle = r.cameras.at(-1)!;
    // (open() points `root` at the new view)
    const other = open({ collapseSmall: true }, inventoryDoc(), true, true);
    await frame();
    other.v.setCamera({ zoom: home / 3 });
    await frame();
    root
      .querySelector(`.mae-floors3d-region[data-floor="${floor}"][data-region="${region}"]`)!
      .dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await frame();
    expect(other.r.cameras.at(-1)).toEqual(byHandle);
    // a region hidden inside another opens too
    v.setCamera({ zoom: home / 3 });
    await frame();
    expect(v.openRegion(inner.dataset.floor!, inner.dataset.region!)).toBe(true);
    await frame();
    expect(v.regionFolded(inner.dataset.floor!, inner.dataset.region!)).toBe(false);
    v.setCamera({ zoom: home });
    await frame();
    for (const e of labels) expect(v.regionFolded(e.dataset.floor!, e.dataset.region!)).toBe(false);
  });

  it("a dropped chip shows when it hides the selection, and a region's chip when selected", async () => {
    const { v } = await zoomedOut();
    const dropped = collapsedLabels().filter((e) => e.hidden);
    expect(dropped.length).toBeGreaterThan(0);
    const members = nodeButtons()
      .filter((b) => b.hidden && v.collapsed(b.dataset.id!) === "inside")
      .map((b) => b.dataset.id!);
    let shown = 0;
    for (const id of members) {
      v.select(id);
      await frame();
      const lit = collapsedLabels().filter((e) => e.dataset.lit === "selected");
      expect(lit.length, id).toBeGreaterThan(0);
      for (const e of lit) expect(e.hidden, `${e.dataset.region}, lit by ${id}`).toBe(false);
      shown += lit.filter((e) => dropped.includes(e)).length;
    }
    // some chip the label pass dropped came back because it hid the selection
    expect(shown).toBeGreaterThan(0);
    v.select(null);
    await frame();
    // a region's own chip, selected, is forced (regionPriority). Since chips
    // stand at their region's centre (2026-12-07) none of the estate's region
    // chips is dropped at a third of Home, so every one is checked: a dropped
    // one would be among them.
    const regions = collapsedLabels().filter((e) => e.dataset.role === "region");
    expect(regions.length).toBeGreaterThan(0);
    for (const e of regions) {
      v.select(e.dataset.id!);
      await frame();
      expect(e.hidden, e.dataset.region).toBe(false);
    }
  });

  it("keeps a hidden element's state current: selected, tied, highlighted", async () => {
    const opened = open({ collapseSmall: true }, inventoryDoc(), true, true);
    const { v, r } = opened;
    await frame();
    const home = r.cameras.at(-1)!.zoom;
    const marked = (k: "selected" | "tied" | "highlighted") =>
      nodeButtons()
        .filter((b) => b.dataset[k] === "true")
        .map((b) => b.dataset.id!)
        .sort();
    // which nodes a third of Home hides
    v.setCamera({ zoom: home / 3 });
    await frame();
    const hidden = nodeButtons()
      .filter((b) => v.collapsed(b.dataset.id!, b.dataset.floor) === "inside")
      .map((b) => b.dataset.id!);
    expect(hidden.length).toBeGreaterThan(1);
    // at Home, nothing hidden: the ties of the second selection, as the oracle
    v.setCamera({ zoom: home });
    await frame();
    const [first, second] = [hidden[0]!, hidden.find((id) => id !== hidden[0])!];
    v.select(second);
    await frame();
    const tiedHome = marked("tied");
    expect(tiedHome.some((id) => hidden.includes(id))).toBe(true);
    // the reader's order: select one, zoom out so it hides, select another
    v.select(first);
    await frame();
    v.setCamera({ zoom: home / 3 });
    await frame();
    expect(button(first).hidden).toBe(true);
    v.select(second);
    await frame();
    expect(marked("selected")).toEqual([second]);
    expect(marked("tied")).toEqual(tiedHome);
    // the host's highlight reaches a hidden node, and clears from it
    v.highlight([first]);
    await frame();
    expect(marked("highlighted")).toEqual([first]);
    v.highlight(null);
    await frame();
    expect(marked("highlighted")).toEqual([]);
    // a region label hidden inside a collapsed region: selected, never collapsed or lit
    const drawn = new Set(r.scenes.at(-1)!.regions.map((x) => `${x.floor} ${x.key}`));
    const inner = [...root.querySelectorAll<HTMLElement>(".mae-floors3d-region")].find(
      (e) => e.dataset.role === "region" && !drawn.has(`${e.dataset.floor} ${e.dataset.region}`),
    )!;
    expect(inner).toBeDefined();
    v.select(inner.dataset.id!);
    await frame();
    expect(inner.hidden).toBe(true);
    expect(inner.dataset.selected).toBe("true");
    expect(inner.dataset.collapsed).toBe("false");
    expect(inner.dataset.lit).toBeUndefined();
    v.select(null);
    await frame();
    expect(inner.dataset.selected).toBe("false");
    expect(marked("selected")).toEqual([]);
    expect(marked("tied")).toEqual([]);
  });

  it("collapseClearance: the default is today's rule; more collapses more, switched live", async () => {
    const hiddenIds = () =>
      nodeButtons()
        .filter((b) => v.collapsed(b.dataset.id!, b.dataset.floor) === "inside")
        .map((b) => b.dataset.id!)
        .sort();
    // stated 0.5, and anything not a positive number, is the default: the same scene at Home/3
    const base = await zoomedOut();
    const baseScene = base.r.scenes.at(-1)!;
    for (const k of [0.5, 0, -1, Number.NaN, Number.POSITIVE_INFINITY]) {
      const o = open({ collapseSmall: true, collapseClearance: k }, inventoryDoc(), true, true);
      await frame();
      o.v.setCamera({ zoom: base.home / 3 });
      await frame();
      expect(o.r.scenes.at(-1), String(k)).toEqual(baseScene);
    }
    // one view, switched live: at Home nothing collapses until the clearance grows
    const { v, r } = open({ collapseSmall: true }, inventoryDoc(), true, true);
    await frame();
    expect(collapsedLabels()).toEqual([]);
    const scenes = r.scenes.length;
    v.setCollapseClearance(2);
    await frame();
    expect(collapsedLabels().length).toBeGreaterThan(0);
    expect(r.scenes.length).toBe(scenes + 1);
    const wide = hiddenIds();
    // never less hidden than a smaller clearance at the same camera
    v.setCollapseClearance(1);
    await frame();
    const mid = hiddenIds();
    expect(mid.every((id) => wide.includes(id))).toBe(true);
    expect(mid.length).toBeLessThan(wide.length);
    // a value that is not a positive number changes nothing; null restores the default
    for (const k of [0, -2, Number.NaN, Number.POSITIVE_INFINITY]) {
      v.setCollapseClearance(k);
      await frame();
      expect(hiddenIds(), String(k)).toEqual(mid);
    }
    v.setCollapseClearance(null);
    await frame();
    expect(collapsedLabels()).toEqual([]);
  });

  it("says what double-click does in English too", () => {
    expect(stringsFor("en").showMembers).toBe("double-click or Shift+Enter to show what it holds");
  });
});

describe("a device's faceplate (B12)", () => {
  const panel = () => root.querySelector<HTMLElement>(".mae-floors3d-faceplate")!;
  const cellOf = (port: string) =>
    panel().querySelector<HTMLButtonElement>(`.mae-faceplate-cell[data-port="${port}"]`)!;
  const lit = () =>
    nodeButtons()
      .filter((b) => b.dataset.highlighted === "true")
      .map((b) => b.dataset.id!)
      .sort();
  const escape = () =>
    viewOf().dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));

  it("double-clicking a device opens its faceplate beside the stage; close and Escape shut it", async () => {
    const said: (string | null)[] = [];
    const { v } = open({ onFaceplate: (id) => said.push(id) }, inventoryDoc());
    await frame();
    expect(panel().hidden).toBe(true);
    button("dev:host-1").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await frame();
    expect(panel().hidden).toBe(false);
    expect(viewOf().classList.contains("is-faceplate")).toBe(true);
    expect(said).toEqual(["dev:host-1"]);
    // named by its title, and drawn by renderFaceplate
    const title = document.getElementById(panel().getAttribute("aria-labelledby")!)!;
    expect(title.textContent).toBe(button("dev:host-1").getAttribute("aria-label")!.split(",")[0]);
    expect(panel().querySelector(".mae-faceplate")!.getAttribute("data-node")).toBe("dev:host-1");
    expect(cellOf("eth0")).not.toBeNull();
    // the stage stays first, the panel next to it
    expect([...viewOf().children].indexOf(panel())).toBe(1);
    const close = panel().querySelector<HTMLButtonElement>(".mae-floors3d-faceplate-close")!;
    expect(close.getAttribute("aria-label")).toBe("Cerrar el panel frontal");
    close.click();
    expect(panel().hidden).toBe(true);
    expect(panel().querySelector(".mae-faceplate")).toBeNull();
    expect(viewOf().classList.contains("is-faceplate")).toBe(false);
    expect(said).toEqual(["dev:host-1", null]);
    // Escape shuts the faceplate before it clears the selection
    v.select("dev:host-1");
    v.faceplate("dev:host-1");
    cellOf("eth0").focus();
    escape();
    expect(panel().hidden).toBe(true);
    expect(viewOf().getAttribute("data-selected")).toBe("dev:host-1");
    // focus left in the hidden panel goes back to the canvas
    expect(document.activeElement).toBe(canvasOf());
    escape();
    expect(viewOf().getAttribute("data-selected")).toBe("");
    expect(said).toEqual(["dev:host-1", null, "dev:host-1", null]);
  });

  it("lights the picked port's path in the view, apart from the host's own highlight", async () => {
    const { v } = open({}, inventoryDoc());
    await frame();
    v.faceplate("sw:cab");
    cellOf("c1").click();
    await frame();
    const m = parseModel(inventoryDoc());
    const path = portPath(m, "sw:cab", "c1");
    const want = [
      ...new Set(path.map((s) => ("node" in s ? s.node : s.panel)).filter((n) => !!button(n))),
    ].sort();
    // more than the device itself: the patch panel and the far end
    expect(want.filter((n) => n !== "sw:cab").length).toBeGreaterThan(1);
    expect(lit()).toEqual(want);
    // the host's highlight adds to it, and clearing it leaves the path
    v.highlight(["sw:s1"]);
    await frame();
    expect(lit()).toEqual([...new Set([...want, "sw:s1"])].sort());
    v.highlight(null);
    await frame();
    expect(lit()).toEqual(want);
    // picking again clears; so does closing
    cellOf("c1").click();
    await frame();
    expect(lit()).toEqual([]);
    cellOf("c1").click();
    v.faceplate(null);
    await frame();
    expect(lit()).toEqual([]);
  });

  it("with faceplate: host, draws no panel and tells the host instead", async () => {
    const said: (string | null)[] = [];
    const { v } = open({ faceplate: "host", onFaceplate: (id) => said.push(id) }, inventoryDoc());
    await frame();
    button("sw:s1").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await frame();
    expect(said).toEqual(["sw:s1"]);
    expect(panel().hidden).toBe(true);
    expect(root.querySelector(".mae-faceplate")).toBeNull();
    expect(viewOf().classList.contains("is-faceplate")).toBe(false);
    // the same device again is not news; another is; Escape closes
    v.centreOn("sw:s1");
    v.centreOn("dev:host-1");
    escape();
    expect(said).toEqual(["sw:s1", "dev:host-1", null]);
  });

  it("Shift+Enter on a device opens it, and the device says so", async () => {
    const said: (string | null)[] = [];
    open({ onFaceplate: (id) => said.push(id) }, inventoryDoc());
    await frame();
    const b = button("sw:s1");
    expect(b.getAttribute("aria-description")).toBe(
      "doble clic o Mayús+Intro para abrir su panel frontal",
    );
    expect(b.title).toContain("Mayús+Intro");
    // a node with no port table says nothing of a faceplate
    const m = parseModel(inventoryDoc());
    const none = nodeButtons().find(
      (x) => (m.ports[x.dataset.id!]?.length ?? 0) === 0 && !x.dataset.thin,
    )!;
    expect(none.getAttribute("aria-description")).toBeNull();
    shiftEnter(b, { altKey: true });
    expect(said).toEqual([]);
    shiftEnter(b);
    expect(said).toEqual(["sw:s1"]);
    expect(panel().hidden).toBe(false);
    expect(viewOf().getAttribute("data-selected")).toBe("");
  });

  it("opens a patch panel's positions too", async () => {
    const said: (string | null)[] = [];
    open({ onFaceplate: (id) => said.push(id) }, inventoryDoc());
    await frame();
    expect(button("pp:a").getAttribute("aria-description")).toBe(
      "doble clic o Mayús+Intro para abrir su panel frontal",
    );
    button("pp:a").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(said).toEqual(["pp:a"]);
    expect(cellOf("2").dataset.state).toBe("conflict");
    // picking a position lights its two ends
    cellOf("1").click();
    await frame();
    expect(lit()).toEqual(["dev:cab-1", "pp:a", "sw:cab"]);
  });

  it("opens only for a device with a port table, and takes the host's words", async () => {
    const said: (string | null)[] = [];
    const { v } = open(
      { onFaceplate: (id) => said.push(id), faceplateStrings: { empty: "libre" } },
      inventoryDoc(),
    );
    await frame();
    v.centreOn("room:server");
    v.faceplate("nope");
    expect(said).toEqual([]);
    expect(panel().hidden).toBe(true);
    v.faceplate("sw:s1");
    expect(cellOf("ge-4").getAttribute("aria-label")).toBe("ge-4, libre");
    // an id with no port table closes it
    v.faceplate("room:server");
    expect(panel().hidden).toBe(true);
    expect(said).toEqual(["sw:s1", null]);
    expect(stringsFor("en").closeFaceplate).toBe("Close the faceplate");
    v.faceplate("sw:s1");
    v.destroy();
    expect(root.querySelector(".mae-faceplate")).toBeNull();
  });
});

const sub = (a: P3, b: P3): P3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a: P3, b: P3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
/** How far `p` is from the camera's line of sight, across the screen (0: in the middle). */
const acrossScreen = (cam: StackCamera, p: P3) => {
  const pose = cameraPose(cam, { centre: [0, 0, 0], radius: 1 });
  const off = sub(p, cam.target);
  return Math.hypot(dot(off, pose.right), dot(off, pose.up));
};

describe("reveal (Amendment 6)", () => {
  function opened(more: StackOptions = {}) {
    const calls: string[] = [];
    const o = open(
      {
        onSelect: (id) => calls.push(`select ${id}`),
        onFocus: (f) => calls.push(`focus ${f}`),
        ...more,
      },
      inventoryDoc(),
      true,
      true,
    );
    return { ...o, calls };
  }
  const floorOfNode = (s: Scene, id: string) => s.nodes.find((n) => n.id === id)?.floor;
  /** A small stage (a phone's map panel): framing a region alone leaves more to zoom. */
  function smallStage(w: number, h: number): () => void {
    const size = (v: number) => ({ configurable: true, get: () => v });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", size(w));
    Object.defineProperty(HTMLElement.prototype, "clientHeight", size(h));
    return () => {
      Object.defineProperty(HTMLElement.prototype, "clientWidth", size(W));
      Object.defineProperty(HTMLElement.prototype, "clientHeight", size(H));
    };
  }

  it("focuses a device's floor, selects it and lands where its rack's devices can be clicked", async () => {
    const { v, r, calls } = opened();
    await frame();
    const home = r.cameras.at(-1)!.zoom;
    expect(v.thinIn("rack:s1")).toBe(true);
    v.reveal("dev:s1-1");
    await frame();
    const floor = floorOfNode(r.scenes[0]!, "dev:s1-1")!;
    expect(calls).toEqual([`focus ${floor}`, "select dev:s1-1"]);
    expect(r.paints.at(-1)!.roles.get("dev:s1-1")).toBe("selected");
    expect(r.cameras.at(-1)!.zoom).toBeGreaterThan(home);
    expect(v.thinIn("rack:s1")).toBe(false);
    // it ends on the machine, not the middle of its rack: on the line of sight
    const base = r.scenes[0]!.nodes.find((n) => n.id === "dev:s1-1")!.base;
    expect(acrossScreen(r.cameras.at(-1)!, base)).toBeLessThan(1e-9);
    // again: nothing moves
    const cam = r.cameras.at(-1)!;
    v.reveal("dev:s1-1");
    await frame();
    expect(r.cameras.at(-1)!.zoom).toBeCloseTo(cam.zoom, 9);
    expect(r.cameras.at(-1)!.target).toEqual(cam.target);
  });

  it("frames a room's own region: its centre in the middle of the stage, closer than its floor", async () => {
    const { v, r } = opened();
    await frame();
    const scene = r.scenes[0]!;
    const room = scene.regions.find((x) => x.id === "room:server" && x.role === "region")!;
    v.focus(room.floor);
    await frame();
    const floorZoom = r.cameras.at(-1)!.zoom;
    v.reveal("room:server");
    await frame();
    const cam = r.cameras.at(-1)!;
    expect(cam.zoom).toBeGreaterThan(floorZoom);
    const y = scene.floors.find((f) => f.id === room.floor)!.y;
    const corners = rectCorners(y, room);
    const centre = corners
      .reduce<P3>((a, p) => [a[0] + p[0], a[1] + p[1], a[2] + p[2]], [0, 0, 0])
      .map((c) => c / corners.length) as unknown as P3;
    expect(acrossScreen(cam, centre)).toBeLessThan(1e-9);
  });

  it("opens a region that folds the element into a count", async () => {
    const { v, r } = opened({ collapseSmall: true });
    await frame();
    v.setCamera({ zoom: r.cameras.at(-1)!.zoom / 3 });
    await frame();
    const drawn = new Set(r.scenes.at(-1)!.nodes.map((n) => n.id));
    const member = nodeButtons().find((b) => !drawn.has(b.dataset.id!))!.dataset.id!;
    expect(v.collapsed(member)).not.toBe(false);
    v.reveal(member);
    await frame();
    expect(v.collapsed(member)).toBe(false);
    expect(button(member).hidden).toBe(false);
  });

  it("on a small stage, zooms on until what framing alone leaves folded opens", async () => {
    const restore = smallStage(160, 110);
    try {
      const { v } = opened({ collapseSmall: true });
      await frame();
      for (const id of ["rack:l3", "dev:nas-1"]) {
        v.focus(null);
        await frame();
        expect(v.collapsed(id)).not.toBe(false);
        v.reveal(id);
        await frame();
        expect(v.collapsed(id)).toBe(false);
        expect(button(id).hidden).toBe(false);
      }
    } finally {
      restore();
    }
  });

  it("does nothing for an id the view does not draw", async () => {
    const { v, r, calls } = opened();
    await frame();
    v.reveal("dev:s1-1");
    await frame();
    calls.length = 0;
    const cameras = r.cameras.length;
    v.reveal("nope");
    await frame();
    expect(calls).toEqual([]);
    expect(r.cameras).toHaveLength(cameras);
    expect(r.paints.at(-1)!.roles.get("dev:s1-1")).toBe("selected");
  });
});
