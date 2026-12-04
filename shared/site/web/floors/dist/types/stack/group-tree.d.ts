import type { FloorModel, Link } from "../model";
import { type RackElevation } from "./elevation";
/** What a region in the tree is. */
export type RegionRole = "region" | "group" | "unplaced";
/** One step of a containment path. */
export interface PathStep {
    id: string;
    label: string;
}
/** A rectangle in the tree: a region, a group or an unplaced bucket. */
export interface TreeRegion {
    /** Unique on its floor: "r:<node id>", "g:<parent id>" or "u:<kind>". */
    key: string;
    role: RegionRole;
    /** The node id (a region, or a group's parent), or the kind (unplaced). */
    id: string;
    label: string;
    /**
     * Where it is, root first, ending with its own node (region) or the parent
     * it is named after (group), across floors. Empty for an unplaced bucket.
     */
    path: PathStep[];
    /** The leaves directly inside, in `byLabel` order. */
    members: string[];
    /** The regions directly inside, in `byLabel` order. */
    children: TreeRegion[];
    /**
     * When its node is a rack the model gives a height (B9): its members by U,
     * top-down, and the lists under the column. `members` still lists every
     * leaf, in `byLabel` order.
     */
    elevation?: RackElevation;
}
/** A node the view will not place, and why. */
export interface Ambiguous {
    id: string;
    reason: "two-parents" | "cycle";
    /** Its placement targets, sorted. */
    parents: string[];
}
/** One floor's tree. */
export interface FloorTree {
    floor: string;
    /** Top-level regions and groups, in path order. */
    regions: TreeRegion[];
    /** By kind, in kind order. A bucket may hold an ambiguous region as a child. */
    unplaced: TreeRegion[];
    /** Two parents or a cycle, by id. Each is also in `unplaced`. */
    ambiguous: Ambiguous[];
}
/** The one order (see the header): label, then id. */
export declare function byLabel(a: PathStep, b: PathStep): number;
/** Per floor, in floor order: the nested regions, the unplaced and the ambiguous (B3). */
export declare function groupTree(model: FloorModel): FloorTree[];
/**
 * The links to draw (B3, B7): every model link except one joining a region
 * and anything inside it at any depth. A same-floor placement edge is such a
 * link, so it is never drawn; a placement edge between floors is drawn.
 * Model order is kept.
 */
export declare function drawnLinks(model: FloorModel, trees: readonly FloorTree[]): Link[];
