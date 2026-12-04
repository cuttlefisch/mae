import type { FloorModel, MapNode, USpan } from "../model";
/** One run of Us, top-down. `u` is [low, high]. */
export type ElevationRow = {
    kind: "item";
    u: USpan;
    id: string;
} | {
    kind: "shelf";
    u: USpan;
    ids: string[];
} | {
    kind: "ghost";
    u: USpan;
    ids: string[];
    floors: string[];
} | {
    kind: "conflict";
    u: USpan;
    ids: string[];
} | {
    kind: "free";
    u: USpan;
};
/** A rack's elevation on one floor. */
export interface RackElevation {
    units: number;
    /** Every U exactly once, top-down. */
    rows: ElevationRow[];
    /** The rack's conflicts, as the model gives them, by U. */
    conflicts: {
        u: USpan;
        claims: string[];
    }[];
    /** This floor's items in a conflict: drawn at no U. */
    conflicted: string[];
    /** On a shelf with no U. */
    shelf: string[];
    freeStanding: string[];
    /** No position, or one the model reports it could not draw. */
    unstated: string[];
    /** The model's reason for each member whose position is not drawn. */
    errors: Record<string, string>;
}
/**
 * The elevation of `rack` on `floor`. `members` are the rack's leaves on this
 * floor, in the tree's order; `parentOf` is each node's one placement parent.
 * The rack must carry `elevation` in the model.
 */
export declare function elevationOf(model: FloorModel, rack: MapNode & {
    elevation: {
        units: number;
    };
}, floor: string, members: readonly string[], parentOf: ReadonlyMap<string, string>): RackElevation;
/** The members drawn under the column, in order: conflicted, shelf, free-standing, unstated. */
export declare function belowColumn(e: RackElevation): string[];
