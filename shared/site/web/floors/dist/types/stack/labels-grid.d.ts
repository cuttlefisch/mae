/** A label that wants a place: its box in CSS px (x, y = top-left corner). */
export interface LabelCandidate {
    id: string;
    x: number;
    y: number;
    w: number;
    h: number;
    /** Higher is placed first. */
    priority: number;
    /** Placed even over others (the selection, the pin). Still not placed off-screen. */
    force?: boolean;
    /** Takes clicks, so it is not placed over a hit target (unless forced). */
    clickable?: boolean;
}
/** A placed label's box. */
export interface PlacedLabel {
    id: string;
    x: number;
    y: number;
    w: number;
    h: number;
}
/** The grid's cell side in CSS px: about one short label wide. */
export declare const LABEL_CELL = 64;
/** Whether two boxes share interior area (touching edges do not collide). */
export declare function overlaps(a: PlacedLabel, b: PlacedLabel): boolean;
/**
 * Place labels greedily, in `order`: a candidate wholly inside the viewport
 * is placed when it is forced, or overlaps no label placed before it and,
 * when it is clickable, no box in `targets`. Returns the placed labels in
 * placement order. Forced labels may overlap each other and any target.
 */
export declare function placeLabels(candidates: readonly LabelCandidate[], width: number, height: number, targets?: readonly PlacedLabel[]): PlacedLabel[];
/** The same pass, checking every placed box: O(n²). The reference `placeLabels` must equal. */
export declare function placeLabelsBrute(candidates: readonly LabelCandidate[], width: number, height: number, targets?: readonly PlacedLabel[]): PlacedLabel[];
