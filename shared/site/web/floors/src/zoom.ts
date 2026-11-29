// SPDX-License-Identifier: GPL-3.0-or-later
// Zoom and pan on a focused floor (ADR-122 D7): a dense floor fits its stage
// only with most labels left out, so the reader zooms in and the label pass
// runs again at the new scale. The state is pure and kept apart from the
// camera: the camera turns the stack, this frames a part of it.
//
// Coordinates are stage pixels relative to the stage's centre. `base` is
// fit()'s offset, which centres the framed floor at zoom 1.

export interface View {
  zoom: number;
  panX: number;
  panY: number;
}

export const HOME: View = { zoom: 1, panX: 0, panY: 0 };
export const MAX_ZOOM = 8;

export interface Size {
  w: number;
  h: number;
}

const clamp = (x: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, x));

/**
 * The view kept in bounds: zoom from 1 to MAX_ZOOM, and pan no further than
 * the enlargement allows, so the framed floor always covers the stage centre
 * and at zoom 1 it sits where fit() put it.
 */
export function clampView(v: View, stage: Size): View {
  const zoom = clamp(v.zoom, 1, MAX_ZOOM);
  const mx = ((zoom - 1) * stage.w) / 2;
  const my = ((zoom - 1) * stage.h) / 2;
  // `+ 0` turns -0 into 0, so a view at rest is always exactly HOME.
  return { zoom, panX: clamp(v.panX, -mx, mx) + 0, panY: clamp(v.panY, -my, my) + 0 };
}

/**
 * Zoom by `factor` about the stage point (px, py), so the content under that
 * point stays under it (unless the result is clamped).
 */
export function zoomAt(
  v: View,
  factor: number,
  px: number,
  py: number,
  base: { dx: number; dy: number },
  stage: Size,
): View {
  const zoom = clamp(v.zoom * factor, 1, MAX_ZOOM);
  const k = zoom / v.zoom;
  // The stack's offset is base + pan; a content point c shows at offset + s·c.
  const tx = base.dx + v.panX;
  const ty = base.dy + v.panY;
  return clampView(
    { zoom, panX: px - k * (px - tx) - base.dx, panY: py - k * (py - ty) - base.dy },
    stage,
  );
}

/** Move the view by (dx, dy) stage pixels. */
export function panBy(v: View, dx: number, dy: number, stage: Size): View {
  return clampView({ zoom: v.zoom, panX: v.panX + dx, panY: v.panY + dy }, stage);
}
