// SPDX-License-Identifier: GPL-3.0-or-later
// What a sidebar shows of a selected room, rack, subnet, host or any other
// node: where it is, what it contains and what it links to, each broken down
// by type (the owner's request, 2026-12-07). A pure reading of the model, as
// `inspectPorts` is, so a host's sidebar and the view agree. Pass the model
// the view draws (`mergeLayers(model, DEFAULT_MERGE)` by default) to have the
// sidebar's containment match the regions on screen.

import type { FloorModel, MapNode } from "./model";
import { portLinkEnds } from "./inspect";
import { isAmbiguous, whereIs } from "./stack/group-tree";

/** One node in a list, with how it is reached. */
export interface InspectedItem {
  id: string;
  label: string;
  kind: string;
  /** In `contains`, placement hops from the selection (1, directly). */
  depth?: number;
  /** The ports through which it is reached, "here ↔ there" (cables, interfaces). */
  via?: string[];
}

/** The items of one kind, by label. */
export interface KindGroup {
  kind: string;
  items: InspectedItem[];
}

/** The typed links of one relation and direction, by the far end's kind. */
export interface RelGroup {
  rel: string;
  /** "out": the selection is the link's `from`; "in", its `to`. */
  dir: "out" | "in";
  groups: KindGroup[];
}

/** A selection as a sidebar lists it. */
export interface InspectedNode {
  id: string;
  label: string;
  kind: string;
  /** What it rests on, nearest first: rack, room, site. */
  where: InspectedItem[];
  /** Everything placed in it at any depth (a room's racks, their servers, their VMs), by kind. */
  contains: KindGroup[];
  /** The nodes with an interface on it (a subnet's or VLAN's), by kind. */
  attached: KindGroup[];
  /** Its typed links, placement left out (that is `where` and `contains`). */
  links: RelGroup[];
  /** The far ends of its port links (cables and logical links), by kind. */
  cables: KindGroup[];
}

const list = (v: string | string[] | undefined): string[] =>
  v === undefined ? [] : Array.isArray(v) ? v : [v];

/** Kinds with the most items first, then by name; items by label within each. */
function grouped(items: Iterable<InspectedItem>): KindGroup[] {
  const by = new Map<string, InspectedItem[]>();
  for (const i of items) {
    if (!by.has(i.kind)) by.set(i.kind, []);
    by.get(i.kind)!.push(i);
  }
  const cmp = (a: string, b: string) => a.localeCompare(b);
  return [...by]
    .map(([kind, items]) => ({
      kind,
      items: items.sort((a, b) => cmp(a.label, b.label) || cmp(a.id, b.id)),
    }))
    .sort((a, b) => b.items.length - a.items.length || cmp(a.kind, b.kind));
}

/**
 * A node as a sidebar lists it; null for an id that is not a node.
 *
 * - `where` is `whereIs`'s path, nearest first: where the view draws it. A
 *   member of a stack the view gathers is inside the stack. Empty when the
 *   node's place is ambiguous (two parents or a cycle), as nothing picks one.
 * - `contains` is every node whose placement chain reaches it, each once at
 *   its shortest depth. A stack contains its members and is not inside them:
 *   it is inside what its first member is in.
 * - `cables` are drawn as the view draws them: a cable on a stack's row ends
 *   at the member switch the row is on, which lists it too.
 * - `attached` is every node with a port row whose `subnet`, `vlan` or
 *   `vlans` attribute names it.
 */
