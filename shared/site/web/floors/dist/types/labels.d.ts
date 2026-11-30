import type { FloorModel } from "./model";
/** Labels longer than this many characters are cut, with an ellipsis. */
export declare const MAX_LABEL_CHARS = 18;
/** A label's text: the name, cut to MAX_LABEL_CHARS, then any count badge. */
export declare function labelText(name: string, quantity?: number): string;
/**
 * The nodes to label, most important first: the selection, then what it is
 * tied to on any floor (by floor, then id), then the focused floor's nodes
 * (by id). With nothing focused and nothing selected, none.
 */
export declare function labelOrder(model: FloorModel, selected: string | null, focused: string | null): string[];
export interface Box {
    x: number;
    y: number;
    w: number;
    h: number;
}
/** A label to place: its node's centre and radius on screen, and its size. */
export interface Candidate {
    id: string;
    cx: number;
    cy: number;
    r: number;
    w: number;
    h: number;
}
export interface Placed {
    id: string;
    box: Box;
}
/** Where a label may go, in order of preference: below, above, right, left. */
export declare function positions(c: Candidate): Box[];
/** Whether two boxes share any area (touching edges do not). */
export declare function overlaps(a: Box, b: Box): boolean;
/**
 * Place `candidates` in their order: each takes the first position inside
 * `bounds` that overlaps no placed label and no obstacle, or is left out.
 */
export declare function placeLabels(candidates: Candidate[], obstacles: Box[], bounds: Box): Placed[];
