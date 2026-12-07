// SPDX-License-Identifier: GPL-3.0-or-later
// The selection as data (ADR-122 Amendment 1, A5; Amendment 2, B3 and B7):
// every link is drawn, the selection's are coloured, containment never is.
import { describe, expect, it } from "vitest";
import { parseModel, type FloorModel } from "../src/model";
import { groupTree } from "../src/stack/group-tree";
import { paintFor } from "../src/stack/lit";
import { drawnLinks } from "../src/stack/group-tree";
import { linkPaint } from "../src/stack/link-paint";
import { inventory, inventoryDoc } from "./inventory";
import type { Paint } from "../src/stack/contract";

function model(extra: Record<string, unknown> = {}): FloorModel {
  return parseModel({
    schema: "floor_model/1",
    kb: "t",
    floors: [
      { id: "f:low", label: "Low", order: 0 },
      { id: "f:high", label: "High", order: 1 },
    ],
    nodes: [
      { id: "h1", kind: "machine", label: "Host 1", floor: "f:low" },
      { id: "h2", kind: "machine", label: "Host 2", floor: "f:low" },
      { id: "s1", kind: "service", label: "Svc 1", floor: "f:high" },
      { id: "s2", kind: "service", label: "Svc 2", floor: "f:high" },
      { id: "s3", kind: "service", label: "Svc 3", floor: "f:high" },
    ],
    links: [
      { from: "s1", to: "s2", rel: "connects-to" },
      { from: "s2", to: "s3", rel: "connects-to" },
      { from: "s1", to: "h1", rel: "hosted-on" },
    ],
    anchors: { s1: ["h1"], s2: ["h2"] },
    regions: [],
    columns: [],
    aspects: [],
    tied: [],
    tie_links: [],
    unanchored: [],
    ...extra,
  });
}

const paint = (m: FloorModel, sel: string | null, focus: string | null = null, f = {}) =>
  paintFor(m, groupTree(m), sel, focus, f);

/** Each drawn link as "a-b:where:style", its ends sorted (a pair is drawn once, either way round). */
const drawn = (p: Paint) =>
  p.links
    .map((l) => `${[l.from, l.to].sort().join("-")}:${l.sameFloor ? "same" : "stair"}:${l.style}`)
    .sort();

describe("paintFor: links (B7)", () => {
  it("with no selection draws every link, at rest, whatever the focus", () => {
    const m = model();
    for (const focus of [null, "f:low", "f:high"]) {
      expect(drawn(paint(m, null, focus))).toEqual([
        "h1-s1:stair:rest",
        "s1-s2:same:rest",
        "s2-s3:same:rest",
      ]);
    }
  });

  it("with a selection colours exactly its links; the rest keep their style", () => {
    const m = model();
    expect(drawn(paint(m, "s1"))).toEqual([
      "h1-s1:stair:selected",
      "s1-s2:same:selected",
      "s2-s3:same:rest",
    ]);
    expect(drawn(paint(m, "s3"))).toEqual([
      "h1-s1:stair:rest",
      "s1-s2:same:rest",
      "s2-s3:same:selected",
    ]);
    // an element with no links colours none, and hides none
    expect(drawn(paint(m, "h2")).every((d) => d.endsWith(":rest"))).toBe(true);
    expect(paint(m, "h2").links).toHaveLength(3);
  });

  it("never draws containment, at any depth, but draws a placement between floors", () => {
    // room ⊃ rack ⊃ h1 on one floor; s1 rests on h1 from the floor above.
    const m = model({
      nodes: [
        { id: "room", kind: "room", label: "Room", floor: "f:low" },
        { id: "rack", kind: "rack", label: "Rack", floor: "f:low" },
        { id: "h1", kind: "machine", label: "Host 1", floor: "f:low" },
        { id: "s1", kind: "service", label: "Svc 1", floor: "f:high" },
      ],
      links: [
        { from: "rack", to: "room", rel: "located-in" },
        { from: "h1", to: "rack", rel: "located-in" },
        // a typed link across two levels of containment is still containment's
        { from: "h1", to: "room", rel: "powered-by" },
        { from: "s1", to: "h1", rel: "hosted-on" },
      ],
      anchors: { rack: ["room"], h1: ["rack"], s1: ["h1"] },
    });
    for (const sel of [null, "room", "rack", "h1", "s1"]) {
      const keys = paint(m, sel).links.map((l) => [l.from, l.to].sort().join("-"));
      expect(keys, String(sel)).toEqual(["h1-s1"]);
    }
  });

  it("draws port links, coloured with either end, once per pair", () => {
    const m = model({
      ports: {
        h1: [{ port: "eth0", peer: ["h2"], peer_port: "eth0" }],
        h2: [{ port: "eth0", peer: ["h1"], peer_port: "eth0" }],
      },
      port_links: [
        {
          a: { node: "h1", port: "eth0" },
          b: { node: "h2", port: "eth0" },
          stated_by: ["h1", "h2"],
        },
      ],
      // the same pair also linked by a typed link: drawn once
      links: [
        { from: "s1", to: "s2", rel: "connects-to" },
        { from: "h2", to: "h1", rel: "backs-up" },
      ],
    });
    expect(drawn(paint(m, null))).toEqual(["h1-h2:same:rest", "s1-s2:same:rest"]);
    for (const sel of ["h1", "h2"]) {
      const hh = paint(m, sel).links.filter((l) => [l.from, l.to].sort().join() === "h1,h2");
      expect(
        hh.map((l) => l.style),
        sel,
      ).toEqual(["selected"]);
    }
    expect(drawn(paint(m, "s1"))).toEqual(["h1-h2:same:rest", "s1-s2:same:selected"]);
  });
});

