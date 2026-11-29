// SPDX-License-Identifier: GPL-3.0-or-later
// The solid floors view's public entry (ADR-122 Amendment 1): what dist/floors.js exports.
export {
  mount,
  sceneFor,
  ISO,
  SOME_HIDDEN,
  THEME_VARS,
  type StackHandle,
  type StackOptions,
} from "./mount";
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
