// SPDX-License-Identifier: GPL-3.0-or-later
// The contracts of the solid floors view (ADR-122 Amendment 1). Every part of
// src/stack/ builds against these types, so the layouts, the selection, the
// renderer, the pin and the focused floor can be written and tested apart.
//
// Coordinates: three.js's, Y up. Each floor is a rounded-rectangle slab
// centred on the Y axis, sized by its contents (Amendment 2, B4): its packed
// regions in the slab's own (x, z) plane, centred on the origin. The renderer
// stacks the slabs.

import type { StackCamera } from "./camera-step";

export type { StackCamera } from "./camera-step";

/** A slab's thickness. */
export const SLAB_THICKNESS = 0.7;
/** The distance between two floors' slab centres. */
export const FLOOR_GAP = 5.6;
/** A solid's footprint at scale 1, in world units (its widest diameter). */
export const NODE_FOOTPRINT = 1.0;
/** A slab's corner radius, in world units: quiet rounded corners (B8). */
export const SLAB_CORNER = 0.6;
/** A rack elevation's item block: a low box as deep as its Us (B9). */
export const BLOCK_HEIGHT = 0.3;
/** A ghost or conflict mark in a rack elevation: a thin plate. */
export const MARK_HEIGHT = 0.05;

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
    case "service-instance":
    case "app":
    case "database":
    case "store":
      return "service";
    case "machine":
    case "host":
    case "device":
    case "server":
    case "hypervisor":
    case "bare-metal-os":
    case "vm":
      return "machine";
    case "rack":
    case "switch":
    case "access-point":
    case "router":
    case "firewall":
    case "ups":
    case "pdu":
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

/** A link to draw: every link is (B7); the selection's are coloured. */
export interface DrawnLink {
  from: string;
  to: string;
  rel: string;
  /** Both ends on one floor: an arc over the slab. Otherwise a stair between slabs. */
  sameFloor: boolean;
  /** "selected": the selection's, opaque in the accent. "rest": translucent. */
  style: "selected" | "rest";
  /**
   * How many port links it stands for (ADR-122 Amendment 4, B10): the links
   * between two nodes are drawn as one, marked ×N when N is 2 or more.
   */
  ports?: number;
  /** Every link it stands for is a logical port link (E7): drawn dotted, never as a cable. */
  logical?: boolean;
}

/** A world-space point. */
export type P3 = [number, number, number];

/** A node as the renderer places it: a solid standing on its slab. */
export interface SceneNode {
  id: string;
  floor: string;
  shape: ShapeName;
  /** The base of the solid, on the slab's top face. */
  base: P3;
  /** 1 for most; larger for a team or a quantity. */
  scale: number;
  /**
   * In a rack elevation (B9): drawn as these blocks, BLOCK_HEIGHT high,
   * instead of its shape. `base` is the first (top) block's centre.
   */
  blocks?: SlabRect[];
}

/** A rectangle on a slab's top face, in world x/z, centred like the slab. */
export interface SlabRect {
  floor: string;
  x: number;
  z: number;
  w: number;
  d: number;
}

/** A run of Us in a rack elevation that no item on this floor holds (B9). */
export interface SceneRackRow extends SlabRect {
  kind: "ghost" | "conflict";
  u: [number, number];
  ids: string[];
}

/** A floor's slab: its height and its size, centred on the Y axis. */
export interface SceneFloor {
  id: string;
  label: string;
  y: number;
  width: number;
  depth: number;
  /**
   * Where what lies outside the estate stands (Amendment 5): a pad beside the
   * slab, drawn as an outline, never a slab. Absent when nothing is external.
   */
  away?: { x: number; z: number; w: number; d: number };
}

/**
 * A region drawn on a slab (B3): an outline with a label, never a solid. Its
 * rectangle is in world x/z, centred like the slab. `id` is the node it
 * stands for (a region's own node, a group's parent), or a kind for an
 * unplaced bucket; selecting its label selects that node.
 */
export interface SceneRegion {
  key: string;
  floor: string;
  role: "region" | "group" | "unplaced";
  id: string;
  label: string;
  /** The kind of the node it is named after (a room, a rack, a host…), when the model has it. */
  kind?: string;
  /** On its floor's away pad, outside the estate (Amendment 5). */
  external?: true;
  x: number;
  z: number;
  w: number;
  d: number;
}

/** What a click meets: a node's solid or rack item, or a region's block (its region's id). */
export interface Picked {
  id: string;
  on: "node" | "region";
}

/** Everything the renderer draws that does not change with the selection. */
export interface Scene {
  floors: SceneFloor[];
  nodes: SceneNode[];
  regions: SceneRegion[];
  /** Where a link to a region ends: the centre of its rectangle on its slab, by node id. */
  regionEnds: Map<string, { floor: string; base: P3 }>;
  /** Each rack elevation's column, outlined (B9). */
  rackColumns: SlabRect[];
  /** Ghost and conflict marks in rack elevations (B9). */
  rackRows: SceneRackRow[];
}

/** What changes with the selection, the focus and the filters. */
export interface Paint {
  roles: Map<string, Role>;
  links: DrawnLink[];
  /** The focused floor, or null when every floor is focused. */
  focus: string | null;
}

/** The theme's colours, read from CSS custom properties by the host side. */
export interface StackTheme {
  background: string;
  ink: string;
  accent: string;
  neighbour: string;
  slab: string;
  rim: string;
  /** Every link at rest (B7): translucent, decoration. */
  linkRest: string;
  /** The rest links' opacity, 0..1, as the CSS variable holds it. */
  linkRestOpacity: string;
  /** The selection's links: opaque, 3:1 against the slab. */
  linkSelected: string;
  /** A rack elevation's conflict mark (B9). */
  conflict: string;
  /** A region's block (Amendment 5): its opacity, 0..1, as the CSS variable holds it. */
  regionOpacity: string;
  /** A region block's tint by what it is: a place (site, building, area), a room, a rack, a group. */
  regionPlace: string;
  regionRoom: string;
  regionRack: string;
  regionGroup: string;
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
  /**
   * What is drawn at a canvas point (CSS px), for a click (Amendment 5): the
   * nearest node solid or rack item the ray from the camera meets, else the
   * nearest region block (its region's id), else null. With a floor in
   * focus, only that floor's are asked: the others are ghosts the reader
   * looks through. What is seen is what is clicked, at any yaw and tilt.
   */
  pick(x: number, y: number): Picked | null;
  /** Draws a frame; true while something it draws is still fading, so the view asks for another. */
  render(): boolean | void;
  destroy(): void;
}

/** Thrown by mount when the browser cannot give a WebGL context (A4). The host mounts its fallback. */
export class FloorsWebGLUnavailable extends Error {
  constructor() {
    super("WebGL is not available");
    this.name = "FloorsWebGLUnavailable";
  }
}
