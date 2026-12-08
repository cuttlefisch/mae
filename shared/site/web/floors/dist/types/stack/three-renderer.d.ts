import { type Renderer, type Role } from "./contract";
/**
 * Opacities of a focused floor and of a context floor (one out of focus). A
 * context floor is a ghost: at 0.3 the floors above a focused one still
 * veiled it (seen on the real map), so its slab, rims and solids keep only
 * enough to say where it is.
 */
export declare const SLAB_OPACITY: {
    focused: number;
    context: number;
};
/**
 * A slab's sides, denser than its top so it reads as one plate rather than
 * two outlines a gap apart (the owner's check on the real map, 2026-12-07).
 */
export declare const SLAB_SIDE_OPACITY: {
    focused: number;
    context: number;
};
/**
 * A region's block: a tint that says "inside", light enough to see what it
 * holds. Its opacity is the theme's (`--floors-region-opacity`); a context
 * floor's blocks keep this share of it, fading with their floor. The owner
 * found 0.16 and then 0.3 too faint on the real map, and asked for 0.8, the
 * slider's top (2026-12-07).
 */
export declare const BLOCK_CONTEXT_SHARE = 0.2;
/** The block opacity when the theme's is not a number in 0..1. */
export declare const BLOCK_OPACITY_FALLBACK = 0.8;
export declare const LINE_OPACITY: {
    focused: number;
    context: number;
};
/**
 * How long a floor takes to fade into or out of focus, in ms. Changed at
 * once, its blocks' colours appeared and vanished abruptly (the owner,
 * 2026-12-07); eased, the slab, its rims and its blocks fade together.
 */
export declare const FADE_MS = 240;
/** A floor's opacities at a focus level from 0 (context) to 1 (focused); its blocks follow it. */
export declare function floorOpacities(level: number, blockOpacity: number): {
    slab: number;
    side: number;
    lines: number;
    blocks: number;
};
/** A floor's parts, in the order they are painted. */
export type FloorPart = "slab" | "blocks" | "lines";
/** The render order of the see-through things drawn over every floor: ghosts and marks. */
export declare const OVER_FLOORS_ORDER = 100000;
/** The links', last: over the ghosts as well. */
export declare const LINKS_ORDER: number;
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
export declare function floorRenderOrder(rank: number, part: FloorPart): number;
/**
 * Whether an element is drawn solid rather than see-through: on a floor in
 * focus (or none is), and neither faded by a selection nor filtered out.
 */
export declare function drawnSolid(role: Role, floor: string | undefined, focus: string | null): boolean;
/** A focus level moved toward its target by `dt` ms of a FADE_MS fade; never past it. */
export declare function stepLevel(level: number, target: number, dt: number): number;
/** The three.js renderer. Throws FloorsWebGLUnavailable when the browser gives no WebGL. */
export declare function createThreeRenderer(canvas: HTMLCanvasElement): Renderer;
