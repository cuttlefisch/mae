// SPDX-License-Identifier: GPL-3.0-or-later
// What an inspector shows of a selection's ports (src/inspect.ts). Oracles from
// the inventory seeds (shared/kb/tests/fixtures/floor-inventory/map), never
// from the code's output.
import { describe, expect, it } from "vitest";
import { inspectPorts, linksBetween } from "../src/inspect";
import { inventory } from "./inventory";

const m = inventory();
const ports = (rows: { row: { port: string } }[]) => rows.map((r) => r.row.port);

describe("inspectPorts", () => {
  it("folds the desk switch's idle ports, and never a contested one", () => {
    // Desk8's p1–p8: p1 is contested (the core stack's combo pair), p2 and p3
    // carry the array's management ports, p8 the host's IPMI.
    const d = inspectPorts(m, "sw:desk-1");
    expect(ports(d.rows)).toEqual(["p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8"]);
    expect(ports(d.unused)).toEqual(["p4", "p5", "p6", "p7"]);
    const p1 = d.rows[0]!;
    expect(p1.links).toEqual([]);
    expect(p1.conflicts.map((c) => `${c.node} ${c.port} ${c.reason}`).sort()).toEqual([
      "stk:core 3/ge-4 combo-both-used",
      "stk:core 3/sfp-1 combo-both-used",
    ]);
    const p2 = d.rows[1]!;
    expect(p2.links.map((l) => [l.a, l.b])).toEqual([
      [
        { node: "dev:array-2", port: "a-mgmt" },
        { node: "sw:desk-1", port: "p2" },
      ],
    ]);
    // every row is the datasheet's
    for (const r of d.rows)
      expect([r.row.from, r.source?.id, r.source?.evidence]).toEqual([
        "model",
        "src:desk8-sheet",
        "datasheet",
      ]);
  });

  it("never folds a logical row, nor one stated with a peer", () => {
    const s = inspectPorts(m, "stk:core");
    const unused = new Set(ports(s.unused));
    for (const p of ["po1", "po3", "vlan10", "vlan20", "1/ge-1", "1/sfp-1"])
      expect(unused.has(p), p).toBe(false);
    // a member's model row nothing touches is idle
    expect(unused.has("3/ge-1")).toBe(true);
    expect(s.members).toEqual(["sw:c1", "sw:c2", "sw:c3", "sw:c4", "sw:c5"]);
    const sfp = s.rows.find((r) => r.row.port === "1/sfp-1")!;
    expect([sfp.source?.id, sfp.source?.evidence, sfp.source?.label]).toEqual([
      "src:migration",
      "provisional",
      "Migration plan",
    ]);
  });

  it("cites a stated row's own source, and its model's for the cells it took (E9)", () => {
    const eth0 = inspectPorts(m, "dev:host-1").rows.find((r) => r.row.port === "eth0")!;
    expect(eth0.row.from).toBeUndefined();
    expect(eth0.row.filled).toEqual(["module", "speed"]);
    expect([eth0.source?.id, eth0.modelSource?.id]).toEqual(["src:cabling", "src:srv1-sheet"]);
    // a row stated whole cites no model
    const own = Object.values(m.ports)
      .flat()
      .filter((r) => r.from === undefined && r.filled === undefined);
    expect(own.length).toBeGreaterThan(0);
    for (const r of own) expect(r.model_source).toBeUndefined();
  });

  it("lists a host's slots and the link through each row", () => {
    const h = inspectPorts(m, "dev:host-1");
    expect(h.modules.map((x) => [x.slot, x.state ?? null, x.from ?? null])).toEqual([
      ["slot-1", "fitted", null],
      ["slot-2", "empty", null],
      ["slot-3", null, null],
      ["onboard", "fitted", "model"],
      ["bmc", "fitted", "model"],
    ]);
    const eth0 = h.rows.find((r) => r.row.port === "eth0")!;
    expect(eth0.links).toHaveLength(1);
    expect(eth0.links[0]!.b).toEqual({ node: "stk:core", port: "1/ge-1" });
  });

  it("is empty for a node with no table", () => {
    expect(inspectPorts(m, "ups:s1")).toEqual({ rows: [], unused: [], modules: [], members: [] });
    expect(inspectPorts(m, "no:such")).toEqual({ rows: [], unused: [], modules: [], members: [] });
  });
});

describe("linksBetween", () => {
  it("is what one drawn link stands for, whichever way it is asked", () => {
    const a = linksBetween(m, "dev:host-1", "stk:core");
    expect(a.map((l) => `${l.a.port}–${l.b.port}`)).toEqual(["eth0–1/ge-1", "eth1–2/ge-1"]);
    expect(linksBetween(m, "stk:core", "dev:host-1")).toEqual(a);
    expect(linksBetween(m, "rt:branch", "stk:core")).toHaveLength(3);
    expect(linksBetween(m, "dev:host-1", "rt:lab")).toEqual([]);
  });
});
