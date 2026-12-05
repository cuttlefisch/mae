// SPDX-License-Identifier: GPL-3.0-or-later
// B13's session log: what each task took and whether it was answered right,
// under a participant code the protocol's organiser assigns. It records no
// name and no free text: a code, the shape and seed of the estate, and per
// task its id, variant, outcome and time. It stays in the browser until the
// organiser downloads it.

import type { EstateShape } from "./estate";
import { check, type Answer, type Assigned } from "./tasks";

export const LOG_SCHEMA = "floors_b13_log/1";

/** A participant code: letters, digits and hyphens, at most eight. */
export const PARTICIPANT = /^[A-Za-z0-9-]{1,8}$/;

export interface Entry {
  task: string;
  variant: number;
  /** "skipped" when the participant gave up on it. */
  outcome: "right" | "wrong" | "skipped";
  ms: number;
}

export interface VariantSummary {
  variant: number;
  tasks: number;
  right: number;
  wrong: number;
  skipped: number;
  /** Median time of the right answers; null when there are none. */
  medianMs: number | null;
}

export interface SessionLog {
  schema: typeof LOG_SCHEMA;
  participant: string;
  shape: EstateShape;
  /** The task draw's seed. */
  taskSeed: number;
  startedAt: string;
  entries: Entry[];
}

export interface Log {
  /** Records one task's outcome; `answer` null or undefined is a skip. */
  record(a: Assigned, answer: Answer | null | undefined, ms: number): Entry;
  summary(): VariantSummary[];
  toJSON(): SessionLog;
}

const median = (xs: number[]): number | null => {
  if (xs.length === 0) return null;
  const s = [...xs].sort((a, b) => a - b);
  const mid = s.length >> 1;
  return s.length % 2 ? s[mid]! : (s[mid - 1]! + s[mid]!) / 2;
};

export function createLog(opts: {
  participant: string;
  shape: EstateShape;
  taskSeed: number;
  startedAt: Date;
}): Log {
  if (!PARTICIPANT.test(opts.participant))
    throw new RangeError(
      "createLog: a participant code is letters, digits and hyphens, at most eight",
    );
  if (Number.isNaN(opts.startedAt.getTime()))
    throw new RangeError("createLog: startedAt is not a date");
  const entries: Entry[] = [];
  const head = {
    schema: LOG_SCHEMA,
    participant: opts.participant,
    shape: { ...opts.shape },
    taskSeed: opts.taskSeed,
    startedAt: opts.startedAt.toISOString(),
  } as const;
  return {
    record(a, answer, ms) {
      if (!(Number.isFinite(ms) && ms >= 0))
        throw new RangeError("record: ms must be a non-negative number");
      const outcome = answer ? (check(a.task, answer) ? "right" : "wrong") : "skipped";
      const e: Entry = { task: a.task.id, variant: a.variant, outcome, ms: Math.round(ms) };
      entries.push(e);
      return { ...e };
    },
    summary() {
      const by = new Map<number, Entry[]>();
      for (const e of entries) by.set(e.variant, [...(by.get(e.variant) ?? []), e]);
      return [...by.entries()]
        .sort(([a], [b]) => a - b)
        .map(([variant, es]) => {
          const n = (o: Entry["outcome"]) => es.filter((e) => e.outcome === o).length;
          return {
            variant,
            tasks: es.length,
            right: n("right"),
            wrong: n("wrong"),
            skipped: n("skipped"),
            medianMs: median(es.filter((e) => e.outcome === "right").map((e) => e.ms)),
          };
        });
    },
    toJSON() {
      return { ...head, shape: { ...head.shape }, entries: entries.map((e) => ({ ...e })) };
    },
  };
}
