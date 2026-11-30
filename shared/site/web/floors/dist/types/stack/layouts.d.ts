import type { FloorModel, MapNode } from "../model";
import { type LayoutFn, type LayoutName, type P2 } from "./contract";
/** A floor's nodes that rest on one thing (or share a kind, resting on nothing). */
export interface Group {
    /** "a:<anchor id>" or "k:<kind>". */
    key: string;
    label: string;
    members: MapNode[];
}
/**
 * A floor's groups: by each node's first anchor (what it rests on), else by
 * kind. Largest first, then by key; members by label, then id. Plain code-unit
 * comparison, never the locale's, so every browser orders alike.
 */
export declare function groupsOf(model: FloorModel, floorId: string): Group[];
/** The largest scale at which every pair of `pts` is at least NODE_SPACING × scale apart, capped at 1. */
export declare function nodeScaleFor(pts: readonly P2[]): number;
/** Cuerdas: one ring, groups as arcs just outside it, same-floor links as deep chords. */
export declare const chords: LayoutFn;
/** Anillos: a sunburst, the groups an inner band, the nodes on the outer ring. */
export declare const rings: LayoutFn;
/** Globos: one packed disc per group, its members in a sunflower. */
export declare const bubbles: LayoutFn;
export declare function layoutFor(name: LayoutName): LayoutFn;
