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
const SETTLE_MS = 600;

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
  const css = readFileSync(resolve(here, "../src/floors.css"), "utf8");
  const html = `<!doctype html><meta charset="utf-8">
<style>body{margin:0;font:14px sans-serif}#root{width:1200px;height:800px}${css}</style>
<div id="root"></div>
<script>${bundle.outputFiles[0].text}</script>
<script>window.DOC = ${readFileSync(fixture, "utf8")};</script>`;
  const path = resolve(out, "page.html");
  writeFileSync(path, html);
  return "file://" + path;
}

/** Each stair's ends against its nodes' circle centres, in stage coordinates. */
function measure() {
  const stage = document.querySelector(".mae-floors-stage").getBoundingClientRect();
  const circle = (id) => {
    const c = document.querySelector(`.mae-floors-node[data-id="${CSS.escape(id)}"] circle`);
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
      const settle = () => new Promise((r) => setTimeout(r, SETTLE_MS));
      // No wait here on purpose: a fresh mount is drawn in its final pose at once,
      // never animated up from a flat stack.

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

      await p.evaluate(() => window.view.setCamera({ yaw: -45, tilt: 55 }));
      await p.evaluate(() => window.view.focus(null));
      await settle();
      await p.screenshot({ path: resolve(out, `${engine.name}.png`) });
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
}
