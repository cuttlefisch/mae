// SPDX-License-Identifier: GPL-3.0-or-later
// What `reveal(id)` frames (ADR-122 Amendment 6): the element's own region
// when it has one on its floor (a room, a rack laid out as a region), else
// the innermost region drawn around where it stands (the room or rack a
// machine is in). Pure, so tested as data; the handle frames the result at
// the Home angles, then centres on the element when it is inside it (mount.ts).

import type { P3, SceneRegion } from "./contract";

/** The region to frame for `id` standing at `point` on `floor`, or undefined for none. */
export function revealRegion(
  regions: readonly SceneRegion[],
  floor: string,
  id: string,
  point: P3,
): SceneRegion | undefined {
  const own = regions.find((r) => r.floor === floor && r.id === id && r.role !== "unplaced");
  if (own) return own;
  let best: SceneRegion | undefined;
  for (const r of regions) {
    if (r.floor !== floor) continue;
    const inside =
      point[0] >= r.x && point[0] <= r.x + r.w && point[2] >= r.z && point[2] <= r.z + r.d;
    // the smallest holding it is the innermost: packed regions nest, never overlap
    if (inside && (best === undefined || r.w * r.d < best.w * best.d)) best = r;
  }
  return best;
}
