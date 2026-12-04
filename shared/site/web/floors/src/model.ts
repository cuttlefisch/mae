// SPDX-License-Identifier: GPL-3.0-or-later
// floor_model/1 (docs/verification/fixtures/floor-model/floor_model.schema.json):
// the types the view reads, and the one parser that admits a document. The parser
// refuses an unknown `schema`, a field of the wrong shape, and any reference to an
// id the model does not hold, so the rest of the view never meets a dangling id.

export const SCHEMA = "floor_model/1";

export interface Page {
  kb: string;
  node_id: string;
}

export interface Floor {
  id: string;
  label: string;
  order: number;
  /** Whether nodes here rest on something below; "none" floors have no gaps. Default "anchored". */
  placement?: "anchored" | "none";
  page?: Page;
}

export type Status = "planned" | "transitional" | "active" | "retiring" | "retired";

export interface State {
  intended?: boolean;
  declared?: boolean;
  observed?: boolean;
}

export interface MapNode {
  id: string;
  kind: string;
  label: string;
  floor: string;
  kb?: string;
  quantity?: number;
  status?: Status;
  state?: State;
  people?: string[];
  proposed?: boolean;
  page?: Page;
  /** Where it sits in the rack it rests on (ADR-121 Amendment 2, E6). */
  position?: Position;
  /** Its height, when its kind lays its contents out by U. */
  elevation?: { units: number };
}

/** A U span, `[low, high]`, U1 at the bottom. */
export type USpan = [number, number];

/**
 * Where an item sits in its rack (E6): on Us (sorted, disjoint spans), on a
 * shelf (on no U, or on the shelf occupying one span), or free-standing.
 */
export type Position =
  { mount: "u"; u: USpan[] } | { mount: "shelf"; u?: [USpan] } | { mount: "free-standing" };

/** A run of Us two or more claimants of one rack take: none is drawn at a U. */
export interface PositionConflict {
  in: string;
  u: USpan;
  claims: string[];
}

/** A position or height that is not drawn, and why. */
export interface PositionError {
  node: string;
  /** "unreadable", "out-of-range", "repeats-u", "not-in-elevation", "unreadable-height", "no-height", or a later reason. */
  reason: string;
}

export interface Region {
  id: string;
  kind: string;
  label: string;
  floor: string;
  members: string[];
}

export interface Column {
  id: string;
  label: string;
  members: string[];
}

export interface Link {
  from: string;
  to: string;
  rel: string;
}

export interface Aspect {
  id: string;
  kind: string;
  label: string;
  about: string[];
  state?: State;
  page?: Page;
}

export interface TiedNode {
  id: string;
  kind: string;
  label: string;
  page?: Page;
}

export interface TiedGroup {
  kb: string;
  type: string;
  group: string;
  nodes: TiedNode[];
}

export interface TieLink {
  src_kb?: string;
  src: string;
  dst: string;
  rel: "covers" | "links-to";
  via?: string[];
}

/**
 * One row of a node's port table (ADR-121 Amendment 1, E1/E3). A link-valued
 * cell (`vlan`, `subnet`, …) is given in `attrs` as node ids; any other cell
 * is text.
 */
export interface PortRow {
  port: string;
  peer?: string[];
  peer_port?: string;
  attrs?: Record<string, string | string[]>;
}

/** One end of a connection. The far end's port may be unspecified (E3). */
export interface PortEnd {
  node: string;
  port: string;
}

/** One connection, whichever side or sides state it (E3). */
export interface PortLink {
  a: PortEnd;
  b: { node: string; port?: string };
  /** The sides whose tables say so: one is normal, both is confirmation. */
  stated_by: string[];
}

/** Two tables that disagree about a port: never drawn, never picked (E3). */
export interface PortConflict {
  node: string;
  port: string;
  /** The claims as the model gives them; the view lists them and reads nothing in them. */
  claims: unknown[];
}

export interface FloorModel {
  schema: typeof SCHEMA;
  kb: string;
  floors: Floor[];
  nodes: MapNode[];
  anchors: Record<string, string[]>;
  regions: Region[];
  columns: Column[];
  links: Link[];
  aspects: Aspect[];
  unanchored: { node: string; host: string }[];
  tied: TiedGroup[];
  tie_links: TieLink[];
  some_hidden: boolean;
  /** Per node with a table: every row, in table order. Absent means none. */
  ports: Record<string, PortRow[]>;
  port_links: PortLink[];
  port_conflicts: PortConflict[];
  /** Absent means none (E6). */
  position_conflicts: PositionConflict[];
  position_errors: PositionError[];
}

