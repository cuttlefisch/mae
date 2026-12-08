// SPDX-License-Identifier: GPL-3.0-or-later
// The data link floor folded into the network floor (ADR-122 Amendment 5).
// On the real map the two held nearly the same things twice over: each VLAN
// has its subnet, and the switches carry both. The owner asked to merge them,
// with VLANs enclosing what they hold, and to compare that with VLANs drawn
// as links (2026-12-07). Pure: a model in, a model out.
//
// Which subnet a VLAN holds is read from the port tables, the only place the
// map states it: a port that names one VLAN (`vlan`, an access or a routed
// sub-interface; never a trunk's `vlans`) and a subnet ties the two.

import type { FloorModel, Link } from "../model";

/** How a VLAN shows the subnets it holds once merged. */
export type VlanShow = "enclose" | "links";

export interface Merge {
  /** The floor folded away, and the one it is folded into. */
  from: string;
  into: string;
  vlans?: VlanShow;
}

/** The relation name a drawn VLAN-to-subnet link carries. */
export const VLAN_SUBNET_REL = "vlan-subnet";

/** The default: data link into network, VLANs enclosing their subnets. */
export const DEFAULT_MERGE: Merge = {
  from: "layer:datalink",
  into: "layer:network",
  vlans: "enclose",
};

/**
 * Each subnet's VLANs, from ports that name one VLAN and a subnet. Ids that
 * are not nodes of the right kinds are left out.
 */
export function subnetVlans(model: FloorModel): Map<string, Set<string>> {
  const kind = new Map(model.nodes.map((n) => [n.id, n.kind]));
  const out = new Map<string, Set<string>>();
  const list = (v: string | string[] | undefined) =>
    v === undefined ? [] : Array.isArray(v) ? v : [v];
  for (const rows of Object.values(model.ports))
    for (const r of rows) {
      const vlans = list(r.attrs?.vlan).filter((v) => kind.get(v) === "vlan");
      if (vlans.length !== 1) continue;
      for (const s of list(r.attrs?.subnet)) {
        if (kind.get(s) !== "subnet") continue;
        if (!out.has(s)) out.set(s, new Set());
        out.get(s)!.add(vlans[0]!);
      }
    }
  return out;
}

/**
 * The model with `from`'s nodes on `into` and `from` gone. With "enclose", a
 * subnet held by exactly one VLAN, and not already placed in anything, is
 * placed in it, so the VLAN is drawn as a region around it; a subnet on
 * several VLANs is linked to each. With "links", every pair is a link.
 * Unchanged when either floor is missing or they are the same.
 */
export function mergeLayers(model: FloorModel, merge: Merge | null | undefined): FloorModel {
  if (!merge || merge.from === merge.into) return model;
  const ids = new Set(model.floors.map((f) => f.id));
  if (!ids.has(merge.from) || !ids.has(merge.into)) return model;
  const onto = (floor: string) => (floor === merge.from ? merge.into : floor);
  const anchors = { ...model.anchors };
  const links: Link[] = [...model.links];
  for (const [subnet, vlans] of [...subnetVlans(model)].sort(([a], [b]) => (a < b ? -1 : 1))) {
    const sorted = [...vlans].sort();
    if ((merge.vlans ?? "enclose") === "enclose" && sorted.length === 1 && !anchors[subnet])
      anchors[subnet] = [sorted[0]!];
    else for (const v of sorted) links.push({ from: v, to: subnet, rel: VLAN_SUBNET_REL });
  }
  return {
    ...model,
    floors: model.floors.filter((f) => f.id !== merge.from),
    nodes: model.nodes.map((n) => (n.floor === merge.from ? { ...n, floor: merge.into } : n)),
    regions: model.regions.map((r) => ({ ...r, floor: onto(r.floor) })),
    anchors,
    links,
  };
}
