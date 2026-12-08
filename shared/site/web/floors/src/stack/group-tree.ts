// SPDX-License-Identifier: GPL-3.0-or-later
// The group tree (ADR-122 Amendment 2, B3): containment drawn as regions,
// never as links. Pure and deterministic: a model in, per floor the nested
// regions, the unplaced and the ambiguous out. The packing (pack.ts), the
// renderer and a host's text fallback all read this one tree.
//
// - A node's parent is its one placement target in `anchors` that is a map
//   node. Targets that are not map nodes (a floor, an aspect) are ignored.
// - Parent on the same floor: the node is drawn inside it, and the parent is
//   a region ("r:"). This nests at every depth.
// - Parent on another floor: the node sits in a group named after that parent
//   ("g:"), whose path repeats where the parent is. Groups are flat: one per
//   parent, ordered by path, so a room's racks sit side by side.
// - No parent: an "unplaced" group by kind ("u:"), unless the node contains
//   others on its floor, which makes it a top-level region.
// - Two parents, or in a placement cycle: unplaced, and named in `ambiguous`.
//   Nothing picks one parent (ADR-121 Amendment 1, E4).
// - A stack (E8, B10) lists its members, and the producer anchors it on them;
//   that is membership, never placement. A stack is a region over its members
//   when they are all on its floor and share one place, which it then takes:
//   a link to it ends over their middle, and its `stacks` links are
//   containment. Otherwise (members split, on another floor, in a rack
//   elevation, or in two stacks) it stays where its own placement puts it.
//
// "Declared order" has no source in floor_model/1 today (nodes carry no order
// and the producer sorts them by id), so every order here is `byLabel`: label,
// then id. It is the one comparator; change it here and every order follows.

import type { FloorModel, Link, MapNode, Position } from "../model";
import { elevationOf, type RackElevation } from "./elevation";

/** What a region in the tree is. */
export type RegionRole = "region" | "group" | "unplaced";

/** One step of a containment path. */
export interface PathStep {
  id: string;
  label: string;
}

/** A rectangle in the tree: a region, a group or an unplaced bucket. */
export interface TreeRegion {
  /** Unique on its floor: "r:<node id>", "g:<parent id>" or "u:<kind>". */
  key: string;
  role: RegionRole;
  /** The node id (a region, or a group's parent), or the kind (unplaced). */
  id: string;
  label: string;
  /**
   * Where it is, root first, ending with its own node (region) or the parent
   * it is named after (group), across floors. Empty for an unplaced bucket.
   */
  path: PathStep[];
  /** The leaves directly inside, in `byLabel` order. */
  members: string[];
  /** The regions directly inside, in `byLabel` order. */
  children: TreeRegion[];
  /**
   * When its node is a rack the model gives a height (B9): its members by U,
   * top-down, and the lists under the column. `members` still lists every
   * leaf, in `byLabel` order.
   */
  elevation?: RackElevation;
}

/** A node the view will not place, and why. */
export interface Ambiguous {
  id: string;
  reason: "two-parents" | "cycle";
  /** Its placement targets, sorted. */
  parents: string[];
}

/** One floor's tree. */
export interface FloorTree {
  floor: string;
  /** Top-level regions and groups, in path order. */
  regions: TreeRegion[];
  /** By kind, in kind order. A bucket may hold an ambiguous region as a child. */
  unplaced: TreeRegion[];
  /** Two parents or a cycle, by id. Each is also in `unplaced`. */
  ambiguous: Ambiguous[];
}

