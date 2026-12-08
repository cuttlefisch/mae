import type { FloorModel, Link, Position } from "../model";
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
/**
 * What `whereIs` answers for a node with two placement targets or on a
 * placement cycle: the tree places it nowhere, and nothing picks one of its
 * parents (ADR-121 Amendment 1, E4). Compare with `isAmbiguous`, never with a
 * string of your own.
 */
export declare const AMBIGUOUS: "ambiguous";
export type Ambiguity = typeof AMBIGUOUS;
/** Where a node is physically, as the group tree draws it. */
export interface Whereabouts {
    /**
     * Its containers, root first, ending with the one it rests in (never
     * itself), across floors. Empty when it is placed in nothing.
     */
    path: PathStep[];
    /** Its place in the rack it rests on, when the model gives one (E6). */
    position?: Position;
}
/** Whether `whereIs` found the node's place ambiguous. */
export declare function isAmbiguous(w: Whereabouts | Ambiguity | undefined): w is Ambiguity;
/**
 * Where `id` is (a sidebar's «where is it physically»), from the placement
 * the view draws, never from link relations: a stack's members are inside
 * the stack, and a stack that gathers them stands where they did.
 * `AMBIGUOUS` for a node with two parents or on a cycle; `undefined` for an
 * id that is not a node. A path stops at an ambiguous container: what lies
 * above it is not known.
 */
export declare function whereIs(model: FloorModel, id: string): Whereabouts | Ambiguity | undefined;
/** Per floor, in floor order: the nested regions, the unplaced and the ambiguous (B3). */
export declare function groupTree(model: FloorModel): FloorTree[];
/**
 * The links to draw (B3, B7): every model link except one joining a region
 * and anything inside it at any depth. A same-floor placement edge is such a
 * link, so it is never drawn; a placement edge between floors is drawn.
 * Model order is kept.
 */
export declare function drawnLinks(model: FloorModel, trees: readonly FloorTree[]): Link[];
