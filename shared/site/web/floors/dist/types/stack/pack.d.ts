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
}
/** Pack one floor: its regions and groups, then its unplaced buckets, in shelves. */
export declare function packFloor(tree: FloorTree): FloorPack;
/** Pack every floor of a group tree, by floor id. */
export declare function packFloors(trees: readonly FloorTree[]): Map<string, FloorPack>;
