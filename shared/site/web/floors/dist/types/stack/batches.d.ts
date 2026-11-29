import { type Deco, type P3, type Paint, type Role, type Scene, type ShapeName, type StackCamera, type StackTheme } from "./contract";
/**
 * A shape's solid at scale 1, centred on its own origin (three.js's primitive
 * geometries are). `radius` is the circumradius of a round or prismatic solid;
 * `width`/`depth` the sides of a box; `sides` the radial segments (6 for the
 * hexagonal prism, 4 for the pyramid, many for a round solid).
 */
export type ShapeDims = {
    solid: "cylinder";
    radius: number;
    height: number;
    sides: number;
} | {
    solid: "box";
    width: number;
    depth: number;
    height: number;
} | {
    solid: "sphere";
    radius: number;
    height: number;
} | {
    solid: "cone";
    radius: number;
    height: number;
    sides: number;
};
/**
 * The six shapes (A1). Each one's widest horizontal diameter is within
 * NODE_FOOTPRINT, so solids at scale 1 and NODE_SPACING never touch; their
 * heights differ so the silhouette, not only the outline, tells the kind.
 */
export declare const SHAPE_DIMS: Readonly<Record<ShapeName, ShapeDims>>;
/** A shape's widest horizontal diameter at scale 1 (its footprint). */
export declare function footprint(shape: ShapeName): number;
/** The height of a node's solid, in world units, at the scale it is drawn. */
export declare function solidHeight(shape: ShapeName, scale: number): number;
/** One solid, ready for a matrix: its centre and its uniform scale. */
export interface Instance {
    id: string;
    /** The solid's centre: its base raised by half its drawn height. */
    position: P3;
    scale: number;
}
/** Where every node's solid stands, per shape, and where each id lives in those lists. */
export interface Placement {
    shapes: Map<ShapeName, Instance[]>;
    /** id → its shape and index in that shape's list. */
    index: Map<string, {
        shape: ShapeName;
        i: number;
    }>;
    /** id → its floor, base and the height of its drawn solid (for curves, stairs and labels). */
    ends: Map<string, End>;
}
/** Where a link may start or end: a node's floor, the base of its solid and its drawn height. */
export interface End {
    floor: string;
    base: P3;
    height: number;
}
/**
 * The instance lists of a scene. A node's drawn scale is its own (a team, a
 * quantity) times its floor plan's `nodeScale`, so a dense floor shrinks its
 * solids rather than overlapping them. A node whose floor has no plan keeps
 * its own scale. A repeated id is drawn once (the first).
 */
export declare function placeInstances(scene: Scene): Placement;
/** Segments per sampled curve. Constant, so a batch's size is 6 · N floats per link. */
export declare const CURVE_SEGMENTS = 24;
/** How far a same-floor curve floats above the slab top, so it never z-fights it. */
export declare const CURVE_LIFT = 0.04;
/**
 * A same-floor link: a quadratic curve on the slab top, lifted CURVE_LIFT,
 * whose control point is the chord's midpoint pulled toward the slab centre
 * (the Y axis) by `bend`: 0 straight, 1 through the centre.
 */
export declare function floorCurve(a: P3, b: P3, bend: number): P3[];
/**
 * A link between floors: a cubic "stair" that leaves the upper node's base
 * going down and arrives at the lower node's top going down, so it reads as a
 * drop from one floor onto the other.
 */
export declare function stairCurve(upperBase: P3, lowerTop: P3): P3[];
/** The two link batches: segment endpoint pairs, xyz each (6 floats per segment). */
export interface LineBatches {
    lit: Float32Array;
    rest: Float32Array;
}
/**
 * The link batches for a paint. Only `paint.links` are drawn (A5); a link
 * with an end the scene does not hold is skipped. The drawing follows the
 * scene: two ends on one floor are a curve on that slab; otherwise a stair,
 * from whichever end stands higher.
 */
