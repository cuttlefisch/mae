import { type P3, type Paint, type Role, type Scene, type SceneFloor, type SceneRegion, type SlabRect, type ShapeName, type StackCamera, type StackTheme } from "./contract";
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
 * NODE_FOOTPRINT, so solids up to scale 1.3 a LEAF_PITCH apart never touch; their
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
/** A box of its own size: a rack elevation's block or mark (B9). */
export interface BoxInstance {
    id: string;
    /** The box's centre. */
    position: P3;
    /** Width, height, depth. */
    size: P3;
}
/** Where every node's solid stands, per shape, and where each id lives in those lists. */
export interface Placement {
    shapes: Map<ShapeName, Instance[]>;
    /** Rack elevation items' blocks: one per block, several for an item on several Us. */
    blocks: BoxInstance[];
    /** Ghost and conflict marks, by kind. */
    marks: {
        ghost: BoxInstance[];
        conflict: BoxInstance[];
    };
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
 * The instance lists of a scene. The packing keeps leaves a pitch apart, so a
 * node's drawn scale is its own (a team, a quantity). A repeated id is drawn
 * once (the first). A region is no solid: its end is the centre of its
 * rectangle, at height 0, so a link to a rack lands on the rack's outline.
 */
export declare function placeInstances(scene: Scene): Placement;
/** Segments per sampled curve. Constant, so a batch's size is 6 · N floats per link. */
export declare const CURVE_SEGMENTS = 24;
/** How far a same-floor curve floats above the slab top, so it never z-fights it. */
export declare const CURVE_LIFT = 0.04;
/** How high a same-floor arc rises, per world unit of its chord. */
export declare const ARC_RISE = 0.18;
/**
 * A same-floor link: a quadratic arc rising over the slab, so it clears the
 * solids it passes and never runs under a region's outline. It starts and
 * ends on the slab top, lifted CURVE_LIFT, and peaks ARC_RISE per unit of
 * its chord above it.
 */
export declare function floorCurve(a: P3, b: P3): P3[];
/**
 * A link between floors: a cubic "stair" that leaves the upper node's base
 * going down and arrives at the lower node's top going down, so it reads as a
 * drop from one floor onto the other.
 */
export declare function stairCurve(upperBase: P3, lowerTop: P3): P3[];
/** The two link batches: segment endpoint pairs, xyz each (6 floats per segment). */
export interface LineBatches {
    selected: Float32Array;
    rest: Float32Array;
    /**
     * With a focused floor, the rest links with neither end on it: drawn
     * fainter than `rest`, so they do not veil the floor read through them.
     * Empty when no floor is focused.
     */
    away: Float32Array;
}
/**
 * A logical link (E7) is drawn dotted (B10), so it is never read as a cable:
 * a dot every DOT_GAP_PX along its curve. Dashes, every other segment of the
 * curve, were as long as the link was ("a bit off", the owner, 2026-12-07):
 * a long link's read as broken cable, a short one's as specks. The dots stay
 * in their batch: no material and no draw call of their own.
 */
export declare const DOT_GAP_PX = 7;
/**
 * The world distance between two dots: DOT_GAP_PX at `zoom`, on a canvas
 * whose short side is `short` px, for a stack of radius `radius` (the
 * orthographic frustum's scale, `orthoFrustum`).
 */
export declare function dotSpacing(radius: number, zoom: number, short: number): number;
/**
 * Push a sampled curve as dots `spacing` apart along it, the first half a
 * gap in: each a segment DOT_LENGTH_SHARE of a gap long, along the curve.
 * At least one dot, at the middle, however short the curve.
 */
export declare function pushDots(out: number[], pts: readonly P3[], spacing: number): void;
/**
 * The link batches for a paint. Every link in `paint.links` is drawn (B7); a
 * link with an end the scene does not hold is skipped. A selected region's
 * outline joins the selected batch, so selecting a rack outlines it in the
 * accent on its own floor and on every floor that groups by it. A logical
 * link's dots are `spacing` apart (`dotSpacing`), by default as they are at
 * zoom 1 on a 1000 px canvas.
 */
export declare function lineBatches(scene: Scene, paint: Paint, placement: Placement, spacing?: number): LineBatches;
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
/** Segments per rounded corner of a slab's rim. */
export declare const CORNER_SEGMENTS = 8;
/**
 * A slab's outline: a rectangle of `width` × `depth` centred on the origin,
 * with corners rounded by SLAB_CORNER (or less, for a small slab), as a
 * closed polygon in the x–z plane. The renderer extrudes the same polygon.
 */
export declare function slabOutline(width: number, depth: number): [number, number][];
/** A rectangle's centre in world x and z: its x and z are its corner. */
export declare function rectCentre(r: {
    x: number;
    z: number;
    w: number;
    d: number;
}): [number, number];
/** The slab's top face height for a floor whose slab is centred at `y`. */
export declare function slabTop(y: number): number;
/**
 * One floor's line work, as segment pairs: the rim of the top face, every
 * flat region's outline on the top (lifted a hair), and each block's top
 * outline and its four upright edges. One draw call. No rim at the bottom
 * face: the top's helps a floor read, the bottom's was clutter (the owner,
 * 2026-12-07).
 */
export declare function floorLines(floor: SceneFloor, regions: readonly SlabRect[], blocks?: readonly RegionBlock[]): Float32Array;
/**
 * How high a region's block stands on its slab, and how much higher for each
 * region it sits inside, so a room steps up from its site and a rack's
 * region from its room. The tallest stays under the lowest solid (a
 * component, 0.5), so what a region holds stands out of it.
 */
export declare const REGION_RISE = 0.08;
export declare const REGION_STEP = 0.05;
export declare const REGION_RISE_MAX = 0.25;
/** What a block is tinted as (Amendment 5): a place, a room, a rack, or a group named after a parent elsewhere. */
export type RegionTint = "place" | "room" | "rack" | "group";
/** A region's tint: a group's is "group"; else by its kind, a place for any kind but a room or a rack. */
export declare function regionTint(r: Pick<SceneRegion, "role" | "kind">): RegionTint;
/** A region drawn as a block: its rectangle, how high it stands, how deep it is nested, and its tint. */
export interface RegionBlock extends SlabRect {
    key: string;
    h: number;
    depth: number;
    tint: RegionTint;
}
/**
 * The blocks a scene's regions stand as: a place (`region`) or a group named
 * after a parent on another floor (`group`), never an unplaced bucket, which
 * names a kind rather than a place and stays an outline. A region's depth is
 * how many other blocks on its floor hold it; equal rectangles hold each
 * other, so each counts the other once and the later one steps up.
 */
export declare function regionBlocks(regions: readonly SceneRegion[]): RegionBlock[];
/** How far a faded solid's ink is mixed toward the background. */
export declare const FADED_MIX = 0.78;
/** How far a filtered solid's ink is mixed toward the background: nearly gone, still drawn. */
export declare const FILTERED_MIX = 0.94;
/** An opacity a CSS variable holds: a number above 0 and at most 1, else `fallback`. */
export declare function unitOpacity(css: string, fallback: number): number;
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
    /**
     * The corners of every slab, at its underside and at the top of its tallest
     * solid: what Home frames (camera-step.ts). Absent, Home is the sphere fit.
     */
    hull?: P3[];
}
/**
 * A rectangle's eight corners on a slab at height `y`: from the slab's
 * underside to the top of the tallest solid, as slabCorners spans its floor.
 * What `reveal` frames for a region (reveal.ts).
 */
