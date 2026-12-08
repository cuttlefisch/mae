import type { USpan } from "../model";
import type { FloorTree } from "./group-tree";
/** The distance between two leaf centres in a grid: a footprint plus room for its label. */
export declare const LEAF_PITCH: number;
/** Leaves per grid row. Fixed, so a new leaf appends and moves no other. */
export declare const LEAF_COLUMNS = 4;
/** Sibling regions per shelf. Fixed, for the same reason (see the header). */
export declare const REGIONS_PER_SHELF = 4;
/** Between a region's outline and its contents. */
export declare const REGION_PADDING = 0.4;
/** Above a region's contents: where its outline label is anchored. */
export declare const REGION_HEADER = 0.6;
/** Between two siblings, and between a region's leaf grid and its child shelves. */
export declare const REGION_GAP = 0.5;
/** Between the slab's rim and its contents. */
export declare const SLAB_MARGIN = 1;
/** A rack elevation's width: two leaf pitches, room for a label at rest. */
export declare const ELEVATION_WIDTH: number;
/** One U's depth in a rack elevation. A 42U rack is 6.3 deep, about three and a half leaf pitches. */
export declare const U_PITCH = 0.15;
/** Trimmed from each end of a block, so two items in adjacent Us read as two. */
export declare const BLOCK_INSET = 0.012;
/**
 * Above a rack's column: half a leaf pitch, so an item in the top U stands as
 * far below the rack's label as a grid's first leaf stands below its region's,
 * and the label's button never covers that item's hit target (seen in the
 * browser test: a click on a switch in the top U selected its rack).
 */
export declare const ELEVATION_TOP: number;
/** An axis-aligned rectangle on the slab: min corner and size. */
export interface Rect {
    x: number;
    z: number;
    w: number;
    d: number;
}
/** One floor packed. */
export interface FloorPack {
    floor: string;
    /** The slab's size; its min corner is the origin. */
    width: number;
    depth: number;
    /** Every region, group and unplaced bucket, by its tree key. */
    regions: Map<string, Rect>;
    /** Every leaf's centre. */
    leaves: Map<string, {
        x: number;
        z: number;
    }>;
    /** Every leaf's grid cell (its centre is the leaf's), for hit-testing and tests. */
    cells: Map<string, Rect>;
    /** An elevation item's blocks, one per row it holds, top first (B9). */
    blocks: Map<string, Rect[]>;
    /** Each elevation's column, by its region's tree key. */
    columns: Map<string, Rect>;
    /** The Us an elevation draws that no item on this floor holds: ghosts and conflicts. */
    rackRows: RackRow[];
}
/** A run of Us drawn as a mark, not a solid. */
export interface RackRow {
    /** The elevation's region key. */
    region: string;
    kind: "ghost" | "conflict";
    u: USpan;
    ids: string[];
    rect: Rect;
}
/**
 * SPIKE: boxes per shelf for `n` siblings: REGIONS_PER_SHELF doubled until it
 * is at least sqrt(n), so the shelves stay near square. It depends on the
 * count alone and changes only when the count crosses 16, 64, 256, ...: within
 * a step, an appended sibling still moves nothing before it.
 */
export declare function shelfWidth(n: number): number;
/** Pack one floor: its regions and groups, then its unplaced buckets, in shelves. */
export declare function packFloor(tree: FloorTree): FloorPack;
/** Pack every floor of a group tree, by floor id. */
export declare function packFloors(trees: readonly FloorTree[]): Map<string, FloorPack>;