export declare function lineBatches(scene: Scene, paint: Paint, placement: Placement): LineBatches;
/** Everything a paint draws: the scene's instances with their roles, and the two link batches. */
export interface Batches {
    shapes: Map<ShapeName, (Instance & {
        role: Role;
    })[]>;
    lines: LineBatches;
}
/** A node the paint does not mention is at rest. */
export declare function roleOf(paint: Paint, id: string): Role;
/** The whole draw list of a scene under a paint. */
export declare function buildBatches(scene: Scene, paint: Paint): Batches;
/** Segments in a full circle (rims and circle decos). */
export declare const CIRCLE_SEGMENTS = 96;
/** Segments in an arc band, per full turn. */
export declare const ARC_SEGMENTS_PER_TURN = 96;
/** The slab's top face height for a floor whose slab is centred at `y`. */
export declare function slabTop(y: number): number;
/**
 * One floor's line work, as segment pairs: the rim at the top and bottom
 * faces and every circle deco on the top (lifted a hair). One draw call.
 */
export declare function floorLines(y: number, decos: readonly Deco[]): Float32Array;
/**
 * One floor's arc bands as triangles (xyz per vertex, three vertices each),
 * flat on the slab top: a band from r0 to r1 between angles a0 and a1
 * (radians, in the slab's x–z plane: x = r cos a, z = r sin a). One draw call.
 */
export declare function floorBands(y: number, decos: readonly Deco[]): Float32Array;
/** How far a ribbon's curves bow toward the slab's centre: 0 straight, 1 through it. */
export declare const RIBBON_PULL = 0.85;
/** How far a faded solid's ink is mixed toward the background. */
export declare const FADED_MIX = 0.78;
/** How far a filtered solid's ink is mixed toward the background: nearly gone, still drawn. */
export declare const FILTERED_MIX = 0.94;
/** A CSS colour as [r, g, b] in 0..255. Accepts #rgb, #rrggbb and rgb()/rgba(); refuses the rest. */
export declare function parseColour(css: string): [number, number, number];
/** A CSS colour the renderer reads, normalised to #rrggbb. */
export declare function toHex(css: string): string;
/** `a` mixed toward `b` by `t` (0 = a, 1 = b), as #rrggbb. */
export declare function mix(a: string, b: string, t: number): string;
/** A role's colour from the theme (A5). Nothing else decides a solid's colour. */
export declare function roleColour(role: Role, theme: StackTheme): string;
/** The stack's bounding sphere: the camera's target and its fitted half-extent. */
export interface Bounds {
    centre: P3;
    radius: number;
}
/**
 * The stack's bounding sphere, from the floors' heights and SLAB_RADIUS only,
 * so it depends on the floor count and never on the camera: a sphere of
 * radius hypot(SLAB_RADIUS, half the stack's height) around its middle, with
 * a small margin. An empty scene gets one slab's sphere.
 */
export declare function stackBounds(scene: Scene): Bounds;
/** A camera pose: where it stands, where it looks and which way is up on screen. */
export interface Pose {
    position: P3;
    target: P3;
    up: P3;
    /** Unit vectors of the screen's right and up, and of the view direction (into the screen). */
    right: P3;
    forward: P3;
}
/**
 * The camera's pose for a yaw and tilt (degrees) around the bounds' centre,
 * standing `3 · radius` away. Tilt 0 looks straight down, 90 side-on; up is
 * the direction of rising elevation, so it is defined at every tilt,
 * top-down included. Tilt is clamped to [0, 90].
 */
export declare function cameraPose(cam: StackCamera, b: Bounds): Pose;
/** An orthographic frustum, in camera space. */
export interface Frustum {
    left: number;
    right: number;
    top: number;
    bottom: number;
    near: number;
    far: number;
}
/**
 * The frustum for the fitted radius, the reader's zoom and the canvas size.
 * The sphere fits the shorter side at zoom 1; zoom 2 shows half as much. It
 * reads no angle, so orbiting can never change the scale (A3).
 */
export declare function orthoFrustum(radius: number, zoom: number, width: number, height: number): Frustum;
/**
 * A world point in CSS pixels of a canvas, through a pose and frustum; null
 * when it lies outside the near and far planes (behind the camera included).
 */
export declare function projectOrtho(p: P3, pose: Pose, f: Frustum, width: number, height: number): {
    x: number;
    y: number;
} | null;
