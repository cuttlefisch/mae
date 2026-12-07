// SPDX-License-Identifier: GPL-3.0-or-later
// ADR-121 Amendment 3 (E7–E12) in floor_model/1: the inventory's fields on a
// port row, a port link, a node and the model. Every one is optional and
// additive; a document without them parses as before. Each is checked for its
// shape here and for its references in `checkInventory`, so the view never
// meets a dangling id or a value outside its vocabulary.

import {
  ModelError,
  isObj,
  list,
  opt,
  page,
  str,
  strings,
  type Obj,
  type Page,
} from "./parse-util";

/** A row's interface type (E7), with its IANA name beside it on the row. */
export type IfType =
  | "physical"
  | "lag"
  | "vlan"
  | "svi"
  | "bridge"
  | "tunnel"
  | "wireless"
  | "virtual"
  | "console"
  | "mgmt";
export const IF_TYPES: readonly IfType[] = [
  "physical",
  "lag",
  "vlan",
  "svi",
  "bridge",
  "tunnel",
  "wireless",
  "virtual",
  "console",
  "mgmt",
];

/** A row's own status (E11). */
export type RowStatus = "active" | "planned" | "disabled" | "in-use";
const ROW_STATUSES: readonly RowStatus[] = ["active", "planned", "disabled", "in-use"];

/** A link's kind (E7): a logical link is never drawn as a cable. */
export type LinkKind = "physical" | "logical" | "unspecified";
const LINK_KINDS: readonly LinkKind[] = ["physical", "logical", "unspecified"];

/** What a node in service is for, when not ordinary use (E11). */
export type Use = "spare" | "template";
const USES: readonly Use[] = ["spare", "template"];

/** How sure the facts a source backs are (E11). */
export type Evidence = "live" | "datasheet" | "record" | "provisional";
const EVIDENCE: readonly Evidence[] = ["live", "datasheet", "record", "provisional"];

/** Why two claims on one port are contested, when not two tables disagreeing. */
export type ConflictReason = "combo-both-used" | "patch-port-shared";
const REASONS: readonly ConflictReason[] = ["combo-both-used", "patch-port-shared"];

/** Whether a slot holds a module (E9). */
export type ModuleState = "fitted" | "empty" | "unknown";
const MODULE_STATES: readonly ModuleState[] = ["fitted", "empty", "unknown"];

/** A port row's inventory fields (E7–E11). */
export interface RowInventory {
  type?: IfType;
  iftype?: string;
  status?: RowStatus;
  /** The source node backing the row: its own, else its node's. */
  source?: string;
  /** The stack member a physical row is on (E8). */
  member?: string;
  /** The slot of the node's modules the row is on (E9). */
  module?: string;
  /** The other row of a combo pair (E9). */
  combo?: string;
  /** Present on a row only the node's hardware model gives (E9). */
  from?: "model";
  /** On a stated row, the columns it took from its model (E9). */
  filled?: string[];
  /** The model's source, when the row took cells from the model (E9, E11). */
  model_source?: string;
  /** The patch panel node the row's `patch` cell links to (E10). */
  panel?: string;
  /** The row's position on its panel (E10). */
  patch_port?: string;
  /** The label on the row's cable (E10). */
  cable?: string;
}

/** One end of a connection: a node and, where stated, its port. */
export interface End {
  node: string;
  port?: string;
}

/** One row of a node's `modules` table (E9). */
export interface ModuleRow {
  slot: string;
  type?: string;
  state?: ModuleState;
  serial?: string;
  /** Another slot of the same node. */
  parent?: string;
  from?: "model";
}

/** A source the rows cite (E11). */
export interface SourceInfo {
  label: string;
  evidence?: Evidence;
  page: Page;
}

/** One connection through a panel position (E10). */
export interface PanelUse {
  patch_port?: string;
  a: End;
  b: End;
}

/** One address held by two or more interfaces in one subnet (E12). */
export interface AddressConflict {
  subnet: string;
  ip: string;
  rows: End[];
}

/** Something the inventory's tables say that cannot stand (any node, map or not). */
export interface InventoryError {
  node: string;
  port?: string;
  reason: string;
  value?: string;
}

