// SPDX-License-Identifier: GPL-3.0-or-later
// The solid floors view's named browser tests (ADR-122 Amendment 2, B6). The
// logic is unit-tested; these check what only a real browser shows, with the
// real WebGL renderer, on the fictional inventory estate:
//   - left-drag orbits, right-drag pans, the wheel zooms;
//   - a drag does not select, a click does, and with one node selected one
//     click on another selects it (one onSelect, no clear first);
//   - the layer labels are on their slabs and focus a floor on click;
//   - a rack is drawn as an elevation, its items top-down (B9);
//   - a click anywhere on what is drawn takes it, at any yaw and tilt and
//     zoomed out, where by default nothing collapses;
//   - there is no floor list and no layout switch;
//   - a device's faceplate (B12) opens on double-click, a click at any cell
//     lands on it, keyboard focus is drawn, a host's button rule resizes no
//     cell, a picked port lights its path's nodes, and Shift+Enter on a
//     focused device opens it as double-click does.
// It saves a screenshot per engine to out/ for a person to look at.

import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import puppeteer from "puppeteer-core";
import { WEBGL_ENGINES as ENGINES } from "./engines.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const out = resolve(here, "out");
const fixture = resolve(
  here,
  "../../../../kb/tests/fixtures/floor-inventory/expected/floor_model.json",
);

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

/**
 * Every visible node whose middle a click does not reach the canvas at: a
 * floor's label lies over it. The node targets take no pointer (the canvas
 * picks what is drawn, Amendment 5), and a region's label or chip passes its
 * click to what is drawn under it, so nothing else may.
 */
const covered = (p) =>
  p.evaluate(() =>
    [...document.querySelectorAll(".mae-floors3d-node")]
      .filter((b) => !b.hidden)
      .flatMap((b) => {
        const r = b.getBoundingClientRect();
        const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
        // off the stage, so nothing can be clicked there
        const s = document.querySelector(".mae-floors3d-stage").getBoundingClientRect();
        if (x < s.left || x > s.right || y < s.top || y > s.bottom) return [];
        const top = document.elementFromPoint(x, y);
        if (top?.tagName === "CANVAS") return [];
        // a region's label or chip passes a pointer's click to what is drawn under it
        if (top?.matches(".mae-floors3d-region")) return [];
        return [`${b.dataset.id} under ${top?.className} ${top?.dataset?.id ?? ""}`];
      }),
  );

/**
 * Every visible node's target centre (a solid's middle, a rack item's top
 * face), in page px, with its floor. Not a rack item too thin to click
 * (hit-box.ts: a click lands on whole pixels, and a face a pixel or two deep
 * can be missed; zooming in makes it clickable), and not one a floor's label
 * lies over (`covered` reports those).
 */
const middles = (p) =>
  p.evaluate(() => {
    const s = document.querySelector(".mae-floors3d-stage").getBoundingClientRect();
    return [...document.querySelectorAll(".mae-floors3d-node")]
      .filter((b) => !b.hidden && b.dataset.thin !== "true")
      .map((b) => {
        const r = b.getBoundingClientRect();
        const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
        return { id: b.dataset.id, floor: b.dataset.floor, x, y };
      })
      .filter((m) => m.x > s.left && m.x < s.right && m.y > s.top && m.y < s.bottom)
      .filter((m) => {
        const top = document.elementFromPoint(m.x, m.y);
        return top?.tagName === "CANVAS" || top?.matches(".mae-floors3d-region");
      });
  });

/** What one click at (x, y) selects (null: it cleared or took nothing), the selection cleared after. */
async function clickTakes(p, x, y) {
  await p.evaluate(() => {
    window.view.select(null);
    window.log.select = [];
  });
  // a click far away first, so the browser never counts this one as the
  // second of a double click (Firefox does, for two quick clicks close by)
  await p.mouse.click(1, 1);
  await p.evaluate(() => (window.log.select = []));
  await p.mouse.click(x, y);
  await frames(p);
  const got = await p.evaluate(() => window.log.select.at(-1) ?? null);
  await p.evaluate(() => window.view.select(null));
  return got;
}

/**
 * Every visible node a click at its solid's middle does not select, and what
 * it selected instead. What is drawn there is the node itself or something in
 * front of it: along the view ray, which descends, that is a node on a higher
 * floor, or on its own floor one nearer the camera, so lower on screen. Never
 * nothing (the ray meets its solid), and never something behind it.
 */
