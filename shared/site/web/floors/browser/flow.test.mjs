// SPDX-License-Identifier: GPL-3.0-or-later
// The floors view's one named browser flow (ADR-122). happy-dom does no layout
// and no CSS 3D, so the unit tests cannot see where anything lands on screen.
// This drives the real fixture in real Chromium and Firefox and checks the two
// things only a browser shows:
//   1. the CSS 3D stack really separates the floors: a node and the node it
//      rests on, one floor down, are drawn apart, not on top of each other;
//   2. every stair ends on the circles of the two nodes it joins, at the default
//      camera, after the camera turns, and after a floor is focused (the stack's
//      transform animates, so a stair measured too early is left behind).
// It also checks the view sits inside its stage, and saves a screenshot per
// engine to out/ for a person to look at.

import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import puppeteer from "puppeteer-core";

const here = dirname(fileURLToPath(import.meta.url));
const out = resolve(here, "out");
const fixture = resolve(here, "../../../../../docs/verification/fixtures/floor-model/example.json");

/** How far, in CSS pixels, a stair's end may sit from its circle's centre. */
const TOLERANCE = 2;
/** Longer than the stack's 0.25 s transition. */
/**
 * Wait until no CSS transition or animation is running, then two frames, so
 * a check never measures or clicks a stack still moving. A fixed sleep here
 * made the flow fail at random under load (a click mid-transition missed its
 * node; a measurement caught the overlay mid-follow).
 */
async function settled(p) {
  await p.waitForFunction(() => document.getAnimations().every((a) => a.playState !== "running"), {
    polling: 16,
    timeout: 10_000,
  });
  await p.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

const ENGINES = [
  {
    name: "chromium",
    launch: {
      executablePath: process.env.MAE_CHROMIUM ?? "/usr/bin/chromium-browser",
      headless: true,
      args: ["--no-sandbox", "--disable-setuid-sandbox"],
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
    entryPoints: [resolve(here, "../src/index.ts")],
    bundle: true,
    format: "iife",
    globalName: "MaeFloors",
    write: false,
  });
  const stress = await build({
    entryPoints: [resolve(here, "../test/stress.ts")],
    bundle: true,
    format: "iife",
    globalName: "MaeStress",
    write: false,
  });
  const css = readFileSync(resolve(here, "../src/floors.css"), "utf8");
  const html = `<!doctype html><meta charset="utf-8">
<style>body{margin:0;font:14px sans-serif}#root{width:1200px;height:800px}${css}</style>
<div id="root"></div>
<script>${bundle.outputFiles[0].text}</script>
<script>${stress.outputFiles[0].text}</script>
<script>window.DOC = ${readFileSync(fixture, "utf8")};</script>`;
  const path = resolve(out, "page.html");
  writeFileSync(path, html);
  return "file://" + path;
}

/** Each stair's ends against its nodes' circle centres, in stage coordinates. */
function measure() {
  const stage = document.querySelector(".mae-floors-stage").getBoundingClientRect();
  const circle = (id) => {
    const c = document.querySelector(
      `.mae-floors-node[data-id="${CSS.escape(id)}"] .mae-floors-dot`,
    );
    if (!c) return null;
    const r = c.getBoundingClientRect();
    return { x: r.left + r.width / 2 - stage.left, y: r.top + r.height / 2 - stage.top };
  };
  const stairs = [...document.querySelectorAll(".mae-floors-stair")].map((l) => ({
    from: l.dataset.from,
    to: l.dataset.to,
    a: { x: +l.getAttribute("x1"), y: +l.getAttribute("y1") },
    b: { x: +l.getAttribute("x2"), y: +l.getAttribute("y2") },
    ca: circle(l.dataset.from),
    cb: circle(l.dataset.to),
  }));
  return { stairs, circle: { svc: circle("m:svc-db"), vm: circle("m:vm-db") } };
}

function assertStairsOnCircles(m, when) {
  const between = m.stairs.filter((s) => s.ca && s.cb);
  assert.ok(between.length > 0, `${when}: no stair between two floor nodes to check`);
  for (const s of between) {
    for (const [end, c] of [
      [s.a, s.ca],
      [s.b, s.cb],
    ]) {
      const d = Math.hypot(end.x - c.x, end.y - c.y);
      assert.ok(
        d <= TOLERANCE,
        `${when}: the stair ${s.from} → ${s.to} ends ${d.toFixed(1)} px from its circle`,
      );
    }
  }
}

/**
 * The visible labels, and every pair that overlaps, or covers a circle of the
 * focused floor. Read in the page.
 */
function tagReport(focused) {
  const boxOf = (e) => {
    const r = e.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height };
  };
  const hit = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
  const tags = [...document.querySelectorAll(".mae-floors-tag")].map((t) => ({
    for: t.dataset.for,
    box: boxOf(t),
    size: getComputedStyle(t).fontSize,
  }));
  const overlapping = [];
  for (let i = 0; i < tags.length; i++) {
    for (let j = i + 1; j < tags.length; j++) {
      if (hit(tags[i].box, tags[j].box)) overlapping.push(`${tags[i].for} / ${tags[j].for}`);
    }
  }
  const circles = focused
    ? [...document.querySelectorAll(`.mae-floors-floor[data-floor="${focused}"] circle`)].map(boxOf)
    : [];
  const covering = tags.filter((t) => circles.some((c) => hit(t.box, c))).map((t) => t.for);
  return {
    tags: tags.map((t) => t.for),
    sizes: [...new Set(tags.map((t) => t.size))],
    overlapping,
    covering,
  };
}

