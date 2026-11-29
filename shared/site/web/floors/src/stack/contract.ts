// SPDX-License-Identifier: GPL-3.0-or-later
// The contracts of the solid floors view (ADR-122 Amendment 1). Every part of
// src/stack/ builds against these types, so the layouts, the selection, the
// renderer, the pin and the focused floor can be written and tested apart.
//
// Coordinates: three.js's, Y up. A floor is a round slab of radius SLAB_RADIUS
// centred on the Y axis; a floor plan is 2D, in the slab's own (x, z) plane,
// with every node inside the slab. The renderer stacks the plans.

import type { FloorModel } from "../model";

/** The three per-floor layouts (Amendment 1, A2). */
export type LayoutName = "chords" | "rings" | "bubbles";
export const LAYOUTS: readonly LayoutName[] = ["chords", "rings", "bubbles"];
/** A map's default when the reader has chosen none (A2). */
export const DEFAULT_LAYOUT: LayoutName = "chords";

/** A slab's radius, in world units. A plan keeps every node within 0.95 of it. */
export const SLAB_RADIUS = 11;
/** A slab's thickness. */
export const SLAB_THICKNESS = 0.7;
/** The distance between two floors' slab centres. */
export const FLOOR_GAP = 5.6;
/** A solid's footprint at scale 1, in world units (its widest diameter). */
export const NODE_FOOTPRINT = 1.0;
/** The least distance between two node centres on a floor, at scale 1. */
export const NODE_SPACING = 1.15;

export interface P2 {
  x: number;
  z: number;
}

/**
 * A group drawn on a slab: what the group's members rest on (their anchor
 * parent), or their kind when they rest on nothing. `key` is stable:
 * "a:<anchor id>" or "k:<kind>".
 */
export type Deco =
  | { type: "circle"; key: string; label: string; size: number; centre: P2; r: number }
  | {
      type: "arc";
      key: string;
      label: string;
      size: number;
      r0: number;
      r1: number;
      a0: number;
      a1: number;
    }
  /**
   * Cuerdas: the same-floor links between two groups, as one ribbon whose
   * width is their count (`size`). It joins the angular slice `a` of one
   * group's arc to the slice `b` of the other's, at radius `r`, through the
   * slab's middle.
   */
  | {
      type: "ribbon";
      key: string;
      label: string;
      size: number;
      r: number;
      a: [number, number];
      b: [number, number];
    };

/** One floor laid out: the pure output of a layout (A2). */
export interface FloorPlan {
  floor: string;
  /** Every node on the floor, exactly once. */
  positions: Map<string, P2>;
  /** The groups, drawn under the nodes. */
  decos: Deco[];
  /**
   * The solids' scale on this floor, in (0, 1]: 1 when every pair of node
   * centres is at least NODE_SPACING apart at full size; smaller when the
   * floor is too dense for that, so solids shrink rather than overlap.
   */
  nodeScale: number;
  /**
   * How far a same-floor link bows toward the slab's centre: 0 straight,
   * 1 through the centre. The renderer draws the curve; the layout picks the bow.
   */
  bend: number;
}

/**
 * A layout: pure and deterministic (the same model gives the same numbers),
 * and stable (adding one node moves no other node on another floor at all,
 * and on its own floor by a bound its tests state).
 */
export type LayoutFn = (model: FloorModel) => Map<string, FloorPlan>;

/** The shape vocabulary (A1): a broad kind, told by shape, never by colour. */
export type ShapeName = "service" | "component" | "machine" | "rack" | "person" | "site";
export const SHAPES: readonly ShapeName[] = [
  "service",
  "component",
  "machine",
  "rack",
  "person",
  "site",
];

/** A node kind's shape. Unknown kinds are components: a shape, never an error. */
export function shapeOf(kind: string): ShapeName {
  switch (kind) {
    case "service":
    case "database":
    case "store":
      return "service";
    case "machine":
    case "host":
    case "vm":
      return "machine";
    case "rack":
    case "switch":
    case "router":
    case "firewall":
    case "network":
      return "rack";
    case "person":
    case "role":
    case "team":
      return "person";
    case "site":
      return "site";
    default:
      return "component";
  }
}