/** Why a document is not a floor model this view can draw. */
export class ModelError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ModelError";
  }
}

const STATUSES: readonly string[] = ["planned", "transitional", "active", "retiring", "retired"];

type Obj = Record<string, unknown>;

function isObj(v: unknown): v is Obj {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function str(o: Obj, k: string, where: string): string {
  const v = o[k];
  if (typeof v !== "string" || v === "")
    throw new ModelError(`${where}: "${k}" must be a non-empty string`);
  return v;
}

function list(o: Obj, k: string, where: string, required = false): unknown[] {
  const v = o[k];
  if (v === undefined && !required) return [];
  if (!Array.isArray(v)) throw new ModelError(`${where}: "${k}" must be an array`);
  return v;
}

function strings(v: unknown, where: string): string[] {
  if (!Array.isArray(v) || v.some((x) => typeof x !== "string")) {
    throw new ModelError(`${where}: must be an array of strings`);
  }
  return v as string[];
}

/** `{[k]: v}`, or no key at all when `v` is undefined (exactOptionalPropertyTypes). */
function opt<K extends string, V>(k: K, v: V | undefined): Partial<Record<K, V>> {
  return v === undefined ? {} : ({ [k]: v } as Record<K, V>);
}

function page(v: unknown, where: string): Page | undefined {
  if (v === undefined) return undefined;
  if (!isObj(v)) throw new ModelError(`${where}: "page" must be {kb, node_id}`);
  return { kb: str(v, "kb", `${where}.page`), node_id: str(v, "node_id", `${where}.page`) };
}

function state(v: unknown, where: string): State | undefined {
  if (v === undefined) return undefined;
  if (!isObj(v)) throw new ModelError(`${where}: "state" must be an object`);
  const out: State = {};
  for (const k of ["intended", "declared", "observed"] as const) {
    if (v[k] === undefined) continue;
    if (typeof v[k] !== "boolean") throw new ModelError(`${where}.state.${k} must be a boolean`);
    out[k] = v[k] as boolean;
  }
  return out;
}

function floorOf(v: unknown, i: number): Floor {
  const w = `floors[${i}]`;
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  if (!Number.isInteger(v.order)) throw new ModelError(`${w}: "order" must be an integer`);
  if (v.placement !== undefined && v.placement !== "anchored" && v.placement !== "none")
    throw new ModelError(`${w}: "placement" must be "anchored" or "none"`);
  return {
    id: str(v, "id", w),
    label: str(v, "label", w),
    order: v.order as number,
    ...opt("placement", v.placement as "anchored" | "none" | undefined),
    ...opt("page", page(v.page, w)),
  };
}

function nodeOf(v: unknown, i: number): MapNode {
  const w = `nodes[${i}]`;
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  const n: MapNode = {
    id: str(v, "id", w),
    kind: str(v, "kind", w),
    label: str(v, "label", w),
    floor: str(v, "floor", w),
  };
  if (v.kb !== undefined) n.kb = str(v, "kb", w);
  if (v.quantity !== undefined) {
    if (!Number.isInteger(v.quantity) || (v.quantity as number) < 2)
      throw new ModelError(`${w}: "quantity" must be an integer of 2 or more`);
    n.quantity = v.quantity as number;
  }
  if (v.status !== undefined) {
    if (!STATUSES.includes(v.status as string)) throw new ModelError(`${w}: unknown "status"`);
    n.status = v.status as Status;
  }
  Object.assign(n, opt("state", state(v.state, w)));
  if (v.people !== undefined) n.people = strings(v.people, `${w}.people`);
  if (v.proposed !== undefined) n.proposed = v.proposed === true;
  Object.assign(n, opt("page", page(v.page, w)));
  if (v.position !== undefined) n.position = positionOf(v.position, `${w}.position`);
  if (v.elevation !== undefined) {
    const e = v.elevation;
    if (
      !isObj(e) ||
      !Number.isInteger(e.units) ||
      (e.units as number) < 1 ||
      (e.units as number) > MAX_UNITS
    )
      throw new ModelError(`${w}.elevation: "units" must be an integer from 1 to ${MAX_UNITS}`);
    n.elevation = { units: e.units as number };
  }
  return n;
}

/** The tallest rack the model draws (mae-kb's MAX_UNITS). */
export const MAX_UNITS = 100;

function spanOf(v: unknown, w: string): USpan {
  if (
    !Array.isArray(v) ||
    v.length !== 2 ||
    !v.every((x) => Number.isInteger(x) && x >= 1 && x <= MAX_UNITS) ||
    v[0] > v[1]
  )
    throw new ModelError(`${w}: a span is [low, high], whole Us from 1 to ${MAX_UNITS}`);
  return [v[0] as number, v[1] as number];
}

function spansOf(v: unknown, w: string): USpan[] {
  if (!Array.isArray(v) || v.length === 0) throw new ModelError(`${w}: "u" must list spans`);
  const out = v.map((x, i) => spanOf(x, `${w}[${i}]`));
  for (let i = 1; i < out.length; i++)
    if (out[i]![0] <= out[i - 1]![1])
      throw new ModelError(`${w}: spans must be sorted and disjoint`);
  return out;
}

function positionOf(v: unknown, w: string): Position {
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  switch (v.mount) {
    case "u":
      return { mount: "u", u: spansOf(v.u, `${w}.u`) };
    case "shelf": {
      if (v.u === undefined) return { mount: "shelf" };
      const u = spansOf(v.u, `${w}.u`);
      if (u.length !== 1) throw new ModelError(`${w}: a shelf takes one span`);
      return { mount: "shelf", u: [u[0]!] };
    }
    case "free-standing":
      return { mount: "free-standing" };
    default:
      throw new ModelError(`${w}: unknown "mount"`);
  }
}

function positionConflictOf(v: unknown, i: number): PositionConflict {
  const w = `position_conflicts[${i}]`;
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  const claims = strings(v.claims, `${w}.claims`);
  if (claims.length < 2) throw new ModelError(`${w}: a conflict has two or more claims`);
  return { in: str(v, "in", w), u: spanOf(v.u, `${w}.u`), claims };
}

function positionErrorOf(v: unknown, i: number): PositionError {
  const w = `position_errors[${i}]`;
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  return { node: str(v, "node", w), reason: str(v, "reason", w) };
}

function tieOf(v: unknown, i: number): TieLink {
  const w = `tie_links[${i}]`;
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  if (v.rel !== "covers" && v.rel !== "links-to")
    throw new ModelError(`${w}: "rel" must be covers or links-to`);
  const t: TieLink = { src: str(v, "src", w), dst: str(v, "dst", w), rel: v.rel };
  if (v.src_kb !== undefined) t.src_kb = str(v, "src_kb", w);
  if (v.via !== undefined) t.via = strings(v.via, `${w}.via`);
  return t;
}

function anchorsOf(v: unknown): Record<string, string[]> {
  if (v === undefined) return {};
  if (!isObj(v)) throw new ModelError(`"anchors" must be an object`);
  const out: Record<string, string[]> = {};
  for (const [k, targets] of Object.entries(v)) out[k] = strings(targets, `anchors.${k}`);
  return out;
}

function portRowOf(v: unknown, w: string): PortRow {
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  const row: PortRow = { port: str(v, "port", w) };
  if (v.peer !== undefined) row.peer = strings(v.peer, `${w}.peer`);
  if (v.peer_port !== undefined) row.peer_port = str(v, "peer_port", w);
  if (v.attrs !== undefined) {
    if (!isObj(v.attrs)) throw new ModelError(`${w}: "attrs" must be an object`);
    const attrs: Record<string, string | string[]> = {};
    for (const [k, a] of Object.entries(v.attrs)) {
      if (typeof a === "string") attrs[k] = a;
      else attrs[k] = strings(a, `${w}.attrs.${k}`);
    }
    row.attrs = attrs;
  }
  return row;
}

function portsOf(v: unknown): Record<string, PortRow[]> {
  if (v === undefined) return {};
  if (!isObj(v)) throw new ModelError(`"ports" must be an object`);
  const out: Record<string, PortRow[]> = {};
  for (const [node, rows] of Object.entries(v)) {
    if (!Array.isArray(rows)) throw new ModelError(`ports.${node}: must be an array`);
    out[node] = rows.map((r, i) => portRowOf(r, `ports.${node}[${i}]`));
  }
  return out;
}

function portLinkOf(v: unknown, i: number): PortLink {
  const w = `port_links[${i}]`;
  if (!isObj(v) || !isObj(v.a) || !isObj(v.b))
    throw new ModelError(`${w}: must be {a: {node, port}, b: {node, port?}, stated_by}`);
  const b: PortLink["b"] = { node: str(v.b, "node", `${w}.b`) };
  if (v.b.port !== undefined) b.port = str(v.b, "port", `${w}.b`);
  const stated = strings(v.stated_by, `${w}.stated_by`);
  if (stated.length === 0) throw new ModelError(`${w}: "stated_by" names no side`);
  const a = { node: str(v.a, "node", `${w}.a`), port: str(v.a, "port", `${w}.a`) };
  if (stated.some((s) => s !== a.node && s !== b.node))
    throw new ModelError(`${w}: "stated_by" names a node that is neither end`);
  return { a, b, stated_by: stated };
}

function portConflictOf(v: unknown, i: number): PortConflict {
  const w = `port_conflicts[${i}]`;
  if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
  if (!Array.isArray(v.claims)) throw new ModelError(`${w}: "claims" must be an array`);
  return { node: str(v, "node", w), port: str(v, "port", w), claims: v.claims };
}

/** The port fields' references: port tables, ends and peers are map nodes. */
function checkPortReferences(m: FloorModel, has: (id: string, where: string) => void): void {
  const nodes = new Set(m.nodes.map((n) => n.id));
  const node = (id: string, where: string) => {
    if (!nodes.has(id)) throw new ModelError(`${where}: no map node "${id}" in the model`);
  };
  for (const [k, rows] of Object.entries(m.ports)) {
    node(k, `ports.${k}`);
    rows.forEach((r, i) => {
      const w = `ports.${k}[${i}]`;
      r.peer?.forEach((p) => node(p, w));
      for (const a of Object.values(r.attrs ?? {}))
        if (Array.isArray(a)) a.forEach((x) => has(x, w));
    });
  }
  m.port_links.forEach((l, i) => {
    [l.a.node, l.b.node].forEach((x) => node(x, `port_links[${i}]`));
  });
  m.port_conflicts.forEach((c, i) => node(c.node, `port_conflicts[${i}]`));
  m.position_conflicts.forEach((c, i) =>
    [c.in, ...c.claims].forEach((x) => node(x, `position_conflicts[${i}]`)),
  );
  m.position_errors.forEach((e, i) => node(e.node, `position_errors[${i}]`));
}

/** Every reference must name an id the model holds (via may name nodes outside it). */
function checkReferences(m: FloorModel): void {
  const floors = new Set(m.floors.map((f) => f.id));
  const ids = new Set<string>([...floors]);
  const add = (id: string, where: string) => {
    if (ids.has(id)) throw new ModelError(`${where}: the id "${id}" is used twice`);
    ids.add(id);
  };
  m.nodes.forEach((n, i) => add(n.id, `nodes[${i}]`));
  m.aspects.forEach((a, i) => add(a.id, `aspects[${i}]`));
  const tied = new Set<string>();
  m.tied.forEach((g) =>
    g.nodes.forEach((n, i) => (add(n.id, `tied.${g.kb}[${i}]`), tied.add(n.id))),
  );
  const has = (id: string, where: string) => {
    if (!ids.has(id)) throw new ModelError(`${where}: no node "${id}" in the model`);
  };
  m.nodes.forEach((n, i) => {
    if (!floors.has(n.floor)) throw new ModelError(`nodes[${i}]: no floor "${n.floor}"`);
  });
  for (const [k, targets] of Object.entries(m.anchors))
    [k, ...targets].forEach((t) => has(t, `anchors.${k}`));
  m.regions.forEach((r) => r.members.forEach((x) => has(x, `regions.${r.id}`)));
  m.columns.forEach((c) => c.members.forEach((x) => has(x, `columns.${c.id}`)));
  m.links.forEach((l, i) => (has(l.from, `links[${i}]`), has(l.to, `links[${i}]`)));
  m.aspects.forEach((a) => a.about.forEach((x) => has(x, `aspects.${a.id}`)));
  m.unanchored.forEach((u, i) => has(u.node, `unanchored[${i}]`));
  m.tie_links.forEach((t, i) => {
    if (!tied.has(t.src)) throw new ModelError(`tie_links[${i}]: no tied node "${t.src}"`);
    has(t.dst, `tie_links[${i}]`);
  });
  checkPortReferences(m, has);
}

/** Admit a parsed JSON document as a floor model, or say why not. */
export function parseModel(doc: unknown): FloorModel {
  if (!isObj(doc)) throw new ModelError("the model must be a JSON object");
  if (doc.schema !== SCHEMA)
    throw new ModelError(`unknown schema ${JSON.stringify(doc.schema)}; this view reads ${SCHEMA}`);
  const obj = (v: unknown, w: string): Obj => {
    if (!isObj(v)) throw new ModelError(`${w}: must be an object`);
    return v;
  };
  const m: FloorModel = {
    schema: SCHEMA,
    kb: str(doc, "kb", "model"),
    floors: list(doc, "floors", "model", true).map(floorOf),
    nodes: list(doc, "nodes", "model", true).map(nodeOf),
    anchors: anchorsOf(doc.anchors),
    regions: list(doc, "regions", "model").map((v, i) => {
      const o = obj(v, `regions[${i}]`);
      const w = `regions[${i}]`;
      return {
        id: str(o, "id", w),
        kind: str(o, "kind", w),
        label: str(o, "label", w),
        floor: str(o, "floor", w),
        members: strings(o.members, `${w}.members`),
      };
    }),
    columns: list(doc, "columns", "model").map((v, i) => {
      const o = obj(v, `columns[${i}]`);
      const w = `columns[${i}]`;
      const members = strings(o.members, `${w}.members`);
      if (members.length < 2) throw new ModelError(`${w}: a column spans at least two nodes`);
      return { id: str(o, "id", w), label: str(o, "label", w), members };
    }),
    links: list(doc, "links", "model").map((v, i) => {
      const o = obj(v, `links[${i}]`);
      const w = `links[${i}]`;
      return { from: str(o, "from", w), to: str(o, "to", w), rel: str(o, "rel", w) };
    }),
    aspects: list(doc, "aspects", "model").map((v, i) => {
      const o = obj(v, `aspects[${i}]`);
      const w = `aspects[${i}]`;
      return {
        id: str(o, "id", w),
        kind: str(o, "kind", w),
        label: str(o, "label", w),
        about: strings(o.about, `${w}.about`),
        ...opt("state", state(o.state, w)),
        ...opt("page", page(o.page, w)),
      };
    }),
    unanchored: list(doc, "unanchored", "model").map((v, i) => {
      const o = obj(v, `unanchored[${i}]`);
      return { node: str(o, "node", `unanchored[${i}]`), host: str(o, "host", `unanchored[${i}]`) };
    }),
    tied: list(doc, "tied", "model").map((v, i) => {
      const o = obj(v, `tied[${i}]`);
      const w = `tied[${i}]`;
      return {
        kb: str(o, "kb", w),
        type: str(o, "type", w),
        group: str(o, "group", w),
        nodes: list(o, "nodes", w, true).map((n, j) => {
          const t = obj(n, `${w}.nodes[${j}]`);
          const wn = `${w}.nodes[${j}]`;
          return {
            id: str(t, "id", wn),
            kind: str(t, "kind", wn),
            label: str(t, "label", wn),
            ...opt("page", page(t.page, wn)),
          };
        }),
      };
    }),
    tie_links: list(doc, "tie_links", "model").map(tieOf),
    some_hidden: doc.some_hidden === true,
    ports: portsOf(doc.ports),
    port_links: list(doc, "port_links", "model").map(portLinkOf),
    port_conflicts: list(doc, "port_conflicts", "model").map(portConflictOf),
    position_conflicts: list(doc, "position_conflicts", "model").map(positionConflictOf),
    position_errors: list(doc, "position_errors", "model").map(positionErrorOf),
  };
  if (m.floors.length === 0) throw new ModelError("the model has no floors");
  checkReferences(m);
  return m;
}
