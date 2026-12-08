// SPDX-License-Identifier: GPL-3.0-or-later
// The solid floors view (ADR-122 Amendments 1 and 2): the group tree, the
// packing, the selection as data and the renderer, joined. Every word and
// every hit target is DOM, on an overlay over the canvas; the renderer draws
// pixels only. The decisions live in pure modules (group-tree, pack, lit,
// link-paint, camera-step, label-cut, labels-grid); this file wires events
// to them and copies their results into the DOM.

import { parseModel, type FloorModel } from "../model";
import { faceplate as faceplateOf } from "../faceplate";
import {
  renderFaceplate,
  type FaceplateHandle,
  type FaceplatePick,
  type FaceplateStrings,
} from "../faceplate-dom";
import type { Filters } from "../selection";
import {
  cameraPose,
  placeInstances,
  rectCorners,
  slabCorners,
  rectCentre,
  regionBlocks,
  slabTop,
  stackBounds,
  type Bounds,
} from "./batches";
import {
  NOTHING_COLLAPSED,
  SNAP_PX,
  collapseFloors,
  collapsedEnd,
  collapsedLinks,
  collapsedScene,
  crowdedRegions,
  foldSeen,
  hiddenRegion,
  isFolded,
  type Appearance,
  litCollapsed,
  sameCollapse,
  type Collapse,
} from "./collapse";
import { countLabels, type CountLabel } from "./counts";
import { edgeAlong, labelAxis, turnedBox, type EdgeAnchor } from "./edge-label";
import {
  clampCamera,
  dragMode,
  HOME_ANGLES,
  homeCamera,
  isDrag,
  pixelsPerUnit,
  step,
  zoomMax,
  type CameraView,
  type Gesture,
} from "./camera-step";
import {
  BLOCK_HEIGHT,
  FLOOR_GAP,
  shapeOf,
  type P3,
  type Paint,
  type Renderer,
  type Role,
  type Scene,
  type SceneNode,
  type SceneRegion,
  type ShapeName,
  type SlabRect,
  type StackCamera,
  type StackTheme,
} from "./contract";
import { groupTree, type FloorTree, type TreeRegion } from "./group-tree";
import { cutLabel } from "./label-cut";
import { placeLabels, type LabelCandidate } from "./labels-grid";
import { MIN_BLOCK_HIT, parallelogram, zoomToClick, type Parallelogram } from "./hit-box";
import { paintFor } from "./lit";
import {
  LEAF_PITCH,
  packFloor,
  packFloors,
  REGION_PADDING,
  SLAB_MARGIN,
  type FloorPack,
  type Rect,
} from "./pack";
import { splitAway } from "./away";
import { DEFAULT_MERGE, mergeLayers, type Merge } from "./l2merge";
import { revealRegion } from "./reveal";
import { createThreeRenderer } from "./three-renderer";
import { createHere } from "./here-dom";
import { createHereToggle, loadHere, saveHere } from "./switches";
import { mountFocusedFloor, quartzVarsFrom, type FocusGraph } from "./focus-graph";

/** The view's words, for a locale this module does not carry. */
export interface StackStrings {
  /** The canvas's accessible name. */
  canvas: string;
  /** The canvas's short keyboard hint (its accessible description). */
  hint: string;
  /** The Reset view control. */
  reset: string;
  /** The overlay's name: the group of element buttons. */
  elements: string;
  /** Said of an item two claims in a rack contest (B9), before its Us. */
  conflict: string;
  /** On a rack's label while its devices are too small to click (B9): what double-click does. */
  showDevices: string;
  /** On a region collapsed to a count (B11): what double-click does. */
  showMembers: string;
  /** On a device with a port table (B12): what double-click does. */
  showFaceplate: string;
  /** The faceplate panel's close button (B12). */
  closeFaceplate: string;
}

const STRINGS: Record<"en" | "es", StackStrings> = {
  en: {
    canvas: "Floors, in 3D",
    hint:
      "Drag to orbit, right-drag or Shift-drag to pan, wheel to zoom. With focus here: " +
      "arrows orbit, Shift+arrows pan, + and − zoom, Home resets, Page Up and Page Down change floor. " +
      "On an element, Shift+Enter does what double-click does.",
    reset: "Reset view",
    elements: "Map elements",
    conflict: "position conflict",
    showDevices: "double-click or Shift+Enter to show its devices",
    showMembers: "double-click or Shift+Enter to show what it holds",
    showFaceplate: "double-click or Shift+Enter to open its faceplate",
    closeFaceplate: "Close the faceplate",
  },
  es: {
    canvas: "Plantas, en 3D",
    hint:
      "Arrastra para girar, botón derecho o Mayús+arrastrar para desplazar, rueda para acercar. " +
      "Con el foco aquí: las flechas giran, Mayús+flechas desplazan, + y − acercan, Inicio " +
      "restablece, Re Pág y Av Pág cambian de planta. Sobre un elemento, Mayús+Intro hace lo " +
      "que el doble clic.",
    reset: "Restablecer vista",
    elements: "Elementos del mapa",
    conflict: "conflicto de posición",
    showDevices: "doble clic o Mayús+Intro para ver sus equipos",
    showMembers: "doble clic o Mayús+Intro para ver lo que contiene",
    showFaceplate: "doble clic o Mayús+Intro para abrir su panel frontal",
    closeFaceplate: "Cerrar el panel frontal",
  },
};

/** A U span as a rack label reads it, top U first: "U5–4", or "U7" for one U. */
export function formatU([lo, hi]: readonly [number, number]): string {
  return lo === hi ? `U${lo}` : `U${hi}\u2013${lo}`;
}

/** The words for a locale ("es…" Spanish, anything else English), with a host's overrides. */
export function stringsFor(locale: string, over: Partial<StackStrings> = {}): StackStrings {
  const base = locale.trim().toLowerCase().startsWith("es") ? STRINGS.es : STRINGS.en;
  const out = { ...base };
  for (const k of Object.keys(base) as (keyof StackStrings)[]) {
    const v = over[k];
    if (typeof v === "string" && v.trim() !== "") out[k] = v;
  }
  return out;
}

export interface StackOptions {
  /** "host": the page draws the pin toggle and the lists; the view draws the stack and its layer labels. */
  controls?: "own" | "host";
  /** CSS custom properties set on the view's root (see `THEME_VARS`). */
  theme?: Record<string, string>;
  /** "es…" for Spanish words, anything else English. Default: the document's lang. */
  locale?: string;
  /** Words to use instead of the locale's. */
  strings?: Partial<StackStrings>;
  /** The elements that carry «Estás aquí» (the page the view opened from). */
  here?: string[] | null;
  /** Whether the pin shows (default: the stored choice with own controls, else true). */
  showHere?: boolean;
  filters?: Filters;
  /**
   * The camera to open on: a plain JSON object, as `onCamera` gave it. It is
   * clamped on the way in, so a stale, edited or hostile one never breaks the
   * view. Default: Home.
   */
  camera?: unknown;
  /** Called when a gesture settles (a drag ends, a wheel or key step, a reset), with a copy. */
  onCamera?: (camera: StackCamera) => void;
  onSelect?: (id: string | null) => void;
  onFocus?: (floor: string | null) => void;
  /**
   * The floor to open focused on (a floor id), framed at Home; the others are
   * drawn as faint context. An id the model does not hold is ignored. Default:
   * no floor focused, Home framing the whole stack.
   */
  focus?: string;
  /** Where a document the host lists sits on screen, for its tie lines; null when not visible. */
  anchorFor?: (id: string) => DOMRect | null;
  /**
   * The focused floor's graph view: quartz-chord-graph's mount(), which the
   * host vendors and passes in (this module carries no copy). Without it, a
   * focused floor is shown in the stack only.
   */
  focusGraph?: FocusGraph;
  /**
   * Where a device's faceplate (B12) shows when it is double-clicked or
   * `centreOn` or `faceplate` is called on it: "own" (the default), in the
   * view's panel beside the stage; "host", nowhere, the host drawing it on
   * `onFaceplate` (renderFaceplate draws the same).
   */
  faceplate?: "own" | "host";
  /** A device's faceplate opened (its id) or closed (null), in either mode. */
  onFaceplate?: (id: string | null) => void;
  /** Words for the view's own faceplate panel, instead of the locale's. */
  faceplateStrings?: Partial<FaceplateStrings>;
  /**
   * A floor folded into another (Amendment 5): its nodes drawn on the other,
   * and it gone. Default: the data link floor into the network floor, each
   * VLAN drawn as a region enclosing the subnet it holds (from the port
   * tables), when the model has both floors; `vlans: "links"` draws those as
   * links instead. Null keeps every floor (the owner's decision, 2026-12-07:
   * the two floors held nearly the same things twice).
   */
  merge?: Merge | null;
  /**
   * Whether a region whose contents are too small on screen to click
   * collapses into a chip with their count, hiding them (B11). Default false:
   * every element is drawn at every zoom, and only names drop out where they
   * would overlap (the owner's decision, 2026-12-07: elements and colours that
   * vanish on zooming out were distracting). True restores B11.
   */
  collapseSmall?: boolean;
  /**
   * Experimental (B13): how far apart, as a multiple of a target's size, two
   * targets' centres must be on screen before a region stays open; plus a
   * pixel a browser may snap. Default 0.5, today's rule. Larger collapses
   * sooner. A usability check runs several values; B13 fixes the default.
   */
  collapseClearance?: number;
  /**
   * At Home and further out, a room holding this many leaves of one kind or
   * more is folded into its count (`crowdedRegions`); zooming in past Home
   * opens it. Default 0: nothing folds this way, and a region folds only when
   * what it holds is too small on screen to click (the owner's decision,
   * 2026-12-07: folding hid too much at Home). FOLD_ALIKE (4) is the value
   * that was the default. A value that is not a whole number from 0 up is 0.
   */
  foldAlike?: number;
  /** The renderer; a test passes a fake. Default: three.js (throws FloorsWebGLUnavailable without WebGL). */
  renderer?: (canvas: HTMLCanvasElement) => Renderer;
}

