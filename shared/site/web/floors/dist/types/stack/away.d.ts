import type { FloorTree } from "./group-tree";
/** A floor's tree split in two: what stands on the slab, and what stands away from it. */
export interface SplitTree {
    estate: FloorTree;
    /** Null when nothing on the floor is external. */
    away: FloorTree | null;
}
/**
 * Splits a floor's tree at its top level. A region or group is away when its
 * root (the first step of its path) is external: an external site takes
 * everything placed in it. An unplaced bucket is away when every node it
 * holds is: the flag is on a kind and a bucket holds one kind, so it is all
 * or none. Order is kept on both sides.
 */
export declare function splitAway(tree: FloorTree, external: (id: string) => boolean): SplitTree;
