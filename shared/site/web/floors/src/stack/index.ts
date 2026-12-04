// SPDX-License-Identifier: GPL-3.0-or-later
// The solid floors view's public entry (ADR-122 Amendment 1): what dist/floors.js exports.
export { mount, sceneFor, ISO, THEME_VARS, type StackHandle, type StackOptions } from "./mount";
export {
  DEFAULT_LAYOUT,
  FloorsWebGLUnavailable,
  LAYOUTS,
  SHAPES,
  shapeOf,
  type LayoutName,
  type ShapeName,
  type StackCamera,
  type StackTheme,
} from "./contract";
export { parseModel, ModelError, SCHEMA, type FloorModel } from "../model";
export type {
  FocusGraph,
  FocusGraphOptions,
  GraphData,
  GraphEntry,
  GraphHandle,
} from "./focus-graph";
// Amendment 2's pure parts: the group tree, the packing, the camera reducer,
// the link paint and the label cut. `StackCamera` here is still Amendment 1's
// (no target) until the mount moves to the reducer; the reducer's camera is
// exported as `TargetedStackCamera` meanwhile.
export {
  byLabel,
  drawnLinks,
  groupTree,
  type Ambiguous,
  type FloorTree,
  type PathStep,
  type RegionRole,
  type TreeRegion,
} from "./group-tree";
export {
  LEAF_COLUMNS,
  LEAF_PITCH,
  REGIONS_PER_SHELF,
  REGION_GAP,
  REGION_HEADER,
  REGION_PADDING,
  SLAB_MARGIN,
  packFloor,
  packFloors,
  type FloorPack,
  type Rect,
} from "./pack";
export {
  DRAG_SLOP,
  HOME_ANGLES,
  TILT_MAX,
  TILT_MIN,
  ZOOM_MAX,
  ZOOM_MIN,
  ZOOM_STEP,
  clampCamera,
  dragMode,
  homeCamera,
  isDrag,
  pixelsPerUnit,
  step,
  type CameraView,
  type Gesture,
  type StackCamera as TargetedStackCamera,
} from "./camera-step";
export {
  LINK_PAINT_VARS,
  LINK_REST_OPACITY_VAR,
  linkPaint,
  type LinkPaint,
  type LinkPaints,
} from "./link-paint";
export { ELLIPSIS, cutLabel, type CutLabel } from "./label-cut";
export type { PortConflict, PortEnd, PortLink, PortRow } from "../model";