export interface StackHandle {
  select(id: string | null): void;
  focus(floor: string | null): void;
  setTheme(theme?: Record<string, string>): void;
  /** Mark elements without selecting them (the host's rail hover); null clears. */
  highlight(ids: string[] | null): void;
  setHere(ids: string[] | null): void;
  showHere(on: boolean): void;
  zoomBy(factor: number): void;
  resetView(): void;
  /** Any part of a camera, target included; the result is clamped. */
  setCamera(camera: Partial<StackCamera>): void;
  /**
   * Centre the view on a node or region (what double-click does). On a rack
   * whose devices are too small to click, also zoom in until they are not
   * (B9); on a region collapsed to a count, or an element hidden in one,
   * until it opens (B11). On a device with a port table, also open its
   * faceplate (B12). An unknown id does nothing.
   */
  centreOn(id: string): void;
  /**
   * Take the reader to an element (Amendment 6): focus the floor it is drawn
   * on (in the merged model), select it, and frame at the Home angles its own
   * region, or else the innermost region around it (its room or rack), and
   * then centre on the element itself when it is inside that region. On a
   * stage too small for that framing to open the element's collapsed region,
   * it zooms in further until it opens (or the zoom's limit). It never opens
   * a faceplate. An id the view does not draw does nothing: the selection and
   * the camera stay as they were.
   */
  reveal(id: string): void;
  /**
   * Open a device's faceplate (B12), or close it with null: in the view's
   * panel, or by `onFaceplate` with `faceplate: "host"`. An id with no port
   * table closes it.
   */
  faceplate(id: string | null): void;
  /**
   * Whether a rack's devices are too small to click at the current camera:
   * some item drawn in its elevation is thinner on screen than MIN_BLOCK_HIT.
   * False for anything that is not a rack with drawn items. Cheap: the rack's
   * items only. A host can offer `centreOn(rack)` while it holds.
   */
  thinIn(rackId: string): boolean;
  /**
   * Whether a region collapsed to a count at the current camera (B11) folds
   * what the reader can see of an element. An id can be drawn more than
   * once (a rack's node, and its group on another floor); `floor` asks about
   * that floor only. False when any appearance is shown: a node, an open
   * region, or a group's chip (it names the id). Else "self" when a region
   * of its own is drawn as a chip, else "inside" when every appearance is
   * hidden in one. False for an unknown id or floor. Both strings are
   * truthy. `centreOn` zooms in until the element shows.
   */
  collapsed(id: string, floor?: string): "self" | "inside" | false;
  /**
   * Whether one region, by its floor and its key (an element's `data-floor`
   * and `data-region`), is drawn as a chip ("self"), hidden inside another
   * collapsed region ("inside"), or open (false). Unlike `collapsed`, a
   * group's or a bucket's chip is "self": this asks about the region, not
   * the id it is named after. False for an unknown pair.
   */
  regionFolded(floor: string, region: string): "self" | "inside" | false;
  /**
   * Experimental (B13): change `collapseClearance` without remounting; null
   * restores the default. A value that is not a positive finite number is
   * ignored.
   */
  setCollapseClearance(k: number | null): void;
  /**
   * Do what double-click on a region's label or chip does: centre it where it
   * stands, and if it is collapsed or hidden in a collapsed region, zoom in by
   * steps until it opens. A group opens where it stands, not at its parent.
   * False, doing nothing, for an unknown floor and key.
   */
  openRegion(floor: string, region: string): boolean;
  destroy(): void;
}

/** The theme's CSS custom properties, with their defaults (light). */
export const THEME_VARS: Record<keyof StackTheme, [string, string]> = {
  background: ["--floors-background", "#f7f7f5"],
  ink: ["--floors-ink", "#56606e"],
  accent: ["--floors-accent", "#d9480f"],
  neighbour: ["--floors-neighbour", "#1c7ed6"],
  slab: ["--floors-slab", "#e9ebef"],
  rim: ["--floors-rim", "#9aa3b0"],
  linkRest: ["--floors-link-rest", "#56606e"],
  linkRestOpacity: ["--floors-link-rest-opacity", "0.1"],
  linkSelected: ["--floors-link-selected", "#d9480f"],
  conflict: ["--floors-conflict", "#c2255c"],
  regionOpacity: ["--floors-region-opacity", "0.8"],
  regionPlace: ["--floors-region-place", "#7f93a8"],
  regionRoom: ["--floors-region-room", "#2f9e94"],
  regionRack: ["--floors-region-rack", "#a88c5c"],
  regionGroup: ["--floors-region-group", "#8467c4"],
};

/** The opening angles (Home): the ISO view. */
export const ISO = HOME_ANGLES;
/** A label's drawn height (line height plus border), as floors3d.css sets it. */
const LABEL_H = 16;
/**
 * Each label's font, as floors3d.css draws it, so a label is measured as wide
 * as it is drawn. Region and layer labels are bold: measured at the regular
 * weight, they were cut too little and drawn over a neighbour's hit target.
 * A test holds these to the stylesheet.
 */
export const LABEL_FONTS = {
  /** `.mae-floors3d-label` */
  node: "400 12px system-ui, sans-serif",
  /** `button.mae-floors3d-region` */
  region: "600 12px system-ui, sans-serif",
  /** `span.mae-floors3d-region`: an unplaced bucket's kind */
  kind: "italic 400 12px system-ui, sans-serif",
  /** `.mae-floors3d-layer` */
  layer: "600 12px system-ui, sans-serif",
} as const;
/** A label's horizontal padding, in CSS px. */
const LABEL_PAD = 8;
/**
 * A floor's label is drawn with a 1 px border outside its padding. Left out,
 * the label pass placed every floor name 2 px narrower than it is drawn, and
 * a name placed flush against one overlapped it (Amendment 7).
 */
const LAYER_BORDER = 1;
/**
 * How wide a region's or a floor's label is drawn, from its text's width:
 * padding and border on both sides. A test holds these, and `LABEL_H`, to
 * floors3d.css.
 */
export const LABEL_WIDTH = {
  region: (text: number) => text + 2 * LABEL_PAD,
  layer: (text: number) => text + 2 * (LABEL_PAD + LAYER_BORDER),
} as const;
/** A label's drawn height, for the same test. */
export const LABEL_HEIGHT = LABEL_H;
/**
 * The narrowest a label is cut to, in CSS px, however far the view is zoomed
 * out: about a dozen characters, so a cut name still reads. Labels that then
 * collide are dropped by the label pass (B8), never squeezed to a stub.
 */
const LABEL_MIN_W = 96;
/** A node's hit target on screen, in CSS px. */
const HIT = 22;
/** Opening a collapsed region (B11) zooms in by this factor until it opens. */
const OPEN_STEP = 1.25;
/** How far in from its block's corner a region's label starts along the edge, in CSS px. */
const EDGE_INSET = 4;
/** A floor's label: how far in from its slab's front-left corner, and above its front edge, in px. */
const LAYER_EDGE_INSET = 10;
const LAYER_EDGE_GAP = 4;
/**
 * Label priorities (B8): layer labels, then the selection, a collapsed
 * region lit because what it hides is tied (its chip is the only sign of the
 * tie, B11), other regions collapsed to a count (each stands for what it
 * hides), regions, tied nodes, the rest. A link's count yields to every name
 * (B10).
 */
export const PRIORITY = {
  layer: 7,
  selected: 6,
  tiedChip: 5,
  collapsed: 4,
  region: 3,
  tied: 2,
  rest: 1,
  count: 0,
} as const;
/** A wheel line, for a wheel that reports lines rather than pixels. */
const WHEEL_LINE_PX = 16;

function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** A node's displayed name: its label, with its quantity when it has one. */
const nameOf = (n: { label: string; quantity?: number }) =>
  n.quantity ? `${n.label} ×${n.quantity}` : n.label;

/** Every region of a floor tree, depth first, in the tree's order. */
function regionsOf(t: FloorTree): TreeRegion[] {
  const out: TreeRegion[] = [];
  const walk = (r: TreeRegion) => {
    out.push(r);
    r.children.forEach(walk);
  };
  [...t.regions, ...t.unplaced].forEach(walk);
  return out;
}

/**
 * The scene for a model: its group tree packed per floor (B4), each slab
 * centred on the Y axis, floors stacked bottom-up in `:ORDER:`. A region is
 * an outline, not a solid; a link to it ends at the centre of its rectangle.
 */
export function sceneFor(model: FloorModel, trees: readonly FloorTree[] = groupTree(model)): Scene {
  const ext = new Set(model.nodes.filter((n) => n.external === true).map((n) => n.id));
  const split = new Map(trees.map((t) => [t.floor, splitAway(t, (id) => ext.has(id))]));
  const packs = packFloors([...split.values()].map((s) => s.estate));
  const awayPacks = new Map(
    [...split.values()].flatMap((s) =>
      s.away ? [[s.away.floor, packFloor(s.away)] as const] : [],
    ),
  );
  const floors = [...model.floors].sort((a, b) => a.order - b.order);
  const y = new Map(floors.map((f, i) => [f.id, (i - (floors.length - 1) / 2) * FLOOR_GAP]));
  const byId = new Map(model.nodes.map((n) => [n.id, n]));
  const scene: Scene = {
    floors: [],
    nodes: [],
    regions: [],
    regionEnds: new Map(),
    rackColumns: [],
    rackRows: [],
  };
  for (const f of floors) {
    const fy = y.get(f.id)!;
    const pack = packs.get(f.id);
    const width = pack?.width ?? 2 * SLAB_MARGIN;
    const depth = pack?.depth ?? 2 * SLAB_MARGIN;
    const awayPack = awayPacks.get(f.id);
    // beside the slab's right edge, centred on its depth
    const away = awayPack && {
      x: width / 2 + AWAY_GAP,
      z: -awayPack.depth / 2,
      w: awayPack.width,
      d: awayPack.depth,
    };
    scene.floors.push({ id: f.id, label: f.label, y: fy, width, depth, ...(away ? { away } : {}) });
    const parts = split.get(f.id);
    if (pack && parts)
      addPack(scene, f.id, fy, pack, parts.estate, -width / 2, -depth / 2, byId, false);
    if (awayPack && away && parts?.away)
      addPack(scene, f.id, fy, awayPack, parts.away, away.x, away.z, byId, true);
  }
  return scene;
}

