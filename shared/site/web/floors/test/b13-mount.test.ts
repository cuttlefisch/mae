// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// B13's estate mounts as a host would mount it, at every variant, in the
// faceplate's host mode the session route uses.
import { afterEach, beforeAll, expect, it } from "vitest";
import type { P3, Renderer } from "../src/stack/contract";
import { mount } from "../src/stack/mount";
import { scaleEstate } from "../src/b13/estate";
import { B13_VARIANTS } from "../src/b13/tasks";

const W = 1200;
const H = 800;
beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => W });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => H,
  });
});
afterEach(() => void (document.body.textContent = ""));

const frame = () => new Promise<void>((r) => requestAnimationFrame(() => r()));

function renderer(): Renderer & { scenes: number } {
  const f = {
    scenes: 0,
    setScene: () => void f.scenes++,
    paint: () => {},
    setCamera: () => {},
    setTheme: () => {},
    resize: () => {},
    project: (p: P3) => ({ x: W / 2 + p[0] * 4, y: H / 2 - p[1] * 4 + p[2] }),
    solidHeight: (_s: unknown, scale: number) => 0.6 * scale,
    pick: () => null,
    render: () => {},
    destroy: () => {},
  };
  return f;
}

it("mounts the B13 estate, opens a panel's faceplate and takes each variant", async () => {
  const root = document.createElement("div");
  document.body.append(root);
  const r = renderer();
  const picked: (string | null)[] = [];
  const v = mount(root, scaleEstate(), {
    renderer: () => r,
    locale: "en",
    faceplate: "host",
    onFaceplate: (id) => void picked.push(id),
  });
  await frame();
  expect(r.scenes).toBeGreaterThan(0);
  expect(root.querySelectorAll(".mae-floors3d-node").length).toBeGreaterThan(500);
  v.faceplate("pp:1-1");
  expect(picked).toEqual(["pp:1-1"]);
  for (const k of B13_VARIANTS) {
    v.setCollapseClearance(k);
    await frame();
  }
  v.setCollapseClearance(null);
  await frame();
  v.destroy();
});
