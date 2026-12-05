// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { scaleEstate, B13_SHAPE } from "../src/b13/estate";
import { parseModel } from "../src/model";
import { faceplate, portPath } from "../src/faceplate";

const doc = scaleEstate();
const model = parseModel(doc);

describe("B13 estate", () => {
  it("is a valid floor_model/1 at the scale B13 needs", () => {
    const per = (f: string) => model.nodes.filter((n) => n.floor === f).length;
    expect(per("layer:physical")).toBeGreaterThanOrEqual(200);
    expect(per("layer:hosts")).toBeGreaterThanOrEqual(200);
    expect(per("layer:datalink")).toBeGreaterThan(B13_SHAPE.rooms * B13_SHAPE.racksPerRoom);
  });

  it("is deterministic in its seed and differs across seeds", () => {
    expect(JSON.stringify(scaleEstate())).toBe(JSON.stringify(doc));
    expect(JSON.stringify(scaleEstate({ seed: 2 }))).not.toBe(JSON.stringify(doc));
  });

  it("refuses a shape that is not a positive integer", () => {
    for (const bad of [{ rooms: 0 }, { racksPerRoom: 1.5 }, { seed: -1 }, { vmsPerHost: NaN }])
      expect(() => scaleEstate(bad)).toThrow(RangeError);
  });

  it("names every link end and anchor as a node", () => {
    const ids = new Set(model.nodes.map((n) => n.id));
    for (const pl of doc.port_links as { a: { node: string }; b: { node: string } }[]) {
      expect(ids.has(pl.a.node)).toBe(true);
      expect(ids.has(pl.b.node)).toBe(true);
    }
    for (const [id, [to]] of Object.entries(doc.anchors as Record<string, string[]>)) {
      expect(ids.has(id)).toBe(true);
      expect(ids.has(to!)).toBe(true);
    }
  });

  it("states each port link on the rows its stated_by names", () => {
    type PL = {
      a: { node: string; port: string };
      b: { node: string; port: string };
      stated_by: string[];
    };
    const rows = doc.ports as Record<string, { port: string; peer?: string[] }[]>;
    const states = (e: { node: string; port: string }, other: string) =>
      (rows[e.node] ?? []).some((r) => r.port === e.port && (r.peer ?? []).includes(other));
    let oneSided = 0;
    for (const pl of doc.port_links as PL[]) {
      expect(states(pl.a, pl.b.node)).toBe(pl.stated_by.includes(pl.a.node));
      expect(states(pl.b, pl.a.node)).toBe(pl.stated_by.includes(pl.b.node));
      if (pl.stated_by.length === 1) oneSided++;
    }
    expect(oneSided).toBeGreaterThan(0);
  });

  it("seeds exactly one patch position in conflict per room", () => {
    const perRoom = new Map<string, number>();
    for (const n of model.nodes.filter((x) => x.kind === "patch-panel")) {
      const conflicts = faceplate(model, n.id)
        .grids.flatMap((g) => g.cells)
        .filter((c) => c.state === "conflict").length;
      const room = n.id.slice(3).split("-")[0]!;
      perRoom.set(room, (perRoom.get(room) ?? 0) + conflicts);
    }
    expect([...perRoom.values()]).toEqual(Array(B13_SHAPE.rooms).fill(1));
  });

  it("routes a server's uplink through its rack's panel", () => {
    const path = portPath(model, "sw:1-1", "ge-1");
    expect(path.map((s) => ("panel" in s ? s.panel : s.node))).toContain("pp:1-1");
  });
});
