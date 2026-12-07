// SPDX-License-Identifier: GPL-3.0-or-later
// What a sidebar shows of a selection: where it is, what it contains and what
// it links to, each by type (the owner's request, 2026-12-07).
import { describe, expect, it } from "vitest";
import { inspectNode, type InspectedNode, type KindGroup } from "../src/inspect-node";
import { parseModel } from "../src/model";
import { scaleEstate } from "../src/b13/estate";
import { isAmbiguous, whereIs } from "../src/stack";
import { inventory, tiny } from "./inventory";

const ids = (gs: KindGroup[]) => new Set(gs.flatMap((g) => g.items.map((i) => i.id)));
const of = (x: InspectedNode | null): InspectedNode => {
  expect(x).not.toBeNull();
  return x!;
};

/** Groups are one kind each, the biggest first, and each item is listed once. */
function wellGrouped(gs: KindGroup[]) {
  const all = gs.flatMap((g) => g.items.map((i) => i.id));
  expect(new Set(all).size).toBe(all.length);
  for (const g of gs) for (const i of g.items) expect(i.kind).toBe(g.kind);
  for (let k = 1; k < gs.length; k++)
    expect(gs[k]!.items.length).toBeLessThanOrEqual(gs[k - 1]!.items.length);
}

describe("inspectNode on the generated estate", () => {
  // three rooms of two racks: the ids name their room, an oracle the anchors do not feed
  const estate = parseModel(scaleEstate({ rooms: 3, racksPerRoom: 2, seed: 7 }));
  const rooms = [1, 2, 3];

  it("a room contains exactly its racks, panels, switches, servers, hosts and VMs", () => {
    for (const r of rooms) {
      const got = of(inspectNode(estate, `room:r${r}`));
      const want = new Set(
        estate.nodes
          .map((n) => n.id)
          .filter(
            (x) => new RegExp(`^(rack|sw|pp|dev|hv|vm):${r}-`).test(x) || x === `sw:core-${r}`,
          ),
      );
      expect(want.size).toBeGreaterThan(10);
      expect(ids(got.contains)).toEqual(want);
      wellGrouped(got.contains);
      const depth = new Map(got.contains.flatMap((g) => g.items.map((i) => [i.id, i.depth])));
      for (const [x, d] of depth) {
        const prefix = x.split(":")[0];
        const expected = { rack: 1, pp: 1, sw: 2, dev: 2, hv: 3, vm: 4 }[prefix!];
        expect(d, x).toBe(expected);
      }
    }
  });

  it("a subnet has the interfaces on it, through their ports, and contains nothing", () => {
    for (const r of rooms) {
      const got = of(inspectNode(estate, `net:r${r}`));
      expect(got.contains).toEqual([]);
      const want = new Set(
        estate.nodes.map((n) => n.id).filter((x) => new RegExp(`^(dev|vm):${r}-`).test(x)),
      );
      expect(ids(got.attached)).toEqual(want);
      wellGrouped(got.attached);
      for (const g of got.attached)
        for (const i of g.items) expect(i.via).toEqual(g.kind === "vm" ? ["net0"] : ["vmbr0"]);
    }
  });

  it("a VM is where its host, server, rack, room, building and site are, nearest first", () => {
    const vm = estate.nodes.find((n) => n.id.startsWith("vm:2-2-"))!.id;
    const [, tag] = /^vm:(\d+-\d+-\d+)/.exec(vm)!;
    expect(of(inspectNode(estate, vm)).where.map((i) => i.id)).toEqual([
      `hv:${tag}`,
      `dev:${tag}`,
      "rack:2-2",
      "room:r2",
      "building:b13",
      "site:b13",
    ]);
  });

  it("a server's cables name both ports, and placement is never listed as a link", () => {
    const got = of(inspectNode(estate, "dev:1-1-01"));
    const sw = got.cables.find((g) => g.kind === "switch")!.items;
    expect(sw.map((i) => [i.id, i.via])).toEqual([["sw:1-1", ["eno1 ↔ ge-1"]]]);
    for (const n of estate.nodes) {
      const x = of(inspectNode(estate, n.id));
      for (const l of x.links)
        for (const g of l.groups)
          for (const i of g.items) {
            const [from, to] = l.dir === "out" ? [n.id, i.id] : [i.id, n.id];
            expect(estate.anchors[from] ?? []).not.toContain(to);
          }
    }
  });
});

