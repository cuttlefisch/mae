// SPDX-License-Identifier: GPL-3.0-or-later
// What a selection reveals (ADR-122 D5, D6) and how opaque each element is
// (D7a). Both are pure functions of the model, the selection, the focused floor
// and the filters, so they are tested as data and the renderer only applies them.

import type { FloorModel } from "./model";

/** A link a selection reveals, drawn between floors or into the stack. */
export interface Stair {
  from: string;
  to: string;
  /** link: a typed link; anchor: a placement one hop down; covers / links-to: a tie. */
  kind: "link" | "anchor" | "covers" | "links-to";
  rel: string;
}

/** Everything a selection is tied to, and the stairs that show it. */
export interface Ties {
  ids: Set<string>;
  stairs: Stair[];
}

export function ties(model: FloorModel, selected: string | null): Ties {
  const ids = new Set<string>();
  const stairs: Stair[] = [];
  if (selected === null) return { ids, stairs };
  ids.add(selected);
  const tie = (other: string, s: Stair) => {
    ids.add(other);
    stairs.push(s);
  };
  for (const l of model.links) {
    if (l.from === selected) tie(l.to, { from: l.from, to: l.to, kind: "link", rel: l.rel });
    else if (l.to === selected) tie(l.from, { from: l.from, to: l.to, kind: "link", rel: l.rel });
  }
  // Down the placement chain, all the way: what the selection rests on, what that
  // rests on, and so on (how it is mounted). Each node is visited once, so a
  // cycle in a malformed model ends, and no chain is followed further than the
  // stack has floors. Up the chain (what rests on the selection), one hop only.
  let frontier = [selected];
  const down = new Set([selected]);
  for (let depth = 0; depth < model.floors.length && frontier.length > 0; depth++) {
    const next: string[] = [];
    for (const node of frontier) {
      for (const t of model.anchors[node] ?? []) {
        tie(t, { from: node, to: t, kind: "anchor", rel: "rests-on" });
        if (!down.has(t)) {
          down.add(t);
          next.push(t);
        }
      }
    }
    frontier = next;
  }
  for (const [node, targets] of Object.entries(model.anchors)) {
    if (!down.has(node) && targets.includes(selected)) {
      tie(node, { from: node, to: selected, kind: "anchor", rel: "rests-on" });
    }
  }
  for (const c of model.columns) {
    if (c.members.includes(selected)) c.members.forEach((m) => ids.add(m));
  }
  for (const r of model.regions) {
    if (r.id === selected) r.members.forEach((m) => ids.add(m));
  }
  for (const t of model.tie_links) {
    if (t.src === selected || t.dst === selected) {
      tie(t.src === selected ? t.dst : t.src, { from: t.src, to: t.dst, kind: t.rel, rel: t.rel });
    }
  }
  for (const a of model.aspects) {
    if (a.id === selected) a.about.forEach((x) => ids.add(x));
    else if (a.about.includes(selected)) ids.add(a.id);
  }
  return { ids, stairs };
}

export interface Filters {
  /** Kinds hidden by the reader. */
  hideKinds?: ReadonlySet<string>;
  /** Statuses hidden by the reader (e.g. retired). */
  hideStatuses?: ReadonlySet<string>;
}

/** D7a's tiers, most opaque first. */
export const TIERS = {
  selected: 1,
  focused: 0.9,
  context: 0.28,
  filtered: 0.06,
} as const;

/**
 * Each element's opacity, per element and never per floor: the selection and
 * everything tied to it are opaque on every floor; then the focused floor's other
 * elements; then the context floors', faded; elements a filter excludes are nearly
 * transparent but stay drawn, so the layout never shifts. With no focused floor,
 * every floor is focused.
 */
export function opacity(
  model: FloorModel,
  selected: string | null,
  focus: string | null,
  filters: Filters = {},
): Map<string, number> {
  const { ids } = ties(model, selected);
  const out = new Map<string, number>();
  const tier = (id: string, floor: string | null, kind: string, status?: string) => {
    if (
      filters.hideKinds?.has(kind) ||
      (status !== undefined && filters.hideStatuses?.has(status))
    ) {
      out.set(id, TIERS.filtered);
    } else if (ids.has(id)) {
      out.set(id, TIERS.selected);
    } else if (focus === null || floor === focus || floor === null) {
      out.set(id, selected === null ? TIERS.selected : TIERS.focused);
    } else {
      out.set(id, TIERS.context);
    }
  };
  for (const n of model.nodes) tier(n.id, n.floor, n.kind, n.status);
  for (const a of model.aspects) tier(a.id, null, a.kind);
  for (const g of model.tied) for (const n of g.nodes) tier(n.id, null, n.kind);
  return out;
}
