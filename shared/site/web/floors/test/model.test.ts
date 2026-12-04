// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { ModelError, parseModel } from "../src/model";
import { example, exampleDoc } from "./fixture";

describe("parseModel", () => {
  it("admits the contract's example with every field", () => {
    const m = example();
    expect(m.floors.length).toBe(6);
    expect(m.nodes.length).toBe(30);
    expect(m.columns[0]?.members.length).toBe(3);
    expect(m.tie_links.map((t) => t.rel).sort()).toEqual([
      "covers",
      "covers",
      "links-to",
      "links-to",
    ]);
    expect(m.some_hidden).toBe(true);
  });

  it("leaves an absent optional field out, never as a key holding undefined", () => {
    const undefinedKeys: string[] = [];
    const walk = (v: unknown, at: string): void => {
      if (Array.isArray(v)) v.forEach((x, i) => walk(x, `${at}[${i}]`));
      else if (typeof v === "object" && v !== null)
        for (const [k, x] of Object.entries(v)) {
          if (x === undefined) undefinedKeys.push(`${at}.${k}`);
          walk(x, `${at}.${k}`);
        }
    };
    const m = example();
    walk(m, "model");
    expect(undefinedKeys).toEqual([]);
    // The example does leave some out, so the walk saw the case it guards.
    expect(m.nodes.some((n) => !("page" in n))).toBe(true);
    expect(m.floors.some((f) => !("page" in f))).toBe(true);
  });

  it("reads a floor's placement, and refuses one it does not know", () => {
    const m = example();
    expect(m.floors.find((f) => f.id === "f:org")?.placement).toBe("none");
    expect(m.floors.find((f) => f.id === "f:site")?.placement).toBeUndefined();
    const doc = exampleDoc();
    (doc.floors as { placement?: string }[])[0]!.placement = "floating";
    expect(() => parseModel(doc)).toThrow(ModelError);
  });

  it("refuses another schema, so an unknown version is never drawn", () => {
    for (const schema of ["floor_model/2", "floor_model/0", undefined]) {
      expect(() => parseModel({ ...exampleDoc(), schema })).toThrow(ModelError);
    }
  });

  it("refuses a reference to an id the model does not hold", () => {
    const cases: [string, (d: Record<string, unknown>) => void][] = [
      ["a node on no floor", (d) => ((d.nodes as { floor: string }[])[0]!.floor = "f:none")],
      [
        "an anchor to nothing",
        (d) => ((d.anchors as Record<string, string[]>)["i:rack-1"] = ["i:none"]),
      ],
      [
        "a link to nothing",
        (d) => (d.links as unknown[]).push({ from: "i:room-a", to: "x", rel: "r" }),
      ],
      [
        "a column through nothing",
        (d) => (d.columns as unknown[]).push({ id: "c:x", label: "x", members: ["i:room-a", "x"] }),
      ],
      [
        "an aspect about nothing",
        (d) =>
          (d.aspects as unknown[]).push({ id: "a:x", kind: "aspect", label: "x", about: ["x"] }),
      ],
      [
        "a tie from no tied node",
        (d) => (d.tie_links as unknown[]).push({ src: "x", dst: "i:room-a", rel: "covers" }),
      ],
      [
        "an id used twice",
        (d) =>
          (d.aspects as unknown[]).push({ id: "i:room-a", kind: "aspect", label: "x", about: [] }),
      ],
    ];
    for (const [name, change] of cases) {
      const d = exampleDoc();
      change(d);
      expect(() => parseModel(d), name).toThrow(ModelError);
    }
  });

  it("refuses a tie that claims more than links-to or covers", () => {
    const d = exampleDoc();
    (d.tie_links as { rel: string }[])[0]!.rel = "documents";
    expect(() => parseModel(d)).toThrow(/covers or links-to/);
  });
});

// ---- the port fields (ADR-121 Amendment 1, E3) --------------------------------
// The inventory golden has no ports yet (the Rust side is being built), so
// these documents are hand-written on top of the contract's example.

type Doc = Record<string, unknown>;