describe("inspectNode on the inventory", () => {
  const inv = inventory();

  it("a stack contains its members and is where its first member is; a member does not contain it", () => {
    for (const [stack, ms] of Object.entries(inv.members)) {
      const got = of(inspectNode(inv, stack));
      expect(ids(got.contains)).toEqual(new Set(ms));
      expect(got.where[0]?.id).toBe(inv.anchors[ms[0]!]![0]);
      for (const m of ms) expect(ids(of(inspectNode(inv, m)).contains).has(stack)).toBe(false);
      // and the room its members are in lists it
      expect(ids(of(inspectNode(inv, got.where[0]!.id)).contains).has(stack)).toBe(true);
    }
  });

  it("a cable on a stack's row is at the member it is on, from both ends; LAG and SVI stay on the stack", () => {
    const member = (port: string) => inv.ports["stk:core"]!.find((r) => r.port === port)!.member!;
    const host = of(inspectNode(inv, "dev:host-1"));
    const at = new Map(host.cables.flatMap((g) => g.items.map((i) => [i.id, i.via])));
    expect(at.get(member("1/ge-1"))).toEqual(["eth0 \u2194 1/ge-1"]);
    expect(at.get(member("2/ge-1"))).toEqual(["eth1 \u2194 2/ge-1"]);
    expect(at.has("stk:core")).toBe(false);
    // the member lists the cable on its row of the stack's table
    const sw = of(inspectNode(inv, member("1/ge-1")));
    const swAt = new Map(sw.cables.flatMap((g) => g.items.map((i) => [i.id, i.via])));
    expect(swAt.get("dev:host-1")).toEqual(["1/ge-1 \u2194 eth0"]);
    // the branch router: its cable on a member, its LAG and SVI on the stack
    const br = of(inspectNode(inv, "rt:branch"));
    const brAt = new Map(br.cables.flatMap((g) => g.items.map((i) => [i.id, i.via])));
    expect(brAt.get(member("1/sfp-1"))).toEqual(["ge0 \u2194 1/sfp-1"]);
    expect(brAt.get("stk:core")).toEqual(["ge2 \u2194 po2", "ge3 \u2194 vlan20"]);
  });

  it("a VLAN has every interface naming it, trunks included", () => {
    for (const vlan of ["vlan:10", "vlan:20", "vlan:30"]) {
      const want = new Set<string>();
      for (const [owner, rows] of Object.entries(inv.ports))
        for (const r of rows) {
          const v = [r.attrs?.vlan ?? [], r.attrs?.vlans ?? []].flat();
          if (v.includes(vlan)) want.add(owner);
        }
      expect(want.size).toBeGreaterThan(0);
      expect(ids(of(inspectNode(inv, vlan)).attached)).toEqual(want);
    }
  });
});

describe("inspectNode on hand-made models", () => {
  it("lists a typed link by relation and direction, placement left out", () => {
    const m = tiny(
      [
        ["a", "f"],
        ["b", "f", "room"],
        ["c", "f", "service"],
        ["d", "f", "team"],
      ],
      { a: ["b"] },
      [
        ["a", "c"],
        ["d", "a"],
        ["a", "b"],
      ],
    );
    const got = of(inspectNode(m, "a"));
    expect(got.where.map((i) => i.id)).toEqual(["b"]);
    expect(got.links.map((l) => [l.rel, l.dir, [...ids(l.groups)]])).toEqual([
      ["uses", "out", ["c"]],
      ["uses", "in", ["d"]],
    ]);
  });

  it("is nowhere on a placement cycle or with two parents (E4), and contains each node once", () => {
    const m = tiny(
      [
        ["a", "f"],
        ["b", "f"],
        ["c", "f"],
        ["d", "f"],
        ["e", "f"],
        ["x", "f"],
      ],
      { a: ["b"], b: ["c"], c: ["a"], x: ["d", "e"] },
    );
    const got = of(inspectNode(m, "a"));
    expect(got.where).toEqual([]);
    expect(ids(got.contains)).toEqual(new Set(["b", "c"]));
    expect(of(inspectNode(m, "x")).where).toEqual([]);
    // and its place is the group tree's: nothing picks a parent for it
    expect(isAmbiguous(whereIs(m, "a"))).toBe(true);
    expect(isAmbiguous(whereIs(m, "x"))).toBe(true);
  });

  it("is where the view draws it: a gathered stack's member is inside the stack", () => {
    const m = {
      ...tiny(
        [
          ["room", "f", "room"],
          ["s", "f", "stack"],
          ["m1", "f"],
          ["m2", "f"],
        ],
        { m1: ["room"], m2: ["room"] },
      ),
      members: { s: ["m1", "m2"] },
    };
    expect(of(inspectNode(m, "m2")).where.map((i) => i.id)).toEqual(["s", "room"]);
    expect(of(inspectNode(m, "s")).where.map((i) => i.id)).toEqual(["room"]);
  });

  it("is null for an id that is not a node", () => {
    expect(inspectNode(tiny([["a", "f"]]), "nope")).toBeNull();
  });
});
