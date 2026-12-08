// SPDX-License-Identifier: GPL-3.0-or-later
// The floor a Home view opens focused on (ADR-122 Amendment 5): the one
// with the most racks that have a height (a rack the model lays out by U).
// The racks are where people go to find a machine, so that floor is the
// building's own. No such rack anywhere, or two floors with the most, and
// there is no Home floor: the view opens on the whole stack. Derived from
// the model each time, never a fixed id, order or label, so a map that grows
// a second room of racks moves Home with it.

import type { FloorModel } from "../model";

/** The Home floor's id, or `undefined` for none (see the header). */
export function homeFloor(model: FloorModel): string | undefined {
  const racks = new Map<string, number>();
  for (const n of model.nodes) if (n.elevation) racks.set(n.floor, (racks.get(n.floor) ?? 0) + 1);
  let best: string | undefined;
  let most = 0;
  let tie = false;
  for (const [floor, count] of racks) {
    if (count > most) [best, most, tie] = [floor, count, false];
    else if (count === most) tie = true;
  }
  return tie ? undefined : best;
}
