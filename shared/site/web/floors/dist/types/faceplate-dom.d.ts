import { type CellState, type PortPathStep } from "./faceplate";
import type { FloorModel } from "./model";
/** The faceplate's words. */
export interface FaceplateStrings {
    conflict: string;
    disabled: string;
    confirmed: string;
    stated: string;
    model: string;
    empty: string;
    /** A grid with no member or module. */
    chassis: string;
    /** The strip of logical interfaces. */
    logical: string;
    /** The list of a picked port's path. */
    path: string;
    /** The key to the marks. */
    legend: string;
    /** Before a panel position in a path ("position 12"), and in a position's name. */
    position: string;
    /** A patch panel's grid of positions. */
    positions: string;
}
/** The words for a locale ("es…" Spanish, anything else English), with a host's overrides. */
export declare function faceplateStrings(locale: string, over?: Partial<FaceplateStrings>): FaceplateStrings;
/** Each state's mark: never colour alone (WCAG 1.4.1). An empty port has none. */
export declare const STATE_MARKS: Record<CellState, string>;
/** What was picked: a port and the path through it. */
export interface FaceplatePick {
    node: string;
    port: string;
    path: PortPathStep[];
}
export interface FaceplateOptions {
    /** "es…" for Spanish words, anything else English. Default: the document's lang. */
    locale?: string;
    strings?: Partial<FaceplateStrings>;
    /** A cell was picked, or the pick cleared (null). */
    onPick?: (pick: FaceplatePick | null) => void;
    /**
     * The heading level of the grids' titles, 2 to 6 (default 3), to sit under
     * the host's own heading (WCAG 1.3.1). Anything else is the default.
     */
    headingLevel?: number;
}
export interface FaceplateHandle {
    /** Pick a port (as a click does), or clear with null; an unknown port clears. */
    pick(port: string | null): void;
    destroy(): void;
}
/**
 * Draw a device's faceplate into `host` (emptied first): its grids, its
 * logical strip, a key to the marks, and a picked port's path. A node with
 * no port table draws nothing.
 */
export declare function renderFaceplate(host: HTMLElement, model: FloorModel, id: string, options?: FaceplateOptions): FaceplateHandle;