async function wrongPicks(p) {
  const order = new Map(
    (
      await p.evaluate(() =>
        [...window.DOC.floors].sort((a, b) => a.order - b.order).map((f) => f.id),
      )
    ).map((f, i) => [f, i]),
  );
  const all = await middles(p);
  const at = new Map(all.map((m) => [m.id, m]));
  const wrong = [];
  let own = 0;
  for (const m of all) {
    const got = await clickTakes(p, m.x, m.y);
    if (got === m.id) {
      own++;
      continue;
    }
    const o = got === null ? undefined : at.get(got);
    const front =
      o !== undefined &&
      (order.get(o.floor) > order.get(m.floor) || (o.floor === m.floor && o.y >= m.y - 1));
    if (!front) wrong.push(`${m.id} took ${got}`);
  }
  return { wrong, own, of: all.length };
}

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
      // (re)mounts the view with these options, logging what it says
      const remount = (more = {}) =>
        p.evaluate((more) => {
          window.view?.destroy();
          window.log = { select: [], camera: [], focus: [], faceplate: [] };
          window.view = window.MaeStack.mount(document.getElementById("root"), window.DOC, {
            onFaceplate: (id) => window.log.faceplate.push(id),
            onSelect: (id) => window.log.select.push(id),
            onCamera: (c) => window.log.camera.push(c),
            onFocus: (f) => window.log.focus.push(f),
            ...more,
          });
        }, more);
      await remount();
      await frames(p);
      const log = () => p.evaluate(() => window.log);
      const reset = () =>
        p.evaluate(() => {
          window.log.select = [];
          window.log.camera = [];
          window.log.focus = [];
        });

      // ---- a host's own button rule never resizes the view's controls -------------
      // A host's reset (here, a hostile one) loses to the module's own rules:
      // every control keeps its box, so labels neither inflate nor overlap.
      const boxes = () =>
        p.evaluate(() =>
          Object.fromEntries(
            [
              ...document.querySelectorAll(
                ".mae-floors3d-node, .mae-floors3d-region, .mae-floors3d-layer, " +
                  ".mae-floors3d-reset, .mae-floors-here-toggle",
              ),
            ]
              .filter((e) => !e.hidden)
              .map((e) => {
                const r = e.getBoundingClientRect();
                const d = e.dataset;
                return [
                  `${e.className} ${d.id ?? ""} ${d.floor ?? ""} ${d.region ?? ""}`,
                  [r.left, r.top, r.width, r.height].map((v) => Math.round(v * 2) / 2),
                ];
              }),
          ),
        );
      const settle = async () => {
        await p.evaluate(() => window.view.resetView());
        await frames(p);
        await frames(p);
      };
      await settle();
      const clean = await boxes();
      assert.ok(
        Object.keys(clean).some((k) => k.startsWith("mae-floors3d-region")) &&
          Object.keys(clean).some((k) => k.startsWith("mae-floors3d-layer")),
        "no region or layer label to measure",
      );
      await p.evaluate(() => {
        const s = document.createElement("style");
        s.id = "hostile-host";
        s.textContent =
          "button{min-height:44px;min-width:88px;height:48px;width:160px;margin:6px;" +
          "padding:12px 24px;border:4px solid red;box-sizing:content-box;line-height:3;" +
          "font-size:22px;letter-spacing:3px;word-spacing:9px;text-transform:uppercase;" +
          "text-indent:8px;text-align:left;vertical-align:middle;max-width:40px;max-height:20px}";
        document.head.append(s);
      });
      await settle();
      assert.deepEqual(await boxes(), clean, "a host's button rule resized the view's controls");
      await p.evaluate(() => document.getElementById("hostile-host").remove());
      await settle();

      // No floor list and no layout switch.
      const extras = await p.evaluate(
        () =>
          document.querySelectorAll('[role="radiogroup"], [role="radio"], ul, ol, select').length,
      );
      assert.equal(extras, 0, "a layout switch or a floor list is drawn");

      // ---- one click selects ---------------------------------------------------
      // the nodes a click at the middle of takes, at Home
      const targets = [];
      for (const m of await middles(p))
        if ((await clickTakes(p, m.x, m.y)) === m.id) targets.push(m.id);
      await reset();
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
      // A selected or focused target is raised over its neighbours, so an
      // upper floor's targets never cover its ring (WCAG 2.4.11).
      const raised = await p.evaluate(
        ([sel, other]) => {
          const z = (id) =>
            getComputedStyle(document.querySelector(`.mae-floors3d-node[data-id="${id}"]`)).zIndex;
          const before = z(other);
          document.querySelector(`.mae-floors3d-node[data-id="${other}"]`).focus();
          return [z(sel), before, z(other)];
        },
        [b, a],
      );
      // every target is above the labels (1: a region's label may lie over one,
      // Amendment 5); a selected or focused one above the rest (2)
      assert.deepEqual(raised, ["2", "1", "2"], "selected, plain and focused targets' z-index");
      await p.evaluate(() => document.activeElement?.blur());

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
      // the top floor's label is higher on screen than the bottom floor's at
      // Home (each is on its own slab's front edge, at either end of it, so
      // neighbours need not be in order: the unit suite pins the edge)
      assert.ok(
        shown.at(-1).y < shown[0].y,
        `${shown.at(-1).floor}'s label is below ${shown[0].floor}'s`,
      );
      // Home frames the stack (a): no empty band above it (the sphere fit put
      // the top floor's label at 31% of the stage's height), and every floor's
      // label is written on its slab, along the front edge
      const stageBox = await p.evaluate(() => {
        const r = document.querySelector(".mae-floors3d-stage").getBoundingClientRect();
        return { top: r.top, height: r.height };
      });
      assert.ok(
        (shown.at(-1).y - stageBox.top) / stageBox.height < 0.2,
        `the top floor's label is at ${shown.at(-1).y - stageBox.top} px of ${stageBox.height}`,
      );
      const sides = await p.evaluate(() =>
        [...document.querySelectorAll(".mae-floors3d-layer")]
          .filter((e) => !e.hidden)
          .map((e) => [e.dataset.floor, e.dataset.side]),
      );
      for (const [floor, side] of sides)
        assert.equal(side, "edge", `${floor}'s label is not on its slab's edge at Home`);
      await p.screenshot({ path: resolve(out, `stack-${engine.name}-home.png`) });

      // ---- a click at any visible node's target lands on that node ---------------------
      // Neither a region's label nor a neighbouring rack item's target covers it,
      // at this size and at a wide one (the host's 1920 px).
      assert.deepEqual(await covered(p), [], "a node's hit target is covered at 1200 px");
      // a click at a node's middle takes it or what is drawn in front of it, at
      // any yaw and tilt: from behind, from the side, from nearly straight down
      // and nearly edge on (the DOM targets' order failed at some of these)
      for (const pose of [{}, { yaw: 212 }, { yaw: 122, tilt: 40 }, { yaw: 300, tilt: 84 }]) {
        await p.evaluate((c) => window.view.setCamera(c), pose);
        await frames(p);
        await frames(p);
        const got = await wrongPicks(p);
        assert.deepEqual(
          got.wrong,
          [],
          `a click took what is behind a node at ${JSON.stringify(pose)}`,
        );
        assert.ok(
          got.own > got.of / 2,
          `${got.own} of ${got.of} nodes take their own click at ${JSON.stringify(pose)}`,
        );
      }
      await p.evaluate(() => window.view.resetView());
      await frames(p);
      await frames(p);
      // Looking nearly straight down (tilt 20) the floors project almost onto
      // one another, so the nearer-floor case is exercised there whatever
      // Home's packing does: a click must reach the higher floor's target,
      // never a lower one's.
      await p.evaluate(() => window.view.setCamera({ tilt: 20 }));
      await frames(p);
      await frames(p);
      const down = await wrongPicks(p);
      assert.deepEqual(
        down.wrong,
        [],
        "a click at a node's middle took what is behind it at tilt 20",
      );
      assert.ok(down.own < down.of, "no node is behind a nearer one at tilt 20");
      // and a floor's label covers no node there (b): it stands clear of every
      // slab, not only its own
      assert.deepEqual(await covered(p), [], "a node's hit target is covered at tilt 20");
      await p.evaluate(() => window.view.resetView());
      await frames(p);
      await frames(p);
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

      // ---- zoomed out, every element is still drawn and takes its click ---------------
      {
        const home = await p.evaluate(() => window.log.camera.at(-1).zoom);
        await p.evaluate((z) => window.view.setCamera({ zoom: z / 3 }), home);
        await frames(p);
        await frames(p);
        const n = await p.evaluate(
          () =>
            document.querySelectorAll('button.mae-floors3d-region[data-collapsed="true"]').length,
        );
        assert.equal(n, 0, "a region collapses by default zoomed out");
        const out = await wrongPicks(p);
        assert.deepEqual(out.wrong, [], "a click took what is behind a node zoomed out");
        assert.ok(out.of > 0, "no node is clickable zoomed out");
      }

      // ---- with collapseSmall, a region too small to click is one target with a count (B11) ----
      await remount({ collapseSmall: true });
      await settle();
      // Nothing is collapsed at Home. At a third of its zoom the hosts close up:
      // each collapsed region is a chip reading "Label · N", a click at its
      // centre lands on it, no node target is covered, and double-clicking it
      // zooms in until it opens.
      const collapsedChips = () =>
        p.evaluate(() =>
          [...document.querySelectorAll('button.mae-floors3d-region[data-collapsed="true"]')]
            .filter((e) => !e.hidden)
            .map((e) => {
              const r = e.getBoundingClientRect();
              const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
              const top = document.elementFromPoint(x, y) === e;
              return { id: e.dataset.id, role: e.dataset.role, text: e.textContent, x, y, top };
            }),
        );
      assert.deepEqual(await collapsedChips(), [], "a region is collapsed at Home");
      const homeZoom = await p.evaluate(() => window.log.camera.at(-1).zoom);
      await p.evaluate((z) => window.view.setCamera({ zoom: z / 3 }), homeZoom);
      await frames(p);
      await frames(p);
      const chips = await collapsedChips();
      assert.ok(chips.length > 0, "nothing collapses at a third of Home");
      for (const c of chips) {
        assert.match(c.text, / · \d+$/, `${c.id}'s chip has no count`);
        assert.ok(c.top, `a click at ${c.id}'s chip lands elsewhere`);
      }
      assert.deepEqual(await covered(p), [], "a node's hit target is covered zoomed out");
      // the ring is an outline inside the box, no inset shadow (a contrast
      // checker resolves the one, not the other), and focus still replaces it
      const chipRing = () =>
        p.evaluate(() => {
          const e = [
            ...document.querySelectorAll('button.mae-floors3d-region[data-collapsed="true"]'),
          ].find((x) => !x.hidden);
          const s = getComputedStyle(e);
          return {
            width: s.outlineWidth,
            offset: s.outlineOffset,
            style: s.outlineStyle,
            inset: s.boxShadow.includes("inset"),
            focused: e.matches(":focus-visible"),
          };
        });
      assert.deepEqual(await chipRing(), {
        width: "1px",
        offset: "-1px",
        style: "solid",
        inset: false,
        focused: false,
      });
      await p.keyboard.press("Shift");
      await p.evaluate(() =>
        [...document.querySelectorAll('button.mae-floors3d-region[data-collapsed="true"]')]
          .find((x) => !x.hidden)
          // after a key, as a keyboard user's: Firefox also wants it asked for
          .focus({ focusVisible: true }),
      );
      assert.deepEqual(await chipRing(), {
        width: "2px",
        offset: "1px",
        style: "solid",
        inset: false,
        focused: true,
      });
      await p.evaluate(() => document.activeElement.blur());
      await p.screenshot({ path: resolve(out, `stack-${engine.name}-collapsed.png`) });
      // a region's own chip: collapsed(id) names the region's node
      const chip = chips.find((c) => c.role === "region");
      assert.ok(chip, "no region of its own collapses at a third of Home");
      await reset();
      await p.mouse.click(chip.x, chip.y, { count: 2 });
      await frames(p);
      await frames(p);
      assert.equal(
        await p.evaluate((id) => window.view.collapsed(id), chip.id),
        false,
        `double-clicking ${chip.id}'s chip did not open it`,
      );
      assert.ok((await log()).camera.at(-1).zoom > homeZoom / 3, "double-click did not zoom in");
      await p.evaluate(() => {
        window.view.select(null);
        window.view.resetView();
      });
      await frames(p);
      await frames(p);
      assert.deepEqual(await collapsedChips(), [], "a region stays collapsed back at Home");
      await remount();
      await frames(p);

      // ---- a device's faceplate (B12) ---------------------------------------------
      const device = await p.evaluate(() =>
        [...document.querySelectorAll(".mae-floors3d-node")]
          .filter((b) => {
            if (b.hidden || b.dataset.thin === "true") return false;
            if (!(window.DOC.ports[b.dataset.id]?.length > 0)) return false;
            const r = b.getBoundingClientRect();
            return (
              document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)?.tagName ===
              "CANVAS"
            );
          })
          .map((b) => b.dataset.id)
          .at(0),
      );
      assert.ok(device, "no visible device with a port table");
      const dc = await centreOf(p, `.mae-floors3d-node[data-id="${device}"]`);
      await p.mouse.click(dc.x, dc.y, { count: 2 });
      await frames(p);
      await frames(p);
      assert.deepEqual((await log()).faceplate, [device], "double-click opened no faceplate");
      const panelBox = () =>
        p.evaluate(() => {
          const e = document.querySelector(".mae-floors3d-faceplate");
          return e.hidden ? null : e.getBoundingClientRect().toJSON();
        });
      assert.ok(await panelBox(), "the faceplate panel is not shown");
      // a patched switch: its path runs through a panel to a device
      await p.evaluate(() => window.view.faceplate("sw:cab"));
      await frames(p);
      await frames(p);
      const cells = () =>
        p.evaluate(() =>
          [...document.querySelectorAll(".mae-floors3d-faceplate .mae-faceplate-cell")].map((e) => {
            const r = e.getBoundingClientRect();
            const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
            const hit = document.elementFromPoint(x, y)?.closest(".mae-faceplate-cell");
            return {
              port: e.dataset.port,
              box: [r.left, r.top, r.width, r.height].map((v) => Math.round(v * 2) / 2),
              x,
              y,
              top: hit === e,
            };
          }),
        );
      const plate = await cells();
      assert.ok(plate.length > 0, "the faceplate draws no cells");
      for (const c of plate) assert.ok(c.top, `a click at ${c.port}'s cell lands elsewhere`);
      // a host's button rule resizes no cell
      await p.evaluate(() => {
        const s = document.createElement("style");
        s.id = "hostile-host";
        s.textContent =
          "button{min-height:44px;min-width:88px;height:48px;width:160px;margin:6px;" +
          "padding:12px 24px;border:4px solid red;box-sizing:content-box;line-height:3;" +
          "font-size:22px;letter-spacing:3px;word-spacing:9px;text-transform:uppercase;" +
          "text-indent:8px;text-align:left;vertical-align:middle;max-width:40px;max-height:20px}";
        document.head.append(s);
      });
      await frames(p);
      assert.deepEqual(
        (await cells()).map((c) => [c.port, c.box]),
        plate.map((c) => [c.port, c.box]),
        "a host's button rule resized a faceplate cell",
      );
      await p.evaluate(() => document.getElementById("hostile-host").remove());
      await frames(p);
      // keyboard focus is drawn: Tab from the close button reaches the first grid
      await p.focus(".mae-floors3d-faceplate-close");
      await p.keyboard.press("Tab");
      const ring = await p.evaluate(() => {
        const e = document.activeElement;
        const st = getComputedStyle(e);
        return {
          cell: e.classList.contains("mae-faceplate-cell"),
          style: st.outlineStyle,
          width: parseFloat(st.outlineWidth),
        };
      });
      assert.ok(ring.cell, "Tab from the close button does not reach a cell");
      assert.ok(ring.style !== "none" && ring.width >= 2, "a focused cell draws no ring");
      // contrast, in both modes: a mark is text (4.5:1) in the text colour, a
      // state's border is a graphic (3:1), and text never sits on the hatch
      const contrast = () =>
        p.evaluate(() => {
          const rgb = (c) => {
            const m = c.match(/rgba?\(([^)]+)\)/);
            const [r, g, b, a = 1] = m[1]
              .split(/[ ,/]+/)
              .filter(Boolean)
              .map(Number);
            return { r, g, b, a };
          };
          const lum = ({ r, g, b }) => {
            const f = (v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
            return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
          };
          const ratio = (x, y) => {
            const [a, b] = [lum(rgb(x)), lum(rgb(y))].sort((m, n) => n - m);
            return Math.round(((a + 0.05) / (b + 0.05)) * 100) / 100;
          };
          const plate = document.querySelector(".mae-floors3d-faceplate .mae-faceplate");
          const text = getComputedStyle(plate).color;
          const out = [];
          for (const e of plate.querySelectorAll(".mae-faceplate-cell, .mae-faceplate-swatch")) {
            const st = getComputedStyle(e);
            const disabled = e.dataset.state === "disabled";
            const panel = disabled
              ? getComputedStyle(e.querySelector(".mae-faceplate-mark")).backgroundColor
              : st.backgroundColor;
            const mark = getComputedStyle(e.querySelector(".mae-faceplate-mark")).color;
            const face = e.querySelector(".mae-faceplate-face");
            out.push({
              state: e.dataset.state,
              solid: rgb(panel).a === 1 && (disabled || st.backgroundImage === "none"),
              faceSolid: !disabled || !face || rgb(getComputedStyle(face).backgroundColor).a === 1,
              markIsText: mark === text,
              mark: ratio(mark, panel),
              border: ratio(st.borderTopColor, panel),
            });
          }
          return out;
        });
      for (const mode of ["light", "dark"]) {
        await p.evaluate((m) => (document.documentElement.dataset.mode = m), mode);
        const found = await contrast();
        const states = new Set(found.map((c) => c.state));
        for (const s of ["confirmed", "stated", "model", "conflict", "disabled"])
          assert.ok(states.has(s), `${mode}: no ${s} mark is drawn`);
        for (const c of found) {
          const at = `${mode}, ${c.state}`;
          assert.ok(c.solid && c.faceSolid, `${at}: text sits on a hatch or a clear backing`);
          assert.ok(c.markIsText, `${at}: the mark is not in the text colour`);
          assert.ok(c.mark >= 4.5, `${at}: the mark's contrast is ${c.mark}:1`);
          // an empty port has no state colour: its border is the plain rim
          if (c.state !== "empty")
            assert.ok(c.border >= 3, `${at}: the border's contrast is ${c.border}:1`);
        }
      }
      await p.evaluate(() => delete document.documentElement.dataset.mode);
      // a picked port lights its path's nodes in the view
      const c1 = plate.find((c) => c.port === "c1");
      assert.ok(c1, "sw:cab has no c1 cell");
      await p.mouse.click(c1.x, c1.y);
      await frames(p);
      await frames(p);
      const litPath = await p.evaluate(() =>
        [...document.querySelectorAll('.mae-floors3d-node[data-highlighted="true"]')]
          .map((b) => b.dataset.id)
          .sort(),
      );
      assert.ok(
        litPath.includes("pp:a") && litPath.includes("dev:cab-1"),
        `the path is not lit: ${litPath.join(", ")}`,
      );
      await p.screenshot({ path: resolve(out, `stack-${engine.name}-faceplate.png`) });
      // Escape, from inside the panel, closes it
      await p.keyboard.press("Escape");
      await frames(p);
      assert.equal(await panelBox(), null, "Escape left the faceplate open");
      assert.deepEqual((await log()).faceplate, [device, "sw:cab", null]);
      // Shift+Enter on a focused device does what double-click does, and selects nothing
      const selectedBefore = (await log()).select.length;
      await p.focus(`.mae-floors3d-node[data-id="${device}"]`);
      await p.keyboard.down("Shift");
      await p.keyboard.press("Enter");
      await p.keyboard.up("Shift");
      await frames(p);
      assert.deepEqual((await log()).faceplate.at(-1), device, "Shift+Enter opened no faceplate");
      assert.equal((await log()).select.length, selectedBefore, "Shift+Enter also selected");
      await p.keyboard.press("Escape");
      await frames(p);
      assert.equal(await panelBox(), null, "Escape left the faceplate open");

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

/** The fixture's floors, bottom-up, as the view stacks them: data link folded into network by default. */
function stackedFloors() {
  const doc = JSON.parse(readFileSync(fixture, "utf8"));
  return [...doc.floors].filter((f) => f.id !== "layer:datalink").sort((x, y) => x.order - y.order);
}
