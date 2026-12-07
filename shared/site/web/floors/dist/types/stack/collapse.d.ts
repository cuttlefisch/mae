import { type DrawnLink, type P3, type Role, type Scene } from "./contract";
import type { FloorTree, RegionRole } from "./group-tree";
/** A point or offset on screen, in CSS px. */
export interface ScreenVec {
    x: number;
    y: number;
}
/** A collapsed region. */
export interface Collapsed {
    floor: string;
    /** The tree key ("r:…" or "g:…"). */
    key: string;
    /** The region's node id: a region's own, or a group's parent's; an unplaced bucket's kind. */
    id: string;
    role: RegionRole;
    /** The id its hidden contents' links end at (`collapsedEnd`). */
    end: string;
    /** The map nodes it hides on its floor: leaves and the regions inside it. */
    count: number;
}
/** What a camera collapses. */
export interface Collapse {
    /** By `collapsedEnd(floor, key)`, in floor and tree order. */
    regions: Map<string, Collapsed>;
    /** Every hidden node id, and every hidden region's tree key on its floor, to its region's `end`. */
    hidden: Map<string, string>;
}
/** The internal id a collapsed region's links end at: never a node id (it starts with NUL). */
export declare function collapsedEnd(floor: string, key: string): string;
/** The key `Collapse.hidden` holds a hidden region under. */
export declare function hiddenRegion(floor: string, key: string): string;
/**
 * Room for a browser snapping a box to whole pixels when it hit-tests, in CSS
 * px: Chromium sent a click 0.58 px outside a target's box to that target.
 */
export declare const SNAP_PX = 1;
/** How far apart, on one screen axis, two targets' centres must be for a click at either's centre to land on it. */
export declare function clearance(hit: number): number;
/**
 * Whether two targets `v` px apart can be told apart by a click at either's
 * centre: `clear` px apart on one axis (default `clearance(hit)`; B13 tries others).
 */
export declare function apart(v: ScreenVec, hit: number, clear?: number): boolean;
/**
 * Whether the neighbours in a grid of `n` leaves are apart on screen: none
 * for one leaf, those across for one row, and across, down and both
 * diagonals for more.
 */
export declare function leavesClickable(screen: (v: P3) => ScreenVec, hit: number, n: number, clear?: number): boolean;
/** Whether a w by d rectangle's screen box holds a whole target. */
export declare function holdsTarget(size: {
    w: number;
    d: number;
}, screen: (v: P3) => ScreenVec, hit: number): boolean;
/** How many leaves of one kind a placed region holds before Home folds it. */
export declare const FOLD_ALIKE = 4;
/**
 * The placed regions Home folds, as `hiddenRegion(floor, key)`, at any depth:
 * `min` or more of their own leaves share a kind drawn as a component or a
 * person, and they hold no network or physical gear: no leaf drawn as a
 * rack, and no rack among the regions directly inside them. A group (named after a parent on another floor), an unplaced bucket
 * (one kind by construction) and a rack given a height (B9) never fold so.
 */
export declare function crowdedRegions(trees: readonly FloorTree[], kindOf: (id: string) => string | undefined, min?: number): Set<string>;
/**
 * The regions a camera collapses, per floor (B11). `size` gives a region's
 * rectangle by floor and tree key (the scene's regions); `screen` maps a
 * world offset to a screen offset (linear with the orthographic camera);
 * `centre` gives a leaf's target centre in the world (a rack's items, drawn
 * as blocks, are not asked); `fold` names regions, as `hiddenRegion(floor,
 * key)`, collapsed whatever their grids (`crowdedRegions`, at Home and out).
 */
export declare function collapseFloors(trees: readonly FloorTree[], size: (floor: string, key: string) => {
    w: number;
    d: number;
} | undefined, screen: (v: P3) => ScreenVec, hit: number, centre: (id: string) => P3 | undefined, clear?: number, fold?: ReadonlySet<string>): Collapse;
/**
 * Whether an element is drawn as a collapsed region or hidden in one. Only a
 * region's own node is the region: a group is named after a parent drawn
 * elsewhere, and an unplaced bucket after a kind.
 */
export declare function isFolded(c: Collapse, id: string): boolean;
/** One place an id is drawn: its node on its floor, or a region named after it (`key`). */
export interface Appearance {
    floor: string;
    key?: string;
    role?: RegionRole;
}
/**
 * How a collapse folds an id, for what the reader can see of it. An id may be
 * drawn more than once: a rack's node on its floor, and its group (B3) on
 * another. Each appearance is hidden in a collapsed region ("inside"), a
 * region of its own drawn as a chip ("self"), or shown: a node, an open
 * region, or a group's chip, which names the id and opens on double-click.
 * Any appearance shown gives false; else a chip gives "self"; else "inside".
 * No appearance gives false. An unplaced bucket names a kind, never an id.
 */
export declare function foldSeen(c: Collapse, id: string, seen: readonly Appearance[]): "self" | "inside" | false;
/** No region collapsed. */
export declare const NOTHING_COLLAPSED: Collapse;
/** Whether two collapses hide the same regions (the scene need not be rebuilt). */
export declare function sameCollapse(a: Collapse, b: Collapse): boolean;
/**
 * The scene a collapse draws: what it hides removed (nodes, regions, and the
 * rack columns and marks inside a collapsed region), and each collapsed
 * region's centre added as the end of the links it now stands for.
 */
export declare function collapsedScene(scene: Scene, c: Collapse): Scene;
/**
 * The links a collapse draws: an end it hides moves to its region's centre;
 * a link both of whose ends land in one region is not drawn; links that now
 * join the same two ends are one, merged as lit.ts merges a pair (ports add,
 * dashed only if every one is logical, selected if any is).
 */
export declare function collapsedLinks(links: readonly DrawnLink[], c: Collapse, floorOf: (id: string) => string | undefined): DrawnLink[];
/**
 * What lights each collapsed region (B11: semantic zoom, never a filter): the
 * strongest of "selected" and "tied" among what it hides, by its end.
 */
export declare function litCollapsed(c: Collapse, roles: ReadonlyMap<string, Role>): Map<string, Role>;
