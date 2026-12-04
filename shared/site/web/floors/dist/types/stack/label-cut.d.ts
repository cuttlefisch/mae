/** What a label shows, and the name it keeps for assistive tech and the tooltip. */
export interface CutLabel {
    shown: string;
    full: string;
    cut: boolean;
}
/** Appended to a cut label. */
export declare const ELLIPSIS = "\u2026";
/**
 * The longest grapheme prefix of `text` that fits `maxWidth` px with the
 * ellipsis after it, or the whole text when it fits. When not even the
 * ellipsis fits, nothing is shown.
 */
export declare function cutLabel(text: string, maxWidth: number, measure: (s: string) => number): CutLabel;
