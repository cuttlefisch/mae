// SPDX-License-Identifier: GPL-3.0-or-later
// The link paint (ADR-122 Amendment 2, B7): every link is drawn, and the
// selection colours its own. Pure: links and a selection in, a paint per
// link out. The renderer maps a paint to a colour through LINK_PAINT_VARS.
//
// - No selection: every link is `rest`, translucent, as in the 2D graph views.
// - A selection: exactly the selected element's links are `selected`, opaque
//   in the accent. Its links are the drawn links with it at an end (same-floor
//   or between floors), the port links with it at an end, and, for a VLAN or
//   a subnet, the port links whose port row names it in a link-valued
//   attribute (E3: `vlan`, `vlans`, `native`, `subnet`, …). Every other link
//   stays `rest`; nothing is faded further.

import type { Link, PortLink, PortRow } from "../model";

/** How one link is drawn. */
export type LinkPaint = "rest" | "selected";

/** The theme variable for each paint (floors3d.css defines them for light and dark). */
export const LINK_PAINT_VARS: Readonly<Record<LinkPaint, string>> = {
  rest: "--floors-link-rest",
  selected: "--floors-link-selected",
};

/** The rest paint's opacity variable: a translucent link is decoration (WCAG 1.4.11). */
export const LINK_REST_OPACITY_VAR = "--floors-link-rest-opacity";

/** The rest links' opacity when the theme's variable is not a number in 0..1. */
export const REST_OPACITY_FALLBACK = 0.35;

/**
 * The rest links' opacity from the theme's variable: a number in 0..1, else
 * REST_OPACITY_FALLBACK, so a hostile or broken theme value never makes the
 * rest links opaque (they would then read as selected) or invisible.
 */
export function restOpacity(css: string): number {
  const v = Number.parseFloat(css);
  return Number.isFinite(v) && v > 0 && v < 1 ? v : REST_OPACITY_FALLBACK;
}

/** A paint per drawn link and per port link, index for index. */
export interface LinkPaints {
  links: LinkPaint[];
  ports: LinkPaint[];
}

/** Whether a port row names `id` in a link-valued (array) attribute. Text cells never match. */
function rowNames(row: PortRow | undefined, id: string): boolean {
  if (row?.attrs === undefined) return false;
  return Object.values(row.attrs).some((v) => Array.isArray(v) && v.includes(id));
}

/** A node's port rows by port name; the first row wins if a table repeats a name. */
function rowsByPort(ports: Readonly<Record<string, readonly PortRow[]>>) {
  const out = new Map<string, Map<string, PortRow>>();
  for (const [node, rows] of Object.entries(ports)) {
    const m = new Map<string, PortRow>();
    for (const r of rows) if (!m.has(r.port)) m.set(r.port, r);
    out.set(node, m);
  }
  return out;
}

/** Whether a port link is the selection's: an end is it, or an end's port row names it. */
function portLinkIs(l: PortLink, id: string, rows: ReturnType<typeof rowsByPort>): boolean {
  if (l.a.node === id || l.b.node === id) return true;
  const row = (node: string, port: string | undefined) =>
    port === undefined ? undefined : rows.get(node)?.get(port);
  return rowNames(row(l.a.node, l.a.port), id) || rowNames(row(l.b.node, l.b.port), id);
}

/** The paint of every drawn link and port link for a selection (B7). */
export function linkPaint(
  links: readonly Link[],
  portLinks: readonly PortLink[],
  ports: Readonly<Record<string, readonly PortRow[]>>,
  selected: string | null,
): LinkPaints {
  if (selected === null)
    return { links: links.map(() => "rest"), ports: portLinks.map(() => "rest") };
  const rows = rowsByPort(ports);
  const paint = (on: boolean): LinkPaint => (on ? "selected" : "rest");
  return {
    links: links.map((l) => paint(l.from === selected || l.to === selected)),
    ports: portLinks.map((l) => paint(portLinkIs(l, selected, rows))),
  };
}
