// SPDX-License-Identifier: GPL-3.0-or-later
// The solid floors view's public entry (ADR-122 Amendment 1): what dist/floors.js exports.
export {
  mount,
  sceneFor,
  clickSelects,
  stringsFor,
  formatU,
  ISO,
  THEME_VARS,
  type StackHandle,
  type StackOptions,
  type StackStrings,
} from "./mount";
export {
  FloorsWebGLUnavailable,
  SHAPES,
  shapeOf,
  type ShapeName,
  type StackCamera,
  type StackTheme,
} from "./contract";
export { parseModel, ModelError, SCHEMA, type FloorModel } from "../model";
// A device's faceplate and the path through a port (B12).
export {
  CELL_STATES,
  FACEPLATE_COLUMNS,
  cellState,
  faceplate,
  onFaceplate,
  portNumber,
  portPath,
  type CellState,
  type Faceplate,
  type FaceplateCell,
  type FaceplateGrid,
  type PortPathStep,
} from "../faceplate";
export {
  STATE_MARKS,
  faceplateStrings,
  renderFaceplate,
  type FaceplateHandle,
  type FaceplateOptions,
  type FaceplatePick,
  type FaceplateStrings,
} from "../faceplate-dom";
// What an inspector shows of a selection's ports (B10, B12).
export {
  inspectPorts,
  linksBetween,
  type Cited,
  type InspectedPorts,
  type InspectedRow,
} from "../inspect";
// The data link floor merged into the network one, as the view draws it by default.
export { DEFAULT_MERGE, mergeLayers, type Merge } from "./l2merge";
// What a sidebar shows of a selection: where it is, what it contains and links to.
export {
  inspectNode,
  type InspectedItem,
  type InspectedNode,
  type KindGroup,
  type RelGroup,
} from "../inspect-node";
// ADR-121 Amendment 3's fields, as the model carries them.
export type {
  AddressConflict,
  ConflictReason,
  End,
  Evidence,
  IfType,
  InventoryError,
  LinkKind,
  ModuleRow,
  ModuleState,
  PanelUse,
  RowInventory,
  RowStatus,
  SourceInfo,
  Use,
} from "../inventory";
// What a selection reveals: the one reading the view itself uses, so a host
// listing a selection's ties agrees with what is lit.
export { ties, type Stair, type Ties } from "../selection";
export type {
  FocusGraph,
  FocusGraphOptions,
  GraphData,
  GraphEntry,
  GraphHandle,
} from "./focus-graph";
// Amendment 2's pure parts: the group tree, the packing, the camera reducer,
// the link paint and the label cut.
export {
  AMBIGUOUS,
  byLabel,
  drawnLinks,
  groupTree,
  isAmbiguous,
  whereIs,
  type Ambiguity,
  type Ambiguous,
  type FloorTree,
  type PathStep,
  type RegionRole,
  type TreeRegion,
  type Whereabouts,
} from "./group-tree";
// Where a Home view opens (Amendment 5).
export { homeFloor } from "./home-floor";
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
} from "./camera-step";
export {
  LINK_PAINT_VARS,
  LINK_REST_OPACITY_VAR,
  REST_OPACITY_FALLBACK,
  linkPaint,
  restOpacity,
  type LinkPaint,
  type LinkPaints,
} from "./link-paint";
export { ELLIPSIS, cutLabel, type CutLabel } from "./label-cut";
export type {
  PortConflict,
  PortEnd,
  PortLink,
  PortRow,
  Position,
  PositionConflict,
  PositionError,
  USpan,
} from "../model";
export { belowColumn, elevationOf, type ElevationRow, type RackElevation } from "./elevation";
export { MIN_BLOCK_HIT } from "./hit-box";
