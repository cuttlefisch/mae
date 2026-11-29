// SPDX-License-Identifier: GPL-3.0-or-later
// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { mount } from "../src/mount";
import { fixedColumn } from "../src/rail";
import { ModelError } from "../src/model";
import { example, exampleDoc } from "./fixture";

describe("mount", () => {
  it("admits the raw JSON itself and draws nothing for a dangling id", () => {
    const root = document.createElement("div");
    const h = mount(root, exampleDoc());
    expect(root.querySelectorAll(".mae-floors-node").length).toBe(30);
    h.destroy();
    const bad = exampleDoc();
    (bad.links as { from: string; to: string; rel: string }[]).push({
      from: "nowhere",
      to: "nowhere-either",
      rel: "uses",
    });
    expect(() => mount(root, bad)).toThrow(ModelError);
    expect(root.children.length).toBe(0);
  });

  it("Enter on a focused node selects it", () => {
    const root = document.createElement("div");
    const seen: (string | null)[] = [];
    const h = mount(root, example(), { onSelect: (id) => seen.push(id) });
    const node = root.querySelector<SVGElement>(".mae-floors-node")!;
    node.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(seen).toEqual([node.dataset.id]);
    h.destroy();
  });

  it("draws one floor per facet value, every node once, and the rail beside them", () => {
    const root = document.createElement("div");
    const h = mount(root, example());
    expect(root.querySelectorAll(".mae-floors-floor").length).toBe(6);
    expect(root.querySelectorAll(".mae-floors-node").length).toBe(30);
    expect(root.querySelectorAll(".mae-floors-rail-entry").length).toBe(3);
    expect(root.querySelectorAll(".mae-floors-aspect").length).toBe(2);
    h.destroy();
    expect(root.children.length).toBe(0);
  });

  it("selecting draws the stairs and reports the selection; Escape-free deselect clears them", () => {
    const root = document.createElement("div");
    const seen: (string | null)[] = [];
    const h = mount(root, example(), { onSelect: (id) => seen.push(id) });
    h.select("r:sys-owner");
    expect(root.querySelectorAll(".mae-floors-stair").length).toBe(5);
    h.select(null);
    expect(root.querySelectorAll(".mae-floors-stair").length).toBe(0);
    expect(seen).toEqual(["r:sys-owner", null]);
    h.destroy();
  });

  it("a links-to tie is drawn as its own, weaker kind", () => {
    const root = document.createElement("div");
    const h = mount(root, example());
    h.select("d:web-design");
    expect(root.querySelectorAll(".mae-floors-stair-links-to").length).toBe(1);
    h.destroy();
  });

  it("focusing a floor marks the others as context (their labels hidden)", () => {
    const root = document.createElement("div");
    const h = mount(root, example());
    h.focus("f:platform");
    expect(root.querySelectorAll(".mae-floors-floor.is-focused").length).toBe(1);
    expect(root.querySelectorAll(".mae-floors-floor.is-context").length).toBe(5);
    h.destroy();
  });

  it("no label reaches the page as markup", () => {
    const m = example();
    m.nodes[0]!.label = "<img src=x onerror=alert(1)>";
    const root = document.createElement("div");
    const h = mount(root, m);
    expect(root.querySelector("img")).toBeNull();
    h.destroy();
  });

  it("the rail strategy is the caller's choice", () => {
    const root = document.createElement("div");
    let calls = 0;
    const h = mount(root, example(), { railStrategy: (g, s) => (calls++, fixedColumn(g, s)) });
    expect(calls).toBe(1);
    h.destroy();
  });
  it("zooms only a focused floor, and a new focus starts from the whole floor", () => {
    const root = document.createElement("div");
    const h = mount(root, example());
    const stack = () => root.querySelector<HTMLElement>(".mae-floors-stack")!.style.transform;
    const before = stack();
    h.zoomBy(2);
    expect(stack()).toBe(before); // nothing focused: no zoom
    h.focus("f:service");
    const whole = stack();
    h.zoomBy(2);
    expect(stack()).not.toBe(whole);
    expect(stack()).toContain("scale(2)");
    h.focus("f:platform");
    expect(stack()).toContain("scale(1)");
    h.focus("f:service");
    expect(stack()).toBe(whole);
    h.zoomBy(2);
    h.resetView();
    expect(stack()).toBe(whole);
    h.destroy();
  });
  it("makes the context floors inert while a floor is focused, and only then", () => {
    const root = document.createElement("div");
    const h = mount(root, example());
    const inert = () =>
      [...root.querySelectorAll<HTMLElement>(".mae-floors-floor[inert]")].map(
        (p) => p.dataset.floor,
      );
    expect(inert()).toEqual([]);
    h.focus("f:service");
    const all = [...root.querySelectorAll<HTMLElement>(".mae-floors-floor")].map(
      (p) => p.dataset.floor,
    );
    expect(inert().sort()).toEqual(all.filter((f) => f !== "f:service").sort());
    h.focus(null);
    expect(inert()).toEqual([]);
    h.destroy();
  });
  it("draws a group as a stacked ring, never as text on the floor", () => {
    const root = document.createElement("div");
    const h = mount(root, example());
    const g = root.querySelector<SVGElement>('.mae-floors-node[data-id="i:sw-spare"]')!;
    expect(g.querySelectorAll("text").length).toBe(0);
    expect(g.querySelectorAll(".mae-floors-stacked").length).toBe(1);
    expect(g.querySelectorAll(".mae-floors-dot").length).toBe(1);
    expect(g.getAttribute("aria-label")).toContain("×2");
    expect(root.querySelectorAll(".mae-floors-floor text").length).toBe(0);
    h.destroy();
  });
});
