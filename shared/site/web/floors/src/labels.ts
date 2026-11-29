// SPDX-License-Identifier: GPL-3.0-or-later
// Node labels (ADR-122 D7a): drawn camera-facing on the 2D overlay at a fixed
// screen size, never lying on a floor scaled with the stack. Only the focused
// floor and the selection's tie chain are labelled; context floors carry none.
//
// Placement is screen-space, because that is where labels are: the stack is
// scaled to fit its stage, so spacing nodes apart on a floor would be scaled
// straight back out. A greedy pass, in priority order, gives each label the
// first of four positions around its node that overlaps no label already
// placed and no obstacle (the focused floor's circles), and drops it if none
// does. So no two visible labels ever overlap, whatever the density. An
// unlabelled node keeps its hover title and is labelled once selected.

import type { FloorModel } from "./model";
import { ties } from "./selection";

/** Labels longer than this many characters are cut, with an ellipsis. */
export const MAX_LABEL_CHARS = 18;

/** A label's text: the name, cut to MAX_LABEL_CHARS, then any count badge. */
export function labelText(name: string, quantity?: number): string {
  const chars = [...name];
  const cut =
    chars.length > MAX_LABEL_CHARS ? `${chars.slice(0, MAX_LABEL_CHARS - 1).join("")}…` : name;
  return quantity ? `${cut} ×${quantity}` : cut;
}

/**
 * The nodes to label, most important first: the selection, then what it is
 * tied to on any floor (by floor, then id), then the focused floor's nodes
 * (by id). With nothing focused and nothing selected, none.
 */
export function labelOrder(
  model: FloorModel,
  selected: string | null,
  focused: string | null,
): string[] {
  const rank = new Map(
    [...model.floors]
      .sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1))
      .map((f, i) => [f.id, i]),
  );
  const floorOf = new Map(model.nodes.map((n) => [n.id, n.floor]));
  const byId = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);
  const out: string[] = [];
  const seen = new Set<string>();
  const push = (id: string) => {
    if (floorOf.has(id) && !seen.has(id)) {
      seen.add(id);
      out.push(id);
    }
  };
  if (selected !== null) {
    push(selected);
    [...ties(model, selected).ids]
      .filter((id) => floorOf.has(id))
      .sort((a, b) => rank.get(floorOf.get(a)!)! - rank.get(floorOf.get(b)!)! || byId(a, b))
      .forEach(push);
  }
  if (focused !== null) {
    model.nodes
      .filter((n) => n.floor === focused)
      .map((n) => n.id)
      .sort(byId)
      .forEach(push);
  }
  return out;
}

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** A label to place: its node's centre and radius on screen, and its size. */
export interface Candidate {
  id: string;
  cx: number;
  cy: number;
  r: number;
  w: number;
  h: number;
}

export interface Placed {
  id: string;
  box: Box;
}

/** Clearance between a label and its node's circle. */
const CLEAR = 2;

/** Where a label may go, in order of preference: below, above, right, left. */
export function positions(c: Candidate): Box[] {
  const { cx, cy, r, w, h } = c;
  return [
    { x: cx - w / 2, y: cy + r + CLEAR, w, h },
    { x: cx - w / 2, y: cy - r - CLEAR - h, w, h },
    { x: cx + r + CLEAR, y: cy - h / 2, w, h },
    { x: cx - r - CLEAR - w, y: cy - h / 2, w, h },
  ];
}

/** Whether two boxes share any area (touching edges do not). */
export function overlaps(a: Box, b: Box): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}

function inside(outer: Box, b: Box): boolean {
  return (
    b.x >= outer.x &&
    b.y >= outer.y &&
    b.x + b.w <= outer.x + outer.w &&
    b.y + b.h <= outer.y + outer.h
  );
}

/**
 * Place `candidates` in their order: each takes the first position inside
 * `bounds` that overlaps no placed label and no obstacle, or is left out.
 */
export function placeLabels(candidates: Candidate[], obstacles: Box[], bounds: Box): Placed[] {
  const placed: Placed[] = [];
  for (const c of candidates) {
    const box = positions(c).find(
      (p) =>
        inside(bounds, p) &&
        !placed.some((q) => overlaps(p, q.box)) &&
        !obstacles.some((o) => overlaps(p, o)),
    );
    if (box) placed.push({ id: c.id, box });
  }
  return placed;
}
