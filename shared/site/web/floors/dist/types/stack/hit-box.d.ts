/** A screen vector, in CSS px. */
export interface Vec {
    x: number;
    y: number;
}
/**
 * The thinnest a rack item's target takes clicks at, in CSS px: a browser's
 * hit test is good to about a pixel, so this leaves more than a pixel either
 * side of a click aimed at the middle.
 */
export declare const MIN_BLOCK_HIT = 4;
/**
 * The zoom at which a target `thinnest` px thick at `zoom` is MIN_BLOCK_HIT
 * thick, with a tenth to spare: screen size is linear in zoom (orthographic).
 * Never less than `zoom`; Infinity when the target has no thickness at all
 * (the camera clamps it to its maximum).
 */
export declare function zoomToClick(thinnest: number, zoom: number): number;
/** A parallelogram target: the CSS matrix for a 1 px element at its centre, and its bounds. */
export interface Parallelogram {
    /** `matrix(...)` for a 1×1 px element whose top-left corner is at the centre, origin 0 0. */
    transform: string;
    /** Its axis-aligned bounds, relative to the centre: for the label pass and the pin. */
    hx: number;
    hy: number;
    /** Its width across its narrower direction: area over its longer side. */
    thickness: number;
}
/**
 * The target spanning c ± a ± b, given its half edge vectors `a` and `b`.
 * The element's unit square maps (u, v) to 2u·a + 2v·b − (a + b), so its
 * centre lands on c. Bounds are the parallelogram's, not a box inside it.
 */
export declare function parallelogram(a: Vec, b: Vec): Parallelogram | null;
