import { type InspectedRow } from "./inspect";
import type { FloorModel, PortRow } from "./model";
import type { PanelUse } from "./inventory";
/** A cell's state, strongest first (B12). */
export type CellState = "conflict" | "disabled" | "confirmed" | "stated" | "model" | "empty";
export declare const CELL_STATES: readonly CellState[];
/**
 * Ports in a faceplate row when the model gives no layout: a 24- or 48-port
 * switch reads as two or four rows of 12, the grouping most faceplates print.
 * B13 may revise it.
 */
export declare const FACEPLATE_COLUMNS = 12;
/** One port on a faceplate, or in its logical strip; or a patch panel's position. */
export interface FaceplateCell {
    /** The port's name; on a panel, the position's number. */
    port: string;
    /** 1-based place on its grid; 0 in the logical strip. */
    row: number;
    col: number;
    state: CellState;
    /** The port's row, read; absent on a panel position. */
    inspected?: InspectedRow;
    /** On a panel: the connections through this position. */
    uses?: PanelUse[];
}
/** One grid: a stack member's ports, a module's, or the chassis's. */
export interface FaceplateGrid {
    /** The member, the module, both, or neither (the chassis). */
    member?: string;
    module?: string;
    /** A patch panel's positions (E10). */
    panel?: true;
    rows: number;
    cols: number;
    cells: FaceplateCell[];
}
/** A device's faceplate; empty for a node with no port table. */
export interface Faceplate {
    node: string;
    grids: FaceplateGrid[];
    /** The logical rows, in table order. */
    logical: FaceplateCell[];
}
/** A cell's state: the first of CELL_STATES that holds. */
export declare function cellState(r: InspectedRow): CellState;
/** Whether a row is a port on the hardware rather than a logical interface. */
export declare function onFaceplate(row: PortRow): boolean;
/**
 * A port name's family and number: the name's last number, and the name
 * without it ("1/ge-24" → "1/ge-", 24; "eth0" → "eth", 0; "1/mgmt" → "/mgmt", 1).
 */
export declare function portNumber(port: string): {
    family: string;
    n: number;
} | undefined;
/** A device's faceplate (B12); empty for a node with no table. */
export declare function faceplate(model: FloorModel, id: string): Faceplate;
/** One step of a path: a port of a node, or a position on a patch panel. */
export type PortPathStep = PortEnd | {
    panel: string;
    patch_port?: string;
};
/** A port of a node; the far end of a connection may name no port (E3). */
type PortEnd = {
    node: string;
    port?: string;
};
/**
 * The path through a port (B12), in order along it, from the port when it
 * leaves one way; empty for an unknown port. Each next step is the one way up
 * (to a parent, or from a LAG member to its LAG), else the only way on, so a
 * VM's NIC reaches the uplink through a bridge that other VMs share too. A
 * port with more than two ways out takes its ways up, then a lone connection
 * or a lone way down.
 */
export declare function portPath(model: FloorModel, node: string, port: string): PortPathStep[];
export {};
