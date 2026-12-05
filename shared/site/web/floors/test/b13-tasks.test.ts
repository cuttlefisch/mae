// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { scaleEstate, B13_SHAPE } from "../src/b13/estate";
import { assign, check, tasks, B13_VARIANTS, type Task } from "../src/b13/tasks";
import { createLog, LOG_SCHEMA } from "../src/b13/log";
import { parseModel } from "../src/model";
import { portPath } from "../src/faceplate";

const model = parseModel(scaleEstate());
const drawn = tasks(model, { seed: 7, count: 24 });
/** The nodes on the view's own path from the task's far end. */
const ends = (t: Task) => {
  const [node, port] =
    t.kind === "uplink"
      ? [t.answer.node, t.answer.port!]
      : [t.id.slice("panel:".length, t.id.lastIndexOf(":")), t.id.slice(t.id.lastIndexOf(":") + 1)];
  return portPath(model, node, port).map((s) => ("panel" in s ? s.panel : s.node));
};

describe("B13 tasks", () => {
  it("draws the same tasks for a seed, alternating kinds, no repeats", () => {
    expect(tasks(model, { seed: 7, count: 24 })).toEqual(drawn);
    expect(tasks(model, { seed: 8, count: 24 })).not.toEqual(drawn);
    expect(drawn.map((t) => t.kind)).toEqual(drawn.map((_, i) => (i % 2 ? "panel" : "uplink")));
    expect(new Set(drawn.map((t) => t.id)).size).toBe(drawn.length);
  });

  it("asks in both languages, naming no id", () => {
    for (const t of drawn) {
      expect(t.question.en).not.toBe(t.question.es);
      expect(`${t.question.en} ${t.question.es}`).not.toMatch(/\b(vm|pp|dev|sw|hv):/);
    }
  });

  it("answers from rows that the view's own path agrees with", () => {
    for (const t of drawn) {
      const path = ends(t);
      if (t.kind === "uplink") {
        const vm = t.id.slice("uplink:".length);
        const server = model.anchors[model.anchors[vm]![0]!]![0]!;
        expect(path).toContain(server);
      } else expect(path).toContain(t.answer.node);
    }
  });

  it("never asks about a position two connections claim", () => {
    for (const t of tasks(model, { seed: 3, count: 2 * 90 }).filter((x) => x.kind === "panel")) {
      const pp = t.id.slice("panel:".length, t.id.lastIndexOf(":"));
      const at = t.id.slice(t.id.lastIndexOf(":") + 1);
      expect(model.panels[pp]!.filter((u) => u.patch_port === at).length).toBe(1);
    }
  });

  it("refuses a count it cannot fill, or a count or seed that is not one", () => {
    expect(() => tasks(model, { count: 100_000 })).toThrow(RangeError);
    for (const count of [0, -1, 1.5, NaN])
      expect(() => tasks(model, { count })).toThrow(RangeError);
    for (const seed of [-1, 0.5, NaN]) expect(() => tasks(model, { seed })).toThrow(RangeError);
  });

  it("checks an answer by node, and an uplink by its port too", () => {
    const up = drawn.find((t) => t.kind === "uplink")!;
    const pan = drawn.find((t) => t.kind === "panel")!;
    expect(check(up, up.answer)).toBe(true);
    expect(check(up, { node: up.answer.node })).toBe(false);
    expect(check(up, { node: up.answer.node, port: "ge-0" })).toBe(false);
    expect(check(up, { node: "sw:none", port: up.answer.port! })).toBe(false);
    expect(check(up, null)).toBe(false);
    expect(check(pan, { node: pan.answer.node, port: "anything" })).toBe(true);
    expect(check(pan, { node: up.answer.node })).toBe(false);
    expect(check(pan, undefined)).toBe(false);
  });
});

