// SPDX-License-Identifier: GPL-3.0-or-later
// What a selection lights, as data (ADR-122 Amendment 1, A5, and Amendment 2,
// B7): each node's role and the links to draw. Pure: the renderer and the
// overlay only apply it.

import type { FloorModel } from "../model";
import { ties, type Filters } from "../selection";
import type { DrawnLink, Paint, Role } from "./contract";
import { drawnLinks, type FloorTree } from "./group-tree";
import { linkPaint } from "./link-paint";
import { portLinkEnds } from "../inspect";
import { pairKey } from "./counts";

/** Each node's role: the selection, what it ties to, the rest, the faded and the filtered. */
function rolesFor(
  model: FloorModel,
  selected: string | null,
  focus: string | null,
  filters: Filters,
): Map<string, Role> {
  const t = ties(model, selected);
  const roles = new Map<string, Role>();
  for (const n of model.nodes) {
    let role: Role;
    if (
      filters.hideKinds?.has(n.kind) ||
      (n.status !== undefined && filters.hideStatuses?.has(n.status))
    ) {
      role = "filtered";
    } else if (n.id === selected) {
      role = "selected";
    } else if (t.ids.has(n.id)) {
      role = "tied";
    } else if (selected !== null) {
      role = "faded";
    } else if (focus === null || n.floor === focus) {
      role = "rest";
    } else {
      role = "faded";
    }
    roles.set(n.id, role);
  }
  return roles;
}

/**
 * The paint for a selection, a focused floor and the filters.
 *
 * - Every link is drawn (B7): the model's links except containment, which is
 *   drawn as regions (B3, `drawnLinks`), and every port link. With no
 *   selection all are `rest`; with one, exactly its links are `selected`
 *   (`linkPaint`) and the rest keep their style.
 * - Node roles follow the selection's ties (D5): the selection, what it ties
 *   to, and the faded rest.
 * - One drawn link per unordered pair and kind of drawing, so a placement
 *   between floors that is also a typed link, or a bond's two member links,
 *   draw once; it is `selected` if any of them is (B10). It counts the port
 *   links it stands for, and is logical, drawn dotted, only when every link
 *   it stands for is a logical port link (E7): a typed link or a physical or
 *   unspecified port link makes it solid.
 */
export function paintFor(
  model: FloorModel,
  trees: readonly FloorTree[],
  selected: string | null,
  focus: string | null,
  filters: Filters = {},
): Paint {
  const floorOf = new Map(model.nodes.map((n) => [n.id, n.floor]));
  const drawn = drawnLinks(model, trees);
  const paints = linkPaint(drawn, model.port_links, model.ports, selected);
  // a cable to a switch stack is drawn to the member its port is on (E8)
  const ends = portLinkEnds(model.port_links, model.ports);
  const all = [
    ...drawn.map((l, i) => ({
      from: l.from,
      to: l.to,
      rel: l.rel,
      style: paints.links[i]!,
      ports: 0,
      logical: false,
    })),
    ...model.port_links.map((l, i) => ({
      from: ends[i]![0],
      to: ends[i]![1],
      rel: "port",
      style: paints.ports[i]!,
      ports: 1,
      logical: l.kind === "logical",
    })),
  ];
  const byKey = new Map<string, DrawnLink>();
  for (const l of all) {
    const fa = floorOf.get(l.from);
    const fb = floorOf.get(l.to);
    if (fa === undefined || fb === undefined || l.from === l.to) continue;
    const key = pairKey(l.from, l.to);
    const had = byKey.get(key);
    const { ports, logical } = l;
    if (had) {
      if (l.style === "selected") had.style = "selected";
      had.ports = (had.ports ?? 0) + ports;
      had.logical = had.logical === true && logical;
      continue;
    }
    byKey.set(key, {
      from: l.from,
      to: l.to,
      rel: l.rel,
      style: l.style,
      sameFloor: fa === fb,
      ports,
      logical,
    });
  }
  return { roles: rolesFor(model, selected, focus, filters), links: [...byKey.values()], focus };
}
