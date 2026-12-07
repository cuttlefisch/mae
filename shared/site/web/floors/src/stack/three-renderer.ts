// SPDX-License-Identifier: GPL-3.0-or-later
// Route A of the floors renderer (ADR-122 Amendment 1, A4): three.js 0.170.0.
// Thin on purpose: every position, curve, colour and camera number comes from
// batches.ts, which is pure and tested; this file only copies them into GPU
// buffers. It draws pixels only; words and hit targets are the overlay's.
//
// Draw calls: per floor a slab and its line work (rims and region outlines,
// 2F); one instanced mesh per shape (<= 6); one for rack elevation blocks and
// two for their ghost and conflict marks (B9, <= 3); two link batches (2). So
// at most 2F + 11, whatever the number of nodes, regions, racks or links.
//
// CSP: named imports only; no eval, no workers, no blob:/data: URLs, no style
// writes (setSize is told not to touch the canvas's style).

import {
  BoxGeometry,
  BufferGeometry,
  Color,
  ConeGeometry,
  CylinderGeometry,
  DirectionalLight,
  ExtrudeGeometry,
  Float32BufferAttribute,
  HemisphereLight,
  InstancedMesh,
  LineBasicMaterial,
  LineSegments,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  OrthographicCamera,
  Quaternion,
  Raycaster,
  Vector2,
  Scene as ThreeScene,
  Shape,
  SphereGeometry,
  Vector3,
  WebGLRenderer,
} from "three";
import { LineMaterial } from "three/examples/jsm/lines/LineMaterial.js";
import { LineSegments2 } from "three/examples/jsm/lines/LineSegments2.js";
import { LineSegmentsGeometry } from "three/examples/jsm/lines/LineSegmentsGeometry.js";
import {
  SHAPE_DIMS,
  cameraPose,
  floorLines,
  regionBlocks,
  unitOpacity,
  type RegionTint,
  slabTop,
  dotSpacing,
  lineBatches,
  orthoFrustum,
  placeInstances,
  projectOrtho,
  roleColour,
  roleOf,
  slabOutline,
  solidHeight,
  stackBounds,
  toHex,
  type BoxInstance,
  type Bounds,
  type Frustum,
  type Placement,
  type Pose,
} from "./batches";
import {
  FloorsWebGLUnavailable,
  SHAPES,
  SLAB_THICKNESS,
  type P3,
  type Picked,
  type Paint,
  type Renderer,
  type Role,
  type Scene,
  type ShapeName,
  type StackCamera,
  type StackTheme,
} from "./contract";
import { restOpacity } from "./link-paint";

/** Used until the host calls setTheme: a neutral light palette. */
const INITIAL_THEME: StackTheme = {
  background: "#f7f7f5",
  ink: "#56606e",
  accent: "#d9480f",
  neighbour: "#1c7ed6",
  slab: "#e9ebef",
  rim: "#9aa3b0",
  linkRest: "#56606e",
  linkRestOpacity: "0.1",
  linkSelected: "#d9480f",
  conflict: "#c2255c",
  regionOpacity: "0.8",
  regionPlace: "#7f93a8",
  regionRoom: "#2f9e94",
  regionRack: "#a88c5c",
  regionGroup: "#8467c4",
};

/**
 * Opacities of a focused floor and of a context floor (one out of focus). A
 * context floor is a ghost: at 0.3 the floors above a focused one still
 * veiled it (seen on the real map), so its slab, rims and solids keep only
 * enough to say where it is.
 */
export const SLAB_OPACITY = { focused: 0.72, context: 0.06 };
/**
 * A slab's sides, denser than its top so it reads as one plate rather than
 * two outlines a gap apart (the owner's check on the real map, 2026-12-07).
 */
export const SLAB_SIDE_OPACITY = { focused: 0.92, context: 0.08 };
/**
 * A region's block: a tint that says "inside", light enough to see what it
 * holds. Its opacity is the theme's (`--floors-region-opacity`); a context
 * floor's blocks keep this share of it, fading with their floor. The owner
 * found 0.16 and then 0.3 too faint on the real map, and asked for 0.8, the
 * slider's top (2026-12-07).
 */
