// SPDX-License-Identifier: GPL-3.0-or-later
// A device's faceplate (ADR-122 Amendment 4, B12): pure readings of the model.
// Its ports laid out as the hardware prints them, each cell in one state, and
// the path through a port. renderFaceplate (faceplate-dom.ts) draws these; a
// host may draw them itself.
//
// - Grids: one per stack member (E8), then per module (E9), then the
//   chassis, in the model's member and module order. A row with a cable (or
//   no type and no parent) is a cell; a logical row (a LAG, a bridge, a
//   subinterface, a VM's NIC) is in the strip below, never on a grid.
// - Layout: the model's faceplate `row` and `col` (E9) when every cell of a
//   grid has both; otherwise the port names' numbering. Each family of two or
//   more numbered ports (the name without its last number: "ge-", "sfp-") is
//   a band of rows of FACEPLATE_COLUMNS, the number its place, gaps kept (a
//   24-port switch with four ports recorded shows where the other twenty are
//   not). A lone or unnumbered port, or one whose place is taken, follows in
//   table order.
// - State, the first that holds: in conflict, disabled, confirmed by both
//   sides, stated by one side, from the model only, empty.
// - A patch panel (E10) has no port table: its faceplate is one grid of its
//   patch positions, from the connections through it, laid out by number. A
//   position two connections claim is in conflict; one is stated. The path
//   through a position is its two ends. A connection that names no position
//   is not drawn.
// - The path through a port follows only what is stated (B12): a row's
//   parent, a LAG's members, and the model's connections, with a panel
//   position between the two ends of a connection through a panel. Each next
//   step is the one way up, else the only way on, so a VM's NIC reaches the
//   uplink through a bridge other VMs share, and a fork elsewhere ends it.
//   Nothing is inferred: a VM's NIC joins its bridge only when one of the two
//   states the connection.

import { inspectPorts, type InspectedRow } from "./inspect";
import type { FloorModel, PortRow } from "./model";
import type { PanelUse } from "./inventory";

/** A cell's state, strongest first (B12). */
export type CellState = "conflict" | "disabled" | "confirmed" | "stated" | "model" | "empty";
export const CELL_STATES: readonly CellState[] = [
  "conflict",
  "disabled",
  "confirmed",
  "stated",
  "model",
  "empty",
];

/**
 * Ports in a faceplate row when the model gives no layout: a 24- or 48-port
 * switch reads as two or four rows of 12, the grouping most faceplates print.
 * B13 may revise it.
 */
export const FACEPLATE_COLUMNS = 12;

/** Interface types that carry a cable (E7), as inspect.ts reads them. */
const CABLED: ReadonlySet<string> = new Set(["physical", "wireless", "console", "mgmt"]);

/** One port on a faceplate, or in its logical strip; or a patch panel's position. */
export interface FaceplateCell {
  /** The port's name; on a panel, the position's number. */
  port: string;
  /** 1-based place on its grid; 0 in the logical strip. */
  row: number;
  col: number;
  state: CellState;
  /** The port's row, read; absent on a panel position. */
  inspected?: InspectedRow;
  /** On a panel: the connections through this position. */
  uses?: PanelUse[];
}

/** One grid: a stack member's ports, a module's, or the chassis's. */
export interface FaceplateGrid {
  /** The member, the module, both, or neither (the chassis). */
  member?: string;
  module?: string;
  /** A patch panel's positions (E10). */
  panel?: true;
  rows: number;
  cols: number;
  cells: FaceplateCell[];
}

/** A device's faceplate; empty for a node with no port table. */
export interface Faceplate {
  node: string;
  grids: FaceplateGrid[];
  /** The logical rows, in table order. */
  logical: FaceplateCell[];
}

/** A cell's state: the first of CELL_STATES that holds. */
export function cellState(r: InspectedRow): CellState {
  if (r.conflicts.length > 0) return "conflict";
  if (r.row.status === "disabled") return "disabled";
  if (r.links.some((l) => new Set(l.stated_by).size >= 2)) return "confirmed";
  if (r.links.length > 0 || (r.row.peer?.length ?? 0) > 0 || r.row.status === "in-use")
    return "stated";
  if (r.row.from === "model") return "model";
  return "empty";
}

/** Whether a row is a port on the hardware rather than a logical interface. */
export function onFaceplate(row: PortRow): boolean {
  if (row.type !== undefined) return CABLED.has(row.type);
  return typeof row.attrs?.parent !== "string";
}

const place = (v: unknown): number | undefined => {
  if (typeof v !== "string" || !/^\s*\d+\s*$/.test(v)) return undefined;
  const n = Number(v);
  return n >= 1 ? n : undefined;
};

/**
 * A port name's family and number: the name's last number, and the name
 * without it ("1/ge-24" → "1/ge-", 24; "eth0" → "eth", 0; "1/mgmt" → "/mgmt", 1).
 */
