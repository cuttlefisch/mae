// SPDX-License-Identifier: GPL-3.0-or-later
// The solid floors view's named browser tests (ADR-122 Amendment 2, B6). The
// logic is unit-tested; these check what only a real browser shows, with the
// real WebGL renderer, on the fictional inventory estate:
//   - left-drag orbits, right-drag pans, the wheel zooms;
//   - a drag does not select, a click does, and with one node selected one
//     click on another selects it (one onSelect, no clear first);
//   - the layer labels sit beside their slabs and focus a floor on click;
//   - a rack is drawn as an elevation, its items top-down (B9);
//   - a click at any visible node's target lands on it: no region label and no
//     neighbouring rack item covers it;
//   - there is no floor list and no layout switch.
// It saves a screenshot per engine to out/ for a person to look at.

import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import puppeteer from "puppeteer-core";

const here = dirname(fileURLToPath(import.meta.url));
const out = resolve(here, "out");
const fixture = resolve(
  here,
  "../../../../kb/tests/fixtures/floor-inventory/expected/floor_model.json",
);

const ENGINES = [
  {
    name: "chromium",
    launch: {
      executablePath: process.env.MAE_CHROMIUM ?? "/usr/bin/chromium-browser",
      headless: true,
      // WebGL without a GPU: SwiftShader
      args: [
        "--no-sandbox",
        "--disable-setuid-sandbox",
        "--use-angle=swiftshader",
        "--enable-unsafe-swiftshader",
      ],
    },
  },
  {
    name: "firefox",
    launch: {
      browser: "firefox",
      executablePath: process.env.MAE_FIREFOX ?? "/usr/bin/firefox",
      headless: true,
      args: ["-no-remote"],
    },
  },
];

async function page() {
  mkdirSync(out, { recursive: true });
  const bundle = await build({
    entryPoints: [resolve(here, "../src/stack/index.ts")],
    bundle: true,
    format: "iife",
    globalName: "MaeStack",
    write: false,
  });
  const css = readFileSync(resolve(here, "../src/stack/floors3d.css"), "utf8");
  const html = `<!doctype html><html lang="en"><meta charset="utf-8">
<style>body{margin:0;font:14px sans-serif}#root{width:1200px;height:800px}${css}</style>
<div id="root"></div>
<script>${bundle.outputFiles[0].text}</script>
<script>window.DOC = ${readFileSync(fixture, "utf8")};</script>`;
  const path = resolve(out, "stack.html");
  writeFileSync(path, html);
  return "file://" + path;
}

/** Two frames: the view draws on the next animation frame. */
const frames = (p) =>
  p.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** The centre of an element, in page pixels. */
const centreOf = (p, selector) =>
  p.evaluate((s) => {
    const e = document.querySelector(s);
    if (!e || e.hidden) return null;
    const r = e.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  }, selector);

/** A point on the stage clear of every hit target and label, for drags and empty clicks. */
const emptyPoint = (p) =>
  p.evaluate(() => {
    const stage = document.querySelector(".mae-floors3d-stage").getBoundingClientRect();
    const boxes = [
      ...document.querySelectorAll(
        ".mae-floors3d-node, .mae-floors3d-label, .mae-floors3d-region, .mae-floors3d-layer",
      ),
    ]
      .filter((e) => !e.hidden)
      .map((e) => e.getBoundingClientRect());
    for (let y = stage.top + 100; y < stage.bottom - 100; y += 10)
      for (let x = stage.left + 100; x < stage.right - 100; x += 10) {
        const near = boxes.some(
          (b) => x > b.left - 30 && x < b.right + 30 && y > b.top - 30 && y < b.bottom + 30,
        );
        if (!near) return { x, y };
      }
    return null;
  });

/** Every visible node whose target's centre is not what a click there hits, and what is. */
const covered = (p) =>
  p.evaluate(() =>
    [...document.querySelectorAll(".mae-floors3d-node")]
      // a rack item too thin to click takes no pointer events (hit-box.ts)
      .filter((b) => !b.hidden && b.dataset.thin !== "true")
      .flatMap((b) => {
        const r = b.getBoundingClientRect();
        const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
        // off the stage, so nothing can be clicked there
        const s = document.querySelector(".mae-floors3d-stage").getBoundingClientRect();
        if (x < s.left || x > s.right || y < s.top || y > s.bottom) return [];
        const top = document.elementFromPoint(x, y);
        if (top === b || b.contains(top)) return [];
        return [`${b.dataset.id} under ${top?.className} ${top?.dataset?.id ?? ""}`];
      }),
  );

const url = await page();