export const BLOCK_CONTEXT_SHARE = 0.2;
/** The block opacity when the theme's is not a number in 0..1. */
export const BLOCK_OPACITY_FALLBACK = 0.8;
export const LINE_OPACITY = { focused: 0.9, context: 0.12 };
/**
 * How long a floor takes to fade into or out of focus, in ms. Changed at
 * once, its blocks' colours appeared and vanished abruptly (the owner,
 * 2026-12-07); eased, the slab, its rims and its blocks fade together.
 */
export const FADE_MS = 240;

/** A floor's opacities at a focus level from 0 (context) to 1 (focused); its blocks follow it. */
export function floorOpacities(
  level: number,
  blockOpacity: number,
): { slab: number; side: number; lines: number; blocks: number } {
  const t = Math.min(1, Math.max(0, level));
  const mix = (o: { focused: number; context: number }) => o.context + (o.focused - o.context) * t;
  return {
    slab: mix(SLAB_OPACITY),
    side: mix(SLAB_SIDE_OPACITY),
    lines: mix(LINE_OPACITY),
    blocks: blockOpacity * (BLOCK_CONTEXT_SHARE + (1 - BLOCK_CONTEXT_SHARE) * t),
  };
}

/** A floor's parts, in the order they are painted. */
export type FloorPart = "slab" | "blocks" | "lines";
const PART_ORDER: Record<FloorPart, number> = { slab: 1, blocks: 2, lines: 3 };
/** The render order of the see-through things drawn over every floor: ghosts and marks. */
export const OVER_FLOORS_ORDER = 100_000;
/** The links', last: over the ghosts as well. */
export const LINKS_ORDER = OVER_FLOORS_ORDER + 1;

/**
 * The render order of a floor's part, given its floor's rank from the bottom
 * (0 the lowest). three.js sorts see-through objects by renderOrder, then by
 * their distance from the camera, measured to the object's position; a
 * floor's blocks are one instanced mesh positioned at the origin, mid-stack,
 * so they sorted on the wrong side of their own slab at some angles, the
 * slab was blended over them and their colour vanished ("appear and
 * disappear", the owner's screenshots, 2026-12-07). Tilt never goes below
 * the horizon (TILT_MIN = 0), so the camera is always above or level with
 * every floor: painting floors bottom-up, each slab, then its blocks, then
 * its rims, is back to front at every angle.
 */
export function floorRenderOrder(rank: number, part: FloorPart): number {
  return 10 * (rank + 1) + PART_ORDER[part];
}

/**
 * Whether an element is drawn solid rather than see-through: on a floor in
 * focus (or none is), and neither faded by a selection nor filtered out.
 */
export function drawnSolid(role: Role, floor: string | undefined, focus: string | null): boolean {
  return (focus === null || floor === focus) && role !== "faded" && role !== "filtered";
}

/** A focus level moved toward its target by `dt` ms of a FADE_MS fade; never past it. */
export function stepLevel(level: number, target: number, dt: number): number {
  const step = Math.max(0, dt) / FADE_MS;
  return level < target ? Math.min(target, level + step) : Math.max(target, level - step);
}
/** A context floor's solids: see-through, and drawn without hiding what is behind them. */
const CONTEXT_SOLID_OPACITY = 0.1;
/** The links away from a focused floor, as a share of the rest links' opacity. */
const AWAY_LINK_SHARE = 0.3;
/** Link widths in CSS px. */
const SELECTED_WIDTH = 3;
const REST_WIDTH = 1.3;

/**
 * A slab: the rounded rectangle of `slabOutline`, extruded to SLAB_THICKNESS
 * and centred on y = 0, lying in the x–z plane.
 */
function slabGeometryFor(width: number, depth: number): BufferGeometry {
  const pts = slabOutline(width, depth);
  const shape = new Shape();
  pts.forEach(([x, z], i) => (i === 0 ? shape.moveTo(x, z) : shape.lineTo(x, z)));
  const g = new ExtrudeGeometry(shape, { depth: SLAB_THICKNESS, bevelEnabled: false });
  // the shape's (x, y) becomes (x, z); the extrusion runs along −y, so lift it by half
  g.rotateX(Math.PI / 2);
  g.translate(0, SLAB_THICKNESS / 2, 0);
  return g;
}

