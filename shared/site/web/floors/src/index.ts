// SPDX-License-Identifier: GPL-3.0-or-later
// The floors view (ADR-122): parse a floor_model/1 document, then mount it.
export { parseModel, ModelError, SCHEMA, type FloorModel } from "./model";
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
