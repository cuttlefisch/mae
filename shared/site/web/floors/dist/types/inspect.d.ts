import type { ModuleRow, SourceInfo } from "./inventory";
import type { FloorModel, PortConflict, PortLink, PortRow } from "./model";
/** A cited source, with its id. */
export interface Cited extends SourceInfo {
    id: string;
}
/** One row of a node's port table, with what backs it and what it joins. */
export interface InspectedRow {
    row: PortRow;
    /** The connections through this row, as the model lists them. */
    links: PortLink[];
    /**
     * The conflicts naming this row, at this row or in a claim on it (a
     * contested link is drawn nowhere, so its far end sees it only here, E3).
     */
    conflicts: PortConflict[];
    /** The row's source (its own, else its node's). */
    source?: Cited;
    /** The model's source, for the cells the row took from it (`row.filled`). */
    modelSource?: Cited;
}
/** A node's ports, as an inspector lists them. */
export interface InspectedPorts {
    /** Every row, in table order. */
    rows: InspectedRow[];
    /**
     * The rows nothing touches: a cabled row (or one of no type) with no peer,
     * no link and no conflict. An inspector folds them into one line ("16
     * unused"); they stay in `rows`.
     */
    unused: InspectedRow[];
    /** The node's slots (E9), in table order. */
    modules: ModuleRow[];
    /** A stack's members (E8). */
    members: string[];
}
/** A node's ports as an inspector lists them; empty for a node with no table. */
export declare function inspectPorts(model: FloorModel, id: string): InspectedPorts;
/**
 * The port links one drawn link between `a` and `b` stands for (B10), in the
 * model's order: what a selection reveals of a link marked ×N.
 */
export declare function linksBetween(model: FloorModel, a: string, b: string): PortLink[];