function assertTags(r, when) {
  assert.deepEqual(r.overlapping, [], `${when}: labels overlap`);
  assert.deepEqual(r.covering, [], `${when}: a label covers a focused circle`);
  if (r.tags.length > 0) assert.deepEqual(r.sizes, ["12px"], `${when}: label size`);
}

const url = await page();

for (const engine of ENGINES) {
  test(`floors flow in ${engine.name}`, async () => {
    const browser = await puppeteer.launch(engine.launch);
    const errors = [];
    try {
      const p = await browser.newPage();
      await p.setViewport({ width: 1280, height: 900 });
      p.on("pageerror", (e) => errors.push(String(e)));
      await p.goto(url, { waitUntil: "load" });
      await p.evaluate(() => {
        window.view = window.MaeFloors.mount(document.getElementById("root"), window.DOC);
      });
      const settle = () => settled(p);
      // No wait here on purpose: a fresh mount is drawn in its final pose at once,
      // never animated up from a flat stack.

      // Every visible word is on the overlay: no text is drawn on a floor plane,
      // where planes stacked above would hide it from a contrast check.
      assert.equal(
        await p.evaluate(() => document.querySelectorAll(".mae-floors-floor text").length),
        0,
        "text is drawn on a floor plane",
      );

      // The view sits inside its stage: no node is clipped off it.
      const outside = await p.evaluate(() => {
        const s = document.querySelector(".mae-floors-stage").getBoundingClientRect();
        return [...document.querySelectorAll(".mae-floors-node circle")]
          .map((c) => c.getBoundingClientRect())
          .filter(
            (r) => r.left < s.left || r.right > s.right || r.top < s.top || r.bottom > s.bottom,
          ).length;
      });
      assert.equal(outside, 0, "nodes are drawn outside the stage");

      await p.evaluate(() => window.view.select("m:svc-db"));
      let m = await p.evaluate(measure);
      assertStairsOnCircles(m, "at the default camera");
      // The placement chain is lit all the way down to the room, each hop a stair.
      const chain = m.stairs.map((s) => `${s.from}>${s.to}`);
      for (const hop of [
        "m:svc-db>m:vm-db",
        "m:vm-db>m:hv-2",
        "m:hv-2>i:srv-2",
        "i:srv-2>i:rack-1",
        "i:rack-1>i:room-a",
      ]) {
        assert.ok(chain.includes(hop), `the stair ${hop} is not drawn`);
      }
      // Labels: the selection's is shown, none overlap, and a node's box is its circle.
      let tags = await p.evaluate(tagReport, null);
      assert.ok(tags.tags.includes("m:svc-db"), "the selected node's label is not shown");
      assertTags(tags, "after selecting");
      const gBox = await p.evaluate(() => {
        const g = document.querySelector('.mae-floors-node[data-id="m:svc-db"]');
        const a = g.getBoundingClientRect();
        const c = g.querySelector(".mae-floors-dot").getBoundingClientRect();
        return Math.max(
          Math.abs(a.left - c.left),
          Math.abs(a.top - c.top),
          Math.abs(a.right - c.right),
          Math.abs(a.bottom - c.bottom),
        );
      });
      assert.ok(gBox <= 1, `a node's box reaches ${gBox.toFixed(1)} px past its circle`);
      const apart = Math.hypot(m.circle.svc.x - m.circle.vm.x, m.circle.svc.y - m.circle.vm.y);
      assert.ok(apart > 40, `a node and what it rests on are only ${apart.toFixed(1)} px apart`);

      await p.evaluate(() => window.view.setCamera({ yaw: -10, tilt: 30 }));
      await settle();
      assertStairsOnCircles(await p.evaluate(measure), "after the camera turns");
      // Once the stack has settled, the stairs stop being redrawn every frame.
      const idle = await p.evaluate(async () => {
        const first = document.querySelector(".mae-floors-stair");
        await new Promise((r) => setTimeout(r, 200));
        return first !== null && first.isConnected;
      });
      assert.ok(idle, "the overlay is still redrawn every frame after the stack settled");

      await p.evaluate(() => window.view.focus("f:service"));
      await settle();
      assertStairsOnCircles(await p.evaluate(measure), "after a floor is focused");
      tags = await p.evaluate(tagReport, "f:service");
      assertTags(tags, "after focusing");

      // A real click (not a programmatic select) on a focused floor's node lands,
      // whatever planes sit above it on screen.
      const clickNode = async (id) => {
        const c = await p.evaluate((id) => {
          const r = document
            .querySelector(`.mae-floors-node[data-id="${id}"] .mae-floors-dot`)
            .getBoundingClientRect();
          return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
        }, id);
        await p.mouse.click(c.x, c.y);
        await settled(p);
        return p.evaluate(
          (id) => !!document.querySelector(`.mae-floors-node.is-selected[data-id="${id}"]`),
          id,
        );
      };
      assert.ok(
        await clickNode("m:svc-web"),
        "a click on a focused floor's node did not select it",
      );

      // Tab from a focused floor's node never lands on another floor's node.
      const strays = await p.evaluate(async () => {
        document
          .querySelector('.mae-floors-floor[data-floor="f:service"] .mae-floors-node')
          .focus();
        return document.querySelectorAll(".mae-floors-node").length;
      });
      const landed = [];
      for (let i = 0; i < strays + 3; i++) {
        await p.keyboard.press("Tab");
        landed.push(
          await p.evaluate(() => {
            const a = document.activeElement;
            const plane = a?.closest?.(".mae-floors-floor");
            return a?.classList?.contains("mae-floors-node") ? plane?.dataset.floor : null;
          }),
        );
      }
      const elsewhere = landed.filter((f) => f !== null && f !== "f:service");
      assert.deepEqual(elsewhere, [], "Tab reached a node on another floor");
      assert.ok(tags.tags.length > 1, "the focused floor has no labels");

      await p.evaluate(() => window.view.setCamera({ yaw: -45, tilt: 55 }));
      await p.evaluate(() => window.view.focus(null));
      await settle();
      // Unfocused, a click on the top floor's node lands too.
      assert.ok(await clickNode("r:dba"), "a click on a top floor's node did not select it");

      // An orbit dragged from the stage's corner across the labels (as a reader
      // does) never selects their text.
      await p.evaluate(() => window.view.select("m:svc-db"));
      await settled(p);
      const corner = await p.evaluate(() => {
        const r = document.querySelector(".mae-floors-stage").getBoundingClientRect();
        return { x0: r.left + 4, y0: r.top + 4, x1: r.right - 4, y1: r.bottom - 4 };
      });
      await p.mouse.move(corner.x0, corner.y0);
      await p.mouse.down();
      await p.mouse.move(corner.x1, corner.y1, { steps: 12 });
      await p.mouse.up();
      await settled(p);
      assert.equal(
        await p.evaluate(() => getSelection().toString()),
        "",
        "an orbit drag selected text",
      );
      // Even a selection made over the stage (as one swept across the page
      // passes through it) holds none of its text, so ::selection can never
      // frame a label.
      const selectable = await p.evaluate(() => {
        getSelection().selectAllChildren(document.querySelector(".mae-floors-stage"));
        const text = getSelection().toString();
        getSelection().removeAllRanges();
        return text;
      });
      assert.equal(selectable, "", "the stage's text can be selected");

      await settle();
      await p.screenshot({ path: resolve(out, `${engine.name}.png`) });
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
}

// The real map's size: 140 nodes, 61 on one floor, in the column widths a page
// gives the view (mae-web's ~650 px at 1366 and 1920, and a wide 1100 px).
const COLUMNS = [
  { viewport: { width: 1366, height: 768 }, column: 650 },
  { viewport: { width: 1920, height: 1080 }, column: 650 },
  { viewport: { width: 1920, height: 1080 }, column: 1100 },
];

for (const engine of ENGINES) {
  test(`dense floor in ${engine.name}`, async () => {
    const browser = await puppeteer.launch(engine.launch);
    const errors = [];
    try {
      const p = await browser.newPage();
      p.on("pageerror", (e) => errors.push(String(e)));
      for (const { viewport, column } of COLUMNS) {
        const where = `${viewport.width}, a ${column} px column`;
        await p.setViewport(viewport);
        await p.goto(url, { waitUntil: "load" });
        const stage = await p.evaluate((w) => {
          const root = document.createElement("div");
          root.style.width = `${w}px`;
          document.body.replaceChildren(root);
          window.view = window.MaeFloors.mount(root, window.MaeStress.stressDoc());
          const r = document.querySelector(".mae-floors-stage").getBoundingClientRect();
          return { w: r.width, h: r.height };
        }, column);
        assert.ok(stage.w >= 400 && stage.h >= 440, `${where}: the stage is ${stage.w}×${stage.h}`);
        await p.evaluate(() => window.view.focus("f:services"));
        await settled(p);
        const clipped = await p.evaluate(() => {
          const st = document.querySelector(".mae-floors-stage").getBoundingClientRect();
          return [...document.querySelectorAll('.mae-floors-floor[data-floor="f:services"] circle')]
            .map((c) => c.getBoundingClientRect())
            .filter(
              (r) =>
                r.left < st.left || r.right > st.right || r.top < st.top || r.bottom > st.bottom,
            ).length;
        });
        assert.equal(clipped, 0, `${where}: focused nodes are clipped by the stage`);
        const report = await p.evaluate(tagReport, "f:services");
        assertTags(report, where);
        const floorWidth = await p.evaluate(
          () =>
            document
              .querySelector('.mae-floors-floor[data-floor="f:services"]')
              .getBoundingClientRect().width,
        );
        assert.ok(
          floorWidth >= 0.8 * stage.w,
          `${where}: the focused floor is ${floorWidth.toFixed(0)} px in a ${stage.w.toFixed(0)} px stage`,
        );
        // Reported, not gated: how many of the 61 get a label at this size.
        console.log(
          `# ${engine.name} ${where}: stage ${stage.w.toFixed(0)}×${stage.h.toFixed(0)}, ` +
            `floor ${floorWidth.toFixed(0)} px, ${report.tags.length} of 61 labelled`,
        );
        await p.screenshot({
          path: resolve(out, `${engine.name}-dense-${viewport.width}-${column}.png`),
        });
        if (column !== 650) continue;
        // Zoom: the wheel at a labelled node's circle keeps that circle under the pointer.
        const circleAt = (id) =>
          p.evaluate((id) => {
            const r = document
              .querySelector(`.mae-floors-node[data-id="${id}"] .mae-floors-dot`)
              .getBoundingClientRect();
            return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
          }, id);
        const target = report.tags[Math.floor(report.tags.length / 2)];
        const before = await circleAt(target);
        await p.mouse.move(before.x, before.y);
        await p.mouse.wheel({ deltaY: -600 });
        await settled(p);
        const after = await circleAt(target);
        const drift = Math.hypot(after.x - before.x, after.y - before.y);
        const zoomed = await p.evaluate(tagReport, "f:services");
        assertTags(zoomed, `${where}, zoomed`);
        const onScreen = await p.evaluate(() => {
          const st = document.querySelector(".mae-floors-stage").getBoundingClientRect();
          return [...document.querySelectorAll('.mae-floors-floor[data-floor="f:services"] circle')]
            .map((c) => c.getBoundingClientRect())
            .filter(
              (r) =>
                r.left >= st.left &&
                r.right <= st.right &&
                r.top >= st.top &&
                r.bottom <= st.bottom,
            ).length;
        });
        console.log(
          `# ${engine.name} ${where}, wheel zoom: ${zoomed.tags.length} labelled of ${onScreen} on screen, ` +
            `pointer drift ${drift.toFixed(1)} px`,
        );
        assert.ok(
          drift <= 2,
          `${where}: the node under the pointer drifted ${drift.toFixed(1)} px`,
        );
        assert.ok(zoomed.tags.length >= 0.6 * onScreen, `${where}: few labels after zooming`);

        // Pan: a drag moves the floor with the pointer, and ending it keeps the selection.
        await p.evaluate((id) => window.view.select(id), target);
        const from = await circleAt(target);
        const stageBox = await p.evaluate(() => {
          const r = document.querySelector(".mae-floors-stage").getBoundingClientRect();
          return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
        });
        await p.mouse.move(stageBox.x + 40, stageBox.y + 40);
        await p.mouse.down();
        await p.mouse.move(stageBox.x - 20, stageBox.y + 10, { steps: 6 });
        await p.mouse.up();
        await settled(p);
        const to = await circleAt(target);
        assert.ok(
          Math.hypot(to.x - from.x + 60, to.y - from.y + 30) <= 3,
          `${where}: a drag of (-60, -30) moved the floor by (${(to.x - from.x).toFixed(1)}, ${(to.y - from.y).toFixed(1)})`,
        );
        const still = await p.evaluate(
          (id) => !!document.querySelector(`.mae-floors-node.is-selected[data-id="${id}"]`),
          target,
        );
        assert.ok(still, `${where}: ending a drag cleared the selection`);
        // A drag never selects the labels' text (the page's ::selection would
        // paint a frame on every label it crossed).
        const selectedText = await p.evaluate(() => getSelection().toString());
        assert.equal(selectedText, "", `${where}: dragging selected text`);
        await p.screenshot({ path: resolve(out, `${engine.name}-zoomed-${viewport.width}.png`) });
      }
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
}