export function inspectNode(model: FloorModel, id: string): InspectedNode | null {
  const nodes = new Map<string, MapNode>(model.nodes.map((n) => [n.id, n]));
  const self = nodes.get(id);
  if (!self) return null;
  const item = (x: string, extra: Partial<InspectedItem> = {}): InspectedItem => {
    const n = nodes.get(x);
    return { id: x, label: n?.label ?? x, kind: n?.kind ?? "", ...extra };
  };
  const members = (x: string): string[] => model.members[x] ?? [];
  // what it is placed in: a stack rests on its own members, so it is where
  // its first member is (they are its parts, not its place)
  const restsOn = (x: string): string[] => {
    const own = (model.anchors[x] ?? []).filter((t) => !members(x).includes(t));
    const first = members(x)[0];
    if (own.length > 0 || first === undefined) return own;
    return (model.anchors[first] ?? []).filter((t) => t !== x);
  };

  // where: the place the view draws it in, nearest first; nothing when that
  // place is ambiguous (two parents or a cycle: nothing picks one)
  const w = whereIs(model, id);
  const where = isAmbiguous(w) || w === undefined ? [] : w.path.map((s) => item(s.id)).reverse();

  // contains: down the inverse placement, breadth first, each node once
  const under = new Map<string, string[]>();
  for (const x of Object.keys(model.anchors))
    for (const t of restsOn(x)) {
      if (!under.has(t)) under.set(t, []);
      under.get(t)!.push(x);
    }
  for (const m of members(id)) {
    if (!under.has(id)) under.set(id, []);
    under.get(id)!.push(m);
  }
  const depth = new Map<string, number>([[id, 0]]);
  let frontier = [id];
  for (let d = 1; frontier.length > 0; d++) {
    const next: string[] = [];
    for (const x of frontier)
      for (const c of under.get(x) ?? [])
        if (!depth.has(c)) {
          depth.set(c, d);
          next.push(c);
        }
    frontier = next;
  }
  depth.delete(id);
  const contains = grouped([...depth].map(([x, d]) => item(x, { depth: d })));

  // attached: the owners of port rows naming it, with those rows' ports
  const ports = new Map<string, Set<string>>();
  for (const [owner, rows] of Object.entries(model.ports))
    for (const r of rows) {
      const a = r.attrs ?? {};
      if (![a.subnet, a.vlan, a.vlans].some((v) => list(v).includes(id))) continue;
      if (!ports.has(owner)) ports.set(owner, new Set());
      ports.get(owner)!.add(r.port);
    }
  const attached = grouped([...ports].map(([x, p]) => item(x, { via: [...p].sort() })));

  // links: by relation and direction, placement edges left out
  const placed = (from: string, to: string) => (model.anchors[from] ?? []).includes(to);
  const rels = new Map<string, { rel: string; dir: "out" | "in"; far: Set<string> }>();
  for (const l of model.links) {
    if (placed(l.from, l.to)) continue;
    const dir = l.from === id ? "out" : l.to === id ? "in" : null;
    if (dir === null) continue;
    const key = `${dir}\u0000${l.rel}`;
    if (!rels.has(key)) rels.set(key, { rel: l.rel, dir, far: new Set() });
    rels.get(key)!.far.add(dir === "out" ? l.to : l.from);
  }
  const links = [...rels.values()]
    .map(({ rel, dir, far }) => ({ rel, dir, groups: grouped([...far].map((x) => item(x))) }))
    .sort((a, b) => a.rel.localeCompare(b.rel) || (a.dir === b.dir ? 0 : a.dir === "out" ? -1 : 1));

  // cables: each port link's far end, where the view draws it (a stack's
  // row on its member, `endNode`), with "here ↔ there" per link; a member
  // switch has the cables on its rows of its stack's table
  const far = new Map<string, string[]>();
  const ends = portLinkEnds(model.port_links, model.ports);
  model.port_links.forEach((l, i) => {
    const [ea, eb] = ends[i]!;
    const mine = (end: { node: string }, drawn: string) => end.node === id || drawn === id;
    const pick = mine(l.a, ea)
      ? ([l.a, l.b, eb] as const)
      : mine(l.b, eb)
        ? ([l.b, l.a, ea] as const)
        : null;
    if (!pick) return;
    const [here, there, at] = pick;
    if (!far.has(at)) far.set(at, []);
    far.get(at)!.push(`${here.port ?? "?"} \u2194 ${there.port ?? "?"}`);
  });
  const cables = grouped([...far].map(([x, v]) => item(x, { via: v.sort() })));

  return { id, label: self.label, kind: self.kind, where, contains, attached, links, cables };
}
