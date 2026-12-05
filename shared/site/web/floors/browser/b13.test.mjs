// SPDX-License-Identifier: GPL-3.0-or-later
// B13's dry-run page (ADR-122 Amendment 4), end to end in a real browser,
// from file:// as the organiser opens it:
//   - a participant code that could carry a name is refused, nothing starts;
//   - a session shows only its task strip and the view, the setup hidden;
//   - an uplink is answered by picking a port on the switch's faceplate, a
//     server by selecting it; Answer with nothing picked does nothing;
//   - the log holds the code, each task's variant in the Latin-square order
//     and its outcome (right, wrong, skipped), and nothing typed;
//   - one clearance in the list fixes every task at it;
//   - the page reads in Spanish with ?lang=es.

import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import puppeteer from "puppeteer-core";
import { WEBGL_ENGINES } from "./engines.mjs";
import { dryRunPage } from "../scripts/dry-run.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const out = resolve(here, "out");

async function pageUrl() {
  mkdirSync(out, { recursive: true });
  const path = resolve(out, "b13-dry-run.html");
  writeFileSync(path, await dryRunPage());
  return pathToFileURL(path).href;
}
const url = await pageUrl();

const frames = (p) =>
  p.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
const shown = (p, id) =>
  p.evaluate((x) => getComputedStyle(document.getElementById(x)).display !== "none", id);
const text = (p, id) => p.evaluate((x) => document.getElementById(x).textContent, id);

async function setUp(p, code, count = "4", variants = "0.5, 0.75, 1") {
  await p.evaluate(
    (c, n, v) => {
      const set = (id, v) => (document.getElementById(id).value = v);
      set("code", c);
      set("order", "1");
      set("seed", "3");
      set("count", n);
      set("variants", v);
    },
    code,
    count,
    variants,
  );
  await p.click("#start");
  await frames(p);
}

for (const engine of WEBGL_ENGINES) {
  test(`B13 dry run in ${engine.name}`, async () => {
    const browser = await puppeteer.launch(engine.launch);
    const errors = [];
    try {
      const p = await browser.newPage();
      await p.setViewport({ width: 1366, height: 900 });
      p.on("pageerror", (e) => errors.push(String(e)));

      await p.goto(url + "?lang=es", { waitUntil: "load" });
      assert.equal(await text(p, "heading"), "Pisos: ensayo de B13");
      assert.equal(await text(p, "start"), "Empezar");

      await p.goto(url, { waitUntil: "load" });
      assert.equal(await shown(p, "session"), false, "the session shows before it starts");
      await setUp(p, "Ana B");
      assert.match(await text(p, "error"), /at most eight/);
      assert.equal(await shown(p, "session"), false, "a refused code started a session");
      // a count the estate cannot fill: the harness refuses it, the page says so
      await setUp(p, "T1", "100000");
      assert.match(await text(p, "error"), /too few/);
      assert.equal(await shown(p, "session"), false, "a refused count started a session");
      await setUp(p, "T1", "4", "0.5, , 1");
      assert.match(await text(p, "error"), /variants/);
      assert.equal(await shown(p, "session"), false, "a refused clearance list started a session");

      await setUp(p, "T1");
      assert.equal(await shown(p, "setup"), false, "the setup shows during the session");
      assert.equal(await shown(p, "session"), true);
      assert.equal(await text(p, "progress"), "Task 1 of 4");

      const current = () => p.evaluate(() => window.dryRun.current());
      const answer = async () => {
        await p.click("#answer");
        await frames(p);
      };

      // 1, an uplink: the switch's faceplate, its port's cell
      let t = await current();
      assert.equal(t.task.kind, "uplink");
      assert.match(await text(p, "question"), /^VM .*switch port/);
      await answer();
      assert.equal(await text(p, "progress"), "Task 1 of 4", "Answer with nothing picked moved on");
      await p.evaluate((n) => window.dryRun.view.faceplate(n), t.task.answer.node);
      await frames(p);
      assert.equal(await shown(p, "faceplate"), true, "the switch's faceplate did not open");
      await p.click(`#faceplate .mae-faceplate-cell[data-port="${t.task.answer.port}"]`);
      assert.ok((await text(p, "picked")).endsWith(t.task.answer.port), "the pick is not shown");
      await frames(p);
      await p.screenshot({ path: resolve(out, `b13-${engine.name}-task.png`) });
      await answer();

      // 2, a panel position: select the server
      t = await current();
      assert.equal(t.task.kind, "panel");
      assert.equal(await shown(p, "faceplate"), false, "the last task's faceplate stayed open");
      await p.evaluate((n) => window.dryRun.view.select(n), t.task.answer.node);
      await answer();

      // 3, an uplink answered with the right switch and no port: wrong
      t = await current();
      await p.evaluate((n) => window.dryRun.view.select(n), t.task.answer.node);
      await answer();

      // 4, skipped
      await p.click("#skip");
      await frames(p);

      assert.equal(await shown(p, "end"), true);
      assert.equal(await shown(p, "session"), false);
      const log = JSON.parse(await text(p, "log"));
      assert.equal(log.schema, "floors_b13_log/1");
      assert.equal(log.participant, "T1");
      assert.equal(log.taskSeed, 3);
      assert.deepEqual(
        log.entries.map((e) => [e.variant, e.outcome]),
        [
          [0.75, "right"],
          [1, "right"],
          [0.5, "wrong"],
          [0.75, "skipped"],
        ],
      );
      assert.ok(log.entries.every((e) => Number.isInteger(e.ms) && e.ms >= 0));
      const rows = await p.evaluate(() => document.querySelectorAll("#summary tr").length);
      assert.equal(rows, 4, "the summary has a row per variant and a header");
      await p.screenshot({ path: resolve(out, `b13-${engine.name}-end.png`) });

      // one clearance fixes every task at it: practice, and the held-out session
      await p.goto(url, { waitUntil: "load" });
      await setUp(p, "T2", "3", "0.75");
      for (let k = 0; k < 3; k++) await p.click("#skip");
      await frames(p);
      const fixed = JSON.parse(await text(p, "log"));
      assert.deepEqual(
        fixed.entries.map((e) => e.variant),
        [0.75, 0.75, 0.75],
      );
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
}
