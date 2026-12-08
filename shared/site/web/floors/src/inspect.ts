// SPDX-License-Identifier: GPL-3.0-or-later
// What an inspector shows of a selection's ports (ADR-122 Amendment 4, B10
// and B12): pure readings of the model, so a host's inspector and the view
// agree. A port table as written, each row with what backs it and what it
// joins; the links one drawn link stands for; and the rows nothing touches,
// folded so a 48-port switch's idle ports do not bury the used ones.

import type { ModuleRow, SourceInfo } from "./inventory";
import type { FloorModel, PortConflict, PortLink, PortRow } from "./model";

/** Interface types that carry a cable (E7): only these can be an unused port. */
const CABLED: ReadonlySet<string> = new Set(["physical", "wireless", "console", "mgmt"]);

/** A cited source, with its id. */
export interface Cited extends SourceInfo {
  id: string;
}

/** One row of a node's port table, with what backs it and what it joins. */
export interface InspectedRow {
  row: PortRow;
  /** The connections through this row, as the model lists them. */
  links: PortLink[];
  /**
   * The conflicts naming this row, at this row or in a claim on it (a
   * contested link is drawn nowhere, so its far end sees it only here, E3).
   */
  conflicts: PortConflict[];
  /** The row's source (its own, else its node's). */
  source?: Cited;
  /** The model's source, for the cells the row took from it (`row.filled`). */
  modelSource?: Cited;
}

/** A node's ports, as an inspector lists them. */
export interface InspectedPorts {
  /** Every row, in table order. */
  rows: InspectedRow[];
  /**
   * The rows nothing touches: a cabled row (or one of no type) with no peer,
   * no link and no conflict. An inspector folds them into one line ("16
   * unused"); they stay in `rows`.
   */
  unused: InspectedRow[];
  /** The node's slots (E9), in table order. */
  modules: ModuleRow[];
  /** A stack's members (E8). */
  members: string[];
}

function cite(model: FloorModel, id: string | undefined): Cited | undefined {
  if (id === undefined) return undefined;
  const s = model.sources[id];
  return s === undefined ? undefined : { id, ...s };
}

/** Whether a link has the port (node, port) at either end. */
function touches(l: PortLink, node: string, port: string): boolean {
  return (l.a.node === node && l.a.port === port) || (l.b.node === node && l.b.port === port);
}

/** A conflict's claim, when it has a link's shape (the schema's portLink). */
function claimLink(x: unknown): PortLink | null {
  if (typeof x !== "object" || x === null) return null;
  const l = x as Partial<PortLink>;
  return typeof l.a?.node === "string" && typeof l.b?.node === "string" ? (l as PortLink) : null;
}

/** Whether a conflict is at (node, port) or has a claim on it. */
function names(c: PortConflict, node: string, port: string): boolean {
  if (c.node === node && c.port === port) return true;
  return c.claims.some((x) => {
    const l = claimLink(x);
    return l !== null && touches(l, node, port);
  });
}

/** Every node's port rows by port name. */
export type RowsByPort = Map<string, Map<string, PortRow>>;

/** A node's port rows by port name; the first row wins if a table repeats a name. */
export function rowsByPort(ports: Readonly<Record<string, readonly PortRow[]>>): RowsByPort {
  const out: RowsByPort = new Map();
  for (const [node, rows] of Object.entries(ports)) {
    const m = new Map<string, PortRow>();
    for (const r of rows) if (!m.has(r.port)) m.set(r.port, r);
    out.set(node, m);
  }
  return out;
}

/**
 * The node a port link's end is drawn at: the stack member its port's row is
 * on (E8: a stack has one table for all its members, each physical row
 * naming its `member`), else the end's own node. So a server's cable to a
 * switch stack lands on the member switch in its rack, not on the stack
 * (the owner saw one run to an abstract "stack", 2026-12-07); an end with no
 * port, or on a row with no member (a LAG, an SVI), stays on the stack.
 */
export function endNode(
  end: { node: string; port?: string | undefined },
  rows: RowsByPort,
): string {
  const row = end.port === undefined ? undefined : rows.get(end.node)?.get(end.port);
  return row?.member ?? end.node;
}

/** Each port link's two drawn ends (`endNode`), index for index. */
export function portLinkEnds(
  portLinks: readonly PortLink[],
  ports: Readonly<Record<string, readonly PortRow[]>>,
): [string, string][] {
  const rows = rowsByPort(ports);
  return portLinks.map((l) => [endNode(l.a, rows), endNode(l.b, rows)]);
}

/** A node's ports as an inspector lists them; empty for a node with no table. */
export function inspectPorts(model: FloorModel, id: string): InspectedPorts {
  const own = model.port_links.filter((l) => l.a.node === id || l.b.node === id);
  const conflicts = model.port_conflicts;
  const rows = (model.ports[id] ?? []).map((row): InspectedRow => {
    const out: InspectedRow = {
      row,
      links: own.filter((l) => touches(l, id, row.port)),
      conflicts: conflicts.filter((c) => names(c, id, row.port)),
    };
    const source = cite(model, row.source);
    if (source) out.source = source;
    const modelSource = cite(model, row.model_source);
    if (modelSource) out.modelSource = modelSource;
    return out;
  });
  const unused = rows.filter(
    (r) =>
      (r.row.type === undefined || CABLED.has(r.row.type)) &&
      (r.row.peer ?? []).length === 0 &&
      r.links.length === 0 &&
      r.conflicts.length === 0,
  );
  return {
    rows,
    unused,
    modules: model.modules[id] ?? [],
    members: model.members[id] ?? [],
  };
}

/**
 * The port links one drawn link between `a` and `b` stands for (B10), in the
 * model's order: what a selection reveals of a link marked ×N.
 */
export function linksBetween(model: FloorModel, a: string, b: string): PortLink[] {
  return model.port_links.filter(
    (l) => (l.a.node === a && l.b.node === b) || (l.a.node === b && l.b.node === a),
  );
}
