// SPDX-License-Identifier: GPL-3.0-or-later
// A link's count (ADR-122 Amendment 4, B10). Pure.
//
// The port links between two nodes are drawn as one link; when two or more
// ports join them it is marked ×N, at the middle of its drawn curve. The
// links themselves are revealed on selection, in the inspector (D5).

import { linkMidpoint, type End } from "./batches";
import type { DrawnLink, P3 } from "./contract";

/** One count label: the link's pair key, its text and where it is written. */
export interface CountLabel {
  /** The link's unordered pair, `from\0to` in order: the overlay's key for it. */
  key: string;
  from: string;
  to: string;
  text: string;
  at: P3;
}

/** The pair key a link is drawn under: one link per unordered pair. */
export function pairKey(a: string, b: string): string {
  return a < b ? `${a}\u0000${b}` : `${b}\u0000${a}`;
}

/** A count label per drawn link that stands for two or more port links and whose ends are placed. */
export function countLabels(
  links: readonly DrawnLink[],
  ends: ReadonlyMap<string, End>,
): CountLabel[] {
  const out: CountLabel[] = [];
  for (const l of links) {
    const n = l.ports ?? 0;
    const a = ends.get(l.from);
    const b = ends.get(l.to);
    if (n < 2 || !a || !b) continue;
    out.push({
      key: pairKey(l.from, l.to),
      from: l.from,
      to: l.to,
      text: `×${n}`,
      at: linkMidpoint(a, b),
    });
  }
  return out;
}
