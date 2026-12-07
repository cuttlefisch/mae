import type { FloorModel } from "./model";
/** One node in a list, with how it is reached. */
export interface InspectedItem {
    id: string;
    label: string;
    kind: string;
    /** In `contains`, placement hops from the selection (1, directly). */
    depth?: number;
    /** The ports through which it is reached, "here ↔ there" (cables, interfaces). */
    via?: string[];
}
/** The items of one kind, by label. */
export interface KindGroup {
    kind: string;
    items: InspectedItem[];
}
/** The typed links of one relation and direction, by the far end's kind. */
export interface RelGroup {
    rel: string;
    /** "out": the selection is the link's `from`; "in", its `to`. */
    dir: "out" | "in";
    groups: KindGroup[];
}
/** A selection as a sidebar lists it. */
export interface InspectedNode {
    id: string;
    label: string;
    kind: string;
    /** What it rests on, nearest first: rack, room, site. */
    where: InspectedItem[];
    /** Everything placed in it at any depth (a room's racks, their servers, their VMs), by kind. */
    contains: KindGroup[];
    /** The nodes with an interface on it (a subnet's or VLAN's), by kind. */
    attached: KindGroup[];
    /** Its typed links, placement left out (that is `where` and `contains`). */
    links: RelGroup[];
    /** The far ends of its port links (cables and logical links), by kind. */
    cables: KindGroup[];
}
/**
 * A node as a sidebar lists it; null for an id that is not a node.
 *
 * - `where` is `whereIs`'s path, nearest first: where the view draws it. A
 *   member of a stack the view gathers is inside the stack. Empty when the
 *   node's place is ambiguous (two parents or a cycle), as nothing picks one.
 * - `contains` is every node whose placement chain reaches it, each once at
 *   its shortest depth. A stack contains its members and is not inside them:
 *   it is inside what its first member is in.
 * - `cables` are drawn as the view draws them: a cable on a stack's row ends
 *   at the member switch the row is on, which lists it too.
 * - `attached` is every node with a port row whose `subnet`, `vlan` or
 *   `vlans` attribute names it.
 */
export declare function inspectNode(model: FloorModel, id: string): InspectedNode | null;
