// SPDX-License-Identifier: GPL-3.0-or-later
// What lies outside the estate (ADR-122 Amendment 5): a provider's
// datacentre, an employee's home holding a backup copy, the Internet. The
// exporter marks a node `external` when its kind declares `:EXTERNAL: true`;
// the view draws such a node, and whatever stands in it, beside its floor's
// slab rather than on it, so the slab is the estate and nothing else. Pure.

import type { FloorTree, TreeRegion } from "./group-tree";

/** A floor's tree split in two: what stands on the slab, and what stands away from it. */
export interface SplitTree {
  estate: FloorTree;
  /** Null when nothing on the floor is external. */
  away: FloorTree | null;
}

/**
 * Splits a floor's tree at its top level. A region or group is away when its
 * root (the first step of its path) is external: an external site takes
 * everything placed in it. An unplaced bucket is away when every node it
 * holds is: the flag is on a kind and a bucket holds one kind, so it is all
 * or none. Order is kept on both sides.
 */
export function splitAway(tree: FloorTree, external: (id: string) => boolean): SplitTree {
  const regionAway = (r: TreeRegion) => {
    const root = r.path[0]?.id ?? r.id;
    return external(root);
  };
  const bucketAway = (r: TreeRegion) =>
    r.members.length > 0 && r.children.length === 0 && r.members.every(external);
  const regions = tree.regions.filter((r) => !regionAway(r));
  const unplaced = tree.unplaced.filter((r) => !bucketAway(r));
  const awayRegions = tree.regions.filter(regionAway);
  const awayUnplaced = tree.unplaced.filter(bucketAway);
  return {
    estate: { ...tree, regions, unplaced },
    away:
      awayRegions.length + awayUnplaced.length === 0
        ? null
        : { floor: tree.floor, regions: awayRegions, unplaced: awayUnplaced, ambiguous: [] },
  };
}