describe("paintFor: roles", () => {
  it("gives the selection, its ties and the rest their roles", () => {
    const p = paint(model(), "s1");
    expect(p.roles.get("s1")).toBe("selected");
    expect(p.roles.get("s2")).toBe("tied");
    expect(p.roles.get("h1")).toBe("tied");
    expect(p.roles.get("s3")).toBe("faded");
    expect(p.roles.get("h2")).toBe("faded");
  });

  it("fades the floors out of focus, and only them", () => {
    const low = paint(model(), null, "f:low");
    expect(low.roles.get("h1")).toBe("rest");
    expect(low.roles.get("s1")).toBe("faded");
    expect(low.focus).toBe("f:low");
  });

  it("filters before anything else, even the selection's ties", () => {
    const p = paint(model(), "s1", null, { hideKinds: new Set(["machine"]) });
    expect(p.roles.get("h1")).toBe("filtered");
  });
});

describe("on the inventory estate (B5)", () => {
  const m = inventory();
  const trees = groupTree(m);
  /** The port links a selection colours, as "a:p-b:q", from the real fixture. */
  const coloured = (sel: string) => {
    const paints = linkPaint(drawnLinks(m, trees), m.port_links, m.ports, sel);
    return m.port_links
      .filter((_, i) => paints.ports[i] === "selected")
      .map((l) => `${l.a.node}:${l.a.port}-${l.b.node}:${l.b.port ?? "?"}`)
      .sort();
  };

  it("a VLAN colours the connections whose port rows name it, and no others", () => {
    // read by hand from the fixture: sw:l1 ge-1 is the conflict (never drawn),
    // and the ae1 bonds carry no link of their own
    expect(coloured("vlan:30")).toEqual([
      "dev:nas-1:eth0-sw:l1:ge-2",
      "fw:edge:port1-sw:s1:ge-3",
      "fw:edge:port3-sw:l1:ge-24",
    ]);
  });

  it("a switch colours its own connections, across floors", () => {
    expect(coloured("sw:s1")).toEqual([
      "ap:lyra:eth0-sw:s1:ge-6",
      "ap:orion:eth0-sw:s1:ge-5",
      "dev:s1-1:eno1-sw:s1:ge-1",
      "dev:s1-2:eno1-sw:s1:ge-2",
      "fw:edge:port1-sw:s1:ge-3",
      "sw:s1:ge-7-sw:s2:ge-7",
      "sw:s1:ge-8-sw:s2:ge-8",
    ]);
  });

  it("never draws a conflict's claims as a port link", () => {
    const conflict = m.port_conflicts[0]!;
    expect(conflict.node).toBe("dev:l2-1");
    const p = paintFor(m, trees, null, null);
    const pairs = new Set(p.links.map((l) => [l.from, l.to].sort().join("|")));
    expect(pairs.has("dev:l2-1|sw:l1")).toBe(false);
    expect(pairs.has("dev:l2-1|sw:s2")).toBe(false);
  });
});

