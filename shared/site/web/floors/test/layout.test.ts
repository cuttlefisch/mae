// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { layoutFloors, type Cell } from "../src/layout";
import { inventory, tiny } from "./inventory";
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
    // "stk:" sorts before "sw:", so a single id-order pass placed each stack
    // before its members, in the free cells' corner. Now it takes the free
    // cell nearest its members' centroid: every cell nearer is held by
    // another node of its floor.
    const m = inventory();
    const l = layoutFloors(m);
    const floorOf = new Map(m.nodes.map((n) => [n.id, n.floor]));
    const cheb = (a: Cell, b: Cell) => Math.max(Math.abs(a.x - b.x), Math.abs(a.y - b.y));
    for (const [stack, members] of Object.entries(m.members)) {
      const t = members.map((x) => l.cells.get(x)!);
      const want = {
        x: Math.round(t.reduce((s, c) => s + c.x, 0) / t.length),
        y: Math.round(t.reduce((s, c) => s + c.y, 0) / t.length),
      };
      const at = l.cells.get(stack)!;
      const held = new Set(
        [...l.cells]
          .filter(([id]) => id !== stack && floorOf.get(id) === floorOf.get(stack))
          .map(([, c]) => `${c.x},${c.y}`),
      );
      const d = cheb(at, want);
      for (let y = want.y - d; y <= want.y + d; y++)
        for (let x = want.x - d; x <= want.x + d; x++)
          if (x >= 0 && y >= 0 && cheb({ x, y }, want) < d)
            expect(held.has(`${x},${y}`), `${stack}: ${x},${y} is nearer and free`).toBe(true);
    }
    expect(l.unanchored).not.toContain("stk:core");
  });

  it("places a node anchored on its own floor after its anchors, exactly", () => {
    // "a" sorts first and rests on b, c, d on its own floor
    const m = tiny(
      [
        ["a", "f", "stack"],
        ["b", "f"],
        ["c", "f"],
        ["d", "f"],
      ],
      { a: ["b", "c", "d"] },
    );
    const l = layoutFloors(m);
    // b, c, d fill the 2x2 grid's first three cells; their centroid rounds
    // to (0, 0), which b holds, so a takes the first free cell around it
    expect(["b", "c", "d"].map((id) => l.cells.get(id))).toEqual([
      { x: 0, y: 0 },
      { x: 1, y: 0 },
      { x: 0, y: 1 },
    ]);
    expect(l.cells.get("a")).toEqual({ x: 1, y: 1 });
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