export declare function rectCorners(y: number, r: {
    x: number;
    z: number;
    w: number;
    d: number;
}): P3[];
/**
 * A floor's eight corners: its slab's underside, and the top of the tallest
 * solid that can stand on it. What Home frames, and what a floor's label
 * keeps clear of.
 */
export declare function slabCorners(f: {
    y: number;
    width: number;
    depth: number;
    away?: {
        x: number;
        z: number;
        w: number;
        d: number;
    } | undefined;
}): P3[];
/**
 * The stack's bounding sphere, from the floors' heights and slab sizes only,
 * so it never depends on the camera: a sphere around the stack's middle whose
 * radius covers the widest slab's half-diagonal and half the stack's height,
 * with a small margin. An empty scene gets EMPTY_RADIUS.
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
 * The camera's pose for a yaw and tilt (degrees) around its target (the
 * bounds' centre when it has none), standing `3 · radius` away. Tilt 0 looks
 * straight down, 90 side-on; up is the direction of rising elevation, so it
 * is defined at every tilt, top-down included. Tilt is clamped to [0, 90].
 * The reducer keeps the target within the sphere, so the stack stays between
 * the near and far planes (camera-step.ts).
 */
export declare function cameraPose(cam: Pick<StackCamera, "yaw" | "tilt"> & {
    zoom?: number;
    target?: P3;
}, b: Bounds): Pose;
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
/** The middle of a link's drawn curve: where its count is written (B10). */
export declare function linkMidpoint(a: End, b: End): P3;