/** How far the away pad stands from its slab's edge, in world units. */
export const AWAY_GAP = 3 * SLAB_MARGIN;

/** One pack's regions and leaves into the scene, its min corner at (ox, oz). */
function addPack(
  scene: Scene,
  floor: string,
  fy: number,
  pack: FloorPack,
  tree: FloorTree,
  ox: number,
  oz: number,
  byId: ReadonlyMap<string, FloorModel["nodes"][number]>,
  external: boolean,
): void {
  const f = { id: floor };
  {
    const top = slabTop(fy);
    for (const r of regionsOf(tree)) {
      const rect = pack.regions.get(r.key);
      if (!rect) continue;
      const region: SceneRegion = {
        key: r.key,
        floor: f.id,
        role: r.role,
        id: r.id,
        label: r.label,
        ...(byId.get(r.id)?.kind !== undefined ? { kind: byId.get(r.id)!.kind } : {}),
        x: rect.x + ox,
        z: rect.z + oz,
        w: rect.w,
        d: rect.d,
        ...(external ? { external: true as const } : {}),
      };
      scene.regions.push(region);
      if (r.role === "region" && !scene.regionEnds.has(r.id))
        scene.regionEnds.set(r.id, {
          floor: f.id,
          base: [region.x + region.w / 2, top, region.z + region.d / 2],
        });
    }
    const onSlab = (r: Rect): SlabRect => ({
      floor: f.id,
      x: r.x + ox,
      z: r.z + oz,
      w: r.w,
      d: r.d,
    });
    for (const [id, p] of pack.leaves) {
      const n = byId.get(id);
      if (!n) continue;
      const blocks = pack.blocks.get(id);
      scene.nodes.push({
        id,
        floor: f.id,
        shape: shapeOf(n.kind),
        base: [p.x + ox, top, p.z + oz],
        scale: n.kind === "team" ? 1.3 : n.quantity ? 1.15 : 1,
        ...(blocks ? { blocks: blocks.map(onSlab) } : {}),
      });
    }
    for (const r of pack.columns.values()) scene.rackColumns.push(onSlab(r));
    for (const r of pack.rackRows)
      scene.rackRows.push({ ...onSlab(r.rect), kind: r.kind, u: r.u, ids: r.ids });
  }
}

/**
 * A region label's place in the label pass (B8, B11). It is forced, like the
 * selection, when the region is selected or its chip hides the selection. A
 * chip hiding something tied outranks every other chip and region, so the
 * tie stays visible when the label pass drops what collides.
 */
export function regionPriority(
  selected: boolean,
  lit: Role | undefined,
  folded: boolean,
): { priority: number; force: boolean } {
  if (selected || lit === "selected") return { priority: PRIORITY.selected, force: true };
  if (folded && lit === "tied") return { priority: PRIORITY.tiedChip, force: false };
  return { priority: folded ? PRIORITY.collapsed : PRIORITY.region, force: false };
}

/**
 * A node name's rank within its tier, by its shape: the gear a reader finds
 * their way by first (network and physical gear, then machines, services and
 * sites), then components (a desk, a device), then people. Under 1, so it
 * orders names within the tier and never lifts one past the next tier.
 */
export const SHAPE_RANK: Readonly<Record<ShapeName, number>> = {
  rack: 5 / 6,
  machine: 4 / 6,
  service: 3 / 6,
  site: 2 / 6,
  component: 1 / 6,
  person: 0,
};

/**
 * A node name's place in the label pass: the selection is forced; a tied
 * name outranks every other name; within each tier, the shape's rank orders
 * the names, so when names collide a switch keeps its name before a desk does.
 */
export function nodePriority(role: Role, shape: ShapeName): { priority: number; force: boolean } {
  if (role === "selected") return { priority: PRIORITY.selected, force: true };
  const tier = role === "tied" ? PRIORITY.tied : PRIORITY.rest;
  return { priority: tier + SHAPE_RANK[shape], force: false };
}

/**
 * What a click on a node's hit target selects (B6): the node, or nothing when
 * it is already the selection. A double-click's second click (`detail` 2 or
 * more) changes nothing, so double-click centres without toggling.
 */
export function clickSelects(
  id: string,
  selected: string | null,
  detail: number,
): string | null | undefined {
  if (detail > 1) return undefined;
  return id === selected ? null : id;
}

/**
 * A text measurer in one font: the canvas's when the browser has one, else an
 * estimate (a bold character a little wider). Cached by text.
 */
function measurer(font: string): (s: string) => number {
  const perChar = font.startsWith("600") ? 7.4 : 6.8;
  let ctx: CanvasRenderingContext2D | null = null;
  try {
    ctx = document.createElement("canvas").getContext("2d");
  } catch {
    ctx = null;
  }
  if (ctx) ctx.font = font;
  const cache = new Map<string, number>();
  return (s) => {
    let w = cache.get(s);
    if (w === undefined) {
      const m = ctx?.measureText(s).width;
      w = typeof m === "number" && Number.isFinite(m) && m > 0 ? m : s.length * perChar;
      cache.set(s, w);
    }
    return w;
  };
}

let viewCount = 0;

