import { type Box } from "./here";
/**
 * A title longer than this many characters is cut, with an ellipsis, so one
 * long name cannot make a label that fits nowhere.
 */
export declare const HERE_MAX_TITLE_CHARS = 40;
/**
 * The label's size when the browser cannot measure it (not yet laid out, or a
 * test DOM): a character's width and a line's height at the label's type size,
 * and the label's padding, in CSS px. Over-estimating is the safe side: the
 * box placed is then at least as large as what is drawn.
 */
export declare const HERE_EST_CHAR_PX = 7.5;
export declare const HERE_EST_LINE_PX = 16;
export declare const HERE_EST_PAD_PX = 6;
export interface HereTarget {
    x: number;
    y: number;
    r: number;
    title: string;
}
export interface Here {
    /** Show one pin per target, placed clear of the obstacles and of each other. */
    update(targets: readonly HereTarget[], obstacles: readonly Box[], viewport: {
        w: number;
        h: number;
    }): void;
    hide(): void;
    destroy(): void;
}
/** A title cut to HERE_MAX_TITLE_CHARS characters, counting characters, not code units. */
export declare function hereTitle(title: string): string;
/** Create the pin layer on the overlay. Nothing shows until `update`. */
export declare function createHere(overlay: HTMLElement, locale: string): Here;
