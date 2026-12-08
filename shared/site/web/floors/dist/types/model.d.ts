import { ModelError, type Page } from "./parse-util";
import { type ConflictReason, type Inventory, type LinkKind, type RowInventory, type Use } from "./inventory";
export { ModelError, type Page };
export declare const SCHEMA = "floor_model/1";
export interface Floor {
    id: string;
    label: string;
    order: number;
    /** Whether nodes here rest on something below; "none" floors have no gaps. Default "anchored". */
    placement?: "anchored" | "none";
    page?: Page;
}
export type Status = "planned" | "transitional" | "active" | "retiring" | "retired";
export interface State {
    intended?: boolean;
    declared?: boolean;
    observed?: boolean;
}
export interface MapNode {
    id: string;
    kind: string;
    label: string;
    floor: string;
    kb?: string;
    quantity?: number;
    status?: Status;
    state?: State;
    people?: string[];
    proposed?: boolean;
    /** Outside the estate: its kind declares `:EXTERNAL: true` (ADR-122 Amendment 5). */
    external?: boolean;
    page?: Page;
    /** Where it sits in the rack it rests on (ADR-121 Amendment 2, E6). */
    position?: Position;
    /** Its height, when its kind lays its contents out by U. */
    elevation?: {
        units: number;
    };
    /** What it is for when not ordinary use (ADR-121 Amendment 3, E11). */
    use?: Use;
    /** The source its own `:SOURCE:` names (E11): a key of the model's `sources`. */
    source?: string;
}
/** A U span, `[low, high]`, U1 at the bottom. */
export type USpan = [number, number];
/**
 * Where an item sits in its rack (E6): on Us (sorted, disjoint spans), on a
 * shelf (on no U, or on the shelf occupying one span), or free-standing.
 */
export type Position = {
    mount: "u";
    u: USpan[];
} | {
    mount: "shelf";
    u?: [USpan];
} | {
    mount: "free-standing";
};
/** A run of Us two or more claimants of one rack take: none is drawn at a U. */
export interface PositionConflict {
    in: string;
    u: USpan;
    claims: string[];
}
/** A position or height that is not drawn, and why. */
export interface PositionError {
    node: string;
    /** "unreadable", "out-of-range", "repeats-u", "not-in-elevation", "unreadable-height", "no-height", or a later reason. */
    reason: string;
}
export interface Region {
    id: string;
    kind: string;
    label: string;
    floor: string;
    members: string[];
}
export interface Column {
    id: string;
    label: string;
    members: string[];
}
export interface Link {
    from: string;
    to: string;
    rel: string;
}
export interface Aspect {
    id: string;
    kind: string;
    label: string;
    about: string[];
    state?: State;
    page?: Page;
}
export interface TiedNode {
    id: string;
    kind: string;
    label: string;
    page?: Page;
}
export interface TiedGroup {
    kb: string;
    type: string;
    group: string;
    nodes: TiedNode[];
}
export interface TieLink {
    src_kb?: string;
    src: string;
    dst: string;
    rel: "covers" | "links-to";
    via?: string[];
}
/**
 * One row of a node's port table (ADR-121 Amendment 1, E1/E3). A link-valued
 * cell (`vlan`, `subnet`, …) is given in `attrs` as node ids; any other cell
 * is text.
 */
export interface PortRow extends RowInventory {
    port: string;
    peer?: string[];
    peer_port?: string;
    attrs?: Record<string, string | string[]>;
}
/** One end of a connection. The far end's port may be unspecified (E3). */
export interface PortEnd {
    node: string;
    port: string;
}
/** One connection, whichever side or sides state it (E3). */
export interface PortLink {
    a: PortEnd;
    b: {
        node: string;
        port?: string;
    };
    /** The sides whose tables say so: one is normal, both is confirmation. */
    stated_by: string[];
    /** From the two ends' types (E7); a logical link is never drawn as a cable. */
    kind?: LinkKind;
    /** The sources its stating rows cite (E11). */
    sources?: string[];
}
/** Two tables that disagree about a port: never drawn, never picked (E3). */
export interface PortConflict {
    node: string;
    port: string;
    /** The claims as the model gives them; the view lists them and reads nothing in them. */
    claims: unknown[];
    /** Absent when two tables disagree (E3); otherwise why (E9, E10). */
    reason?: ConflictReason;
}
export interface FloorModel extends Inventory {
    schema: typeof SCHEMA;
    kb: string;
    floors: Floor[];
    nodes: MapNode[];
    anchors: Record<string, string[]>;
    regions: Region[];
    columns: Column[];
    links: Link[];
    aspects: Aspect[];
    unanchored: {
        node: string;
        host: string;
    }[];
    tied: TiedGroup[];
    tie_links: TieLink[];
    some_hidden: boolean;
    /** Per node with a table: every row, in table order. Absent means none. */
    ports: Record<string, PortRow[]>;
    port_links: PortLink[];
    port_conflicts: PortConflict[];
    /** Absent means none (E6). */
    position_conflicts: PositionConflict[];
    position_errors: PositionError[];
}
/** The tallest rack the model draws (mae-kb's MAX_UNITS). */
export declare const MAX_UNITS = 100;
/** Admit a parsed JSON document as a floor model, or say why not. */
export declare function parseModel(doc: unknown): FloorModel;
