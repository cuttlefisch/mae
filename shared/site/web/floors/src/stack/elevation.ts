// SPDX-License-Identifier: GPL-3.0-or-later
// A rack as an elevation (ADR-122 Amendment 3, B9; the model's fields are
// ADR-121 Amendment 2, E6). Pure: a model, a rack, a floor and the rack's
// members on that floor in; the rack's rows, top-down, and the lists under
// it out. The packing, the renderer and a host's phone list read this one
// structure, so they always agree.
//
// - Every U of the rack is in exactly one row, from the top U down.
// - A U is an "item" row when one item on this floor holds it, a "shelf" row
//   when one shelf holds it with at least one of its items on this floor, a
//   "ghost" row when its holder is on another floor, a "conflict" row when an
//   item in one of the rack's conflicts holds it, and "free" otherwise. So a
//   gap always means a free U.
// - An item in a conflict is drawn at no U (nothing is picked, D10): it is
//   listed under the column, first. Then the bare shelf, the free-standing,
//   and the items whose position is unstated or not read.
// - Rows hold numbers, never formatted labels: a host localises its own.

import type { FloorModel, MapNode, Position, USpan } from "../model";

/** One run of Us, top-down. `u` is [low, high]. */
export type ElevationRow =
  | { kind: "item"; u: USpan; id: string }
  | { kind: "shelf"; u: USpan; ids: string[] }
  | { kind: "ghost"; u: USpan; ids: string[]; floors: string[] }
  | { kind: "conflict"; u: USpan; ids: string[] }
  | { kind: "free"; u: USpan };

/** A rack's elevation on one floor. */
export interface RackElevation {
  units: number;
  /** Every U exactly once, top-down. */
  rows: ElevationRow[];
  /** The rack's conflicts, as the model gives them, by U. */
  conflicts: { u: USpan; claims: string[] }[];
  /** This floor's items in a conflict: drawn at no U. */
  conflicted: string[];
  /** On a shelf with no U. */
  shelf: string[];
  freeStanding: string[];
  /** No position, or one the model reports it could not draw. */
  unstated: string[];
  /** The model's reason for each member whose position is not drawn. */
  errors: Record<string, string>;
}

/** Who holds a U: an item, or a shelf (every item stating that span). */
interface Holder {
  key: string;
  ids: string[];
}

/**
 * Each U's holders in the rack, across every floor. An item with a span past
 * the top holds no U at all: it is listed unstated, never half drawn.
 */
function holders(
  model: FloorModel,
  rack: string,
  units: number,
  parentOf: ReadonlyMap<string, string>,
) {
  const at = new Map<number, Map<string, Holder>>();
  const add = (u: number, key: string, id: string) => {
    const here = at.get(u) ?? new Map<string, Holder>();
    const h = here.get(key) ?? { key, ids: [] };
    if (!h.ids.includes(id)) h.ids.push(id);
    here.set(key, h);
    at.set(u, here);
  };
  for (const n of model.nodes) {
    if (parentOf.get(n.id) !== rack || !n.position) continue;
    const p = n.position;
    const spans = p.mount === "u" ? p.u : p.mount === "shelf" ? (p.u ?? []) : [];
    if (spans.length === 0) continue; // a bare shelf or free-standing: no U
    if (spans.some(([, hi]) => hi > units)) continue;
    const key = p.mount === "shelf" ? `shelf:${spans[0]![0]}-${spans[0]![1]}` : `item:${n.id}`;
    for (const [lo, hi] of spans) for (let u = lo; u <= hi; u++) add(u, key, n.id);
  }
  return at;
}

/** One U's row, before runs are merged. */
function rowAt(
  u: number,
  here: Map<string, Holder> | undefined,
  conflicted: ReadonlySet<string>,
  floorOf: (id: string) => string,
  floor: string,
): ElevationRow {
  const hs = here ? [...here.values()] : [];
  const span: USpan = [u, u];
  if (hs.length === 0) return { kind: "free", u: span };
  const ids = hs.flatMap((h) => h.ids).sort();
  if (ids.some((id) => conflicted.has(id))) return { kind: "conflict", u: span, ids };
  const h = hs[0]!;
  const mine = h.ids.filter((id) => floorOf(id) === floor).sort();
  if (mine.length === 0) {
    const floors = [...new Set(ids.map(floorOf))].sort();
    return { kind: "ghost", u: span, ids, floors };
  }
  if (h.key.startsWith("shelf:")) return { kind: "shelf", u: span, ids: mine };
  return { kind: "item", u: span, id: mine[0]! };
}

/** Whether two adjacent rows are one run: the same kind and the same holders. */
function sameRun(a: ElevationRow, b: ElevationRow): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "item" && b.kind === "item") return a.id === b.id;
  if (a.kind === "free") return true;
  const ids = (r: ElevationRow) => ("ids" in r ? r.ids.join("\n") : "");
  return ids(a) === ids(b);
}

/**
 * The elevation of `rack` on `floor`. `members` are the rack's leaves on this
 * floor, in the tree's order; `parentOf` is each node's one placement parent.
 * The rack must carry `elevation` in the model.
 */
export function elevationOf(
  model: FloorModel,
  rack: MapNode & { elevation: { units: number } },
  floor: string,
  members: readonly string[],
  parentOf: ReadonlyMap<string, string>,
): RackElevation {
  const byId = new Map(model.nodes.map((n) => [n.id, n]));
  const floorOf = (id: string) => byId.get(id)?.floor ?? "";
  const conflicts = model.position_conflicts
    .filter((c) => c.in === rack.id)
    .map((c) => ({ u: c.u, claims: c.claims }));
  const at = holders(model, rack.id, rack.elevation.units, parentOf);
  // The model's claimants, and anyone sharing a U the model forgot to list:
  // two holders of one U are never drawn one over the other.
  const conflicted = new Set(conflicts.flatMap((c) => c.claims));
  for (const here of at.values())
    if (here.size > 1) for (const h of here.values()) h.ids.forEach((id) => conflicted.add(id));
  const rows: ElevationRow[] = [];
  for (let u = rack.elevation.units; u >= 1; u--) {
    const row = rowAt(u, at.get(u), conflicted, floorOf, floor);
    const last = rows[rows.length - 1];
    if (last && sameRun(last, row)) last.u = [u, last.u[1]];
    else rows.push(row);
  }
  const errors: Record<string, string> = {};
  for (const e of model.position_errors) if (members.includes(e.node)) errors[e.node] = e.reason;
  const out: RackElevation = {
    units: rack.elevation.units,
    rows,
    conflicts,
    conflicted: [],
    shelf: [],
    freeStanding: [],
    unstated: [],
    errors,
  };
  const fits = (p: Position) =>
    p.mount === "free-standing" || (p.u ?? []).every(([, hi]) => hi <= rack.elevation.units);
  for (const id of members) {
    const p = byId.get(id)?.position;
    if (conflicted.has(id)) out.conflicted.push(id);
    // a span past the top would be in no row: never lose an item
    else if (!p || !fits(p)) out.unstated.push(id);
    else if (p.mount === "free-standing") out.freeStanding.push(id);
    else if (p.mount === "shelf" && !p.u) out.shelf.push(id);
  }
  return out;
}

/** The members drawn under the column, in order: conflicted, shelf, free-standing, unstated. */
export function belowColumn(e: RackElevation): string[] {
  return [...e.conflicted, ...e.shelf, ...e.freeStanding, ...e.unstated];
}
