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
} from "../src/stack/contract";
import { mount, type StackOptions } from "../src/stack/mount";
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
}

/** An orthographic projection anyone can check by hand: x → right, y → up, z → down the page a little. */
function fake(): Fake {
  const f: Fake = {
    scenes: [],
    paints: [],
    setScene: (s) => void f.scenes.push(s),
    paint: (p) => void f.paints.push(p),
    setCamera: () => {},
    setTheme: () => {},
    resize: () => {},
    project: (p: P3) => ({ x: W / 2 + p[0] * 30, y: H / 2 - p[1] * 30 + p[2] * 8 }),
    solidHeight: (_s, scale) => 0.6 * scale,
    render: () => {},
    destroy: () => {},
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
