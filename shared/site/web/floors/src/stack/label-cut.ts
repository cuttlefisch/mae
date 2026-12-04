// SPDX-License-Identifier: GPL-3.0-or-later
// Cutting a label to its room (ADR-122 Amendment 2, B8): by its measured
// width at its placed size, never by a character count. Pure: the caller
// injects `measure`, a canvas's measureText in the browser, so the same cut
// is testable with any metric. The full name is kept for the accessible name
// and the tooltip.
//
// The cut is on grapheme clusters (Intl.Segmenter), so an accent, an emoji or
// a flag is never split from what it modifies. It assumes a longer prefix is
// never narrower, true of text in a single run.

/** What a label shows, and the name it keeps for assistive tech and the tooltip. */
export interface CutLabel {
  shown: string;
  full: string;
  cut: boolean;
}

/** Appended to a cut label. */
export const ELLIPSIS = "…";

const segmenter = new Intl.Segmenter(undefined, { granularity: "grapheme" });

function graphemes(text: string): string[] {
  return [...segmenter.segment(text)].map((s) => s.segment);
}

/**
 * The longest grapheme prefix of `text` that fits `maxWidth` px with the
 * ellipsis after it, or the whole text when it fits. When not even the
 * ellipsis fits, nothing is shown.
 */
export function cutLabel(text: string, maxWidth: number, measure: (s: string) => number): CutLabel {
  if (measure(text) <= maxWidth) return { shown: text, full: text, cut: false };
  const g = graphemes(text);
  const fits = (n: number) => measure(g.slice(0, n).join("").trimEnd() + ELLIPSIS) <= maxWidth;
  if (!fits(0)) return { shown: "", full: text, cut: true };
  let lo = 0; // fits
  let hi = g.length; // the whole text does not fit, with or without the ellipsis
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (fits(mid)) lo = mid;
    else hi = mid;
  }
  return { shown: g.slice(0, lo).join("").trimEnd() + ELLIPSIS, full: text, cut: true };
}
