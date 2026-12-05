// SPDX-License-Identifier: GPL-3.0-or-later
// The floors view (ADR-122): parse a floor_model/1 document, then mount it.
export { parseModel, ModelError, SCHEMA, type FloorModel } from "./model";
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
} from "./faceplate";
export {
  STATE_MARKS,
  faceplateStrings,
  renderFaceplate,
  type FaceplateHandle,
  type FaceplateOptions,
  type FaceplatePick,
  type FaceplateStrings,
} from "./faceplate-dom";
// What an inspector shows of a selection's ports (B10, B12).
export {
  inspectPorts,
  linksBetween,
  type Cited,
  type InspectedPorts,
  type InspectedRow,
} from "./inspect";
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
} from "./inventory";
export { layoutFloors, type FloorLayout, type Cell } from "./layout";
export { opacity, ties, TIERS, type Filters, type Stair, type Ties } from "./selection";
export { fixedColumn, type RailStrategy, type RailPlace } from "./rail";
export { mount, type FloorsHandle, type FloorsOptions } from "./mount";
export {
  clampCamera,
  fit,
  ISOMETRIC,
  projectedBounds,
  type Bounds,
  type Camera,
  type Fit,
} from "./camera";
