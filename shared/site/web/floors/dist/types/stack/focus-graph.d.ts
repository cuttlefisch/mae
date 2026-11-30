import type { FloorModel } from "../model";
/** One note of the graph: the fields of Quartz's contentIndex that it reads. */
export interface GraphEntry {
    slug: string;
    title: string;
    links: string[];
    tags?: string[];
}
/** Keyed by slug. */
export type GraphData = Record<string, GraphEntry>;
/** mount()'s options (its MountOptions). */
export interface FocusGraphOptions {
    data: GraphData | Promise<GraphData>;
    /** The current note's slug; "" for none (no note is current, every link shows). */
    current: string;
    /** The reader opened a note: here a selection, never a page change. */
    navigate: (slug: string) => void;
    /** The graph's own options (its ChordGraphOptions). */
    options?: Record<string, unknown>;
    locale?: string;
}
/** mount()'s handle (its GraphHandle). */
export interface GraphHandle {
    update(current: string, data?: GraphData | Promise<GraphData>): void;
    destroy(): void;
}
/** quartz-chord-graph's mount(), as the host passes it. */
export type FocusGraph = (el: HTMLElement, o: FocusGraphOptions) => GraphHandle;
import type { LayoutName } from "./contract";
export interface FloorGraph {
    /** slug -> entry, in the shape the graph reads. */
    data: GraphData;
    /** Every node on the floor -> its slug. */
    slugOf: Map<string, string>;
    /** The inverse of slugOf. */
    idOf: Map<string, string>;
}
/**
 * One floor as the graph's data. Pure and deterministic.
 *
 * - Folders are the stack's groups (A2): a node's folder is its first anchor
 *   target (labelled with that target's label), or its kind when it rests on
 *   nothing. Group keys are "a:<id>" / "k:<kind>", as the layouts' decos.
 * - A slug is "<folder>/<note>", both segments [a-z0-9-], from the labels.
 *   Groups are visited by key and members by id, so the same model gives the
 *   same slugs whatever the order of its arrays. Collisions, empty or
 *   non-Latin labels and "index" are resolved by `claim`; "/" in a label is
 *   just another separator, so a slug holds exactly one "/".
 * - links: every model link whose two ends are on this floor, listed on its
 *   source (the graph draws a chord either way); self-links and repeats are
 *   dropped, and each list is sorted.
 * - A floor the model does not hold gives empty data.
 */
export declare function floorGraphData(model: FloorModel, floorId: string): FloorGraph;
/**
 * The Quartz variables the vendored stylesheet reads, from the floors theme:
 * - --floors-background: the page surface -> --light;
 * - --floors-ink: text and notes -> --darkgray, --dark; mixed into the
 *   background for --lightgray (borders) and --gray (muted text);
 * - --floors-accent: mixed into the background for --highlight;
 * - --floors-neighbour: accepted for symmetry with the stack's roles; Quartz
 *   has no variable for it (the graph's own neighbour colour is its
 *   `colors` option, hex only);
 * - --floors-font (optional) -> --bodyFont, else "inherit" (the host's font).
 * A variable the theme lacks is left unset, never set to a placeholder.
 */
export declare function quartzVarsFrom(floorsTheme: Record<string, string>): Record<string, string>;
export interface FocusedFloorOptions {
    /** The host's graph mount (`focusGraph`). */
    graph: FocusGraph;
    layout: LayoutName;
    /** The shared selection, on this floor or not. */
    selected: string | null;
    /** The graph's strings ("es-ES", "en-US"); by default the document's lang. */
    locale?: string;
    /** The floors theme's variables (see quartzVarsFrom), set on `el` through the CSSOM. */
    theme?: Record<string, string>;
    /**
     * The reader opened a node in the graph. A request: the host owns the
     * shared selection and calls select() back to make it so.
     */
    onSelect(id: string): void;
}
export interface FocusedFloorHandle {
    /** The shared selection changed. */
    select(id: string | null): void;
    /** The floors view switched layouts: the graph is re-mounted on the same current note. */
    setLayout(layout: LayoutName): void;
    /** Removes the graph's markup and listeners, and the variables set on `el`. */
    destroy(): void;
}
/**
 * Mount the graph view of one floor into `el`.
 *
 * - Only the chosen layout is offered (`layouts` is not passed): the floors
 *   view owns the layout switch, so the graph shows none of its own.
 * - The current note is the selection when it is on this floor; otherwise
 *   (nothing selected, or a node on another floor, a document or an aspect)
 *   there is none ("") and no pin is drawn: every link shows (A5 at rest),
 *   and A7 pins only the selection.
 *   Moving between "pinned" and "unpinned" re-mounts, since the marker is a
 *   mount option; any other move is the graph's own update().
 */
export declare function mountFocusedFloor(el: HTMLElement, model: FloorModel, floorId: string, opts: FocusedFloorOptions): FocusedFloorHandle;