/** The one order (see the header): label, then id. */
export function byLabel(a: PathStep, b: PathStep): number {
  if (a.label !== b.label) return a.label < b.label ? -1 : 1;
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

/** Paths compared step by step with `byLabel`; a prefix comes first. */
function byPath(a: readonly PathStep[], b: readonly PathStep[]): number {
  for (let i = 0; i < Math.min(a.length, b.length); i++) {
    const c = byLabel(a[i]!, b[i]!);
    if (c !== 0) return c;
  }
  return a.length - b.length;
}

/** Who rests on what: each node's distinct node targets, and the ambiguous set. */
interface Placement {
  nodes: Map<string, MapNode>;
  parent: Map<string, string>;
  ambiguous: Map<string, Ambiguous>;
}

function targetsOf(model: FloorModel, nodes: Map<string, MapNode>): Map<string, string[]> {
  const out = new Map<string, string[]>();
  for (const [id, ts] of Object.entries(model.anchors)) {
    if (!nodes.has(id)) continue;
    const members = new Set(model.members[id] ?? []);
    const t = [...new Set(ts.filter((x) => nodes.has(x) && !members.has(x)))].sort();
    if (t.length > 0) out.set(id, t);
  }
  return out;
}

/** The nodes on a placement cycle (a self-anchor is a cycle of one). */
function cycleMembers(parent: ReadonlyMap<string, string>): Set<string> {
  const onCycle = new Set<string>();
  const done = new Set<string>();
  for (const start of parent.keys()) {
    const trail: string[] = [];
    const at = new Map<string, number>();
    let cur: string | undefined = start;
    while (cur !== undefined && !done.has(cur) && !at.has(cur)) {
      at.set(cur, trail.length);
      trail.push(cur);
      cur = parent.get(cur);
    }
    if (cur !== undefined && at.has(cur)) trail.slice(at.get(cur)).forEach((x) => onCycle.add(x));
    trail.forEach((x) => done.add(x));
  }
  return onCycle;
}

function placementOf(model: FloorModel): Placement {
  const nodes = new Map(model.nodes.map((n) => [n.id, n]));
  const targets = targetsOf(model, nodes);
  const parent = new Map<string, string>();
  const ambiguous = new Map<string, Ambiguous>();
  for (const [id, t] of targets) {
    if (t.length > 1) ambiguous.set(id, { id, reason: "two-parents", parents: t });
    else parent.set(id, t[0]!);
  }
  for (const id of cycleMembers(parent)) {
    ambiguous.set(id, { id, reason: "cycle", parents: [parent.get(id)!] });
    parent.delete(id);
  }
  gatherStacks(model, { nodes, parent, ambiguous });
  return { nodes, parent, ambiguous };
}

/** Whether `id` is `at` or above it. */
function atOrAbove(parent: ReadonlyMap<string, string>, at: string, id: string): boolean {
  for (let cur: string | undefined = at; cur !== undefined; cur = parent.get(cur))
    if (cur === id) return true;
  return false;
}

/**
 * Each stack over its members (see the header): the members nest in it and it
 * takes their one place. Stacks in id order; a member claimed by two stacks
 * stays put. The tree stays acyclic: a stack never moves under itself.
 */
function gatherStacks(model: FloorModel, p: Placement): void {
  const claims = new Map<string, number>();
  for (const ms of Object.values(model.members))
    for (const m of new Set(ms)) claims.set(m, (claims.get(m) ?? 0) + 1);
  const stacks = Object.keys(model.members).sort();
  for (const id of stacks) {
    const stack = p.nodes.get(id);
    const ms = [...new Set(model.members[id])];
    if (!stack || p.ambiguous.has(id) || ms.length === 0) continue;
    const alone = (m: string) =>
      m !== id &&
      p.nodes.get(m)?.floor === stack.floor &&
      claims.get(m) === 1 &&
      !p.ambiguous.has(m);
    if (!ms.every(alone)) continue;
    const places = new Set(ms.map((m) => p.parent.get(m)));
    if (places.size !== 1) continue;
    const at = ms.map((m) => p.parent.get(m))[0];
    const own = p.parent.get(id);
    if (own !== undefined && own !== at) continue;
    if (at !== undefined && (atOrAbove(p.parent, at, id) || p.nodes.get(at)!.elevation)) continue;
    for (const m of ms) p.parent.set(m, id);
    if (at !== undefined) p.parent.set(id, at);
  }
}

/** A node's containment path, root first, ending with itself. Stops at an ambiguous node. */
function pathOf(p: Placement, id: string): PathStep[] {
  const out: PathStep[] = [];
  let cur: string | undefined = id;
  while (cur !== undefined) {
    out.push({ id: cur, label: p.nodes.get(cur)!.label });
    cur = p.parent.get(cur);
  }
  return out.reverse();
}

const step = (n: MapNode): PathStep => ({ id: n.id, label: n.label });

/**
 * What `whereIs` answers for a node with two placement targets or on a
 * placement cycle: the tree places it nowhere, and nothing picks one of its
 * parents (ADR-121 Amendment 1, E4). Compare with `isAmbiguous`, never with a
 * string of your own.
 */
export const AMBIGUOUS = "ambiguous" as const;
export type Ambiguity = typeof AMBIGUOUS;

/** Where a node is physically, as the group tree draws it. */
export interface Whereabouts {
  /**
   * Its containers, root first, ending with the one it rests in (never
   * itself), across floors. Empty when it is placed in nothing.
   */
  path: PathStep[];
  /** Its place in the rack it rests on, when the model gives one (E6). */
  position?: Position;
}

/** Whether `whereIs` found the node's place ambiguous. */
export function isAmbiguous(w: Whereabouts | Ambiguity | undefined): w is Ambiguity {
  return w === AMBIGUOUS;
}

/**
 * Where `id` is (a sidebar's «where is it physically»), from the placement
 * the view draws, never from link relations: a stack's members are inside
 * the stack, and a stack that gathers them stands where they did.
 * `AMBIGUOUS` for a node with two parents or on a cycle; `undefined` for an
 * id that is not a node. A path stops at an ambiguous container: what lies
 * above it is not known.
 */
export function whereIs(model: FloorModel, id: string): Whereabouts | Ambiguity | undefined {
  const p = placementOf(model);
  const node = p.nodes.get(id);
  if (!node) return undefined;
  if (p.ambiguous.has(id)) return AMBIGUOUS;
  const path = pathOf(p, id).slice(0, -1);
  return node.position ? { path, position: node.position } : { path };
}

/** The same-floor children of every node that has any. */
function childrenByParent(p: Placement): Map<string, string[]> {
  const out = new Map<string, string[]>();
  for (const [child, par] of p.parent) {
    if (p.nodes.get(child)!.floor !== p.nodes.get(par)!.floor) continue;
    const list = out.get(par) ?? [];
    list.push(child);
    out.set(par, list);
  }
  return out;
}

/** A bucket of nodes laid out as leaves and nested regions. */
function fill(
  r: TreeRegion,
  ids: readonly string[],
  p: Placement,
  kids: ReadonlyMap<string, string[]>,
): TreeRegion {
  const sorted = ids.map((id) => step(p.nodes.get(id)!)).sort(byLabel);
  for (const s of sorted) {
    if (kids.has(s.id)) r.children.push(regionOf(s.id, p, kids));
    else r.members.push(s.id);
  }
  return r;
}

function regionOf(id: string, p: Placement, kids: ReadonlyMap<string, string[]>): TreeRegion {
  const n = p.nodes.get(id)!;
  const r: TreeRegion = {
    key: `r:${id}`,
    role: "region",
    id,
    label: n.label,
    path: pathOf(p, id),
    members: [],
    children: [],
  };
  return fill(r, kids.get(id) ?? [], p, kids);
}

/** Sort the top-level placed entries: a region by its own path, a group by its parent's. */
function placedTop(
  roots: string[],
  groups: Map<string, string[]>,
  p: Placement,
  kids: ReadonlyMap<string, string[]>,
): TreeRegion[] {
  const out: TreeRegion[] = roots.map((id) => regionOf(id, p, kids));
  for (const [par, ids] of groups) {
    const n = p.nodes.get(par)!;
    const g: TreeRegion = {
      key: `g:${par}`,
      role: "group",
      id: par,
      label: n.label,
      path: pathOf(p, par),
      members: [],
      children: [],
    };
    out.push(fill(g, ids, p, kids));
  }
  return out.sort((a, b) => byPath(a.path, b.path) || (a.role < b.role ? -1 : 1));
}

function floorTree(
  floor: string,
  model: FloorModel,
  p: Placement,
  kids: ReadonlyMap<string, string[]>,
): FloorTree {
  const roots: string[] = [];
  const groups = new Map<string, string[]>();
  const loose = new Map<string, string[]>();
  for (const n of model.nodes) {
    if (n.floor !== floor) continue;
    const par = p.parent.get(n.id);
    if (p.ambiguous.has(n.id) || (par === undefined && !kids.has(n.id))) {
      loose.set(n.kind, [...(loose.get(n.kind) ?? []), n.id]);
    } else if (par === undefined) {
      roots.push(n.id);
    } else if (p.nodes.get(par)!.floor !== floor) {
      groups.set(par, [...(groups.get(par) ?? []), n.id]);
    }
  }
  const unplaced = [...loose.keys()].sort().map((kind) => {
    const u: TreeRegion = {
      key: `u:${kind}`,
      role: "unplaced",
      id: kind,
      label: kind,
      path: [],
      members: [],
      children: [],
    };
    return fill(u, loose.get(kind)!, p, kids);
  });
  const ambiguous = [...p.ambiguous.values()]
    .filter((a) => p.nodes.get(a.id)!.floor === floor)
    .sort((a, b) => (a.id < b.id ? -1 : 1));
  const regions = placedTop(roots, groups, p, kids);
  const elevate = (r: TreeRegion) => {
    const n = p.nodes.get(r.id);
    if (r.role !== "unplaced" && n?.elevation)
      r.elevation = elevationOf(
        model,
        { ...n, elevation: n.elevation },
        floor,
        r.members,
        p.parent,
      );
    r.children.forEach(elevate);
  };
  regions.forEach(elevate);
  return { floor, regions, unplaced, ambiguous };
}

/** Per floor, in floor order: the nested regions, the unplaced and the ambiguous (B3). */
export function groupTree(model: FloorModel): FloorTree[] {
  const p = placementOf(model);
  const kids = childrenByParent(p);
  return [...model.floors]
    .sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1))
    .map((f) => floorTree(f.id, model, p, kids));
}

/** Every region node of a tree, with every node inside it at any depth. */
function enclosing(trees: readonly FloorTree[]): Map<string, Set<string>> {
  const out = new Map<string, Set<string>>();
  const walk = (r: TreeRegion, outer: readonly string[]) => {
    const here = r.role === "region" ? [...outer, r.id] : outer;
    for (const m of [...r.members, ...r.children.map((c) => c.id)]) {
      const set = out.get(m) ?? new Set<string>();
      here.forEach((x) => x !== m && set.add(x));
      out.set(m, set);
    }
    r.children.forEach((c) => walk(c, here));
  };
  for (const t of trees) [...t.regions, ...t.unplaced].forEach((r) => walk(r, []));
  return out;
}

/**
 * The links to draw (B3, B7): every model link except one joining a region
 * and anything inside it at any depth. A same-floor placement edge is such a
 * link, so it is never drawn; a placement edge between floors is drawn.
 * Model order is kept.
 */
export function drawnLinks(model: FloorModel, trees: readonly FloorTree[]): Link[] {
  const outer = enclosing(trees);
  const inside = (a: string, b: string) => outer.get(a)?.has(b) === true;
  return model.links.filter((l) => !inside(l.from, l.to) && !inside(l.to, l.from));
}
