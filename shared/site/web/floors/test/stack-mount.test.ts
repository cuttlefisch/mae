// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The solid view joined (ADR-122 Amendment 1), with a fake renderer: WebGL is
// not in happy-dom, and every word and hit target is DOM, which is what is
// tested here. The renderer's own batching is tested in stack-batches.
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  FloorsWebGLUnavailable,
  type P3,
  type Renderer,
  type Scene,
  type Paint,
  type StackCamera,
} from "../src/stack/contract";
import { mount, type StackOptions } from "../src/stack/mount";
import type { FocusGraph } from "../src/stack/focus-graph";
import { exampleDoc } from "./fixture";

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
}

/** An orthographic projection anyone can check by hand: x → right, y → up, z → down the page a little. */
function fake(): Fake {
  const f: Fake = {
    scenes: [],
    paints: [],
    cameras: [],
    renders: 0,
    destroys: 0,
    setScene: (s) => void f.scenes.push(s),
    paint: (p) => void f.paints.push(p),
    setCamera: (c) => void f.cameras.push(c),
    setTheme: () => {},
    resize: () => {},
    project: (p: P3) => ({ x: W / 2 + p[0] * 30, y: H / 2 - p[1] * 30 + p[2] * 8 }),
    solidHeight: (_s, scale) => 0.6 * scale,
    render: () => void f.renders++,
    destroy: () => void f.destroys++,
  };
  return f;
}

const frame = () => new Promise<void>((r) => requestAnimationFrame(() => r()));
let root: HTMLElement;
let views: { destroy(): void }[] = [];

