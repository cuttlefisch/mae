export declare const SCHEMA = "floor_model/1";
export interface Page {
    kb: string;
    node_id: string;
}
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
    page?: Page;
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
export interface FloorModel {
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
}
/** Why a document is not a floor model this view can draw. */
export declare class ModelError extends Error {
    constructor(message: string);
}
/** Admit a parsed JSON document as a floor model, or say why not. */
export declare function parseModel(doc: unknown): FloorModel;
