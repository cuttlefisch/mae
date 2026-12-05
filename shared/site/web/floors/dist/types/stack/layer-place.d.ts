/** A point on screen, in CSS px, y down. */
export interface Pt {
    x: number;
    y: number;
}
/** Where a floor's label goes, and on which side of the slabs it stands. */
export interface LayerPlace {
    x: number;
    y: number;
    /** "outside": clear of every slab; "inside": just inside its own slab's rim, as no room was left. */
    side: "outside" | "inside";
}
/** The convex hull of a few points (monotone chain), counter-clockwise in screen space. */
export declare function convexHull(points: readonly Pt[]): Pt[];
/**
 * The leftmost x of a convex polygon within the band of rows [y0, y1], or
 * +Infinity when it does not reach the band. Each edge is clipped to the band;
 * the leftmost point of a convex shape in a band lies on its boundary.
 */
export declare function leftInBand(poly: readonly Pt[], y0: number, y1: number): number;
/**
 * A floor's label, `w` by `h` px: its row centred on `corner` (its slab's
 * leftmost projected corner), its right edge `gap` px left of the leftmost
 * point of any slab in that row, its own included. When that leaves it off
 * the left edge of the canvas, it stands just inside its own slab's rim, as
 * before: never pinned to the edge, never dropped for want of room.
 */
export declare function placeLayerLabel(corner: Pt, w: number, h: number, slabs: readonly (readonly Pt[])[], gap: number): LayerPlace;
