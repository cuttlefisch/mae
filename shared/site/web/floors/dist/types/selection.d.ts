import type { FloorModel } from "./model";
/** A link a selection reveals, drawn between floors or into the stack. */
export interface Stair {
    from: string;
    to: string;
    /** link: a typed link; anchor: a placement one hop down; covers / links-to: a tie. */
    kind: "link" | "anchor" | "covers" | "links-to";
    rel: string;
}
/** Everything a selection is tied to, and the stairs that show it. */
export interface Ties {
    ids: Set<string>;
    stairs: Stair[];
}
export declare function ties(model: FloorModel, selected: string | null): Ties;
export interface Filters {
    /** Kinds hidden by the reader. */
    hideKinds?: ReadonlySet<string>;
    /** Statuses hidden by the reader (e.g. retired). */
    hideStatuses?: ReadonlySet<string>;
}
/** D7a's tiers, most opaque first. */
export declare const TIERS: {
    readonly selected: 1;
    readonly focused: 0.9;
    readonly context: 0.28;
    readonly filtered: 0.06;
};
/**
 * Each element's opacity, per element and never per floor: the selection and
 * everything tied to it are opaque on every floor; then the focused floor's other
 * elements; then the context floors', faded; elements a filter excludes are nearly
 * transparent but stay drawn, so the layout never shifts. With no focused floor,
 * every floor is focused.
 */
export declare function opacity(model: FloorModel, selected: string | null, focus: string | null, filters?: Filters): Map<string, number>;