describe("B13 assignment", () => {
  it("is a Latin square over consecutive participants", () => {
    for (const n of [B13_VARIANTS.length, 7, 12]) {
      const ts = drawn.slice(0, n);
      const v = B13_VARIANTS.length;
      for (let base = 0; base < 4; base++) {
        const rounds = Array.from({ length: v }, (_, k) => assign(ts, base + k));
        ts.forEach((_, i) =>
          expect(new Set(rounds.map((r) => r[i]!.variant))).toEqual(new Set(B13_VARIANTS)),
        );
        for (const r of rounds) {
          const counts = B13_VARIANTS.map((x) => r.filter((a) => a.variant === x).length);
          expect(Math.max(...counts) - Math.min(...counts)).toBeLessThanOrEqual(1);
        }
      }
    }
  });

  it("refuses a bad order or variant list", () => {
    for (const o of [-1, 0.5, NaN]) expect(() => assign(drawn, o)).toThrow(RangeError);
    for (const vs of [[], [0.5, 0], [Infinity], [NaN]])
      expect(() => assign(drawn, 0, vs)).toThrow(RangeError);
  });
});

describe("B13 log", () => {
  const at = new Date("2026-12-05T10:00:00Z");
  const make = (participant: string) =>
    createLog({ participant, shape: B13_SHAPE, taskSeed: 7, startedAt: at });

  it("accepts a code and refuses anything that could carry a name", () => {
    for (const ok of ["P01", "a-2", "ABCDEFGH"]) expect(() => make(ok)).not.toThrow();
    for (const bad of ["", "ABCDEFGHI", "Ana B", "José", "p@x", "P1\n"])
      expect(() => make(bad)).toThrow(RangeError);
    expect(() =>
      createLog({ participant: "P1", shape: B13_SHAPE, taskSeed: 7, startedAt: new Date(NaN) }),
    ).toThrow(RangeError);
  });

  it("records outcomes and summarises per variant", () => {
    const log = make("P01");
    const as = assign(drawn.slice(0, 6), 0);
    expect(log.record(as[0]!, as[0]!.task.answer, 1200.4).outcome).toBe("right");
    expect(log.record(as[1]!, { node: "nowhere" }, 900).outcome).toBe("wrong");
    expect(log.record(as[2]!, null, 3000).outcome).toBe("skipped");
    log.record(as[3]!, as[3]!.task.answer, 2000);
    log.record(as[4]!, as[4]!.task.answer, 4000);
    log.record(as[5]!, as[5]!.task.answer, 500);
    expect(() => log.record(as[0]!, null, -1)).toThrow(RangeError);
    expect(() => log.record(as[0]!, null, NaN)).toThrow(RangeError);
    expect(log.summary()).toEqual([
      { variant: 0.5, tasks: 2, right: 2, wrong: 0, skipped: 0, medianMs: 1600 },
      { variant: 0.75, tasks: 2, right: 1, wrong: 1, skipped: 0, medianMs: 4000 },
      { variant: 1, tasks: 2, right: 1, wrong: 0, skipped: 1, medianMs: 500 },
    ]);
  });

  it("serialises only the code, the estate and the outcomes, as a copy", () => {
    const log = make("P02");
    const a = assign(drawn.slice(0, 1), 0)[0]!;
    log.record(a, { node: "free text the participant typed", port: "x" }, 10);
    const j = log.toJSON();
    expect(Object.keys(j).sort()).toEqual([
      "entries",
      "participant",
      "schema",
      "shape",
      "startedAt",
      "taskSeed",
    ]);
    expect(j.schema).toBe(LOG_SCHEMA);
    expect(JSON.stringify(j)).not.toContain("free text");
    expect(Object.keys(j.entries[0]!).sort()).toEqual(["ms", "outcome", "task", "variant"]);
    j.entries.length = 0;
    j.shape.rooms = 99;
    expect(log.toJSON().entries).toHaveLength(1);
    expect(log.toJSON().shape.rooms).toBe(B13_SHAPE.rooms);
  });
});