export function mount(root: HTMLElement, json: unknown, options: StackOptions = {}): StackHandle {
  const model = mergeLayers(
    parseModel(json),
    options.merge === undefined ? DEFAULT_MERGE : options.merge,
  );
  const own = options.controls !== "host";
  const locale = options.locale ?? document.documentElement.lang ?? "en";
  const words = stringsFor(locale, options.strings);
  const uid = `mae-floors3d-${++viewCount}`;

  const view = h("div", "mae-floors3d");
  const stage = h("div", "mae-floors3d-stage");
  const canvas = h("canvas", "mae-floors3d-canvas");
  // The canvas takes focus for the camera's keys (B6), so it is named and described.
  canvas.tabIndex = 0;
  canvas.setAttribute("role", "application");
  canvas.setAttribute("aria-label", words.canvas);
  const hint = h("span", "mae-floors3d-hint", words.hint);
  hint.id = `${uid}-hint`;
  hint.hidden = true;
  canvas.setAttribute("aria-describedby", hint.id);
  // The renderer first: without WebGL it throws before anything is attached.
  const renderer = (options.renderer ?? createThreeRenderer)(canvas);

  const overlay = h("div", "mae-floors3d-overlay");
  overlay.setAttribute("role", "group");
  overlay.setAttribute("aria-label", words.elements);
  // Shift+Enter on an element does what double-click does (WCAG 2.1.1): open a
  // collapsed region, show a rack's devices, open a faceplate. A bucket's chip
  // opens on a keyboard press of its own (detail 0), so it takes a click.
  overlay.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || !e.shiftKey || e.altKey || e.ctrlKey || e.metaKey) return;
    const t = e.target as HTMLElement | null;
    if (!(t instanceof HTMLButtonElement) || !overlay.contains(t)) return;
    e.preventDefault();
    e.stopPropagation();
    if (t.dataset.role === "unplaced") t.click();
    else t.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  });
  const ties = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  ties.setAttribute("class", "mae-floors3d-ties");
  ties.setAttribute("aria-hidden", "true");
  stage.append(canvas, hint, ties, overlay);
  const controls = h("div", "mae-floors3d-controls");
  const focusPanel = h("div", "mae-floors3d-focus");
  focusPanel.hidden = true;
  // A device's faceplate (B12), between the stage and the focused floor's graph.
  const platePanel = h("div", "mae-floors3d-faceplate");
  platePanel.hidden = true;
  platePanel.setAttribute("role", "region");
  const plateHead = h("div", "mae-floors3d-faceplate-head");
  const plateTitle = h("h2", "mae-floors3d-faceplate-title");
  plateTitle.id = `${uid}-faceplate`;
  platePanel.setAttribute("aria-labelledby", plateTitle.id);
  const plateClose = h("button", "mae-floors3d-faceplate-close", "\u00d7");
  plateClose.type = "button";
  plateClose.setAttribute("aria-label", words.closeFaceplate);
  plateClose.title = words.closeFaceplate;
  plateHead.append(plateTitle, plateClose);
  const plateBody = h("div", "mae-floors3d-faceplate-body");
  platePanel.append(plateHead, plateBody);
  view.append(stage, platePanel, focusPanel);
  if (own) view.append(controls);
  root.append(view);

  // ---- state ------------------------------------------------------------------
  const trees = groupTree(model);
  const scene = sceneFor(model, trees);
  /** How high each region's block stands (Amendment 5), by floor and tree key: its label sits on it. */
  const blockHeight = new Map(
    regionBlocks(scene.regions).map((b) => [`${b.floor}\u0000${b.key}`, b.h]),
  );
  const bounds: Bounds = stackBounds(scene);
  let selected: string | null = null;
  let focused: string | null =
    options.focus !== undefined && model.floors.some((f) => f.id === options.focus)
      ? options.focus
      : null;
  let camera: StackCamera = clampCamera(options.camera, bounds);
  let highlighted = new Set<string>();
  /** The nodes on the path of the port picked in the view's faceplate panel. */
  let onPath = new Set<string>();
  let here: string[] = options.here ?? [];
  let hereOn = options.showHere ?? (own ? loadHere(true) : true);
  let paint: Paint = paintFor(model, trees, null, focused, options.filters);
  const byId = new Map(model.nodes.map((n) => [n.id, n]));
  const sceneNode = new Map<string, SceneNode>(scene.nodes.map((n) => [n.id, n]));
  /** The nodes with a faceplate (B12): a port table with a cell or a logical row. */
  const plated = new Set(
    model.nodes
      .filter((n) => {
        const f = faceplateOf(model, n.id);
        return f.grids.length > 0 || f.logical.length > 0;
      })
      .map((n) => n.id),
  );
  /** Where each id is drawn: its node, and the regions named after it (`collapsed`). */
  const appearances = new Map<string, Appearance[]>();
  for (const n of scene.nodes) appearances.set(n.id, [{ floor: n.floor }]);
  for (const x of scene.regions)
    appearances.set(x.id, [
      ...(appearances.get(x.id) ?? []),
      { floor: x.floor, key: x.key, role: x.role },
    ]);
  const floorById = new Map(scene.floors.map((f) => [f.id, f]));
  const measure = {
    node: measurer(LABEL_FONTS.node),
    region: measurer(LABEL_FONTS.region),
    kind: measurer(LABEL_FONTS.kind),
    layer: measurer(LABEL_FONTS.layer),
  };
  // Home keeps the floor labels' room clear at the left, up to a share of the
  // stage: each stands left of its slab's leftmost corner, and the lowest
  // slab's is the hull's (a); one that does not fit stands inside its rim.
  /** What Home frames: the focused floor's slab, else every slab (the stack's hull). */
  const framed = (): Bounds => {
    const f = focused === null ? undefined : floorById.get(focused);
    return f ? { ...bounds, hull: slabCorners(f) } : bounds;
  };
  const cameraView = (): CameraView => ({
    width: stage.clientWidth,
    height: stage.clientHeight,
    bounds: framed(),
    // the floors' labels are on their slabs: Home keeps no room beside the stack
    inset: { left: 0, right: 0, top: 0, bottom: 0 },
  });
  // Home, framed, once the stage has a size; until the reader moves the
  // camera, a resize (a host's panel opening) frames it again.
  let atHome = options.camera === undefined;
  if (stage.clientWidth > 0 && stage.clientHeight > 0)
    camera = clampCamera(options.camera, framed(), cameraView());
  /** Where a node or region stands: a solid's base, or a region's centre on its slab. */
  const standsAt = (id: string): P3 | undefined =>
    sceneNode.get(id)?.base ?? scene.regionEnds.get(id)?.base;

  // ---- semantic zoom (B11) -------------------------------------------------------
  // What the camera collapses to a count. The scene, links and counts drawn
  // follow it; the model, the selection and the paint's roles never change.
  let collapse: Collapse = NOTHING_COLLAPSED;
  let drawnScene: Scene = scene;
  const regionRect = new Map(scene.regions.map((r) => [`${r.floor}\u0000${r.key}`, r]));
  const dot = (a: P3, b: P3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  /** A node's hit target's centre in the world: half way up its solid, as layoutOverlay puts it. */
  const targetCentre = (id: string): P3 | undefined => {
    const n = sceneNode.get(id);
    if (!n) return undefined;
    const h = n.blocks ? BLOCK_HEIGHT : renderer.solidHeight(n.shape, n.scale);
    return [n.base[0], n.base[1] + h / 2, n.base[2]];
  };
  /** The collapse rule's clearance in px (B11; `collapseClearance`, B13). */
  const DEFAULT_CLEARANCE = 0.5;
  const clearanceOf = (k: unknown) =>
    (typeof k === "number" && Number.isFinite(k) && k > 0 ? k : DEFAULT_CLEARANCE) * HIT + SNAP_PX;
  let clear = clearanceOf(options.collapseClearance);
  /** The rooms folded at Home and further out: `foldAlike` leaves or more of one kind (none by default). */
  const alike = options.foldAlike;
  const crowded =
    typeof alike === "number" && Number.isInteger(alike) && alike > 0
      ? crowdedRegions(trees, (id) => byId.get(id)?.kind, alike)
      : new Set<string>();
  /**
   * What a camera at `zoom` collapses: what is too small to click with
   * `collapseSmall`, and at Home's zoom or below the crowded rooms
   * (`foldAlike`); nothing before the stage has a size.
   *
   * Sizes are measured at the camera's yaw but never at a tilt past Home's:
   * tilting toward side-on squashes a slab's depth toward nothing, and
   * measured there every floor folded to its chips at any zoom (seen on the
   * real map). Toward top-down, sizes only grow, so less folds.
   */
  const collapseAt = (zoom: number): Collapse => {
    const v = cameraView();
    const small = options.collapseSmall === true;
    if ((!small && crowded.size === 0) || v.width <= 0 || v.height <= 0) return NOTHING_COLLAPSED;
    const home = homeCamera(bounds, v).zoom;
    const k = pixelsPerUnit(zoom, v);
    const measured = { ...camera, tilt: Math.min(camera.tilt, HOME_ANGLES.tilt) };
    const { right, up } = cameraPose(measured, bounds);
    return collapseFloors(
      trees,
      (f, key) => regionRect.get(`${f}\u0000${key}`),
      (p) => ({ x: k * dot(p, right), y: -k * dot(p, up) }),
      // without collapseSmall, no size is too small: only the crowded fold
      small ? HIT : 0,
      targetCentre,
      small ? clear : 0,
      crowded.size > 0 && zoom <= home * (1 + 1e-9) ? crowded : undefined,
    );
  };
  /** The zoom from `from` up at which `folded` no longer holds; undefined if it does not now. */
  const zoomUntilOpen = (folded: (c: Collapse) => boolean, from: number): number | undefined => {
    if (!folded(collapseAt(from))) return undefined;
    // zooming in only ever shows more (a test holds it), so the first open step is the least
    let z = from;
    while (z < zoomMax(bounds) && folded(collapseAt(z)))
      z = Math.min(zoomMax(bounds), z * OPEN_STEP);
    return z;
  };
  const floorOf = (id: string) => sceneNode.get(id)?.floor ?? scene.regionEnds.get(id)?.floor;
  /** The paint as drawn: links re-ended at the collapsed regions. */
  const drawnPaint = (): Paint =>
    collapse.regions.size === 0
      ? paint
      : { ...paint, links: collapsedLinks(paint.links, collapse, floorOf) };
  /** Where an element is drawn: its own place, or the centre of the region hiding it. */
  const endOf = (id: string): P3 | undefined => {
    const end = collapse.hidden.get(id);
    return end !== undefined ? drawnScene.regionEnds.get(end)?.base : standsAt(id);
  };

  // ---- theme --------------------------------------------------------------------
  const readTheme = (): StackTheme => {
    const cs = getComputedStyle(view);
    const out = {} as StackTheme;
    for (const [k, [name, fallback]] of Object.entries(THEME_VARS) as [
      keyof StackTheme,
      [string, string],
    ][]) {
      out[k] = cs.getPropertyValue(name).trim() || fallback;
    }
    return out;
  };
  const applyTheme = (vars?: Record<string, string>) => {
    for (const [k, v] of Object.entries(vars ?? {})) view.style.setProperty(k, v);
    const t = readTheme();
    renderer.setTheme(t);
    for (const [k, v] of Object.entries(
      quartzVarsFrom({
        "--floors-background": t.background,
        "--floors-ink": t.ink,
        "--floors-accent": t.accent,
        "--floors-neighbour": t.neighbour,
      }),
    ))
      focusPanel.style.setProperty(k, v);
  };

  // ---- the overlay ----------------------------------------------------------------
  // One hit target per drawn node, whatever the selection (B6: hiding untied
  // nodes' targets made the first click on another node fall through to the
  // canvas and clear). A label per node, cut to its measured width.
  const buttons = new Map<string, HTMLButtonElement>();
  const labels = new Map<string, HTMLElement>();
  // an item in a rack conflict says so, with the contested Us (B9)
  const contested = new Map<string, string[]>();
  for (const c of model.position_conflicts)
    for (const id of c.claims) contested.set(id, [...(contested.get(id) ?? []), formatU(c.u)]);
  for (const sn of scene.nodes) {
    const n = byId.get(sn.id)!;
    const b = h("button", "mae-floors3d-node");
    b.type = "button";
    b.dataset.id = n.id;
    b.dataset.floor = sn.floor;
    const clash = contested.get(n.id);
    const name = clash ? `${nameOf(n)} (${words.conflict}: ${clash.join(", ")})` : nameOf(n);
    if (clash) b.dataset.conflict = "true";
    // a rack item's target is its block on screen, set per frame (blockHit)
    if (sn.blocks) b.dataset.block = "true";
    b.setAttribute("aria-label", name);
    b.title = plated.has(n.id) ? `${name} (${words.showFaceplate})` : name;
    if (plated.has(n.id)) b.setAttribute("aria-description", words.showFaceplate);
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      const next = clickSelects(n.id, selected, e.detail);
      if (next !== undefined) handle.select(next);
    });
    b.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      handle.centreOn(n.id);
    });
    buttons.set(n.id, b);
    const l = h("span", "mae-floors3d-label", nameOf(n));
    l.setAttribute("aria-hidden", "true");
    labels.set(n.id, l);
    overlay.append(b, l);
  }
  // A region's label is its hit target: it selects the region's node (a
  // group's parent). An unplaced bucket names a kind, so it is text only.
  const regionLabels = new Map<string, HTMLElement>();
  // An unplaced bucket collapsed to a count (B11) is a chip that opens it: its
  // label is text, and there is nothing to select. The chip takes the label's
  // place in the overlay while the bucket is collapsed, so one element stands
  // for a region at a time and a host re-finds it by its floor and region.
  const kindChips = new Map<string, HTMLButtonElement>();
  for (const r of scene.regions) {
    const selectable = r.role !== "unplaced";
    const e = selectable
      ? h("button", "mae-floors3d-region", r.label)
      : h("span", "mae-floors3d-region", r.label);
    // Two plain attributes, never one joined by a separator: a selector
    // re-finds the label by them (an accessibility tool, a test). The NUL
    // joins them only in the map key below.
    e.dataset.region = r.key;
    e.dataset.id = r.id;
    e.dataset.role = r.role;
    e.dataset.floor = r.floor;
    e.title = r.label;
    if (e instanceof HTMLButtonElement) {
      e.type = "button";
      e.setAttribute("aria-label", r.label);
      // A pointer's click on the label or chip takes a node drawn under it: it
      // may lie over a node (only its centre is kept clear, Amendment 5), and
      // what is seen there is the node. The keyboard's (detail 0) takes the region.
      const under = (ev: MouseEvent) => {
        if (ev.detail === 0) return r.id;
        const hit = pickAt(ev);
        return hit?.on === "node" ? hit.id : r.id;
      };
      e.addEventListener("click", (ev) => {
        ev.stopPropagation();
        const next = clickSelects(under(ev), selected, ev.detail);
        if (next !== undefined) handle.select(next);
      });
      e.addEventListener("dblclick", (ev) => {
        ev.stopPropagation();
        // collapsed, it opens where it stands (a group's parent is elsewhere)
        if (collapse.regions.has(collapsedEnd(r.floor, r.key))) openRegion(r);
        else handle.centreOn(under(ev));
      });
    } else {
      e.setAttribute("aria-hidden", "true");
      const chip = h("button", "mae-floors3d-region");
      chip.type = "button";
      chip.dataset.region = r.key;
      chip.dataset.id = r.id;
      chip.dataset.role = r.role;
      chip.dataset.floor = r.floor;
      chip.hidden = true;
      // a double click's second click, or the keyboard's (detail 0), opens it
      chip.addEventListener("click", (ev) => {
        ev.stopPropagation();
        if (ev.detail !== 1) openRegion(r);
      });
      kindChips.set(`${r.floor}\u0000${r.key}`, chip);
    }
    regionLabels.set(`${r.floor}\u0000${r.key}`, e);
    overlay.append(e);
  }
  /** Centre on a region where it stands and zoom in until it is not collapsed (B11). */
  function openRegion(r: SceneRegion): void {
    const f = floorById.get(r.floor);
    if (!f) return;
    const end = collapsedEnd(r.floor, r.key);
    const inner = `${r.floor}\u0000${r.key}`;
    const zoom = zoomUntilOpen((c) => c.regions.has(end) || c.hidden.has(inner), camera.zoom);
    const [cx, cz] = rectCentre(r);
    const point: P3 = [cx, slabTop(f.y), cz];
    gesture({ kind: "centre", point, ...(zoom !== undefined ? { zoom } : {}) }, true);
  }
  // A link's count (B10): ×N at the middle of its curve, for a link standing
  // for two or more port links. Decoration: the links are listed on selection.
  // Rebuilt from the links drawn when what is collapsed changes (B11).
  let counts: CountLabel[] = [];
  const countEls = new Map<string, HTMLElement>();
  const countSlot = document.createComment("counts");
  overlay.append(countSlot);
  const buildCounts = () => {
    for (const e of countEls.values()) e.remove();
    countEls.clear();
    counts = countLabels(drawnPaint().links, placeInstances(drawnScene).ends);
    for (const c of counts) {
      const e = h("span", "mae-floors3d-count", c.text);
      e.setAttribute("aria-hidden", "true");
      countEls.set(c.key, e);
      overlay.insertBefore(e, countSlot);
    }
  };
  buildCounts();
  // A layer label per floor, on its slab's front edge: it focuses that floor.
  const layerLabels = new Map<string, HTMLButtonElement>();
  for (const f of scene.floors) {
    const b = h("button", "mae-floors3d-layer", f.label);
    b.type = "button";
    b.dataset.floor = f.id;
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      handle.focus(focused === f.id ? null : f.id);
    });
    layerLabels.set(f.id, b);
    overlay.append(b);
  }
  const pin = createHere(overlay, locale);

  const visible = (id: string, floor: string) => {
    const role = paint.roles.get(id);
    if (role === "filtered") return false;
    if (role === "selected" || role === "tied") return true;
    return focused === null || floor === focused;
  };

  const place = (e: HTMLElement, x: number, y: number) => {
    e.style.setProperty("left", `${x}px`);
    e.style.setProperty("top", `${y}px`);
  };

  /** Each rack's items drawn as blocks, on every floor (B9). */
  const rackItems = new Map<string, string[]>();
  const collectRacks = (r: TreeRegion) => {
    if (r.elevation) {
      const ids = rackItems.get(r.id) ?? [];
      for (const row of r.elevation.rows)
        if (row.kind === "item") ids.push(row.id);
        else if (row.kind === "shelf") ids.push(...row.ids);
      rackItems.set(r.id, ids);
    }
    r.children.forEach(collectRacks);
  };
  for (const t of trees) t.regions.forEach(collectRacks);

  /** The thinnest of a rack's items on screen now, in px; Infinity for no rack or no items. */
  function thinnest(rackId: string): number {
    let min = Number.POSITIVE_INFINITY;
    for (const id of rackItems.get(rackId) ?? []) {
      const sn = sceneNode.get(id);
      if (!sn?.blocks) continue;
      min = Math.min(min, blockHit(sn)?.thickness ?? 0);
    }
    return min;
  }

  /**
   * Where a rack's devices are drawn: the middle of its items on the floor of
   * the thinnest. Since the stack view a rack's items stand in its group on
   * their own floor (a switch on Network), not in its region on Physical, so
   * centring on the rack's region would zoom in on neither. Undefined for a
   * rack with no drawn items, or no rack.
   */
  function itemsCentre(rackId: string): P3 | undefined {
    const drawn = (rackItems.get(rackId) ?? [])
      .map((id) => sceneNode.get(id))
      .filter((sn): sn is SceneNode => sn?.blocks !== undefined);
    let thin: SceneNode | undefined;
    let min = Number.POSITIVE_INFINITY;
    for (const sn of drawn) {
      const t = blockHit(sn)?.thickness ?? 0;
      if (thin === undefined || t < min) [thin, min] = [sn, t];
    }
    if (thin === undefined) return undefined;
    const on = drawn.filter((sn) => sn.floor === thin.floor);
    const xs = on.map((sn) => sn.base[0]);
    const zs = on.map((sn) => sn.base[2]);
    const mid = (v: number[]) => (Math.min(...v) + Math.max(...v)) / 2;
    return [mid(xs), thin.base[1], mid(zs)];
  }

  /**
   * A rack item's target (B9): its top block's top face on screen, the part
   * a reader sees, so it never covers a neighbour's (hit-box.ts).
   */
  function blockHit(sn: SceneNode): Parallelogram | null {
    const [cx, , cz] = sn.base;
    const y = sn.base[1] + BLOCK_HEIGHT;
    const b0 = sn.blocks![0]!;
    const c = renderer.project([cx, y, cz]);
    const a = renderer.project([cx, y, cz + b0.d / 2]);
    const b = renderer.project([cx + b0.w / 2, y, cz]);
    if (!c || !a || !b) return null;
    return parallelogram({ x: a.x - c.x, y: a.y - c.y }, { x: b.x - c.x, y: b.y - c.y });
  }

  /** A rack's label says what double-click does while its devices are too small to click. */
  function rackHint(e: HTMLButtonElement, rackId: string, label: string): void {
    const thin = thinnest(rackId) < MIN_BLOCK_HIT;
    e.dataset.thin = String(thin);
    e.title = thin ? `${label} (${words.showDevices})` : label;
    if (thin) e.setAttribute("aria-description", words.showDevices);
    else if (plated.has(rackId) && e.classList.contains("mae-floors3d-node")) {
      e.title = `${label} (${words.showFaceplate})`;
      e.setAttribute("aria-description", words.showFaceplate);
    } else e.removeAttribute("aria-description");
  }

  function layoutOverlay(): void {
    const w = stage.clientWidth;
    const hgt = stage.clientHeight;
    const scale = pixelsPerUnit(camera.zoom, cameraView());
    const candidates: LabelCandidate[] = [];
    /**
     * Where each label goes; a region's runs along its block's edge, turned
     * by `angle`, at its own place or one of `alts` (the label pass says which).
     */
    type At = { x: number; y: number; angle?: number | undefined };
    const where = new Map<
      string,
      { e: HTMLElement; x: number; y: number; angle?: number; alts?: At[] }
    >();
    /** Each visible node's hit target: its centre and half sizes. */
    const targets = new Map<string, { x: number; y: number; hx: number; hy: number }>();

    // one way for every region's and floor's label this frame (edge-label.ts)
    const [ox, oy, oz] = bounds.centre;
    const axis = labelAxis(
      (
        [
          [0, 0],
          [1, 0],
          [1, 1],
          [0, 1],
        ] as const
      ).map(([x, z]) => renderer.project([ox + x, oy, oz + z])),
    );

    // Floor labels: written on the slab, along its front edge from the left
    // end, as a region's is on its block (Amendment 5). Set beside the stack
    // and moved apart, they drifted away from the slab they name ("way
    // detached", the owner, 2026-12-07).
    for (const f of scene.floors) {
      const b = layerLabels.get(f.id)!;
      b.dataset.focused = String(focused === f.id);
      const top = slabTop(f.y);
      const edge =
        axis === undefined
          ? undefined
          : edgeAlong(
              (
                [
                  [-f.width / 2, -f.depth / 2],
                  [f.width / 2, -f.depth / 2],
                  [f.width / 2, f.depth / 2],
                  [-f.width / 2, f.depth / 2],
                ] as const
              ).map(([x, z]) => renderer.project([x, top, z])),
              axis,
            );
      if (!edge) {
        b.hidden = true;
        continue;
      }
      const lw = LABEL_WIDTH.layer(measure.layer(f.label));
      const [cos, sin] = [Math.cos(edge.angle), Math.sin(edge.angle)];
      // On the front edge, never over a node's target: inside the rim (its
      // bottom LAYER_EDGE_GAP above the edge) at the left end, then the
      // right, then hanging from the edge (its top on it) at either end.
      const at = (inside: boolean, end: boolean) => {
        const up = inside ? LABEL_H + LAYER_EDGE_GAP : 0;
        const from = end
          ? Math.max(LAYER_EDGE_INSET, edge.length - LAYER_EDGE_INSET - lw)
          : LAYER_EDGE_INSET;
        const x = edge.x + from * cos + up * sin;
        const y = edge.y + from * sin - up * cos;
        return { x, y, angle: edge.angle, box: turnedBox(x, y, lw, LABEL_H, edge.angle) };
      };
      const [own, ...alts] = [at(true, false), at(true, true), at(false, false), at(false, true)];
      b.dataset.side = "edge";
      const id = `layer\u0000${f.id}`;
      candidates.push({
        id,
        ...own!.box,
        priority: PRIORITY.layer,
        clickable: true,
        // a floor's name is never lost (Amendment 4): over a target if it must
        keep: true,
        alts: alts.map((a) => a.box),
      });
      where.set(id, {
        e: b,
        x: own!.x,
        y: own!.y,
        angle: edge.angle,
        alts: alts.map(({ x, y, angle }) => ({ x, y, angle })),
      });
    }

    // region labels: inside the region's header, cut to its width; a region
    // collapsed to a count (B11) is one target at its centre, "Label · N",
    // lit by what it hides
    const lit = litCollapsed(collapse, paint.roles);
    for (const r of scene.regions) {
      const key = `${r.floor}\u0000${r.key}`;
      const label = regionLabels.get(key)!;
      const chip = kindChips.get(key);
      const folded = collapse.regions.get(collapsedEnd(r.floor, r.key));
      const e = folded && chip ? chip : label;
      const other = e === label ? chip : label;
      if (other?.isConnected) other.replaceWith(e);
      // the state first, kept current while hidden: a host reads it. A region
      // hidden inside a collapsed one is never itself collapsed (stack-collapse
      // pins it), so it is neither a chip nor lit.
      const inside = collapse.hidden.has(key);
      const glow = folded && lit.get(folded.end);
      const role = paint.roles.get(r.id);
      e.dataset.selected = String(role === "selected");
      e.dataset.collapsed = String(folded !== undefined);
      if (glow) e.dataset.lit = glow;
      else delete e.dataset.lit;
      if (inside) {
        e.hidden = true;
        continue;
      }
      const rank = regionPriority(role === "selected", glow || undefined, folded !== undefined);
      if (folded) {
        const said = `${r.label} \u00b7 ${folded.count}`;
        e.title = `${said} (${words.showMembers})`;
        e.setAttribute("aria-label", said);
        e.setAttribute("aria-description", words.showMembers);
      } else if (e instanceof HTMLButtonElement) {
        e.title = r.label;
        e.setAttribute("aria-label", r.label);
        e.removeAttribute("aria-description");
        if (rackItems.has(r.id)) rackHint(e, r.id, r.label);
      }
      const f = floorById.get(r.floor);
      const top = f && slabTop(f.y) + (blockHeight.get(key) ?? 0);
      const seen = f && (focused === null || r.floor === focused || role === "selected" || glow);
      // collapsed: one target at the region's centre; open: written along the
      // front edge of its block's top, inside it (Amendment 5)
      const p =
        seen && folded ? renderer.project([rectCentre(r)[0], top!, rectCentre(r)[1]]) : null;
      const edge =
        seen && !folded && axis !== undefined
          ? edgeAlong(
              (
                [
                  [r.x, r.z],
                  [r.x + r.w, r.z],
                  [r.x + r.w, r.z + r.d],
                  [r.x, r.z + r.d],
                ] as const
              ).map(([x, z]) => renderer.project([x, top!, z])),
              axis,
            )
          : undefined;
      if (!p && !edge) {
        e.hidden = true;
        continue;
      }
      const room = edge
        ? Math.max(LABEL_MIN_W, edge.length - 2 * EDGE_INSET)
        : Math.max(LABEL_MIN_W, (r.w - 2 * REGION_PADDING) * scale);
      const m = e === label && r.role === "unplaced" ? measure.kind : measure.region;
      const tail = folded ? ` \u00b7 ${folded.count}` : "";
      const cut = cutLabel(r.label, room - 2 * LABEL_PAD - m(tail), m);
      e.textContent = cut.shown + tail;
      const lw = LABEL_WIDTH.region(m(cut.shown + tail));
      const id = `region\u0000${key}`;
      let x: number, y: number, angle: number | undefined;
      let bx: { x: number; y: number; w: number; h: number };
      const alts: (At & { box: { x: number; y: number; w: number; h: number } })[] = [];
      if (edge) {
        // along the one edge, at one angle: EDGE_INSET in from its left end,
        // inside the block (its bottom on the edge), then at its right end,
        // then the same two outside it (its top on the edge). Never the other
        // edge: a label that moved there ran at another angle than its
        // neighbours' ("haphazard", the owner, 2026-12-07).
        const along = (e: EdgeAnchor, inside: boolean, end: boolean) => {
          const [cos, sin] = [Math.cos(e.angle), Math.sin(e.angle)];
          const up = inside ? LABEL_H : 0;
          const from = end ? Math.max(EDGE_INSET, e.length - EDGE_INSET - lw) : EDGE_INSET;
          const at = {
            x: e.x + from * cos + up * sin,
            y: e.y + from * sin - up * cos,
            angle: e.angle,
          };
          return { ...at, box: turnedBox(at.x, at.y, lw, LABEL_H, e.angle) };
        };
        const tries = [
          along(edge, true, false),
          along(edge, true, true),
          along(edge, false, false),
          along(edge, false, true),
        ];
        const own = tries[0]!;
        ({ x, y, angle } = own);
        bx = own.box;
        alts.push(...tries.slice(1));
      } else {
        x = p!.x - lw / 2;
        y = p!.y - LABEL_H / 2;
        bx = { x, y, w: lw, h: LABEL_H };
      }
      candidates.push({
        id,
        ...bx,
        ...(alts.length > 0 ? { alts: alts.map((a) => a.box) } : {}),
        ...rank,
        // a region's label is a button drawn under the nodes' targets: they
        // keep their clicks where it overlaps them, and its centre is kept
        // clear so a click there is the region's. Kept off the targets
        // wholly, a dense floor's regions lost every label (the real map's
        // physical floor, 2026-12-07: 0 of 9 shown at Home).
        clickable: e instanceof HTMLButtonElement ? ("centre" as const) : false,
      });
      where.set(
        id,
        angle === undefined
          ? { e, x, y }
          : { e, x, y, angle, alts: alts.map(({ x, y, angle }) => ({ x, y, angle })) },
      );
    }

    // node hit targets and labels
    const nodeRoom = Math.max(LABEL_MIN_W, LEAF_PITCH * scale);
    for (const sn of scene.nodes) {
      const b = buttons.get(sn.id)!;
      const l = labels.get(sn.id)!;
      // the state first, kept current while hidden: a host reads it
      const role = paint.roles.get(sn.id) ?? "rest";
      b.dataset.selected = String(role === "selected");
      b.dataset.tied = String(role === "tied");
      // faded by the selection or out of focus: its name fades with its solid
      l.dataset.faded = String(role === "faded");
      b.dataset.highlighted = String(highlighted.has(sn.id) || onPath.has(sn.id));
      if (collapse.hidden.has(sn.id)) {
        b.hidden = true;
        l.hidden = true;
        continue;
      }
      const height = sn.blocks ? BLOCK_HEIGHT : renderer.solidHeight(sn.shape, sn.scale);
      const base = visible(sn.id, sn.floor) ? renderer.project(sn.base) : null;
      const tip = base && renderer.project([sn.base[0], sn.base[1] + height, sn.base[2]]);
      if (!base || !tip) {
        b.hidden = true;
        l.hidden = true;
        continue;
      }
      b.hidden = false;
      const cx = (base.x + tip.x) / 2;
      const cy = (base.y + tip.y) / 2;
      if (sn.blocks) {
        // too thin to click apart from its neighbours: keyboard only (hit-box.ts)
        const block = blockHit(sn);
        const thin = !block || block.thickness < MIN_BLOCK_HIT;
        b.dataset.thin = String(thin);
        if (block) b.style.setProperty("transform", block.transform);
        // on its top face, the part a reader sees (hit-box.ts)
        place(b, tip.x, tip.y);
        if (block && !thin) targets.set(sn.id, { x: tip.x, y: tip.y, hx: block.hx, hy: block.hy });
      } else {
        place(b, cx - HIT / 2, cy - HIT / 2);
        targets.set(sn.id, { x: cx, y: cy, hx: HIT / 2, hy: HIT / 2 });
      }
      const full = nameOf(byId.get(sn.id)!);
      const cut = cutLabel(full, nodeRoom - 2 * LABEL_PAD, measure.node);
      l.textContent = cut.shown;
      const lw = measure.node(cut.shown) + 2 * LABEL_PAD;
      const x = tip.x - lw / 2;
      const y = tip.y - LABEL_H - 4;
      candidates.push({
        id: sn.id,
        x,
        y,
        w: lw,
        h: LABEL_H,
        ...nodePriority(role, sn.shape),
      });
      where.set(sn.id, { e: l, x, y });
    }

    // link counts (B10): shown while both ends are, below every name
    for (const c of counts) {
      const e = countEls.get(c.key)!;
      const shown = [c.from, c.to].every((id) => {
        const f = sceneNode.get(id)?.floor ?? drawnScene.regionEnds.get(id)?.floor;
        return f !== undefined && visible(id, f);
      });
      const p = shown ? renderer.project(c.at) : null;
      if (!p) {
        e.hidden = true;
        continue;
      }
      const lw = measure.node(c.text) + 2 * LABEL_PAD;
      const id = `count\u0000${c.key}`;
      const [x, y] = [p.x - lw / 2, p.y - LABEL_H / 2];
      candidates.push({ id, x, y, w: lw, h: LABEL_H, priority: PRIORITY.count });
      where.set(id, { e, x, y });
    }
    const hitBoxes = [...targets].map(([id, t]) => ({
      id,
      x: t.x - t.hx,
      y: t.y - t.hy,
      w: 2 * t.hx,
      h: 2 * t.hy,
    }));
    const placed = placeLabels(candidates, w, hgt, hitBoxes);
    const shown = new Map(placed.map((p) => [p.id, p.at]));
    for (const c of candidates) {
      const w0 = where.get(c.id)!;
      w0.e.hidden = !shown.has(c.id);
      if (w0.e.hidden) continue;
      const k = shown.get(c.id);
      const at: At = k === undefined ? w0 : (w0.alts?.[k - 1] ?? w0);
      place(w0.e, at.x, at.y);
      if (at.angle) w0.e.style.setProperty("transform", `rotate(${at.angle}rad)`);
      else w0.e.style.removeProperty("transform");
    }

    // «Estás aquí»: a pin per here element, clear of the labels and hit targets.
    if (hereOn && here.length) {
      const pins = here
        .map((id) => {
          const end = endOf(id);
          const p = end && renderer.project(end);
          return p ? { x: p.x, y: p.y, r: HIT / 2 + 4, title: byId.get(id)?.label ?? id } : null;
        })
        .filter((t): t is NonNullable<typeof t> => t !== null);
      const obstacles = [
        ...placed.map((p) => ({ x: p.x, y: p.y, w: p.w, h: p.h })),
        // every hit target but the pinned elements' own (their ring covers them)
        ...hitBoxes.filter((t) => !here.includes(t.id)),
      ];
      pin.update(pins, obstacles, { w, h: hgt });
    } else pin.hide();
    drawDocumentTies(w, hgt);
  }

  /** A selected document's tie lines run from the host's list entry to each tied element. */
  function drawDocumentTies(w: number, hgt: number): void {
    while (ties.firstChild) ties.firstChild.remove();
    ties.setAttribute("viewBox", `0 0 ${w} ${hgt}`);
    if (selected === null || byId.has(selected) || !options.anchorFor) return;
    const r = options.anchorFor(selected);
    if (!r) return;
    const o = stage.getBoundingClientRect();
    for (const [id, role] of paint.roles) {
      if (role !== "tied") continue;
      const end = endOf(id);
      const p = end && renderer.project(end);
      if (!p) continue;
      const x1 = Math.min(Math.max(p.x, r.left - o.left), r.right - o.left);
      const y1 = Math.min(Math.max(p.y, r.top - o.top), r.bottom - o.top);
      const line = document.createElementNS("http://www.w3.org/2000/svg", "line");
      line.setAttribute("class", "mae-floors3d-tie");
      line.setAttribute("x1", String(x1));
      line.setAttribute("y1", String(y1));
      line.setAttribute("x2", String(p.x));
      line.setAttribute("y2", String(p.y));
      ties.append(line);
    }
  }

  let frame = 0;
  // After destroy() the handle is inert: no frame is queued against the
  // disposed renderer or the removed DOM, and destroy itself runs once.
  let dead = false;
  /** Follow the camera (B11): rebuild what is drawn when what collapses changes. */
  const recollapse = () => {
    const next = collapseAt(camera.zoom);
    if (sameCollapse(next, collapse)) return;
    collapse = next;
    drawnScene = collapsedScene(scene, collapse);
    renderer.setScene(drawnScene);
    renderer.paint(drawnPaint());
    buildCounts();
  };
  const draw = () => {
    frame = 0;
    if (dead) return;
    recollapse();
    const fading = renderer.render() === true;
    layoutOverlay();
    if (fading) schedule();
  };
  const schedule = () => {
    if (!dead && frame === 0) frame = requestAnimationFrame(draw);
  };
  const repaint = () => {
    paint = paintFor(model, trees, selected, focused, options.filters);
    renderer.paint(drawnPaint());
    view.dataset.selected = selected ?? "";
    schedule();
  };
  const resize = () => {
    renderer.resize(stage.clientWidth, stage.clientHeight);
    if (atHome && stage.clientWidth > 0 && stage.clientHeight > 0) {
      camera = homeCamera(framed(), cameraView());
      renderer.setCamera(camera);
    }
    schedule();
  };

  // ---- the camera ------------------------------------------------------------------
  /** Apply a camera; `settled` tells the host (a drag's moves do not, its end does). */
  const useCamera = (next: StackCamera, settled: boolean) => {
    if (dead) return;
    atHome = false;
    camera = next;
    renderer.setCamera(camera);
    if (settled) options.onCamera?.({ ...camera, target: [...camera.target] });
    schedule();
  };
  const gesture = (g: Gesture, settled: boolean): boolean => {
    const next = step(camera, g, cameraView());
    if (next === camera) return false;
    useCamera(next, settled);
    atHome = g.kind === "reset" || (g.kind === "key" && g.key === "Home");
    return true;
  };

  // ---- the focused floor: the graph view -------------------------------------------
  let graph: ReturnType<typeof mountFocusedFloor> | null = null;
  const openFocus = () => {
    graph?.destroy();
    graph = null;
    const body = focusPanel.querySelector(".mae-floors3d-graph");
    body?.remove();
    const panel = focused !== null && options.focusGraph !== undefined;
    focusPanel.hidden = !panel;
    view.classList.toggle("is-focusing", panel);
    if (!panel || focused === null || !options.focusGraph) return;
    const title =
      focusPanel.querySelector(".mae-floors3d-focus-title") ??
      focusPanel.appendChild(h("h2", "mae-floors3d-focus-title"));
    title.textContent = model.floors.find((f) => f.id === focused)?.label ?? focused;
    const g = h("div", "mae-floors3d-graph");
    focusPanel.append(g);
    graph = mountFocusedFloor(g, model, focused, {
      graph: options.focusGraph,
      selected,
      locale,
      onSelect: (id) => handle.select(id),
    });
  };

  // ---- a device's faceplate (B12) -------------------------------------------------
  const plateMode = options.faceplate === "host" ? "host" : "own";
  let plateOf: string | null = null;
  let plate: FaceplateHandle | null = null;
  const hasFaceplate = (id: string) => plated.has(id);
  /** The path's nodes, lit in the view: its ports' devices and its panels. */
  const lightPath = (pick: FaceplatePick | null) => {
    onPath = new Set(
      (pick?.path ?? []).map((s) => ("node" in s ? s.node : s.panel)).filter((n) => byId.has(n)),
    );
    schedule();
  };
  const closePlate = () => {
    // focus left in a panel about to empty and hide goes back to the canvas
    const inside = platePanel.contains(document.activeElement);
    plate?.destroy();
    plate = null;
    platePanel.hidden = true;
    view.classList.remove("is-faceplate");
    if (inside) canvas.focus();
  };
  const openPlate = (id: string | null) => {
    const next = id !== null && byId.has(id) && hasFaceplate(id) ? id : null;
    if (next === plateOf) return;
    plateOf = next;
    onPath = new Set();
    if (plateMode === "own") {
      closePlate();
      if (next !== null) {
        plateTitle.textContent = nameOf(byId.get(next)!);
        plate = renderFaceplate(plateBody, model, next, {
          locale,
          ...(options.faceplateStrings ? { strings: options.faceplateStrings } : {}),
          onPick: lightPath,
        });
        platePanel.hidden = false;
        view.classList.add("is-faceplate");
      }
      resize();
    }
    schedule();
    options.onFaceplate?.(plateOf);
  };
  plateClose.addEventListener("click", () => openPlate(null));

  // ---- input (B6) --------------------------------------------------------------------
  // A press that moves further than DRAG_SLOP is a drag, and the click the
  // browser fires on release must not then clear the selection. Two pointers
  // pinch: their distance zooms about their midpoint, its movement pans.
  const pointers = new Map<number, { x: number; y: number }>();
  let drag: {
    mode: "orbit" | "pan" | "zoom";
    x0: number;
    y0: number;
    x: number;
    y: number;
    moved: boolean;
  } | null = null;
  let dragged = false;
  const local = (x: number, y: number) => {
    const r = canvas.getBoundingClientRect();
    return { x: x - r.left, y: y - r.top };
  };
  const pinchOf = () => {
    const [a, b] = [...pointers.values()] as [{ x: number; y: number }, { x: number; y: number }];
    return { d: Math.hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
  };
  canvas.addEventListener("pointerdown", (e) => {
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    dragged = false;
    canvas.setPointerCapture?.(e.pointerId);
    if (pointers.size === 1) {
      const mode =
        e.pointerType === "touch"
          ? "orbit"
          : dragMode(e.button, {
              shift: e.shiftKey,
              ctrl: e.ctrlKey,
            });
      drag = mode
        ? { mode, x0: e.clientX, y0: e.clientY, x: e.clientX, y: e.clientY, moved: false }
        : null;
    } else {
      // a second finger: the one-finger orbit stops, the pinch starts
      drag = null;
      dragged = true;
    }
  });
  canvas.addEventListener("pointermove", (e) => {
    const was = pointers.get(e.pointerId);
    if (!was) return;
    if (pointers.size === 2) {
      const before = pinchOf();
      pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
      const after = pinchOf();
      const at = local(after.x, after.y);
      gesture(
        {
          kind: "pinch",
          scale: before.d > 0 ? after.d / before.d : 1,
          x: at.x,
          y: at.y,
          dx: after.x - before.x,
          dy: after.y - before.y,
        },
        false,
      );
      return;
    }
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (!drag) return;
    if (!drag.moved && isDrag(e.clientX - drag.x0, e.clientY - drag.y0)) drag.moved = true;
    if (!drag.moved) return;
    dragged = true;
    const dx = e.clientX - drag.x;
    const dy = e.clientY - drag.y;
    drag.x = e.clientX;
    drag.y = e.clientY;
    if (drag.mode === "orbit") gesture({ kind: "orbit", dx, dy }, false);
    else if (drag.mode === "pan") gesture({ kind: "pan", dx, dy }, false);
    else gesture({ kind: "drag-zoom", dy }, false);
  });
  const endPointer = (e: PointerEvent) => {
    if (!pointers.delete(e.pointerId)) return;
    if (pointers.size === 0) {
      if (dragged) useCamera(camera, true);
      drag = null;
    }
  };
  canvas.addEventListener("pointerup", endPointer);
  canvas.addEventListener("pointercancel", endPointer);
  canvas.addEventListener("contextmenu", (e) => e.preventDefault());
  // A click picks what is drawn under it (Amendment 5): a solid, a rack item
  // or a region's block, at any yaw and tilt, with a floor in focus asking
  // that floor only. The nodes' DOM targets stay for the keyboard.
  const pickAt = (e: MouseEvent) => {
    const at = local(e.clientX, e.clientY);
    return renderer.pick(at.x, at.y);
  };
  canvas.addEventListener("click", (e) => {
    if (dragged) {
      dragged = false;
      return;
    }
    const id = pickAt(e)?.id ?? null;
    if (id === null) return handle.select(null);
    const next = clickSelects(id, selected, e.detail);
    if (next !== undefined) handle.select(next);
  });
  canvas.addEventListener("dblclick", (e) => {
    const id = pickAt(e)?.id;
    if (id !== undefined) handle.centreOn(id);
  });
  // the pointer says what a click would take: at most one pick a frame
  let hoverAt: MouseEvent | null = null;
  canvas.addEventListener("pointermove", (e) => {
    if (pointers.size > 0 || hoverAt !== null) {
      hoverAt = pointers.size > 0 ? null : e;
      return;
    }
    hoverAt = e;
    requestAnimationFrame(() => {
      const ev = hoverAt;
      hoverAt = null;
      if (ev === null) return;
      const id = pickAt(ev)?.id ?? null;
      canvas.style.cursor = id === null ? "" : "pointer";
      canvas.title = id === null ? "" : byId.get(id) ? nameOf(byId.get(id)!) : "";
    });
  });
  stage.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const px =
        e.deltaMode === 1
          ? e.deltaY * WHEEL_LINE_PX
          : e.deltaMode === 2
            ? e.deltaY * stage.clientHeight
            : e.deltaY;
      // without a pointer position (a synthetic event), zoom about the centre
      const at =
        Number.isFinite(e.clientX) && Number.isFinite(e.clientY)
          ? local(e.clientX, e.clientY)
          : { x: stage.clientWidth / 2, y: stage.clientHeight / 2 };
      gesture({ kind: "wheel", deltaY: px, x: at.x, y: at.y }, true);
    },
    { passive: false },
  );
  // The camera's keys only while the canvas has focus (B6).
  canvas.addEventListener("keydown", (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (gesture({ kind: "key", key: e.key, shift: e.shiftKey }, true)) e.preventDefault();
  });
  const floorsInOrder = () => scene.floors.map((f) => f.id);
  view.addEventListener("keydown", (e) => {
    if (e.defaultPrevented) return;
    // Keys typed into a field inside the view (the graph's search) are text.
    const t = e.target as HTMLElement | null;
    if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
    const order = floorsInOrder();
    switch (e.key) {
      case "Escape":
        // the innermost first: the faceplate, the selection, the focused floor
        if (plateOf !== null) openPlate(null);
        else if (selected !== null) handle.select(null);
        else if (focused !== null) handle.focus(null);
        else return;
        break;
      case "0":
        handle.resetView();
        break;
      case "PageUp":
      case "PageDown": {
        const i = focused === null ? -1 : order.indexOf(focused);
        const next = e.key === "PageUp" ? Math.min(order.length - 1, i + 1) : i <= 0 ? -1 : i - 1;
        handle.focus(next < 0 ? null : order[next]!);
        break;
      }
      default:
        return;
    }
    e.preventDefault();
  });

  // ---- own controls ----------------------------------------------------------------
  let reset: HTMLButtonElement | null = null;
  if (own) {
    reset = h("button", "mae-floors3d-reset", words.reset);
    reset.type = "button";
    reset.addEventListener("click", () => handle.resetView());
    controls.append(reset);
  }
  const hereToggle = own
    ? createHereToggle(controls, locale, hereOn, (on) => handle.showHere(on))
    : null;
  const hereSwitch = () =>
    controls.querySelector<HTMLElement>("[data-floors-here-toggle]") ?? undefined;
  const showToggle = () => {
    const s = hereSwitch();
    if (s) s.hidden = here.length === 0;
  };
  showToggle();

  // ---- the handle ------------------------------------------------------------------
  const ro = typeof ResizeObserver === "function" ? new ResizeObserver(resize) : null;
  ro?.observe(stage);

  const handle: StackHandle = {
    select(id) {
      const next =
        id !== null &&
        (byId.has(id) ||
          model.aspects.some((a) => a.id === id) ||
          model.tied.some((g) => g.nodes.some((n) => n.id === id)))
          ? id
          : null;
      if (next === selected) return;
      selected = next;
      repaint();
      graph?.select(selected);
      options.onSelect?.(selected);
    },
    focus(floor) {
      const next = floor !== null && model.floors.some((f) => f.id === floor) ? floor : null;
      if (next === focused) return;
      focused = next;
      openFocus();
      repaint();
      resize();
      // picking a floor frames it (and clearing the focus frames the stack)
      gesture({ kind: "reset" }, true);
      options.onFocus?.(focused);
    },
    setTheme(vars) {
      applyTheme(vars);
      schedule();
    },
    highlight(ids) {
      highlighted = new Set(ids ?? []);
      schedule();
    },
    setHere(ids) {
      here = ids ?? [];
      showToggle();
      schedule();
    },
    showHere(on) {
      hereOn = on;
      hereToggle?.set(on);
      if (own) saveHere(on);
      schedule();
    },
    zoomBy(factor) {
      if (!(factor > 0) || !Number.isFinite(factor)) return;
      useCamera(clampCamera({ ...camera, zoom: camera.zoom * factor }, bounds), true);
    },
    resetView() {
      gesture({ kind: "reset" }, true);
    },
    setCamera(c) {
      useCamera(clampCamera({ ...camera, ...c }, bounds), true);
    },
    centreOn(id) {
      // a rack: where its devices are drawn, which its region is not
      const point = itemsCentre(id) ?? standsAt(id);
      if (!point) return;
      const t = thinnest(id);
      // finite: the camera drops a gesture holding Infinity, centring and all
      const thin =
        t < MIN_BLOCK_HIT ? Math.min(zoomMax(bounds), zoomToClick(t, camera.zoom)) : undefined;
      const open = zoomUntilOpen((c) => isFolded(c, id), thin ?? camera.zoom);
      const zoom = open ?? thin;
      gesture({ kind: "centre", point, ...(zoom !== undefined ? { zoom } : {}) }, true);
      if (byId.has(id) && hasFaceplate(id)) openPlate(id);
    },
    reveal(id) {
      const floor = floorOf(id);
      const point = standsAt(id);
      const slab = floor === undefined ? undefined : floorById.get(floor);
      if (floor === undefined || point === undefined || slab === undefined) return;
      handle.focus(floor);
      handle.select(id);
      const r = revealRegion(scene.regions, floor, id, point);
      if (r)
        useCamera(homeCamera({ ...bounds, hull: rectCorners(slab.y, r) }, cameraView()), false);
      // a small stage can leave it folded into a count at that framing: zoom on until it opens.
      // (A rack's devices need no such step: its own region fills the stage.)
      const zoom = zoomUntilOpen((c) => isFolded(c, id), camera.zoom);
      // inside its region (a machine in its rack or room), it ends in the middle of the stage
      const centre = zoom !== undefined || r?.id !== id;
      if (
        !centre ||
        !gesture({ kind: "centre", point, ...(zoom !== undefined ? { zoom } : {}) }, true)
      )
        useCamera(camera, true);
    },
    faceplate(id) {
      openPlate(id);
    },
    thinIn(rackId) {
      return thinnest(rackId) < MIN_BLOCK_HIT;
    },
    collapsed(id, floor) {
      const seen = (appearances.get(id) ?? []).filter(
        (a) => floor === undefined || a.floor === floor,
      );
      return foldSeen(collapseAt(camera.zoom), id, seen);
    },
    regionFolded(floor, region) {
      const c = collapseAt(camera.zoom);
      if (c.hidden.has(hiddenRegion(floor, region))) return "inside";
      return c.regions.has(collapsedEnd(floor, region)) ? "self" : false;
    },
    setCollapseClearance(k) {
      if (k !== null && !(typeof k === "number" && Number.isFinite(k) && k > 0)) return;
      clear = clearanceOf(k);
      schedule();
    },
    openRegion(floor, region) {
      const r = regionRect.get(`${floor}\u0000${region}`);
      if (!r) return false;
      openRegion(r);
      return true;
    },
    destroy() {
      if (dead) return;
      dead = true;
      if (frame) cancelAnimationFrame(frame);
      ro?.disconnect();
      graph?.destroy();
      plate?.destroy();
      pin.destroy();
      hereToggle?.destroy();
      renderer.destroy();
      view.remove();
    },
  };

  renderer.setScene(scene);
  applyTheme(options.theme);
  renderer.setCamera(camera);
  renderer.resize(stage.clientWidth, stage.clientHeight);
  if (focused !== null) openFocus();
  repaint();
  return handle;
}
