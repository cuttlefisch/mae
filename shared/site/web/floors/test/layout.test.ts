// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { layoutFloors } from "../src/layout";
import { inventory } from "./inventory";
import { example } from "./fixture";

describe("layoutFloors", () => {
  it("is deterministic: the same model gives the same cells", () => {
    const a = layoutFloors(example());
    const b = layoutFloors(example());
    expect([...a.cells.entries()]).toEqual([...b.cells.entries()]);
  });

  it("puts each node in its own cell on its floor", () => {
    const m = example();
    const l = layoutFloors(m);
    for (const f of m.floors) {
      const seen = new Set<string>();
      for (const n of m.nodes.filter((x) => x.floor === f.id)) {
        const c = l.cells.get(n.id)!;
        expect(seen.has(`${c.x},${c.y}`), n.id).toBe(false);
        seen.add(`${c.x},${c.y}`);
      }
    }
    expect(l.cells.size).toBe(m.nodes.length);
  });

  it("places an anchored node over what it rests on, within one cell when that cell is free", () => {
    const m = example();
    const l = layoutFloors(m);
    // A node with a single anchor and no rival for the cell sits right over it.
    expect(l.cells.get("m:svc-dns")).toEqual(l.cells.get("m:vm-dns"));
    // On the same floor a host holds its own cell, so what rests on it sits
    // beside it; across floors it sits right over it.
    expect(l.cells.get("m:svc-db")).toEqual(l.cells.get("m:vm-db"));
    for (const [id, targets] of Object.entries(m.anchors)) {
      const c = l.cells.get(id)!;
      const t = targets.map((x) => l.cells.get(x)!);
      const cx = t.reduce((s, x) => s + x.x, 0) / t.length;
      const cy = t.reduce((s, x) => s + x.y, 0) / t.length;
      expect(Math.max(Math.abs(c.x - cx), Math.abs(c.y - cy)), id).toBeLessThanOrEqual(3);
    }
  });

  it("places a stack over its members' centroid, whatever the ids sort to (B10)", () => {
    const m = inventory();
    const l = layoutFloors(m);
    const near = (id: string, on: string[]) => {
      const c = l.cells.get(id)!;
      const t = on.map((x) => l.cells.get(x)!);
      const cx = t.reduce((s, x) => s + x.x, 0) / t.length;
      const cy = t.reduce((s, x) => s + x.y, 0) / t.length;
      return Math.max(Math.abs(c.x - cx), Math.abs(c.y - cy));
    };
    // "stk:" sorts before "sw:", so a single id-order pass placed each stack
    // before its members and left it in the free cells' corner, 5.4 and 7
    // cells away. The members hold the centroid's cell and its ring, so the
    // nearest free cell is up to two away.
    for (const [stack, members] of Object.entries(m.members))
      expect(near(stack, members), stack).toBeLessThanOrEqual(2);
    expect(l.unanchored).not.toContain("stk:core");
  });

  it("lists the nodes it placed with no anchor", () => {
    const l = layoutFloors(example());
    expect(l.unanchored).toContain("m:vm-orphan");
    expect(l.unanchored).not.toContain("m:svc-web");
    // The lowest floor rests on nothing, so its nodes are not gaps.
    expect(l.unanchored).not.toContain("i:room-a");
    // A "placement": "none" floor's nodes rest on nothing by declaration.
    for (const role of ["t:ops", "r:sys-owner", "r:dba"]) expect(l.unanchored).not.toContain(role);
    // Every other floor's unanchored node is still a gap, deliberately.
    expect(l.unanchored).toEqual(["i:sw-spare", "m:vm-new", "m:vm-orphan"]);
  });
});
