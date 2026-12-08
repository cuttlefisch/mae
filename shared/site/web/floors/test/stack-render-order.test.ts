// SPDX-License-Identifier: GPL-3.0-or-later
// The see-through parts of the stack are painted back to front at every
// angle: floors bottom-up, each slab, then its blocks, then its rims; the
// ghosts and marks over every floor, and the links last.
import { describe, expect, it } from "vitest";
import {
  LINKS_ORDER,
  OVER_FLOORS_ORDER,
  floorRenderOrder,
  type FloorPart,
} from "../src/stack/three-renderer";
import { TILT_MIN } from "../src/stack/camera-step";

const PARTS: FloorPart[] = ["slab", "blocks", "lines"];

describe("floorRenderOrder", () => {
  it("is bottom-up across floors and slab, blocks, rims within one", () => {
    // the order rests on the camera never going below the stack
    expect(TILT_MIN).toBeGreaterThanOrEqual(0);
    // a big stack, not two floors: every pair of (floor, part) in paint order
    const seq = Array.from({ length: 60 }, (_, rank) =>
      PARTS.map((p) => floorRenderOrder(rank, p)),
    ).flat();
    for (let i = 1; i < seq.length; i++) expect(seq[i]!).toBeGreaterThan(seq[i - 1]!);
    // a block is never sorted against its slab by distance (the vanishing colours)
    for (const rank of [0, 3, 17])
      expect(floorRenderOrder(rank, "blocks")).not.toBe(floorRenderOrder(rank, "slab"));
  });

  it("keeps every floor under the ghosts, and the ghosts under the links", () => {
    expect(floorRenderOrder(5_000, "lines")).toBeLessThan(OVER_FLOORS_ORDER);
    expect(LINKS_ORDER).toBeGreaterThan(OVER_FLOORS_ORDER);
  });
});