/**
 * What a node is to the current selection (A5). The renderer maps a role to
 * a colour from the theme; nothing else decides colour.
 * - selected: the selection itself (the accent);
 * - tied: tied to it (the neighbour hue), with a mark when a document is selected;
 * - rest: no selection, or on the focused floor and untied (the ink);
 * - faded: untied while something is selected, or on a context floor;
 * - filtered: excluded by a filter, nearly transparent but drawn.
 */
export type Role = "selected" | "tied" | "rest" | "faded" | "filtered";

/** A link to draw. Only the selection's links when there is one; else the same-floor links, faint (A5). */
export interface DrawnLink {
  from: string;
  to: string;
  rel: string;
  /** Both ends on one floor: a curve on the slab. Otherwise a stair between slabs. */
  sameFloor: boolean;
  /**
   * "lit": the selection's, in the accent. "rest": a same-floor link with no
   * selection, faint. "dim": a same-floor link not the selection's while
   * something is selected, nearly gone (only with restLinks "faint").
   */
  style: "lit" | "rest" | "dim";
}

/** A world-space point. */
export type P3 = [number, number, number];

/** A node as the renderer places it. */
export interface SceneNode {
  id: string;
  floor: string;
  shape: ShapeName;
  /** The base of the solid, on the slab's top face. */
  base: P3;
  /** 1 for most; larger for a team or a quantity. */
  scale: number;
}

/** Everything the renderer draws that does not change with the selection. */
export interface Scene {
  floors: { id: string; label: string; y: number }[];
  nodes: SceneNode[];
  /** Per floor, its decos and bend (the plan minus positions). */
  plans: Map<string, { decos: Deco[]; bend: number; nodeScale: number }>;
}

/** What changes with the selection, the focus and the filters. */
export interface Paint {
  roles: Map<string, Role>;
  links: DrawnLink[];
  /** The focused floor, or null when every floor is focused. */
  focus: string | null;
}

/**
 * The links of elements that are not highlighted (A5): "faint" draws the
 * same-floor ones faint at rest and nearly gone beside a selection, as the
 * graph views do; "hidden" draws none at rest and only the selection's with
 * one. Links between floors are drawn only for a selection either way (D5).
 */
export type RestLinks = "faint" | "hidden";
export const DEFAULT_REST_LINKS: RestLinks = "faint";

/** An orthographic camera: yaw and tilt in degrees, and a zoom the reader sets (1 = fit). */
export interface StackCamera {
  yaw: number;
  /** 0 = top-down, 90 = side-on. */
  tilt: number;
  zoom: number;
}

/** The theme's colours, read from CSS custom properties by the host side. */
export interface StackTheme {
  background: string;
  ink: string;
  accent: string;
  neighbour: string;
  slab: string;
  rim: string;
}

/**
 * The renderer (A4): one interface, so route B (our own WebGL2) can replace
 * route A (three.js) without touching layouts, selection or the overlay.
 * It draws pixels only. Every word and every hit target is DOM, on the
 * overlay the mount owns; the renderer projects points for it.
 */
export interface Renderer {
  setScene(scene: Scene): void;
  paint(paint: Paint): void;
  setCamera(camera: StackCamera): void;
  setTheme(theme: StackTheme): void;
  /** The drawing buffer's CSS size. */
  resize(width: number, height: number): void;
  /**
   * A world point in CSS pixels of the canvas, or null when it is behind the
   * camera. The scale is fixed at fit time: the same world distance is the
   * same pixels at every yaw and tilt (A3).
   */
  project(p: P3): { x: number; y: number } | null;
  /** The height of a node's solid in world units (for placing its label above it). */
  solidHeight(shape: ShapeName, scale: number): number;
  render(): void;
  destroy(): void;
}

/** Thrown by mount when the browser cannot give a WebGL context (A4). The host mounts its fallback. */
export class FloorsWebGLUnavailable extends Error {
  constructor() {
    super("WebGL is not available");
    this.name = "FloorsWebGLUnavailable";
  }
}
