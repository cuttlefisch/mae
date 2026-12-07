// SPDX-License-Identifier: GPL-3.0-or-later
// A region's label written along its block's front edge (ADR-122 Amendment
// 5): the owner found labels standing in a region's header strip hard to tie
// to their region on the real map, and asked for them fixed to the edge of
// the block they name. Pure: screen points in, an anchor and an angle out.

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
export function frontEdge(corners: readonly (ScreenPt | null)[]): EdgeAnchor | undefined {
  return nearEdges(corners)[0];
}

/**
 * Both edges meeting at the corner lowest on screen, the more level first
 * (`frontEdge` is the first): a label's places, in order. The rectangle lies
 * above both on screen. Empty when a corner is not on screen; an edge of no
 * length is left out.
 */
export function nearEdges(corners: readonly (ScreenPt | null)[]): EdgeAnchor[] {
  if (corners.length !== 4 || corners.some((c) => c === null)) return [];
  const c = corners as ScreenPt[];
  let near = 0;
  for (let i = 1; i < 4; i++) if (c[i]!.y > c[near]!.y) near = i;
  const edges = (
    [
      [c[near]!, c[(near + 1) % 4]!, near],
      [c[(near + 3) % 4]!, c[near]!, (near + 3) % 4],
    ] as const
  ).map(([a, b, side]) => {
    // run left to right, so the words are never upside down
    const [l, r] = a.x <= b.x ? [a, b] : [b, a];
    const angle = Math.atan2(r.y - l.y, r.x - l.x);
    return { x: l.x, y: l.y, angle, length: Math.hypot(r.x - l.x, r.y - l.y), side };
  });
  return edges.filter((e) => e.length > 0).sort((a, b) => Math.abs(a.angle) - Math.abs(b.angle));
}

/**
 * Which way every region's label runs this frame: 0 along the sides joining
 * corners 0–1 and 2–3 (the x sides of a floor's rectangles), 1 along the
 * others. Every rectangle on a floor is axis-aligned and the camera is
 * orthographic, so one answer holds for all of them; asked per region, near
 * a tie (a yaw of about 45°) neighbours picked different edges and their
 * labels ran at two angles (the owner: "haphazard", 2026-12-07). The answer
 * is the front edge's of a reference square; undefined when it is not on screen.
 */
export function labelAxis(square: readonly (ScreenPt | null)[]): 0 | 1 | undefined {
  const e = nearEdges(square)[0];
  return e === undefined ? undefined : ((e.side % 2) as 0 | 1);
}

/** The edge of the two at the lowest corner that runs along `axis` (`labelAxis`). */
export function edgeAlong(
  corners: readonly (ScreenPt | null)[],
  axis: 0 | 1,
): EdgeAnchor | undefined {
  return nearEdges(corners).find((e) => e.side % 2 === axis);
}

/**
 * The screen box a w by h label covers when its top-left corner is at
 * (x, y) and it is turned by `angle` about that corner: the axis-aligned box
 * the label pass checks collisions with.
 */
export function turnedBox(
  x: number,
  y: number,
  w: number,
  h: number,
  angle: number,
): { x: number; y: number; w: number; h: number } {
  const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
  const xs = [0, w * cos, w * cos - h * sin, -h * sin];
  const ys = [0, w * sin, w * sin + h * cos, h * cos];
  const [x0, x1] = [Math.min(...xs), Math.max(...xs)];
  const [y0, y1] = [Math.min(...ys), Math.max(...ys)];
  return { x: x + x0, y: y + y0, w: x1 - x0, h: y1 - y0 };
}
