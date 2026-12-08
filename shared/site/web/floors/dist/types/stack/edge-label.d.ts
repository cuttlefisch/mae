/** A point on screen, in CSS px, y down. */
export interface ScreenPt {
    x: number;
    y: number;
}
/** Where an edge label starts, which way it runs, and how much room the edge gives. */
export interface EdgeAnchor {
    /** The edge's left end, on screen. */
    x: number;
    y: number;
    /** The edge's direction from its left end, in radians (y down, so positive turns clockwise). */
    angle: number;
    /** The edge's length on screen, in CSS px. */
    length: number;
    /** Which side of the rectangle: edge i joins corners i and i + 1. Sides 0 and 2 run one way, 1 and 3 the other. */
    side: number;
}
/**
 * The front edge of a rectangle seen on screen, given its four corners in
 * order round it: of the two edges meeting at the corner lowest on screen
 * (the nearest to a viewer looking down on the floor), the one closer to
 * level, so the words read. Its left end is the anchor. Undefined when a
 * corner is not on screen or the rectangle projects to nothing.
 */
export declare function frontEdge(corners: readonly (ScreenPt | null)[]): EdgeAnchor | undefined;
/**
 * Both edges meeting at the corner lowest on screen, the more level first
 * (`frontEdge` is the first): a label's places, in order. The rectangle lies
 * above both on screen. Empty when a corner is not on screen; an edge of no
 * length is left out.
 */
export declare function nearEdges(corners: readonly (ScreenPt | null)[]): EdgeAnchor[];
/**
 * Which way every region's label runs this frame: 0 along the sides joining
 * corners 0–1 and 2–3 (the x sides of a floor's rectangles), 1 along the
 * others. Every rectangle on a floor is axis-aligned and the camera is
 * orthographic, so one answer holds for all of them; asked per region, near
 * a tie (a yaw of about 45°) neighbours picked different edges and their
 * labels ran at two angles (the owner: "haphazard", 2026-12-07). The answer
 * is the front edge's of a reference square; undefined when it is not on screen.
 */
export declare function labelAxis(square: readonly (ScreenPt | null)[]): 0 | 1 | undefined;
/** The edge of the two at the lowest corner that runs along `axis` (`labelAxis`). */
export declare function edgeAlong(corners: readonly (ScreenPt | null)[], axis: 0 | 1): EdgeAnchor | undefined;
/**
 * The screen box a w by h label covers when its top-left corner is at
 * (x, y) and it is turned by `angle` about that corner: the axis-aligned box
 * the label pass checks collisions with.
 */
export declare function turnedBox(x: number, y: number, w: number, h: number, angle: number): {
    x: number;
    y: number;
    w: number;
    h: number;
};
