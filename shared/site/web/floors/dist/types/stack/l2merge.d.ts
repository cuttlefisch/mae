import type { FloorModel } from "../model";
/** How a VLAN shows the subnets it holds once merged. */
export type VlanShow = "enclose" | "links";
export interface Merge {
    /** The floor folded away, and the one it is folded into. */
    from: string;
    into: string;
    vlans?: VlanShow;
}
/** The relation name a drawn VLAN-to-subnet link carries. */
export declare const VLAN_SUBNET_REL = "vlan-subnet";
/** The default: data link into network, VLANs enclosing their subnets. */
export declare const DEFAULT_MERGE: Merge;
/**
 * Each subnet's VLANs, from ports that name one VLAN and a subnet. Ids that
 * are not nodes of the right kinds are left out.
 */
export declare function subnetVlans(model: FloorModel): Map<string, Set<string>>;
/**
 * The model with `from`'s nodes on `into` and `from` gone. With "enclose", a
 * subnet held by exactly one VLAN, and not already placed in anything, is
 * placed in it, so the VLAN is drawn as a region around it; a subnet on
 * several VLANs is linked to each. With "links", every pair is a link.
 * Unchanged when either floor is missing or they are the same.
 */
export declare function mergeLayers(model: FloorModel, merge: Merge | null | undefined): FloorModel;
