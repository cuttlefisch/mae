import type { Box } from "../labels";
export type { Box };
/** A leader line, from the target's edge to the label's nearest point: [x1, y1, x2, y2]. */
export type Leader = [number, number, number, number];
/**
 * Which rule placed the label: one of the four beside positions, the nearest
 * free box, or, when nothing is free, the least-covering box.
 */
export type HereWhere = "right" | "left" | "above" | "below" | "nearest" | "least";
export interface HerePlacement {
    box: Box;
    leader: Leader | null;
    where: HereWhere;
}
/**
 * The space between the target's ring and the label, in CSS px. Wide enough
 * that the ring's stroke and the label's border never touch, narrow enough
 * that the label still reads as the ring's own.
 */
export declare const HERE_GAP = 6;
/** The least space between the label and the viewport's edge, in CSS px (the reference's margin). */
export declare const HERE_EDGE = 4;
/**
 * The least space between the label and any obstacle, in CSS px: touching a
 * name's box would read as one run of text.
 */
export declare const HERE_CLEARANCE = 2;
/**
 * The search grid's cell, in CSS px: the reference's step. Finer finds spots
 * a few pixels closer at quadratic cost; coarser misses narrow gaps.
 */
export declare const HERE_STEP = 4;
/**
 * The most grid cells along either side of the viewport. Past it the cell
 * grows, so a huge viewport costs bounded memory and time (512² cells is one
 * 1 MB table, scanned in a few milliseconds).
 */
export declare const HERE_MAX_GRID = 512;
/**
 * A label within this many gaps of the ring reads as attached to it and gets
 * no leader; farther, the eye needs the line to find what it names.
 */
export declare const HERE_ADJACENT_GAPS = 2;
/** The pin's wording: «Estás aquí» for a Spanish locale, else English. */
export declare function hereWording(locale: string): string;
/** The distance from a point to a box (0 inside it). */
export declare function distanceToBox(b: Box, x: number, y: number): number;
/**
 * Place the pin's label for a target ring at (x, y) of radius r.
 *
 * In order:
 * 1. beside the ring, at `gap` from it: right, left, above, below; the first
 *    that is inside the viewport (HERE_EDGE in) and clear of every obstacle
 *    (by HERE_CLEARANCE) wins, with no leader;
 * 2. else the free box nearest the ring, from a scan of the viewport on a
 *    HERE_STEP grid (ties go to the first in reading order, so the result is
 *    deterministic), never covering the ring itself;
 * 3. else, when nothing is free, the box covering the fewest obstacle cells
 *    (then the nearest), preferring boxes off the ring. So this result MAY
 *    overlap an obstacle; `where` is "least" exactly then.
 *
 * A leader is drawn exactly when the box is farther than HERE_ADJACENT_GAPS
 * gaps from the ring, from the ring's edge to the box's nearest point. It
 * never throws: sizes that are negative or not finite count as 0, and a label
 * larger than the viewport is put at its top-left corner.
 */
export declare function placeHere(target: {
    x: number;
    y: number;
    r: number;
}, label: {
    w: number;
    h: number;
}, obstacles: readonly Box[], viewport: {
    w: number;
    h: number;
}, gap?: number): HerePlacement;