for (const engine of ENGINES) {
  test(`solid floors view in ${engine.name}`, async () => {
    const browser = await puppeteer.launch(engine.launch);
    const errors = [];
    try {
      const p = await browser.newPage();
      await p.setViewport({ width: 1280, height: 900 });
      p.on("pageerror", (e) => errors.push(String(e)));
      await p.goto(url, { waitUntil: "load" });
      await p.evaluate(() => {
        window.log = { select: [], camera: [], focus: [] };
        window.view = window.MaeStack.mount(document.getElementById("root"), window.DOC, {
          onSelect: (id) => window.log.select.push(id),
          onCamera: (c) => window.log.camera.push(c),
          onFocus: (f) => window.log.focus.push(f),
        });
      });
      await frames(p);
      const log = () => p.evaluate(() => window.log);
      const reset = () =>
        p.evaluate(() => {
          window.log.select = [];
          window.log.camera = [];
          window.log.focus = [];
        });

      // No floor list and no layout switch.
      const extras = await p.evaluate(
        () =>
          document.querySelectorAll('[role="radiogroup"], [role="radio"], ul, ol, select').length,
      );
      assert.equal(extras, 0, "a layout switch or a floor list is drawn");

      // ---- one click selects ---------------------------------------------------
      const targets = await p.evaluate(() =>
        [...document.querySelectorAll(".mae-floors3d-node")]
          // a rack item too thin to click at this zoom takes no clicks (hit-box.ts)
          .filter((b) => !b.hidden && b.dataset.thin !== "true")
          .map((b) => b.dataset.id),
      );
      assert.ok(targets.length >= 2, `only ${targets.length} visible hit targets`);
      const [a, b] = [targets[0], targets[Math.floor(targets.length / 2)]];
      const clickNode = async (id) => {
        const c = await centreOf(p, `.mae-floors3d-node[data-id="${id}"]`);
        assert.ok(c, `${id} has no visible hit target`);
        await p.mouse.click(c.x, c.y);
        await frames(p);
      };
      await clickNode(a);
      assert.deepEqual((await log()).select, [a], "a click did not select");
      await reset();
      await clickNode(b);
      assert.deepEqual(
        (await log()).select,
        [b],
        "with one node selected, a click on another did not select it alone",
      );
      // the clicked node's target is still there and marked
      const marked = await p.evaluate(
        (id) =>
          document.querySelector(`.mae-floors3d-node[data-id="${id}"]`)?.dataset.selected ===
          "true",
        b,
      );
      assert.ok(marked, "the selection is not marked");

      // ---- a drag never selects; left-drag orbits -----------------------------------
      const empty = await emptyPoint(p);
      assert.ok(empty, "no empty point on the stage");
      await reset();
      await p.mouse.move(empty.x, empty.y);
      await p.mouse.down();
      await p.mouse.move(empty.x + 80, empty.y + 30, { steps: 8 });
      await p.mouse.up();
      await frames(p);
      let l = await log();
      assert.deepEqual(l.select, [], "an orbit drag changed the selection");
      assert.equal(l.camera.length, 1, "an orbit drag did not settle once");
      assert.notEqual(l.camera[0].yaw, 32, "a left-drag did not orbit");

      // ---- right-drag pans -------------------------------------------------------
      await reset();
      const before = l.camera[0];
      await p.mouse.move(empty.x, empty.y);
      await p.mouse.down({ button: "right" });
      await p.mouse.move(empty.x - 60, empty.y + 40, { steps: 6 });
      await p.mouse.up({ button: "right" });
      await frames(p);
      l = await log();
      assert.equal(l.select.length, 0, "a pan drag changed the selection");
      assert.equal(l.camera.length, 1, "a right-drag did not settle once");
      const panned = l.camera[0];
      assert.equal(panned.yaw, before.yaw, "a right-drag changed the yaw");
      assert.equal(panned.tilt, before.tilt, "a right-drag changed the tilt");
      assert.notDeepEqual(panned.target, before.target, "a right-drag did not pan");

      // ---- the wheel zooms ----------------------------------------------------------
      await reset();
      await p.mouse.move(empty.x, empty.y);
      await p.mouse.wheel({ deltaY: -100 });
      await frames(p);
      l = await log();
      assert.ok(l.camera.length >= 1, "the wheel did not move the camera");
      assert.ok(l.camera.at(-1).zoom > panned.zoom, "the wheel did not zoom in");

      // ---- a click on empty space clears -----------------------------------------
      await reset();
      const clear = await emptyPoint(p);
      await p.mouse.click(clear.x, clear.y);
      await frames(p);
      assert.deepEqual((await log()).select, [null], "a click on empty space did not clear");

      // ---- layer labels --------------------------------------------------------------
      await p.evaluate(() => window.view.resetView());
      await frames(p);
      const layers = await p.evaluate(() => {
        const stage = document.querySelector(".mae-floors3d-stage").getBoundingClientRect();
        return [...document.querySelectorAll(".mae-floors3d-layer")].map((e) => {
          const r = e.getBoundingClientRect();
          return {
            floor: e.dataset.floor,
            text: e.textContent,
            hidden: e.hidden,
            inside:
              r.left >= stage.left &&
              r.right <= stage.right &&
              r.top >= stage.top &&
              r.bottom <= stage.bottom,
            y: r.top + r.height / 2,
          };
        });
      });
      const floors = stackedFloors();
      assert.deepEqual(
        layers.map((x) => x.floor),
        floors.map((f) => f.id),
        "one layer label per floor, in order",
      );
      const shown = layers.filter((x) => !x.hidden);
      assert.ok(shown.length >= 2, `only ${shown.length} layer labels at Home`);
      for (const x of shown) assert.ok(x.inside, `${x.floor}'s label is outside the stage`);
      // a higher floor's label is higher on screen at the Home view
      for (let i = 1; i < shown.length; i++)
        assert.ok(
          shown[i].y < shown[i - 1].y,
          `${shown[i].floor}'s label is below the floor under it`,
        );
      await p.screenshot({ path: resolve(out, `stack-${engine.name}-home.png`) });

      // ---- a click at any visible node's target lands on that node ---------------------
      // Neither a region's label nor a neighbouring rack item's target covers it,
      // at this size and at a wide one (the host's 1920 px).
      assert.deepEqual(await covered(p), [], "a node's hit target is covered at 1200 px");
      await p.setViewport({ width: 1920, height: 1080 });
      await p.evaluate(() => {
        Object.assign(document.getElementById("root").style, { width: "1900px", height: "1000px" });
        window.view.resetView();
      });
      await frames(p);
      await frames(p);
      assert.deepEqual(await covered(p), [], "a node's hit target is covered at 1900 px");
      await p.setViewport({ width: 1280, height: 900 });
      await p.evaluate(() => {
        Object.assign(document.getElementById("root").style, { width: "", height: "" });
        window.view.resetView();
      });
      await frames(p);
      await frames(p);

      // ---- a rack is an elevation: rack S1's items read top-down on screen ----------
      // U20-19, U18-17 and U2-1: the top U is at the back, so higher on screen at Home
      const rackS1 = [];
      for (const id of ["dev:s1-1", "dev:s1-2", "ups:s1"]) {
        const c = await centreOf(p, `.mae-floors3d-node[data-id="${id}"]`);
        assert.ok(c, `${id} has no visible hit target`);
        rackS1.push(c.y);
      }
      assert.ok(
        rackS1[0] < rackS1[1] && rackS1[1] < rackS1[2],
        `rack S1 is not top-down on screen: ${rackS1.join(", ")}`,
      );
      // At Home rack S1's devices are too small to click. Centring on the
      // rack (what double-click does) zooms in until each is clickable, and a
      // click on one selects that one (fixed round targets on adjacent Us
      // overlapped, so a click on dev:s1-1 selected dev:s1-2).
      assert.equal(
        await p.evaluate(() => window.view.thinIn("rack:s1")),
        true,
        "rack S1 is not thin at Home",
      );
      await p.evaluate(() => window.view.centreOn("rack:s1"));
      await frames(p);
      await frames(p);
      const thick = await p.evaluate(() =>
        ["dev:s1-1", "dev:s1-2", "ups:s1"].map(
          (id) => document.querySelector(`.mae-floors3d-node[data-id="${id}"]`).dataset.thin,
        ),
      );
      assert.deepEqual(
        thick,
        ["false", "false", "false"],
        "rack S1's items are not clickable after centreOn",
      );
      assert.equal(
        await p.evaluate(() => window.view.thinIn("rack:s1")),
        false,
        "rack S1 is still thin after centreOn",
      );
      assert.deepEqual(
        await covered(p),
        [],
        "a node's hit target is covered, zoomed in on rack S1",
      );
      await reset();
      await clickNode("dev:s1-1");
      assert.deepEqual((await log()).select, ["dev:s1-1"], "a click on dev:s1-1 selected another");
      await p.evaluate(() => {
        window.view.select(null);
        window.view.resetView();
      });
      await frames(p);
      await frames(p);

      const conflicted = await p.evaluate(() =>
        [...document.querySelectorAll('.mae-floors3d-node[data-conflict="true"]')]
          .map((b) => b.dataset.id)
          .sort(),
      );
      assert.deepEqual(conflicted, ["dev:array-l4", "ups:l4"], "the conflict is not named");
      await reset();
      const layer = shown[1];
      const lc = await centreOf(p, `.mae-floors3d-layer[data-floor="${layer.floor}"]`);
      await p.mouse.click(lc.x, lc.y);
      await frames(p);
      assert.deepEqual((await log()).focus, [layer.floor], "a layer label did not focus its floor");

      await frames(p);
      await p.screenshot({ path: resolve(out, `stack-${engine.name}.png`) });
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
}

/** The fixture's floors, bottom-up, as the view stacks them. */
function stackedFloors() {
  const doc = JSON.parse(readFileSync(fixture, "utf8"));
  return [...doc.floors].sort((x, y) => x.order - y.order);
}
