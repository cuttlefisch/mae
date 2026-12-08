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
    /**
     * Never lost (a floor's name): when none of its places is free, it takes
     * the first of them wholly on screen that overlaps no label placed before
     * it, else the first wholly on screen, over the hit targets if it must.
     */
    keep?: boolean;
    /**
     * Takes clicks, so it is not placed over a hit target (unless forced):
     * `true`, no part of it; `"centre"`, not its centre (it is drawn under the
     * targets, so they keep their clicks where it overlaps them).
     */
    clickable?: boolean | "centre";
    /**
     * Other places it may stand, tried in order when its own box is not free
     * (the cartographer's preferred positions: a region's label inside its
     * block's edge, then outside it, then along the other edge). A forced
     * label takes its own box only.
     */
    alts?: readonly {
        x: number;
        y: number;
        w: number;
        h: number;
    }[];
}
/** A placed label's box. */
export interface PlacedLabel {
    id: string;
    x: number;
    y: number;
    w: number;
    h: number;
    /** Which of its `alts` it took, from 1; absent when it took its own box. */
    at?: number;
}
/** The grid's cell side in CSS px: about one short label wide. */
export declare const LABEL_CELL = 64;
/**
 * A box's centre as a box: one CSS px square, so a target whose interior
 * holds the centre overlaps it, and one whose edge only touches it does not.
 */
export declare function centreOf(b: PlacedLabel): PlacedLabel;
/** Whether two boxes share interior area (touching edges do not collide). */
export declare function overlaps(a: PlacedLabel, b: PlacedLabel): boolean;
/**
 * Place labels greedily, in `order`: a candidate wholly inside the viewport
 * is placed when it is forced, or overlaps no label placed before it and,
 * when it is clickable, no box in `targets`; a kept one, with no such place,
 * takes its first place on screen clear of labels, else its first on screen. Returns the placed labels in
 * placement order. Forced labels may overlap each other and any target.
 */
export declare function placeLabels(candidates: readonly LabelCandidate[], width: number, height: number, targets?: readonly PlacedLabel[]): PlacedLabel[];
/** The same pass, checking every placed box: O(n²). The reference `placeLabels` must equal. */
export declare function placeLabelsBrute(candidates: readonly LabelCandidate[], width: number, height: number, targets?: readonly PlacedLabel[]): PlacedLabel[];