export function portNumber(port: string): { family: string; n: number } | undefined {
  const m = /(\d+)(\D*)$/.exec(port);
  return m ? { family: port.slice(0, m.index) + m[2], n: Number(m[1]) } : undefined;
}

/** Lay out one grid's cells (row, col set in place). */
function layOut(cells: FaceplateCell[]): { rows: number; cols: number } {
  const given = cells.map((c) => {
    const a = c.inspected?.row.attrs ?? {};
    const [row, col] = [place(a.row), place(a.col)];
    return row !== undefined && col !== undefined ? { row, col } : undefined;
  });
  const taken = new Set<string>();
  const loose: FaceplateCell[] = [];
  const put = (c: FaceplateCell, row: number, col: number) => {
    const k = `${row} ${col}`;
    if (taken.has(k)) return false;
    taken.add(k);
    [c.row, c.col] = [row, col];
    return true;
  };
  if (cells.length > 0 && given.every((g) => g !== undefined)) {
    cells.forEach((c, i) => put(c, given[i]!.row, given[i]!.col) || loose.push(c));
  } else {
    // each family of two or more numbered ports is a band of rows, in the
    // order the table first names it; a lone port follows with the unnumbered
    const families = new Map<string, { c: FaceplateCell; n: number }[]>();
    for (const c of cells) {
      const p = portNumber(c.port);
      if (p) families.set(p.family, [...(families.get(p.family) ?? []), { c, n: p.n }]);
    }
    let base = 0;
    for (const list of families.values()) {
      if (list.length < 2) continue;
      // a family numbered from 0 (eth0, eth1) starts at the first place
      const shift = list.some((x) => x.n === 0) ? 1 : 0;
      let last = base;
      for (const { c, n } of list) {
        const at = n + shift - 1;
        const row = base + Math.floor(at / FACEPLATE_COLUMNS) + 1;
        if (put(c, row, (at % FACEPLATE_COLUMNS) + 1)) last = Math.max(last, row);
      }
      base = last;
    }
    for (const c of cells) if (c.row === 0) loose.push(c);
  }
  // what has no place follows, in table order, from the row after the last
  let row = Math.max(0, ...cells.filter((c) => !loose.includes(c)).map((c) => c.row));
  let col = FACEPLATE_COLUMNS;
  for (const c of loose) {
    do {
      if (++col > FACEPLATE_COLUMNS) [row, col] = [row + 1, 1];
    } while (!put(c, row, col));
  }
  return {
    rows: Math.max(0, ...cells.map((c) => c.row)),
    cols: Math.max(0, ...cells.map((c) => c.col)),
  };
}

/** A device's faceplate (B12); empty for a node with no table. */
export function faceplate(model: FloorModel, id: string): Faceplate {
  const ins = inspectPorts(model, id);
  const cellOf = (r: InspectedRow): FaceplateCell => ({
    port: r.row.port,
    row: 0,
    col: 0,
    state: cellState(r),
    inspected: r,
  });
  const logical = ins.rows.filter((r) => !onFaceplate(r.row)).map(cellOf);
  const byKey = new Map<string, FaceplateGrid>();
  for (const r of ins.rows.filter((r) => onFaceplate(r.row))) {
    const { member, module } = r.row;
    const key = `${member ?? ""}\u0000${module ?? ""}`;
    let g = byKey.get(key);
    if (!g) {
      g = {
        ...(member ? { member } : {}),
        ...(module ? { module } : {}),
        rows: 0,
        cols: 0,
        cells: [],
      };
      byKey.set(key, g);
    }
    g.cells.push(cellOf(r));
  }
  // members in the stack's order, then modules in the table's, the chassis last
  const members = model.members[id] ?? [];
  const slots = (model.modules[id] ?? []).map((m) => m.slot);
  const rank = (list: readonly string[], v: string | undefined) =>
    v === undefined ? Number.MAX_SAFE_INTEGER : list.indexOf(v) < 0 ? list.length : list.indexOf(v);
  const grids = [...byKey.values()].sort(
    (a, b) =>
      rank(members, a.member) - rank(members, b.member) ||
      rank(slots, a.module) - rank(slots, b.module),
  );
  const positions = panelGrid(model, id);
  if (positions) grids.push(positions);
  for (const g of grids) Object.assign(g, layOut(g.cells));
  return { node: id, grids, logical };
}

/** A patch panel's positions (E10), one cell each; undefined for a node that is not one. */
function panelGrid(model: FloorModel, id: string): FaceplateGrid | undefined {
  const uses = model.panels[id];
  if (!uses) return undefined;
  const at = new Map<string, PanelUse[]>();
  for (const u of uses)
    if (u.patch_port !== undefined) at.set(u.patch_port, [...(at.get(u.patch_port) ?? []), u]);
  if (at.size === 0) return undefined;
  const cells = [...at].map(([port, list]): FaceplateCell => ({
    port,
    row: 0,
    col: 0,
    state: list.length > 1 ? "conflict" : "stated",
    uses: list,
  }));
  return { panel: true, rows: 0, cols: 0, cells };
}

