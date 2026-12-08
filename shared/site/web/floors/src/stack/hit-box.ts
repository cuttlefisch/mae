// SPDX-License-Identifier: GPL-3.0-or-later
// A rack item's hit target (ADR-122 Amendment 3, B9). Pure.
//
// A rack item is a block one or a few Us deep, often shallower on screen than a
// node's fixed round hit target. Fixed targets on adjacent Us overlapped, and a
// click on one item selected its neighbour. So a block's target is the block
// itself on screen: a 1 px button stretched by a CSS matrix onto the
// parallelogram that the block's top face projects to.
//
// Since Amendment 5 a pointer's click goes to the canvas, which picks what is
// drawn under it, and this target is the keyboard's: its focus ring. It is the
// top face because that is the part of the block a reader sees: from above,
// the middle of a block's section at mid-height lies under the top of the
// block in front of it, so a click there rightly took the neighbour.
//
// Why two targets cannot overlap: the camera is orthographic, so that face
// projects to a parallelogram centred on the target's centre. Two blocks on one
// floor are disjoint rectangles in one plane, and an affine map keeps them
// disjoint. A browser hit-tests a transformed element by its transformed shape.
//
// That holds only down to about a pixel: measured in both engines, a rack item
// 1–1.6 px thick on screen (2U at the opening view) had its centre hit-tested
// to its neighbour (Chromium) or to nothing (Firefox). So a target thinner than
// MIN_BLOCK_HIT takes no pointer events: a click there selects nothing rather
// than maybe the wrong item, and zooming in makes it clickable. It still takes
// keyboard focus.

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
export const MIN_BLOCK_HIT = 4;

/**
 * The zoom at which a target `thinnest` px thick at `zoom` is MIN_BLOCK_HIT
 * thick, with a tenth to spare: screen size is linear in zoom (orthographic).
 * Never less than `zoom`; Infinity when the target has no thickness at all
 * (the camera clamps it to its maximum).
 */
export function zoomToClick(thinnest: number, zoom: number): number {
  if (!(thinnest > 0)) return Number.POSITIVE_INFINITY;
  return Math.max(zoom, (zoom * MIN_BLOCK_HIT * 1.1) / thinnest);
}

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
export function parallelogram(a: Vec, b: Vec): Parallelogram | null {
  const vals = [2 * a.x, 2 * a.y, 2 * b.x, 2 * b.y, -(a.x + b.x), -(a.y + b.y)];
  if (!vals.every(Number.isFinite)) return null;
  const f = (n: number) => String(Math.round(n * 1000) / 1000 + 0);
  const area = 4 * Math.abs(a.x * b.y - a.y * b.x);
  const side = 2 * Math.max(Math.hypot(a.x, a.y), Math.hypot(b.x, b.y));
  return {
    transform: `matrix(${vals.map(f).join(", ")})`,
    hx: Math.abs(a.x) + Math.abs(b.x),
    hy: Math.abs(a.y) + Math.abs(b.y),
    thickness: side > 0 ? area / side : 0,
  };
}
