// SPDX-License-Identifier: GPL-3.0-or-later
// Route A of the floors renderer (ADR-122 Amendment 1, A4): three.js 0.170.0.
// Thin on purpose: every position, curve, colour and camera number comes from
// batches.ts, which is pure and tested; this file only copies them into GPU
// buffers. It draws pixels only; words and hit targets are the overlay's.
//
// Draw calls: per floor a slab, its line work (rims and circle decos) and, when
// it has arcs, its bands (<= 3F); one instanced mesh per shape (<= 6); two link
// batches (2). So at most 3F + 8, whatever the number of nodes or links.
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
  DoubleSide,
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
  Scene as ThreeScene,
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
  floorBands,
  floorLines,
  lineBatches,
  orthoFrustum,
  placeInstances,
  projectOrtho,
  roleColour,
  roleOf,
  solidHeight,
  stackBounds,
  toHex,
  type Bounds,
  type Frustum,
  type Placement,
  type Pose,
} from "./batches";
import {
  FloorsWebGLUnavailable,
  SHAPES,
  SLAB_RADIUS,
  SLAB_THICKNESS,
  type P3,
  type Paint,
  type Renderer,
  type Role,
  type Scene,
  type ShapeName,
  type StackCamera,
  type StackTheme,
} from "./contract";

/** Used until the host calls setTheme: a neutral light palette. */
const INITIAL_THEME: StackTheme = {
  background: "#f7f7f5",
  ink: "#56606e",
  accent: "#d9480f",
  neighbour: "#1c7ed6",
  slab: "#e9ebef",
  rim: "#9aa3b0",
};

/** Opacities of a focused floor and of a context floor (one out of focus). */
const SLAB_OPACITY = { focused: 0.72, context: 0.3 };
const LINE_OPACITY = { focused: 0.9, context: 0.3 };
const BAND_OPACITY = { focused: 0.45, context: 0.16 };
/** Link widths in CSS px, and the faint rest links' opacity. */
const LIT_WIDTH = 3;
const REST_WIDTH = 1.3;
const REST_OPACITY = 0.55;
/**
 * The same batch beside a selection ("dim", restLinks "faint"): nearly gone,
 * so the selection's links stand out and the rest still shows the structure.
 */
const DIM_OPACITY = 0.14;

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
  bands: Mesh | null;
}

/** The three.js renderer. Throws FloorsWebGLUnavailable when the browser gives no WebGL. */
/**
 * Whether the browser gives a WebGL2 context, asked on a throwaway canvas:
 * three.js logs a console error before it throws when there is none, and a
 * host whose checks fail on any console error must get the typed error alone.
 * A null context and a throwing getContext both mean no.
 */
export function hasWebGL2(doc: Document): boolean {
  try {
    const probe = doc.createElement("canvas");
    const ctx = probe.getContext("webgl2");
    if (!ctx) return false;
    (ctx as WebGL2RenderingContext).getExtension("WEBGL_lose_context")?.loseContext();
    return true;
  } catch {
    return false;
  }
}