/** One step of a path: a port of a node, or a position on a patch panel. */
export type PortPathStep = PortEnd | { panel: string; patch_port?: string };
/** A port of a node; the far end of a connection may name no port (E3). */
type PortEnd = { node: string; port?: string };

/** How one port reaches the next: to its parent or LAG (up), back (down), or across a connection. */
type Way = "up" | "down" | "across";
interface Step {
  to: string;
  way: Way;
  /** What lies between: a panel position on a connection through a panel. */
  via: PortPathStep[];
  end: PortPathStep;
}

/**
 * The path through a port (B12), in order along it, from the port when it
 * leaves one way; empty for an unknown port. Each next step is the one way up
 * (to a parent, or from a LAG member to its LAG), else the only way on, so a
 * VM's NIC reaches the uplink through a bridge that other VMs share too. A
 * port with more than two ways out takes its ways up, then a lone connection
 * or a lone way down.
 */
export function portPath(model: FloorModel, node: string, port: string): PortPathStep[] {
  // a panel's position: its two ends, when one connection claims it
  const through = (model.panels[node] ?? []).filter((u) => u.patch_port === port);
  if (through.length > 0 && !(model.ports[node] ?? []).some((r) => r.port === port)) {
    const here: PortPathStep = { panel: node, patch_port: port };
    if (through.length > 1) return [here];
    const end = (e: PanelUse["a"]): PortPathStep => ({
      node: e.node,
      ...(e.port !== undefined ? { port: e.port } : {}),
    });
    return [end(through[0]!.a), here, end(through[0]!.b)];
  }
  const rows = (n: string) => model.ports[n] ?? [];
  if (!rows(node).some((r) => r.port === port)) return [];
  const key = (n: string, p?: string) => `${n}\u0000${p ?? ""}`;
  const rowOf = (n: string, p?: string) => rows(n).find((r) => r.port === p);
  const next = new Map<string, Step[]>();
  const add = (from: string, s: Step) => next.set(from, [...(next.get(from) ?? []), s]);
  /** `a` to `b`; `up` when b is a's parent or LAG. */
  const join = (a: PortEnd, b: PortEnd, via: PortPathStep[], up: boolean) => {
    const [ka, kb] = [key(a.node, a.port), key(b.node, b.port)];
    add(ka, { to: kb, way: up ? "up" : "across", via, end: b });
    add(kb, { to: ka, way: up ? "down" : "across", via: [...via].reverse(), end: a });
  };
  const ownRow = (n: string, name: unknown) =>
    typeof name === "string" && rows(n).some((r) => r.port === name) ? name : undefined;
  for (const [n, list] of Object.entries(model.ports))
    for (const r of list)
      // a bridge or subinterface over its parent; a LAG member under its LAG
      for (const up of [ownRow(n, r.attrs?.parent), ownRow(n, r.attrs?.lag)])
        if (up !== undefined && up !== r.port)
          join({ node: n, port: r.port }, { node: n, port: up }, [], true);
  for (const l of model.port_links) {
    const [ra, rb] = [rowOf(l.a.node, l.a.port), rowOf(l.b.node, l.b.port)];
    const patched = ra?.panel !== undefined ? ra : rb?.panel !== undefined ? rb : undefined;
    const via: PortPathStep[] = patched
      ? [
          {
            panel: patched.panel!,
            ...(patched.patch_port ? { patch_port: patched.patch_port } : {}),
          },
        ]
      : [];
    join(
      { node: l.a.node, port: l.a.port },
      { node: l.b.node, ...(l.b.port !== undefined ? { port: l.b.port } : {}) },
      via,
      false,
    );
  }
  const start = key(node, port);
  const seen = new Set([start]);
  /** The one way on from a port: its one way up, else its only way. */
  const onward = (at: string): Step | undefined => {
    const ahead = (next.get(at) ?? []).filter((x) => !seen.has(x.to));
    const ups = ahead.filter((x) => x.way === "up");
    return ups.length === 1 ? ups[0] : ahead.length === 1 ? ahead[0] : undefined;
  };
  const extend = (first: Step): PortPathStep[] => {
    const out: PortPathStep[] = [];
    for (let s: Step | undefined = first; s; s = onward(s.to)) {
      out.push(...s.via, s.end);
      seen.add(s.to);
    }
    return out;
  };
  const all = next.get(start) ?? [];
  const lone = (way: Way) => {
    const w = all.filter((x) => x.way === way);
    return w.length === 1 ? w : [];
  };
  const dirs =
    all.length <= 2
      ? all
      : [...all.filter((x) => x.way === "up"), ...lone("across"), ...lone("down")].slice(0, 2);
  const here: PortPathStep = { node, port };
  // the second way may already be on the first (a LAG's two members meet again)
  const [a, b] = dirs.map((d) => (seen.has(d.to) ? [] : extend(d)));
  if (!a?.length) return [here, ...(b ?? [])];
  if (!b?.length) return [here, ...a];
  return [...a.reverse(), here, ...b];
}