function open(opts: StackOptions = {}) {
  root = document.createElement("div");
  document.body.append(root);
  const r = fake();
  const v = mount(root, exampleDoc(), { renderer: () => r, locale: "es", ...opts });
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

describe("the solid view's overlay", () => {
  it("has one named button per node, carrying its floor", async () => {
    const doc = exampleDoc() as { nodes: { id: string; floor: string; label: string }[] };
    open();
    await frame();
    const ids = nodeButtons()
      .map((b) => b.dataset.id)
      .sort();
    expect(ids).toEqual(doc.nodes.map((n) => n.id).sort());
    for (const b of nodeButtons()) {
      const n = doc.nodes.find((x) => x.id === b.dataset.id)!;
      expect(b.dataset.floor).toBe(n.floor);
      expect(b.getAttribute("aria-label")).toContain(n.label);
    }
  });

  it("selects on click, marks the selection and its ties, and hides the untied", async () => {
    const onSelect = vi.fn();
    const { r } = open({ onSelect });
    await frame();
    nodeButtons()
      .find((b) => b.dataset.id === "m:svc-web")!
      .click();
    await frame();
    expect(onSelect).toHaveBeenLastCalledWith("m:svc-web");
    const last = r.paints.at(-1)!;
    const tied = [...last.roles]
      .filter(([, role]) => role === "tied")
      .map(([id]) => id)
      .sort();
    expect(tied.length).toBeGreaterThan(0);
    const on = shown();
    expect(on.find((b) => b.dataset.id === "m:svc-web")?.dataset.selected).toBe("true");
    expect(
      on
        .filter((b) => b.dataset.tied === "true")
        .map((b) => b.dataset.id)
        .sort(),
    ).toEqual(tied);
    expect(on.length).toBe(tied.length + 1); // nothing untied is a target while something is selected
    // the selection's same-floor link (svc-web -> svc-dns) is drawn, and lit
    expect(
      last.links.some(
        (l) => l.sameFloor && l.style === "lit" && [l.from, l.to].includes("m:svc-dns"),
      ),
    ).toBe(true);
  });

  it("never shows two overlapping labels", async () => {
    open();
    await frame();
    const boxes = [...root.querySelectorAll<HTMLElement>(".mae-floors3d-label")]
      .filter((l) => !l.hidden)
      .map((l) => ({
        x: parseFloat(l.style.left),
        y: parseFloat(l.style.top),
        w: (l.textContent ?? "").length * 6.8 + 8,
        h: 16,
      }));
    expect(boxes.length).toBeGreaterThan(0);
    for (let i = 0; i < boxes.length; i++)
      for (let j = i + 1; j < boxes.length; j++) {
        const [a, b] = [boxes[i]!, boxes[j]!];
        const overlap = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
        expect(overlap).toBe(false);
      }
  });

  it("keeps the selection across a layout switch, and tells the host", async () => {
    const onLayout = vi.fn();
    const { v, r } = open({ onLayout, controls: "host", layout: "chords" });
    v.select("m:svc-web");
    v.setLayout("bubbles");
    await frame();
    expect(onLayout).toHaveBeenCalledWith("bubbles");
    expect(r.scenes.length).toBe(2);
    expect(r.paints.at(-1)!.roles.get("m:svc-web")).toBe("selected");
    expect(shown().find((b) => b.dataset.selected === "true")?.dataset.id).toBe("m:svc-web");
  });

  it("deselects on Escape and walks the floors with PageUp", async () => {
    const onSelect = vi.fn();
    const onFocus = vi.fn();
    const { v } = open({ onSelect, onFocus });
    v.select("m:svc-web");
    const view = root.querySelector(".mae-floors3d")!;
    view.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(onSelect).toHaveBeenLastCalledWith(null);
    view.dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }));
    const lowest = (exampleDoc() as { floors: { id: string; order: number }[] }).floors.sort(
      (a, b) => a.order - b.order,
    )[0]!.id;
    expect(onFocus).toHaveBeenLastCalledWith(lowest);
  });

  it("draws its own switch and keeps the reader's layout, but not under host controls", async () => {
    open();
    const radios = [...root.querySelectorAll('[role="radio"]')];
    expect(radios.length).toBe(3);
    (radios.find((r) => r.getAttribute("aria-checked") !== "true") as HTMLElement).click();
    views.forEach((x) => x.destroy());
    views = [];
    const again = open();
    void again;
    const checked = root.querySelector('[role="radio"][aria-checked="true"]');
    expect(checked).not.toBeNull();
    expect(checked!.textContent).toBe(
      (radios.find((r) => r.getAttribute("aria-checked") === "true") ?? radios[0])!.textContent,
    );
    views.forEach((x) => x.destroy());
    views = [];
    open({ controls: "host" });
    expect(root.querySelectorAll('[role="radio"]').length).toBe(0);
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

describe("the solid view's input and lifecycle", () => {
  const pointer = (el: Element, type: string, x: number, y: number) =>
    el.dispatchEvent(
      new PointerEvent(type, { clientX: x, clientY: y, bubbles: true, pointerId: 1 }),
    );

  it("keeps the selection through an orbit drag, and clears it on a plain click", () => {
    const onSelect = vi.fn();
    const { v, r } = open({ onSelect });
    v.select("m:svc-web");
    const canvas = root.querySelector("canvas")!;
    pointer(canvas, "pointerdown", 100, 100);
    pointer(canvas, "pointermove", 160, 130);
    pointer(canvas, "pointerup", 160, 130);
    canvas.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(onSelect).toHaveBeenLastCalledWith("m:svc-web");
    expect(r.cameras.at(-1)!.yaw).not.toBe(r.cameras[0]!.yaw); // it did orbit
    pointer(canvas, "pointerdown", 100, 100);
    pointer(canvas, "pointerup", 101, 100);
    canvas.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(onSelect).toHaveBeenLastCalledWith(null);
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
    root.querySelector(".mae-floors3d")!.append(input);
    v.setCamera({ zoom: 2 });
    for (const key of ["0", "-", "+", "PageUp"]) {
      const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
      input.dispatchEvent(e);
      expect(e.defaultPrevented).toBe(false);
    }
    expect(r.cameras.at(-1)!.zoom).toBe(2);
    expect(onFocus).not.toHaveBeenCalled();
  });

  it("zooms with + - 0, and clamps the camera", () => {
    const { v, r } = open();
    const view = root.querySelector(".mae-floors3d")!;
    view.dispatchEvent(new KeyboardEvent("keydown", { key: "+", bubbles: true }));
    expect(r.cameras.at(-1)!.zoom).toBeCloseTo(1.25);
    view.dispatchEvent(new KeyboardEvent("keydown", { key: "-", bubbles: true }));
    expect(r.cameras.at(-1)!.zoom).toBeCloseTo(1);
    v.setCamera({ tilt: 500, zoom: 1e6 });
    expect(r.cameras.at(-1)!.tilt).toBeLessThanOrEqual(80);
    expect(r.cameras.at(-1)!.zoom).toBeLessThanOrEqual(8);
    view.dispatchEvent(new KeyboardEvent("keydown", { key: "0", bubbles: true }));
    expect(r.cameras.at(-1)).toEqual({ yaw: 32, tilt: 66, zoom: 1 });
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
    v.highlight(["m:svc-db", "m:vm-db"]);
    await frame();
    const marked = nodeButtons()
      .filter((b) => b.dataset.highlighted === "true")
      .map((b) => b.dataset.id)
      .sort();
    expect(marked).toEqual(["m:svc-db", "m:vm-db"]);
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

describe("links at rest (A5)", () => {
  it("draws them faint by default, hides them on request, and keeps the reader's choice", async () => {
    const { v, r } = open();
    const sameFloor = () => r.paints.at(-1)!.links.filter((l) => l.sameFloor);
    expect(sameFloor().length).toBeGreaterThan(0);
    expect(sameFloor().every((l) => l.style === "rest")).toBe(true);
    // beside a selection the others stay, dim
    v.select("m:svc-web");
    expect(r.paints.at(-1)!.links.some((l) => l.style === "dim")).toBe(true);
    const toggle = root.querySelector<HTMLButtonElement>('[role="switch"].mae-floors-rest-toggle')!;
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    toggle.click();
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(r.paints.at(-1)!.links.every((l) => l.style === "lit")).toBe(true);
    v.select(null);
    expect(r.paints.at(-1)!.links).toEqual([]);
    // a fresh view opens on the stored choice
    views.forEach((x) => x.destroy());
    views = [];
    const again = open();
    expect(again.r.paints.at(-1)!.links).toEqual([]);
    expect(root.querySelector(".mae-floors-rest-toggle")!.getAttribute("aria-checked")).toBe(
      "false",
    );
  });
});

describe("some_hidden (agreed wording with the vendoring site)", () => {
  const withHidden = (on: boolean) => ({ ...exampleDoc(), some_hidden: on });
  const note = () => root.querySelector<HTMLElement>(".mae-floors3d-hidden-note");

  it("says so, in exactly the agreed words, as a note, in English by default and Spanish for es", () => {
    root = document.createElement("div");
    document.body.append(root);
    views.push(mount(root, withHidden(true), { renderer: () => fake(), locale: "en" }));
    expect(note()?.textContent).toBe("Some items are in KBs you can't read.");
    expect(note()?.getAttribute("role")).toBe("note");
    views.forEach((v) => v.destroy());
    views = [];
    root = document.createElement("div");
    document.body.append(root);
    views.push(mount(root, withHidden(true), { renderer: () => fake(), locale: "es" }));
    expect(note()?.textContent).toBe("Algunos elementos están en KBs que no puedes leer.");
  });

  it("is absent when nothing is withheld, and under host controls (the host shows its own)", () => {
    root = document.createElement("div");
    document.body.append(root);
    views.push(mount(root, withHidden(false), { renderer: () => fake(), locale: "en" }));
    expect(note()).toBeNull();
    views.forEach((v) => v.destroy());
    views = [];
    root = document.createElement("div");
    document.body.append(root);
    views.push(
      mount(root, withHidden(true), { renderer: () => fake(), locale: "en", controls: "host" }),
    );
    expect(note()).toBeNull();
  });
});