// ADR-122 Amendment 4, B10: the port links between two nodes draw as one link
// counting them, dashed only when every one is logical (E7). Oracles from the
// inventory seeds (shared/kb/tests/fixtures/floor-inventory/map).
describe("paintFor: one link per pair of nodes, counted, and dashed when logical (B10)", () => {
  const linkOf = (p: Paint, a: string, b: string) => {
    const got = p.links.filter((l) => (l.from === a && l.to === b) || (l.from === b && l.to === a));
    expect(got.length, `${a}–${b}`).toBe(1);
    return got[0]!;
  };
  const at = (m: FloorModel, a: string, b: string) => {
    const l = linkOf(paintFor(m, groupTree(m), null, null), a, b);
    return [l.ports, l.logical];
  };

  /** The member switch a row of the core stack's table is on (E8). */
  const memberOf = (m: FloorModel, port: string) =>
    m.ports["stk:core"]!.find((r) => r.port === port)!.member!;

  it("draws a cable on a stack's row to the member it is on, a bond's two to their two members", () => {
    // host-1's eth0 and eth1 on the core stack's 1/ge-1 and 2/ge-1: two members
    const m = inventory();
    const [one, two] = [memberOf(m, "1/ge-1"), memberOf(m, "2/ge-1")];
    expect(one).not.toBe(two);
    expect(at(m, "dev:host-1", one)).toEqual([1, false]);
    expect(at(m, "dev:host-1", two)).toEqual([1, false]);
    const p = paintFor(m, groupTree(m), null, null);
    expect(p.links.some((l) => [l.from, l.to].sort().join() === "dev:host-1,stk:core")).toBe(false);
  });

  it("selecting a member switch selects the cables on its rows of the stack's table", () => {
    const m = inventory();
    const one = memberOf(m, "1/ge-1");
    const p = paintFor(m, groupTree(m), one, null);
    const sel = p.links
      .filter((l) => l.style === "selected")
      .map((l) => [l.from, l.to].sort().join());
    expect(sel).toContain([one, "dev:host-1"].sort().join());
    // and not host-1's other cable, on another member
    const two = memberOf(m, "2/ge-1");
    expect(sel).not.toContain([two, "dev:host-1"].sort().join());
  });

  it("keeps on the stack what is on no member, its LAG and SVI, and lands the cable on a member", () => {
    // the branch router: ge0 by cable, ge2 and ge3 to the stack's LAG and SVI
    const m = inventory();
    const p = paintFor(m, groupTree(m), null, null);
    const cable = p.links.filter(
      (l) =>
        (l.from === "rt:branch" || l.to === "rt:branch") &&
        m.members["stk:core"]!.includes(l.from === "rt:branch" ? l.to : l.from),
    );
    expect(cable.map((l) => [l.ports, l.logical])).toEqual([[1, false]]);
    expect(at(m, "rt:branch", "stk:core")).toEqual([2, true]);
  });

  it("is dashed when every link is logical", () => {
    expect(at(inventory(), "rt:branch", "rt:lab")).toEqual([1, true]); // a tunnel
    expect(at(inventory(), "dev:s1-1", "vm:db-1")).toEqual([1, true]); // a VM NIC on a bridge
  });

  it("is solid when a typed link joins the same pair, counting only port links", () => {
    const doc = inventoryDoc() as { links: unknown[] };
    doc.links.push({ from: "rt:lab", to: "rt:branch", rel: "peers-with" });
    expect(at(parseModel(doc), "rt:branch", "rt:lab")).toEqual([1, false]);
  });

  it("counts no ports on a link only the model's relations draw", () => {
    const m = inventory();
    const l = linkOf(paintFor(m, groupTree(m), null, null), "app:db", "vm:db-1");
    expect([l.ports, l.logical]).toEqual([0, false]);
  });
});