/** The model's inventory fields; each absent field reads as empty. */
export interface Inventory {
  /** Each stack's members (E8). */
  members: Record<string, string[]>;
  modules: Record<string, ModuleRow[]>;
  sources: Record<string, SourceInfo>;
  panels: Record<string, PanelUse[]>;
  address_conflicts: AddressConflict[];
  inventory_errors: InventoryError[];
}

/** One of `allowed`, or a ModelError naming the field. */
function oneOf<T extends string>(v: unknown, allowed: readonly T[], where: string): T {
  if (typeof v !== "string" || !allowed.includes(v as T))
    throw new ModelError(`${where}: must be one of ${allowed.join(", ")}`);
  return v as T;
}

/** An optional string field, or a ModelError if present and not a non-empty string. */
function optStr(o: Obj, k: string, where: string): string | undefined {
  return o[k] === undefined ? undefined : str(o, k, where);
}

function endOf(v: unknown, where: string): End {
  if (!isObj(v)) throw new ModelError(`${where}: must be {node, port?}`);
  return { node: str(v, "node", where), ...opt("port", optStr(v, "port", where)) };
}

/** A port row's inventory fields. */
export function rowInventory(v: Obj, w: string): RowInventory {
  const out: RowInventory = {};
  if (v.type !== undefined) out.type = oneOf(v.type, IF_TYPES, `${w}.type`);
  if (v.status !== undefined) out.status = oneOf(v.status, ROW_STATUSES, `${w}.status`);
  if (v.from !== undefined) {
    if (v.from !== "model") throw new ModelError(`${w}.from: must be "model"`);
    out.from = "model";
  }
  if (v.filled !== undefined) {
    const f = strings(v.filled, `${w}.filled`);
    if (f.length === 0 || new Set(f).size !== f.length)
      throw new ModelError(`${w}.filled: must name each column once, at least one`);
    out.filled = f;
  }
  for (const k of [
    "iftype",
    "source",
    "member",
    "module",
    "combo",
    "model_source",
    "panel",
    "patch_port",
    "cable",
  ] as const) {
    const s = optStr(v, k, w);
    if (s !== undefined) out[k] = s;
  }
  return out;
}

/** A port link's kind and sources. */
export function linkInventory(v: Obj, w: string): { kind?: LinkKind; sources?: string[] } {
  return {
    ...opt("kind", v.kind === undefined ? undefined : oneOf(v.kind, LINK_KINDS, `${w}.kind`)),
    ...opt("sources", v.sources === undefined ? undefined : strings(v.sources, `${w}.sources`)),
  };
}

/** A port conflict's reason. */
export function conflictReason(v: Obj, w: string): ConflictReason | undefined {
  return v.reason === undefined ? undefined : oneOf(v.reason, REASONS, `${w}.reason`);
}

/** A node's `use` and `source`. */
export function nodeInventory(v: Obj, w: string): { use?: Use; source?: string } {
  return {
    ...opt("use", v.use === undefined ? undefined : oneOf(v.use, USES, `${w}.use`)),
    ...opt("source", optStr(v, "source", w)),
  };
}

function record<T>(
  v: unknown,
  name: string,
  item: (x: unknown, where: string) => T,
): Record<string, T> {
  if (v === undefined) return {};
  if (!isObj(v)) throw new ModelError(`"${name}" must be an object`);
  const out: Record<string, T> = {};
  for (const [k, x] of Object.entries(v)) out[k] = item(x, `${name}.${k}`);
  return out;
}

function array<T>(v: unknown, where: string, item: (x: unknown, w: string) => T): T[] {
  if (!Array.isArray(v)) throw new ModelError(`${where}: must be an array`);
  return v.map((x, i) => item(x, `${where}[${i}]`));
}

function moduleOf(v: unknown, w: string): ModuleRow {
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  const m: ModuleRow = { slot: str(v, "slot", w) };
  if (v.state !== undefined) m.state = oneOf(v.state, MODULE_STATES, `${w}.state`);
  if (v.from !== undefined) {
    if (v.from !== "model") throw new ModelError(`${w}.from: must be "model"`);
    m.from = "model";
  }
  for (const k of ["type", "serial", "parent"] as const) {
    const s = optStr(v, k, w);
    if (s !== undefined) m[k] = s;
  }
  return m;
}