export function createThreeRenderer(canvas: HTMLCanvasElement): Renderer {
  if (!hasWebGL2(canvas.ownerDocument)) throw new FloorsWebGLUnavailable();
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

  // shared, made once: the slab, the six solids and the materials
  const slabGeometry = new CylinderGeometry(SLAB_RADIUS, SLAB_RADIUS, SLAB_THICKNESS, 160, 1);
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
  const slabMat = (opacity: number) =>
    new MeshStandardMaterial({ transparent: true, opacity, roughness: 0.9, depthWrite: false });
  const slabMats = {
    focused: slabMat(SLAB_OPACITY.focused),
    context: slabMat(SLAB_OPACITY.context),
  };
  const lineMat = (opacity: number) => new LineBasicMaterial({ transparent: true, opacity });
  const lineMats = {
    focused: lineMat(LINE_OPACITY.focused),
    context: lineMat(LINE_OPACITY.context),
  };
  const bandMat = (opacity: number) =>
    new MeshBasicMaterial({ transparent: true, opacity, side: DoubleSide, depthWrite: false });
  const bandMats = {
    focused: bandMat(BAND_OPACITY.focused),
    context: bandMat(BAND_OPACITY.context),
  };

  // The selection's links are drawn last and over everything: three.js renders
  // every opaque object before the transparent ones, whatever their
  // renderOrder, so an opaque lit line was painted over by the translucent
  // slabs above it and read faint (seen in the real-map check). In the
  // transparent pass, after the slabs, without depth testing, it always reads.
  const litMaterial = new LineMaterial({
    linewidth: LIT_WIDTH,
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
    opacity: REST_OPACITY,
  });
  const litLine = new LineSegments2(new LineSegmentsGeometry(), litMaterial);
  const restLine = new LineSegments2(new LineSegmentsGeometry(), restMaterial);
  for (const l of [litLine, restLine]) {
    l.renderOrder = 3;
    l.visible = false;
    l.frustumCulled = false;
    root.add(l);
  }

  let data: Scene | null = null;
  let placement: Placement | null = null;
  let bounds: Bounds = { centre: [0, 0, 0], radius: SLAB_RADIUS };
  let floors: FloorObjects[] = [];
  let meshes = new Map<ShapeName, InstancedMesh>();
  let current: Paint | null = null;
  let theme = INITIAL_THEME;
  let roleColours = new Map<Role, Color>();
  let view: StackCamera = { yaw: 32, tilt: 66, zoom: 1 };
  let width = 1;
  let height = 1;
  let pose: Pose = cameraPose(view, bounds);
  let frustum: Frustum = orthoFrustum(bounds.radius, view.zoom, width, height);

  function applyCamera(): void {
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
    for (const m of Object.values(slabMats)) m.color.set(toHex(theme.slab));
    const rim = toHex(theme.rim);
    for (const m of Object.values(lineMats)) m.color.set(rim);
    for (const m of Object.values(bandMats)) m.color.set(rim);
    hemi.groundColor.set(rim);
    litMaterial.color.set(roleColour("selected", theme));
    restMaterial.color.set(roleColour("rest", theme));
  }

  function clearScene(): void {
    for (const f of floors) {
      root.remove(f.slab, f.lines);
      f.lines.geometry.dispose();
      if (f.bands) {
        root.remove(f.bands);
        f.bands.geometry.dispose();
      }
    }
    floors = [];
    for (const m of meshes.values()) {
      root.remove(m);
      m.dispose(); // the instance buffers; the shared geometry stays
    }
    meshes = new Map();
  }

  function applyRoles(): void {
    if (placement === null) return;
    for (const [shape, list] of placement.shapes) {
      const mesh = meshes.get(shape);
      if (mesh === undefined) continue;
      list.forEach((inst, i) => {
        const role = current === null ? "rest" : roleOf(current, inst.id);
        mesh.setColorAt(i, roleColours.get(role) as Color);
      });
      if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;
    }
  }

  function setLine(line: LineSegments2, positions: Float32Array): void {
    line.geometry.dispose();
    line.geometry = new LineSegmentsGeometry();
    line.visible = positions.length > 0;
    if (line.visible) line.geometry.setPositions(positions);
  }

  function applyPaint(): void {
    applyRoles();
    const focus = current?.focus ?? null;
    for (const f of floors) {
      const k = focus === null || f.id === focus ? "focused" : "context";
      f.slab.material = slabMats[k];
      f.lines.material = lineMats[k];
      if (f.bands) f.bands.material = bandMats[k];
    }
    if (data === null || placement === null || current === null) {
      setLine(litLine, new Float32Array(0));
      setLine(restLine, new Float32Array(0));
      return;
    }
    const lines = lineBatches(data, current, placement);
    setLine(litLine, lines.lit);
    setLine(restLine, lines.rest);
  }

  applyTheme();
  applyCamera();

  return {
    setScene(scene: Scene): void {
      clearScene();
      data = scene;
      placement = placeInstances(scene);
      for (const f of scene.floors) {
        const plan = scene.plans.get(f.id);
        const decos = plan?.decos ?? [];
        const slab = new Mesh(slabGeometry, slabMats.focused);
        slab.position.y = f.y;
        slab.renderOrder = 1;
        const lg = new BufferGeometry();
        lg.setAttribute("position", new Float32BufferAttribute(floorLines(f.y, decos), 3));
        const lines = new LineSegments(lg, lineMats.focused);
        lines.renderOrder = 2;
        root.add(slab, lines);
        let bands: Mesh | null = null;
        const tri = floorBands(f.y, decos);
        if (tri.length > 0) {
          const bg = new BufferGeometry();
          bg.setAttribute("position", new Float32BufferAttribute(tri, 3));
          bands = new Mesh(bg, bandMats.focused);
          bands.renderOrder = 2;
          root.add(bands);
        }
        floors.push({ id: f.id, slab, lines, bands });
      }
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
        list.forEach((inst, i) => {
          m4.compose(p.set(...inst.position), q, s.set(inst.scale, inst.scale, inst.scale));
          mesh.setMatrixAt(i, m4);
        });
        mesh.instanceMatrix.needsUpdate = true;
        mesh.computeBoundingSphere();
        meshes.set(shape, mesh);
        root.add(mesh);
      }
      // fitted once per scene, from the floor count: orbiting never refits (A3)
      bounds = stackBounds(scene);
      applyCamera();
      applyPaint();
    },

    paint(paint: Paint): void {
      current = paint;
      // One batch for the links that are not the selection's: faint at rest,
      // nearly gone when they are dim beside a selection.
      restMaterial.opacity = paint.links.some((l) => l.style === "dim")
        ? DIM_OPACITY
        : REST_OPACITY;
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
      litMaterial.resolution.set(width, height);
      restMaterial.resolution.set(width, height);
      applyCamera();
    },

    project(pt: P3): { x: number; y: number } | null {
      return projectOrtho(pt, pose, frustum, width, height);
    },

    solidHeight(shape: ShapeName, scale: number): number {
      return solidHeight(shape, scale);
    },

    render(): void {
      gl.render(root, camera);
    },

    destroy(): void {
      clearScene();
      for (const l of [litLine, restLine]) {
        root.remove(l);
        l.geometry.dispose();
      }
      slabGeometry.dispose();
      for (const g of geometries.values()) g.dispose();
      for (const m of solidMaterials.values()) m.dispose();
      for (const group of [slabMats, lineMats, bandMats])
        for (const m of Object.values(group)) m.dispose();
      litMaterial.dispose();
      restMaterial.dispose();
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