const ROLES: readonly Role[] = ["selected", "tied", "rest", "faded", "filtered"];

function shapeGeometry(shape: ShapeName): BufferGeometry {
  const d = SHAPE_DIMS[shape];
  switch (d.solid) {
    case "cylinder":
      return new CylinderGeometry(d.radius, d.radius, d.height, d.sides);
    case "box":
      return new BoxGeometry(d.width, d.height, d.depth);
    case "sphere":
      return new SphereGeometry(d.radius, 24, 16);
    case "cone":
      return new ConeGeometry(d.radius, d.height, d.sides);
  }
}

interface FloorObjects {
  id: string;
  slab: Mesh;
  lines: LineSegments;
  /** Its regions as blocks (Amendment 5), or null when it has none. */
  blocks: InstancedMesh | null;
  /** Its own materials, so it fades on its own (FADE_MS). */
  mats: {
    slab: MeshStandardMaterial;
    side: MeshStandardMaterial;
    lines: LineBasicMaterial;
    blocks: MeshStandardMaterial;
  };
  /** Its focus level now and the one it is fading to: 1 focused, 0 context. */
  level: number;
  target: number;
}

/** The three.js renderer. Throws FloorsWebGLUnavailable when the browser gives no WebGL. */
export function createThreeRenderer(canvas: HTMLCanvasElement): Renderer {
  let gl: WebGLRenderer;
  try {
    gl = new WebGLRenderer({ canvas, antialias: true, powerPreference: "low-power" });
  } catch (_e) {
    throw new FloorsWebGLUnavailable();
  }
  gl.setPixelRatio(globalThis.devicePixelRatio ?? 1);

  const root = new ThreeScene();
  const camera = new OrthographicCamera(-1, 1, 1, -1, 0.1, 100);
  const hemi = new HemisphereLight(0xffffff, 0xb9bec7, 1.6);
  const sun = new DirectionalLight(0xffffff, 1.9);
  sun.position.set(0.4, 1, 0.6);
  root.add(hemi, sun);

  // shared, made once: the six solids and the materials (a slab's geometry is its floor's)
  const geometries = new Map(SHAPES.map((s) => [s, shapeGeometry(s)]));
  const solidMaterials = new Map(
    SHAPES.map((s) => [
      s,
      new MeshStandardMaterial({
        roughness: 0.55,
        metalness: 0.05,
        flatShading: SHAPE_DIMS[s].solid !== "sphere" && s !== "service",
      }),
    ]),
  );
  // a context floor's solids: the same shapes, see-through
  const ghostMaterial = new MeshStandardMaterial({
    roughness: 0.55,
    metalness: 0.05,
    transparent: true,
    opacity: CONTEXT_SOLID_OPACITY,
    depthWrite: false,
  });
  // rack elevations (B9): one unit box, scaled per instance to a block or a mark
  const unitBox = new BoxGeometry(1, 1, 1);
  const blockMaterial = new MeshStandardMaterial({
    roughness: 0.55,
    metalness: 0.05,
    flatShading: true,
  });
  const markMaterials = {
    ghost: new MeshBasicMaterial({ transparent: true, opacity: 0.35, depthWrite: false }),
    conflict: new MeshBasicMaterial({ transparent: true, opacity: 0.85, depthWrite: false }),
  };
  const slabMat = (opacity: number) =>
    new MeshStandardMaterial({ transparent: true, opacity, roughness: 0.9, depthWrite: false });
  /** A floor's own materials, in the theme's colours. */
  const floorMats = (): FloorObjects["mats"] => {
    const rim = toHex(theme.rim);
    const m = {
      slab: slabMat(SLAB_OPACITY.focused),
      side: slabMat(SLAB_SIDE_OPACITY.focused),
      lines: new LineBasicMaterial({ transparent: true, opacity: LINE_OPACITY.focused }),
      // a block's colour is its instance's tint (the material's white multiplies it)
      blocks: slabMat(blockOpacity),
    };
    m.slab.color.set(toHex(theme.slab));
    // the sides in the rim's ink, so the plate's edge reads in either theme
    m.side.color.set(rim);
    m.lines.color.set(rim);
    m.blocks.color.set(0xffffff);
    return m;
  };
  let blockOpacity = BLOCK_OPACITY_FALLBACK;
  /** When the fades last moved, for the next step; null when none is running. */
  let lastFade: number | null = null;
  /** Each floor's blocks' tints, index for index, so a theme change recolours them. */
  let blockTints = new Map<string, RegionTint[]>();

  // The selection's links are drawn last and over everything: three.js renders
  // every opaque object before the transparent ones, whatever their
  // renderOrder, so an opaque lit line was painted over by the translucent
  // slabs above it and read faint (seen in the real-map check). In the
  // transparent pass, after the slabs, without depth testing, it always reads.
  const selectedMaterial = new LineMaterial({
    linewidth: SELECTED_WIDTH,
    worldUnits: false,
    transparent: true,
    opacity: 1,
    depthTest: false,
    depthWrite: false,
  });
  const restMaterial = new LineMaterial({
    linewidth: REST_WIDTH,
    worldUnits: false,
    transparent: true,
    opacity: restOpacity(""),
  });
  const awayMaterial = new LineMaterial({
    linewidth: REST_WIDTH,
    worldUnits: false,
    transparent: true,
    opacity: restOpacity("") * AWAY_LINK_SHARE,
  });
  const selectedLine = new LineSegments2(new LineSegmentsGeometry(), selectedMaterial);
  const restLine = new LineSegments2(new LineSegmentsGeometry(), restMaterial);
  const awayLine = new LineSegments2(new LineSegmentsGeometry(), awayMaterial);
  for (const l of [selectedLine, restLine, awayLine]) {
    l.renderOrder = LINKS_ORDER;
    l.visible = false;
    l.frustumCulled = false;
    root.add(l);
  }

  let data: Scene | null = null;
  let placement: Placement | null = null;
  let bounds: Bounds = { centre: [0, 0, 0], radius: 6 };
  let floors: FloorObjects[] = [];
  let meshes = new Map<ShapeName, InstancedMesh>();
  /** Per shape, the same instances see-through: each drawn in one of the two. */
  let ghosts = new Map<ShapeName, InstancedMesh>();
  let blockMesh: InstancedMesh | null = null;
  let blockGhost: InstancedMesh | null = null;
  /** Each instance's own matrix, by shape, and the blocks', to move between a mesh and its ghost. */
  let matrices = new Map<ShapeName, Matrix4[]>();
  let blockMatrices: Matrix4[] = [];
  let floorOfNode = new Map<string, string>();
  /** Each floor's region blocks' region ids, index for index, for picking. */
  let blockIds = new Map<string, string[]>();
  const raycaster = new Raycaster();
  const ndc = new Vector2();
  let markMeshes: InstancedMesh[] = [];
  let current: Paint | null = null;
  let theme = INITIAL_THEME;
  let roleColours = new Map<Role, Color>();
  let view: StackCamera = { yaw: 32, tilt: 66, zoom: 1, target: [0, 0, 0] };
  let width = 1;
  let height = 1;
  let pose: Pose = cameraPose(view, bounds);
  let frustum: Frustum = orthoFrustum(bounds.radius, view.zoom, width, height);

  /** The dot spacing the drawn lines were built with (NaN before any). */
  let linesSpacing = NaN;
  /**
   * The dot spacing for the current zoom and canvas: the zoom snapped to a
   * step of √2, so orbiting and small zooms never rebuild the lines and a
   * dot's gap on screen stays within √2 of DOT_GAP_PX.
   */
  const spacingNow = () =>
    dotSpacing(
      bounds.radius,
      2 ** (Math.round(2 * Math.log2(view.zoom > 0 ? view.zoom : 1)) / 2),
      Math.min(width, height),
    );

  function applyCamera(): void {
    // a zoom past a step re-spaces the logical links' dots
    if (current?.links.some((l) => l.logical === true) && spacingNow() !== linesSpacing)
      applyLines();
    pose = cameraPose(view, bounds);
    frustum = orthoFrustum(bounds.radius, view.zoom, width, height);
    camera.position.set(...pose.position);
    camera.up.set(...pose.up);
    camera.lookAt(new Vector3(...pose.target));
    camera.left = frustum.left;
    camera.right = frustum.right;
    camera.top = frustum.top;
    camera.bottom = frustum.bottom;
    camera.near = frustum.near;
    camera.far = frustum.far;
    camera.updateProjectionMatrix();
  }

  function applyTheme(): void {
    roleColours = new Map(ROLES.map((r) => [r, new Color(roleColour(r, theme))]));
    gl.setClearColor(new Color(toHex(theme.background)), 1);
    const rim = toHex(theme.rim);
    blockOpacity = unitOpacity(theme.regionOpacity, BLOCK_OPACITY_FALLBACK);
    for (const f of floors) {
      f.mats.slab.color.set(toHex(theme.slab));
      f.mats.side.color.set(rim);
      f.mats.lines.color.set(rim);
    }
    applyLevels();
    paintBlocks();
    hemi.groundColor.set(rim);
    markMaterials.ghost.color.set(rim);
    markMaterials.conflict.color.set(toHex(theme.conflict));
    // the links' colours are the theme's link variables, never a role's (B7)
    selectedMaterial.color.set(toHex(theme.linkSelected));
    restMaterial.color.set(toHex(theme.linkRest));
    restMaterial.opacity = restOpacity(theme.linkRestOpacity);
    awayMaterial.color.set(toHex(theme.linkRest));
    awayMaterial.opacity = restMaterial.opacity * AWAY_LINK_SHARE;
  }

  /** Every floor's opacities at its level. */
  function applyLevels(): void {
    for (const f of floors) {
      const o = floorOpacities(Number.isNaN(f.level) ? f.target : f.level, blockOpacity);
      f.mats.slab.opacity = o.slab;
      f.mats.side.opacity = o.side;
      f.mats.lines.opacity = o.lines;
      f.mats.blocks.opacity = o.blocks;
    }
  }

  /** Moves the fades on to `now`; true while one is still running. */
  function stepFades(now: number): boolean {
    const moving = floors.some((f) => f.level !== f.target);
    if (!moving) {
      lastFade = null;
      return false;
    }
    const dt = lastFade === null ? 1000 / 60 : now - lastFade;
    lastFade = now;
    for (const f of floors) f.level = stepLevel(f.level, f.target, dt);
    applyLevels();
    return floors.some((f) => f.level !== f.target);
  }

  /** Colour every block by its tint, from the theme. */
  function paintBlocks(): void {
    const tints: Record<RegionTint, Color> = {
      place: new Color(toHex(theme.regionPlace)),
      room: new Color(toHex(theme.regionRoom)),
      rack: new Color(toHex(theme.regionRack)),
      group: new Color(toHex(theme.regionGroup)),
    };
    for (const f of floors) {
      if (!f.blocks) continue;
      const list = blockTints.get(f.id) ?? [];
      list.forEach((t, i) => f.blocks!.setColorAt(i, tints[t]));
      if (f.blocks.instanceColor) f.blocks.instanceColor.needsUpdate = true;
    }
  }

  function clearScene(): void {
    for (const f of floors) {
      root.remove(f.slab, f.lines);
      f.slab.geometry.dispose();
      f.lines.geometry.dispose();
      if (f.blocks) {
        root.remove(f.blocks);
        f.blocks.dispose(); // the instance buffers; the unit box stays
      }
      for (const m of Object.values(f.mats)) m.dispose();
    }
    floors = [];
    for (const m of [...meshes.values(), ...ghosts.values()]) {
      root.remove(m);
      m.dispose(); // the instance buffers; the shared geometry stays
    }
    meshes = new Map();
    ghosts = new Map();
    matrices = new Map();
    for (const m of [blockMesh, blockGhost, ...markMeshes]) {
      if (m === null) continue;
      root.remove(m);
      m.dispose();
    }
    blockMesh = null;
    blockGhost = null;
    blockMatrices = [];
    markMeshes = [];
  }

  function applyRoles(): void {
    if (placement === null) return;
    const colour = (list: readonly { id: string }[], ms: (InstancedMesh | null | undefined)[]) => {
      for (const mesh of ms) {
        if (!mesh) continue;
        list.forEach((inst, i) => {
          const role = current === null ? "rest" : roleOf(current, inst.id);
          mesh.setColorAt(i, roleColours.get(role) as Color);
        });
        if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;
      }
    };
    for (const [shape, list] of placement.shapes)
      colour(list, [meshes.get(shape), ghosts.get(shape)]);
    colour(placement.blocks, [blockMesh, blockGhost]);
  }

  /**
   * Each instance in its mesh when it is drawn solid, else in the ghost; the
   * other holds it at scale 0. Solid: on a floor in focus, and not faded by
   * a selection or filtered out. With one element selected, everything it is
   * not tied to is see-through, so the selection and its ties stand out
   * (the owner, 2026-12-07: "the others should fade").
   */
  function applyFocus(): void {
    if (placement === null) return;
    const focus = current?.focus ?? null;
    const none = new Matrix4().makeScale(0, 0, 0);
    const split = (
      list: readonly { id: string }[],
      own: Matrix4[],
      mesh: InstancedMesh | null | undefined,
      ghost: InstancedMesh | null | undefined,
    ) => {
      if (!mesh || !ghost) return;
      list.forEach((inst, i) => {
        const role = current === null ? "rest" : roleOf(current, inst.id);
        const near = drawnSolid(role, floorOfNode.get(inst.id), focus);
        mesh.setMatrixAt(i, near ? own[i]! : none);
        ghost.setMatrixAt(i, near ? none : own[i]!);
      });
      mesh.instanceMatrix.needsUpdate = true;
      ghost.instanceMatrix.needsUpdate = true;
      // three caches the union's sphere for culling and picking: moved instances make it stale
      mesh.boundingSphere = null;
      ghost.boundingSphere = null;
    };
    for (const [shape, list] of placement.shapes)
      split(list, matrices.get(shape) ?? [], meshes.get(shape), ghosts.get(shape));
    split(placement.blocks, blockMatrices, blockMesh, blockGhost);
  }

  /** An instanced mesh of unit boxes, each scaled to its own size. */
  function boxes(
    list: readonly BoxInstance[],
    material: MeshStandardMaterial | MeshBasicMaterial,
  ): InstancedMesh {
    const mesh = new InstancedMesh(unitBox, material, list.length);
    const m4 = new Matrix4();
    const q = new Quaternion();
    const p = new Vector3();
    const s = new Vector3();
    list.forEach((b, i) => {
      m4.compose(p.set(...b.position), q, s.set(...b.size));
      mesh.setMatrixAt(i, m4);
    });
    mesh.instanceMatrix.needsUpdate = true;
    mesh.computeBoundingSphere();
    root.add(mesh);
    return mesh;
  }

  function setLine(line: LineSegments2, positions: Float32Array): void {
    line.geometry.dispose();
    line.geometry = new LineSegmentsGeometry();
    line.visible = positions.length > 0;
    if (line.visible) line.geometry.setPositions(positions);
  }

  function applyPaint(): void {
    applyRoles();
    applyFocus();
    const focus = current?.focus ?? null;
    for (const f of floors) {
      f.target = focus === null || f.id === focus ? 1 : 0;
      // a new scene starts where its paint puts it; after that, floors fade
      if (Number.isNaN(f.level)) f.level = f.target;
    }
    applyLevels();
    if (data === null || placement === null || current === null) {
      for (const l of [selectedLine, restLine, awayLine]) setLine(l, new Float32Array(0));
      return;
    }
    applyLines();
  }

  function applyLines(): void {
    if (data === null || placement === null || current === null) return;
    linesSpacing = spacingNow();
    const lines = lineBatches(data, current, placement, linesSpacing);
    setLine(selectedLine, lines.selected);
    setLine(restLine, lines.rest);
    setLine(awayLine, lines.away);
  }

  applyTheme();
  applyCamera();

  return {
    setScene(scene: Scene): void {
      clearScene();
      data = scene;
      placement = placeInstances(scene);
      floorOfNode = new Map(scene.nodes.map((n) => [n.id, n.floor]));
      const allBlocks = regionBlocks(scene.regions);
      blockTints = new Map();
      blockIds = new Map();
      const regionId = new Map(scene.regions.map((r) => [`${r.floor}\u0000${r.key}`, r.id]));
      const flat = [...scene.regions.filter((r) => r.role === "unplaced"), ...scene.rackColumns];
      const bm = new Matrix4();
      // each floor's rank from the bottom, for its parts' render order
      const rank = new Map(
        [...scene.floors].sort((a, b) => a.y - b.y).map((f, i) => [f.id, i] as const),
      );
      for (const f of scene.floors) {
        const order = (part: FloorPart) => floorRenderOrder(rank.get(f.id)!, part);
        const mats = floorMats();
        // an extruded shape's groups: 0 its top and bottom, 1 its sides
        const slab = new Mesh(slabGeometryFor(f.width, f.depth), [mats.slab, mats.side]);
        slab.position.y = f.y;
        slab.renderOrder = order("slab");
        const mine = allBlocks.filter((b) => b.floor === f.id);
        const lg = new BufferGeometry();
        lg.setAttribute("position", new Float32BufferAttribute(floorLines(f, flat, mine), 3));
        const lines = new LineSegments(lg, mats.lines);
        lines.renderOrder = order("lines");
        root.add(slab, lines);
        let blocks: InstancedMesh | null = null;
        if (mine.length > 0) {
          blocks = new InstancedMesh(unitBox, mats.blocks, mine.length);
          const top = slabTop(f.y);
          mine.forEach((b, i) => {
            bm.makeScale(b.w, b.h, b.d);
            bm.setPosition(b.x + b.w / 2, top + b.h / 2, b.z + b.d / 2);
            blocks!.setMatrixAt(i, bm);
          });
          blocks.instanceMatrix.needsUpdate = true;
          blockTints.set(
            f.id,
            mine.map((b) => b.tint),
          );
          blockIds.set(
            f.id,
            mine.map((b) => regionId.get(`${f.id}\u0000${b.key}`) ?? ""),
          );
          blocks.renderOrder = order("blocks");
          root.add(blocks);
        }
        floors.push({ id: f.id, slab, lines, blocks, mats, level: NaN, target: 1 });
      }
      paintBlocks();
      const m4 = new Matrix4();
      const q = new Quaternion();
      const p = new Vector3();
      const s = new Vector3();
      for (const [shape, list] of placement.shapes) {
        if (list.length === 0) continue;
        const mesh = new InstancedMesh(
          geometries.get(shape) as BufferGeometry,
          solidMaterials.get(shape) as MeshStandardMaterial,
          list.length,
        );
        const own = list.map((inst) =>
          m4.compose(p.set(...inst.position), q, s.set(inst.scale, inst.scale, inst.scale)).clone(),
        );
        own.forEach((m, i) => mesh.setMatrixAt(i, m));
        mesh.instanceMatrix.needsUpdate = true;
        mesh.computeBoundingSphere();
        const ghost = new InstancedMesh(
          geometries.get(shape) as BufferGeometry,
          ghostMaterial,
          list.length,
        );
        own.forEach((m, i) => ghost.setMatrixAt(i, m));
        ghost.computeBoundingSphere();
        ghost.renderOrder = OVER_FLOORS_ORDER;
        matrices.set(shape, own);
        meshes.set(shape, mesh);
        ghosts.set(shape, ghost);
        root.add(mesh, ghost);
      }
      if (placement.blocks.length > 0) {
        blockMesh = boxes(placement.blocks, blockMaterial);
        blockGhost = boxes(placement.blocks, ghostMaterial);
        blockGhost.renderOrder = OVER_FLOORS_ORDER;
        blockMatrices = placement.blocks.map((b) =>
          m4.compose(p.set(...b.position), q, s.set(...b.size)).clone(),
        );
      }
      for (const kind of ["ghost", "conflict"] as const) {
        const list = placement.marks[kind];
        if (list.length === 0) continue;
        const mesh = boxes(list, markMaterials[kind]);
        mesh.renderOrder = OVER_FLOORS_ORDER;
        markMeshes.push(mesh);
      }
      // fitted once per scene, from the slabs: orbiting never refits (A3)
      bounds = stackBounds(scene);
      applyCamera();
      applyPaint();
    },

    paint(paint: Paint): void {
      current = paint;
      applyPaint();
    },

    setCamera(cam: StackCamera): void {
      view = { ...cam };
      applyCamera();
    },

    setTheme(t: StackTheme): void {
      theme = { ...t };
      applyTheme();
      applyRoles();
    },

    resize(w: number, h: number): void {
      width = Math.max(1, Math.round(w));
      height = Math.max(1, Math.round(h));
      gl.setSize(width, height, false);
      selectedMaterial.resolution.set(width, height);
      restMaterial.resolution.set(width, height);
      awayMaterial.resolution.set(width, height);
      applyCamera();
    },

    project(pt: P3): { x: number; y: number } | null {
      return projectOrtho(pt, pose, frustum, width, height);
    },

    solidHeight(shape: ShapeName, scale: number): number {
      return solidHeight(shape, scale);
    },

    pick(x: number, y: number): Picked | null {
      if (placement === null || width <= 0 || height <= 0) return null;
      const focus = current?.focus ?? null;
      const asked = (floor: string | undefined) => focus === null || floor === focus;
      camera.updateMatrixWorld();
      raycaster.setFromCamera(ndc.set((x / width) * 2 - 1, 1 - (y / height) * 2), camera);
      // the solids and rack items on the floors asked (a ghost's instances are
      // the same, by index; each is drawn in one of the two, scale 0 in the other)
      let best: { id: string; d: number } | null = null;
      const ask = (mesh: InstancedMesh | null | undefined, ids: readonly { id: string }[]) => {
        if (!mesh) return;
        for (const hit of raycaster.intersectObject(mesh, false)) {
          const id = hit.instanceId === undefined ? undefined : ids[hit.instanceId]?.id;
          if (id === undefined || !asked(floorOfNode.get(id))) continue;
          if (!best || hit.distance < best.d) best = { id, d: hit.distance };
          break; // sorted nearest first
        }
      };
      // a faded element is in its ghost and still takes its click
      for (const [shape, list] of placement.shapes) {
        ask(meshes.get(shape), list);
        ask(ghosts.get(shape), list);
      }
      ask(blockMesh, placement.blocks);
      ask(blockGhost, placement.blocks);
      if (best) return { id: (best as { id: string }).id, on: "node" };
      // else the region block under it
      let region: { id: string; d: number } | null = null;
      for (const f of floors) {
        if (!f.blocks || !asked(f.id)) continue;
        const ids = blockIds.get(f.id) ?? [];
        const hit = raycaster.intersectObject(f.blocks, false)[0];
        const id = hit?.instanceId === undefined ? undefined : ids[hit.instanceId];
        if (hit && id && (!region || hit.distance < region.d)) region = { id, d: hit.distance };
      }
      return region ? { id: (region as { id: string }).id, on: "region" } : null;
    },

    render(): boolean {
      const more = stepFades(performance.now());
      gl.render(root, camera);
      return more;
    },

    destroy(): void {
      clearScene();
      for (const l of [selectedLine, restLine, awayLine]) {
        root.remove(l);
        l.geometry.dispose();
      }
      for (const g of geometries.values()) g.dispose();
      unitBox.dispose();
      blockMaterial.dispose();
      ghostMaterial.dispose();
      for (const m of Object.values(markMaterials)) m.dispose();
      for (const m of solidMaterials.values()) m.dispose();
      selectedMaterial.dispose();
      restMaterial.dispose();
      awayMaterial.dispose();
      gl.dispose();
      try {
        gl.forceContextLoss();
      } catch (_e) {
        // the context is already gone
      }
      data = null;
      placement = null;
      current = null;
    },
  };
}