function sourceOf(v: unknown, w: string): SourceInfo {
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  const p = page(v.page, w);
  if (!p) throw new ModelError(`${w}: "page" is required`);
  return {
    label: str(v, "label", w),
    ...opt("evidence", v.evidence === undefined ? undefined : oneOf(v.evidence, EVIDENCE, w)),
    page: p,
  };
}

/** The model's inventory fields. */
export function inventoryOf(doc: Obj): Inventory {
  return {
    members: record(doc.members, "members", (x, w) => strings(x, w)),
    modules: record(doc.modules, "modules", (x, w) => array(x, w, moduleOf)),
    sources: record(doc.sources, "sources", sourceOf),
    panels: record(doc.panels, "panels", (x, w) =>
      array(x, w, (u, wu) => {
        if (!isObj(u)) throw new ModelError(`${wu}: must be an object`);
        return {
          ...opt("patch_port", optStr(u, "patch_port", wu)),
          a: endOf(u.a, `${wu}.a`),
          b: endOf(u.b, `${wu}.b`),
        };
      }),
    ),
    address_conflicts: list(doc, "address_conflicts", "model").map((v, i) => {
      const w = `address_conflicts[${i}]`;
      if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
      const rows = array(v.rows, `${w}.rows`, endOf);
      if (rows.length < 2) throw new ModelError(`${w}: an address conflict holds two rows or more`);
      return { subnet: str(v, "subnet", w), ip: str(v, "ip", w), rows };
    }),
    inventory_errors: list(doc, "inventory_errors", "model").map((v, i) => {
      const w = `inventory_errors[${i}]`;
      if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
      return {
        node: str(v, "node", w),
        ...opt("port", optStr(v, "port", w)),
        reason: str(v, "reason", w),
        ...opt("value", optStr(v, "value", w)),
      };
    }),
  };
}

/** What `checkInventory` reads of the model. */
export interface InventoryRefs extends Inventory {
  nodes: { id: string; source?: string }[];
  ports: Record<string, RowInventory[]>;
  port_links: { sources?: string[] }[];
}

/**
 * The inventory's references: stacks, members, panels, subnets and every end
 * are map nodes; every cited source is listed in `sources`. An error may name
 * any node (a model, a source), so its node is not checked.
 *
 * `sourcesListed` false: the model has no `sources` table, or an empty one,
 * as a producer before E11 wrote it. Its citations are then not checked, so
 * that model still draws, with no source shown for any row (inspect's
 * `cite`); a table that lists sources and lacks a cited one is still refused.
 */
export function checkInventory(m: InventoryRefs, sourcesListed = true): void {
  const nodes = new Set(m.nodes.map((n) => n.id));
  const node = (id: string, where: string) => {
    if (!nodes.has(id)) throw new ModelError(`${where}: no map node "${id}" in the model`);
  };
  const cited = (id: string | undefined, where: string) => {
    if (sourcesListed && id !== undefined && !(id in m.sources))
      throw new ModelError(`${where}: the source "${id}" is not in "sources"`);
  };
  m.nodes.forEach((n, i) => cited(n.source, `nodes[${i}].source`));
  for (const [k, rows] of Object.entries(m.ports))
    rows.forEach((r, i) => {
      const w = `ports.${k}[${i}]`;
      if (r.member !== undefined) node(r.member, `${w}.member`);
      if (r.panel !== undefined) node(r.panel, `${w}.panel`);
      cited(r.source, `${w}.source`);
      cited(r.model_source, `${w}.model_source`);
    });
  m.port_links.forEach((l, i) => l.sources?.forEach((s) => cited(s, `port_links[${i}].sources`)));
  for (const [stack, ms] of Object.entries(m.members))
    [stack, ...ms].forEach((x) => node(x, `members.${stack}`));
  for (const k of Object.keys(m.modules)) node(k, `modules.${k}`);
  for (const [panel, uses] of Object.entries(m.panels)) {
    node(panel, `panels.${panel}`);
    uses.forEach((u, i) => [u.a, u.b].forEach((e) => node(e.node, `panels.${panel}[${i}]`)));
  }
  m.address_conflicts.forEach((c, i) =>
    [c.subnet, ...c.rows.map((r) => r.node)].forEach((x) => node(x, `address_conflicts[${i}]`)),
  );
}
