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
/**
 * Cuerdas' groups: by region when the model declares one, else by what the
 * node rests on, else by kind. Ordered by key, so one added node shifts the
 * ring by at most one slot.
 */
export declare function chordGroups(model: FloorModel, floorId: string): Group[];
/**
 * Cuerdas: a chord diagram of the floor's groups. Each group is an arc of the
 * ring with its nodes; the same-floor links between two groups are one ribbon
 * whose width is their count, each group's arc shared among its ribbons in
 * proportion. Links inside one group make no ribbon. A node's own chords are
 * drawn only for the selection (A5), bowed by `bend`.
 */
export declare const chords: LayoutFn;
/**
 * Anillos: a sunburst of the floor's hierarchy. The inner ring is the
 * region (or, without one, the kind), the middle ring what the nodes rest on
 * (absent for a node that rests on nothing), and the nodes sit on the outer
 * ring, every node one equal slot. Ordered by keys then label, so one added
 * node shifts the ring by at most one slot.
 */
export declare const rings: LayoutFn;
/** Globos: one packed disc per group, its members in a sunflower. */
export declare const bubbles: LayoutFn;
export declare function layoutFor(name: LayoutName): LayoutFn;
