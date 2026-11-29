// SPDX-License-Identifier: GPL-3.0-or-later
// What a selection lights, as data (ADR-122 Amendment 1, A5): each node's role
// and the links to draw. Pure: the renderer and the overlay only apply it.

import type { FloorModel } from "../model";
import { ties, type Filters } from "../selection";
import type { DrawnLink, Paint, Role } from "./contract";

/**
 * The paint for a selection, a focused floor and the filters.
 *
 * - With a selection, ONLY its links are drawn, all lit: one hop along every
 *   relation, the placement chain all the way down, one hop up (D5, as
 *   `ties`). A same-floor link is a curve on the slab like any other lit link.
 * - With none, only same-floor links are drawn, faint (`rest`), and only the
 *   focused floor's when one is focused. Links between floors are revealed by
 *   selection, never drawn at rest (D5).
 * - A link whose end is not on a floor (a document, an aspect) is not here:
 *   the overlay draws those toward the host's anchor (`anchorFor`).
 * - One link per unordered pair and kind of drawing, so a placement that is
 *   also a typed link is drawn once.
 */
export function paintFor(
  model: FloorModel,
  selected: string | null,
  focus: string | null,
  filters: Filters = {},
): Paint {
  const floorOf = new Map(model.nodes.map((n) => [n.id, n.floor]));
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

  const links: DrawnLink[] = [];
  const seen = new Set<string>();
  const add = (from: string, to: string, rel: string, style: DrawnLink["style"]) => {
    const fa = floorOf.get(from);
    const fb = floorOf.get(to);
    if (fa === undefined || fb === undefined || from === to) return;
    const key =
      (from < to ? `${from}\0${to}` : `${to}\0${from}`) + (fa === fb ? "\0same" : "\0stair");
    if (seen.has(key)) return;
    seen.add(key);
    links.push({ from, to, rel, sameFloor: fa === fb, style });
  };
  if (selected !== null) {
    for (const s of t.stairs) add(s.from, s.to, s.rel, "lit");
  } else {
    for (const l of model.links) {
      const f = floorOf.get(l.from);
      if (f !== undefined && f === floorOf.get(l.to) && (focus === null || f === focus))
        add(l.from, l.to, l.rel, "rest");
    }
  }
  return { roles, links, focus };
}
