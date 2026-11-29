// SPDX-License-Identifier: GPL-3.0-or-later
// ADR-122 D6: where the off-stack groups (documents, systems) go is a strategy, a
// pure function from the groups and the stack's geometry to each entry's place.
// The fixed column is the default; others plug in without touching the floors.

import type { TiedGroup } from "./model";

export interface RailEntry {
  id: string;
  label: string;
  kind: string;
  /** The group (column) it is drawn in: the type's :MAP_GROUP:. */
  group: string;
  kb: string;
}

export interface RailPlace {
  entry: RailEntry;
  /** Column index (one per group, in first-seen order) and row within it. */
  column: number;
  row: number;
}

/** The stack's geometry a strategy may use. */
export interface StackGeometry {
  floors: number;
}

export type RailStrategy = (groups: TiedGroup[], geometry: StackGeometry) => RailPlace[];

/** The default: one column per group, entries in their group's order, then by id. */
export const fixedColumn: RailStrategy = (groups) => {
  const columns: string[] = [];
  const rows = new Map<string, number>();
  const out: RailPlace[] = [];
  for (const g of groups) {
    if (!columns.includes(g.group)) columns.push(g.group);
    const nodes = [...g.nodes].sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
    for (const n of nodes) {
      const row = rows.get(g.group) ?? 0;
      rows.set(g.group, row + 1);
      out.push({
        entry: { id: n.id, label: n.label, kind: n.kind, group: g.group, kb: g.kb },
        column: columns.indexOf(g.group),
        row,
      });
    }
  }
  return out;
};
