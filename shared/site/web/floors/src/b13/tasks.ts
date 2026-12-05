// SPDX-License-Identifier: GPL-3.0-or-later
// B13's tasks (ADR-122 Amendment 4): questions a participant answers by
// finding something in the view, each with its answer read straight from the
// model's rows and panels, never from the view's own derivations (portPath,
// the faceplate), so a defect in those shows up as a wrong answer rather than
// as a task that agrees with it.
//
// Two kinds, both of which cross floors:
// - uplink: start at a VM on the hosts floor, end at a switch port on the data
//   link floor (VM → host → server → the switch row that names the server);
// - panel: start at a patch panel's position, end at the server it carries.

import type { FloorModel } from "../model";
import { rng, shuffled } from "./rng";

export type TaskKind = "uplink" | "panel";

/** What a participant answers: a node, and for an uplink its port. */
export interface Answer {
  node: string;
  port?: string;
}

export interface Task {
  id: string;
  kind: TaskKind;
  question: { en: string; es: string };
  answer: Answer;
}

/** A task and the collapse clearance its session runs at. */
export interface Assigned {
  task: Task;
  variant: number;
}

/** B11's candidate clearances, in units of the hit size. */
export const B13_VARIANTS: readonly number[] = [0.5, 0.75, 1.0];

const sole = <T>(xs: T[]): T | undefined => (xs.length === 1 ? xs[0] : undefined);

function uplinks(m: FloorModel, label: (id: string) => string): Task[] {
  const kind = new Map(m.nodes.map((n) => [n.id, n.kind]));
  const out: Task[] = [];
  for (const n of m.nodes) {
    if (n.kind !== "vm") continue;
    const host = sole(m.anchors[n.id] ?? []);
    const server = host && sole(m.anchors[host] ?? []);
    if (!server) continue;
    const at = sole(
      Object.entries(m.ports).flatMap(([sw, rows]) =>
        kind.get(sw) === "switch"
          ? rows
              .filter((r) => (r.peer ?? []).includes(server))
              .map((r) => ({ node: sw, port: r.port }))
          : [],
      ),
    );
    if (!at) continue;
    const vm = label(n.id);
    out.push({
      id: `uplink:${n.id}`,
      kind: "uplink",
      question: {
        en: `${vm}: on which switch port is the uplink of the server it runs on?`,
        es: `${vm}: ¿en qué puerto de switch está el enlace del servidor en el que corre?`,
      },
      answer: at,
    });
  }
  return out;
}

function positions(m: FloorModel, label: (id: string) => string): Task[] {
  const kind = new Map(m.nodes.map((n) => [n.id, n.kind]));
  const out: Task[] = [];
  for (const [panel, uses] of Object.entries(m.panels)) {
    if (!kind.has(panel)) continue;
    const at = new Map<string, number>();
    for (const u of uses) if (u.patch_port) at.set(u.patch_port, (at.get(u.patch_port) ?? 0) + 1);
    for (const u of uses) {
      // a position two connections claim has no one answer
      if (!u.patch_port || at.get(u.patch_port) !== 1) continue;
      const server = sole([u.a, u.b].filter((e) => kind.get(e.node) === "device"));
      if (!server) continue;
      const p = label(panel);
      out.push({
        id: `panel:${panel}:${u.patch_port}`,
        kind: "panel",
        question: {
          en: `${p}, position ${u.patch_port}: which server is patched through it?`,
          es: `${p}, posición ${u.patch_port}: ¿qué servidor está parcheado en ella?`,
        },
        answer: { node: server.node },
      });
    }
  }
  return out;
}

/**
 * `count` tasks drawn by `seed`, the kinds alternating (uplink first).
 * Throws when the model has too few of a kind.
 */
export function tasks(model: FloorModel, { seed = 1, count = 12 } = {}): Task[] {
  if (!Number.isInteger(count) || count < 1)
    throw new RangeError("tasks: count must be a positive integer");
  if (!Number.isInteger(seed) || seed < 0)
    throw new RangeError("tasks: seed must be a non-negative integer");
  const labels = new Map(model.nodes.map((n) => [n.id, n.label]));
  const label = (id: string) => labels.get(id) ?? id;
  const next = rng(seed);
  const pools = [shuffled(uplinks(model, label), next), shuffled(positions(model, label), next)];
  const out: Task[] = [];
  for (let i = 0; i < count; i++) {
    const t = pools[i % 2]![Math.floor(i / 2)];
    if (!t)
      throw new RangeError(
        `tasks: the model has too few ${i % 2 ? "panel" : "uplink"} tasks for ${count}`,
      );
    out.push(t);
  }
  return out;
}

/** Whether `got` answers `task`: the node, and for an uplink the port too. */
export function check(task: Task, got: Answer | null | undefined): boolean {
  if (!got || got.node !== task.answer.node) return false;
  return task.kind !== "uplink" || got.port === task.answer.port;
}

/**
 * Each task with its variant, rotated by the participant's place in the
 * schedule (0, 1, 2, …): a Latin square, so every participant sees every
 * variant about equally often, and across `variants.length` consecutive
 * participants every task is seen at every variant once.
 */
export function assign(
  ts: readonly Task[],
  order: number,
  variants: readonly number[] = B13_VARIANTS,
): Assigned[] {
  if (!Number.isInteger(order) || order < 0)
    throw new RangeError("assign: order must be a non-negative integer");
  if (variants.length === 0 || variants.some((v) => !(Number.isFinite(v) && v > 0)))
    throw new RangeError("assign: variants must be positive numbers");
  return ts.map((task, i) => ({ task, variant: variants[(i + order) % variants.length]! }));
}
