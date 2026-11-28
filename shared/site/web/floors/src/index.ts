// SPDX-License-Identifier: GPL-3.0-or-later
// The floors view (ADR-122): parse a floor_model/1 document, then mount it.
export { parseModel, ModelError, SCHEMA, type FloorModel } from "./model";
export { layoutFloors, type FloorLayout, type Cell } from "./layout";
export { opacity, ties, TIERS, type Filters, type Stair, type Ties } from "./selection";
export { fixedColumn, type RailStrategy, type RailPlace } from "./rail";
export {
  mount,
  clampCamera,
  ISOMETRIC,
  type Camera,
  type FloorsHandle,
  type FloorsOptions,
} from "./mount";
