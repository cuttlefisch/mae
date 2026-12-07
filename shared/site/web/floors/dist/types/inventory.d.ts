import { type Obj, type Page } from "./parse-util";
/** A row's interface type (E7), with its IANA name beside it on the row. */
export type IfType = "physical" | "lag" | "vlan" | "svi" | "bridge" | "tunnel" | "wireless" | "virtual" | "console" | "mgmt";
export declare const IF_TYPES: readonly IfType[];
/** A row's own status (E11). */
export type RowStatus = "active" | "planned" | "disabled" | "in-use";
/** A link's kind (E7): a logical link is never drawn as a cable. */
export type LinkKind = "physical" | "logical" | "unspecified";
/** What a node in service is for, when not ordinary use (E11). */
export type Use = "spare" | "template";
/** How sure the facts a source backs are (E11). */
export type Evidence = "live" | "datasheet" | "record" | "provisional";
/** Why two claims on one port are contested, when not two tables disagreeing. */
export type ConflictReason = "combo-both-used" | "patch-port-shared";
/** Whether a slot holds a module (E9). */
export type ModuleState = "fitted" | "empty" | "unknown";
/** A port row's inventory fields (E7–E11). */
export interface RowInventory {
    type?: IfType;
    iftype?: string;
    status?: RowStatus;
    /** The source node backing the row: its own, else its node's. */
    source?: string;
    /** The stack member a physical row is on (E8). */
    member?: string;
    /** The slot of the node's modules the row is on (E9). */
    module?: string;
    /** The other row of a combo pair (E9). */
    combo?: string;
    /** Present on a row only the node's hardware model gives (E9). */
    from?: "model";
    /** On a stated row, the columns it took from its model (E9). */
    filled?: string[];
    /** The model's source, when the row took cells from the model (E9, E11). */
    model_source?: string;
    /** The patch panel node the row's `patch` cell links to (E10). */
    panel?: string;
    /** The row's position on its panel (E10). */
    patch_port?: string;
    /** The label on the row's cable (E10). */
    cable?: string;
}
/** One end of a connection: a node and, where stated, its port. */
export interface End {
    node: string;
    port?: string;
}
/** One row of a node's `modules` table (E9). */
export interface ModuleRow {
    slot: string;
    type?: string;
    state?: ModuleState;
    serial?: string;
    /** Another slot of the same node. */
    parent?: string;
    from?: "model";
}
/** A source the rows cite (E11). */
export interface SourceInfo {
    label: string;
    evidence?: Evidence;
    page: Page;
}
/** One connection through a panel position (E10). */
export interface PanelUse {
    patch_port?: string;
    a: End;
    b: End;
}
/** One address held by two or more interfaces in one subnet (E12). */
export interface AddressConflict {
    subnet: string;
    ip: string;
    rows: End[];
}
/** Something the inventory's tables say that cannot stand (any node, map or not). */
export interface InventoryError {
    node: string;
    port?: string;
    reason: string;
    value?: string;
}
/** The model's inventory fields; each absent field reads as empty. */
export interface Inventory {
    /** Each stack's members (E8). */
    members: Record<string, string[]>;
    modules: Record<string, ModuleRow[]>;
    sources: Record<string, SourceInfo>;
    panels: Record<string, PanelUse[]>;
    address_conflicts: AddressConflict[];
    inventory_errors: InventoryError[];
}
/** A port row's inventory fields. */
export declare function rowInventory(v: Obj, w: string): RowInventory;
/** A port link's kind and sources. */
export declare function linkInventory(v: Obj, w: string): {
    kind?: LinkKind;
    sources?: string[];
};
/** A port conflict's reason. */
export declare function conflictReason(v: Obj, w: string): ConflictReason | undefined;
/** A node's `use` and `source`. */
export declare function nodeInventory(v: Obj, w: string): {
    use?: Use;
    source?: string;
};
/** The model's inventory fields. */
export declare function inventoryOf(doc: Obj): Inventory;
/** What `checkInventory` reads of the model. */
export interface InventoryRefs extends Inventory {
    nodes: {
        id: string;
        source?: string;
    }[];
    ports: Record<string, RowInventory[]>;
    port_links: {
        sources?: string[];
    }[];
}
/**
 * The inventory's references: stacks, members, panels, subnets and every end
 * are map nodes; every cited source is listed in `sources`. An error may name
 * any node (a model, a source), so its node is not checked.
 *
 * `sourcesListed` false: the model has no `sources` table, or an empty one,
 * as a producer before E11 wrote it. Its citations are then not checked, so
 * that model still draws, with no source shown for any row (inspect's
 * `cite`); a table that lists sources and lacks a cited one is still refused.
 */
export declare function checkInventory(m: InventoryRefs, sourcesListed?: boolean): void;