/** The example with a port table on two of its nodes, a port link and a conflict. */
function withPorts(): Doc {
  const d = exampleDoc();
  const ids = (d.nodes as { id: string }[]).map((n) => n.id);
  const [a, b, c] = [ids[0]!, ids[1]!, ids[2]!];
  d.ports = {
    [a]: [
      { port: "ge-1", peer: [b], peer_port: "eno1", attrs: { mode: "access", vlan: [c] } },
      { port: "ge-2" },
      { port: "ae0.100", attrs: { parent: "ae0", vlan: [c] } },
    ],
    [b]: [{ port: "eno1", peer: [a, c] }],
  };
  d.port_links = [
    { a: { node: b, port: "eno1" }, b: { node: a, port: "ge-1" }, stated_by: [b, a] },
    { a: { node: b, port: "eno1" }, b: { node: c }, stated_by: [b] },
  ];
  d.port_conflicts = [{ node: a, port: "ge-3", claims: [{ by: a }, { by: b }] }];
  return d;
}

describe("parseModel: ports, port_links, port_conflicts", () => {
  it("reads absent port fields as empty", () => {
    const m = example();
    expect(m.ports).toEqual({});
    expect(m.port_links).toEqual([]);
    expect(m.port_conflicts).toEqual([]);
  });

  it("reads every row in table order, a link-valued cell as ids and a text cell as text", () => {
    const d = withPorts();
    const m = parseModel(d);
    expect(m.ports).toEqual(d.ports);
    const [a] = Object.keys(d.ports as object);
    const rows = m.ports[a!]!;
    expect(rows.map((r) => r.port)).toEqual(["ge-1", "ge-2", "ae0.100"]);
    expect(rows[1]).toEqual({ port: "ge-2" });
    expect("peer" in rows[1]!).toBe(false);
    // an unspecified far port stays absent, never a key holding undefined
    expect(Object.keys(m.port_links[1]!.b)).toEqual(["node"]);
    expect(m.port_conflicts[0]!.claims).toHaveLength(2);
  });

  it("refuses each wrong shape and each dangling id, and admits the document beside it", () => {
    type Change = (d: Doc) => void;
    const ports = (d: Doc) => d.ports as Record<string, Doc[]>;
    const first = (d: Doc) => Object.values(ports(d))[0]!;
    const links = (d: Doc) => d.port_links as Doc[];
    const cases: [string, Change][] = [
      ["ports not an object", (d) => (d.ports = [])],
      ["a table not an array", (d) => (ports(d)[Object.keys(ports(d))[0]!] = {} as never)],
      ["a row with no port", (d) => delete first(d)[0]!.port],
      ["an empty port name", (d) => (first(d)[0]!.port = "")],
      ["a peer that is not a list", (d) => (first(d)[0]!.peer = "x")],
      ["an empty peer_port", (d) => (first(d)[0]!.peer_port = "")],
      ["an attr that is a number", (d) => (first(d)[0]!.attrs = { speed: 1000 })],
      ["an attr list holding a number", (d) => (first(d)[0]!.attrs = { vlan: [1] })],
      ["a table on no node", (d) => (ports(d)["no-such"] = [{ port: "p" }])],
      ["a dangling peer", (d) => (first(d)[0]!.peer = ["no-such"])],
      ["a dangling link-valued cell", (d) => (first(d)[0]!.attrs = { vlan: ["no-such"] })],
      ["port_links not a list", (d) => (d.port_links = {})],
      ["a port link with no b", (d) => delete links(d)[0]!.b],
      ["a port link end with no port", (d) => delete (links(d)[0]!.a as Doc).port],
      ["a port link to no node", (d) => ((links(d)[0]!.b as Doc).node = "no-such")],
      ["a port link stated by nobody", (d) => (links(d)[0]!.stated_by = [])],
      [
        "a port link stated by a third node",
        (d) => (links(d)[1]!.stated_by = [(d.nodes as { id: string }[])[3]!.id]),
      ],
      ["a conflict on no node", (d) => ((d.port_conflicts as Doc[])[0]!.node = "no-such")],
      ["a conflict with no claims", (d) => delete (d.port_conflicts as Doc[])[0]!.claims],
    ];
    expect(() => parseModel(withPorts())).not.toThrow();
    for (const [name, change] of cases) {
      const d = withPorts();
      change(d);
      expect(() => parseModel(d), name).toThrow(ModelError);
    }
  });

  it("refuses a port table on a tied node or an aspect: ports belong to map nodes", () => {
    const d = withPorts();
    const aspect = (d.aspects as { id: string }[])[0]!.id;
    (d.ports as Record<string, unknown>)[aspect] = [{ port: "p" }];
    expect(() => parseModel(d)).toThrow(/no map node/);
  });
});
