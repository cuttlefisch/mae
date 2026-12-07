// SPDX-License-Identifier: GPL-3.0-or-later
// ADR-121 Amendment 3's fields (src/inventory.ts): carried through whole, and
// every malformed or dangling one refused, naming where it is.
import { describe, expect, it } from "vitest";
import { ModelError, parseModel } from "../src/model";
import { exampleDoc } from "./fixture";
import { inventoryDoc } from "./inventory";

type Doc = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

/** The golden with `edit` applied to a fresh copy. */
const edited = (edit: (d: Doc) => void): Doc => {
  const d = inventoryDoc() as Doc;
  edit(d);
  return d;
};

/** The first row of the golden's that has `key`, as [node, index]. */
const rowWith = (d: Doc, key: string): [string, number] => {
  for (const [n, rows] of Object.entries(d.ports as Record<string, Doc[]>)) {
    const i = rows.findIndex((r) => key in r);
    if (i >= 0) return [n, i];
  }
  throw new Error(`no row with ${key}`);
};

describe("parseModel: the inventory's fields (ADR-121 Amendment 3)", () => {
  it("carries every inventory field through whole, as the producer wrote it", () => {
    const raw = inventoryDoc() as Doc;
    const m = parseModel(raw);
    // Every row, link and conflict key the golden uses is one the parser reads:
    // a field it dropped or reshaped fails here.
    expect(m.ports).toEqual(raw.ports);
    expect(m.port_links).toEqual(raw.port_links);
    expect(m.port_conflicts).toEqual(raw.port_conflicts);
    for (const k of [
      "members",
      "modules",
      "sources",
      "panels",
      "address_conflicts",
      "inventory_errors",
    ] as const) {
      expect(raw[k], k).toBeDefined();
      expect(m[k], k).toEqual(raw[k]);
    }
    const rawNodes = new Map((raw.nodes as Doc[]).map((n) => [n.id, n]));
    for (const n of m.nodes)
      for (const k of ["status", "state", "use", "source"] as const)
        expect(n[k], `${n.id}.${k}`).toEqual(rawNodes.get(n.id)![k]);
    // the golden exercises them, so the checks above are not vacuous
    const rows = Object.values(m.ports).flat();
    expect(rows.some((r) => r.from === "model")).toBe(true);
    expect(rows.some((r) => r.panel !== undefined)).toBe(true);
    expect(m.port_links.some((l) => l.kind === "logical")).toBe(true);
    expect(m.nodes.some((n) => n.use === "spare")).toBe(true);
    // ADR-121 E9 and E11: what a stated row took from its model, and a node's own source
    expect(rows.some((r) => (r.filled ?? []).length > 0 && r.model_source !== undefined)).toBe(
      true,
    );
    expect(m.nodes.some((n) => n.source !== undefined)).toBe(true);
  });

  it("reads a document without them as before, each as empty", () => {
    const m = parseModel(exampleDoc());
    expect([m.members, m.modules, m.sources, m.panels]).toEqual([{}, {}, {}, {}]);
    expect([m.address_conflicts, m.inventory_errors]).toEqual([[], []]);
  });

  it("draws a model from before E11, whose citations have no sources table", () => {
    // A producer before E11 wrote each node's and row's source id but no
    // `sources`: refusing it would refuse a whole real map for one missing
    // table. Its citations go unchecked and cite nothing.
    const d = edited((x) => {
      delete x.sources;
    });
    const cites = JSON.stringify(d).includes('"source":');
    expect(cites).toBe(true);
    const m = parseModel(d);
    expect(m.sources).toEqual({});
    expect(m.nodes.length).toBe((inventoryDoc() as Doc).nodes.length);
    // a host may hand mount() the parsed model, which parses it again
    expect(parseModel(JSON.parse(JSON.stringify(m)))).toEqual(m);
  });

  it("still refuses a citation the given sources table lacks", () => {
    const d = edited((x) => {
      expect(Object.keys(x.sources).length).toBeGreaterThan(0);
      x.nodes[0].source = "src:unlisted";
    });
    expect(() => parseModel(d)).toThrow(/the source "src:unlisted" is not in "sources"/);
  });

  it("admits an error naming a node outside the map (a model, a source)", () => {
    const m = parseModel(
      edited((d) => d.inventory_errors.push({ node: "hw:nowhere", reason: "two-models" })),
    );
    expect(m.inventory_errors.some((e) => e.node === "hw:nowhere")).toBe(true);
  });

  // Each case breaks one field of the real golden, so everything else about
  // the document is valid, and must be refused with its place named.
  const cases: [string, (d: Doc) => void, RegExp][] = [
    [
      "an unknown interface type",
      (d) => {
        const [n, i] = rowWith(d, "type");
        d.ports[n][i].type = "fibre";
      },
      /\.type: must be one of/,
    ],
    [
      "an unknown row status",
      (d) => {
        const [n, i] = rowWith(d, "status");
        d.ports[n][i].status = "spare";
      },
      /\.status: must be one of/,
    ],
    [
      "a `from` other than model",
      (d) => {
        const [n, i] = rowWith(d, "from");
        d.ports[n][i].from = "datasheet";
      },
      /\.from: must be "model"/,
    ],
    [
      "an empty `filled`",
      (d) => {
        const [n, i] = rowWith(d, "port");
        d.ports[n][i].filled = [];
      },
      /\.filled: must name each column once/,
    ],
    [
      "a column filled twice",
      (d) => {
        const [n, i] = rowWith(d, "port");
        d.ports[n][i].filled = ["speed", "speed"];
      },
      /\.filled: must name each column once/,
    ],
    [
      "a row citing a source not listed",
      (d) => {
        const [n, i] = rowWith(d, "source");
        d.ports[n][i].source = "src:unlisted";
      },
      /\.source: the source "src:unlisted" is not in "sources"/,
    ],
    [
      "a row's model source not listed",
      (d) => {
        const [n, i] = rowWith(d, "port");
        d.ports[n][i].model_source = "src:unlisted";
      },
      /\.model_source: the source "src:unlisted"/,
    ],
    [
      "a node's source not listed",
      (d) => {
        d.nodes[0].source = "src:unlisted";
      },
      /nodes\[0\]\.source: the source "src:unlisted"/,
    ],
    [
      "a link citing a source not listed",
      (d) => {
        d.port_links[0].sources = ["src:unlisted"];
      },
      /port_links\[0\]\.sources: the source/,
    ],
    [
      "an unknown link kind",
      (d) => {
        d.port_links[0].kind = "cable";
      },
      /port_links\[0\]\.kind: must be one of/,
    ],
    [
      "an unknown conflict reason",
      (d) => {
        d.port_conflicts[0].reason = "both";
      },
      /port_conflicts\[0\]\.reason: must be one of/,
    ],
    [
      "a member that is no map node",
      (d) => {
        const s = Object.keys(d.members)[0]!;
        d.members[s].push("sw:ghost");
      },
      /members\..*: no map node "sw:ghost"/,
    ],
    [
      "a row on a member that is no map node",
      (d) => {
        const [n, i] = rowWith(d, "member");
        d.ports[n][i].member = "sw:ghost";
      },
      /\.member: no map node "sw:ghost"/,
    ],
    [
      "a row's panel that is no map node",
      (d) => {
        const [n, i] = rowWith(d, "panel");
        d.ports[n][i].panel = "pp:ghost";
      },
      /\.panel: no map node "pp:ghost"/,
    ],
    [
      "a panel use's end that is no map node",
      (d) => {
        const p = Object.keys(d.panels)[0]!;
        d.panels[p][0].b.node = "dev:ghost";
      },
      /panels\..*: no map node "dev:ghost"/,
    ],
    [
      "modules of no map node",
      (d) => {
        d.modules["dev:ghost"] = [{ slot: "s1" }];
      },
      /modules\.dev:ghost: no map node/,
    ],
    [
      "an unknown module state",
      (d) => {
        const k = Object.keys(d.modules)[0]!;
        d.modules[k][0].state = "rumoured";
      },
      /\.state: must be one of/,
    ],
    [
      "an unknown evidence",
      (d) => {
        const k = Object.keys(d.sources)[0]!;
        d.sources[k].evidence = "rumour";
      },
      /sources\..*: must be one of/,
    ],
    [
      "a source with no page",
      (d) => {
        const k = Object.keys(d.sources)[0]!;
        delete d.sources[k].page;
      },
      /sources\..*: "page" is required/,
    ],
    [
      "an address held by one row only",
      (d) => {
        d.address_conflicts[0].rows = d.address_conflicts[0].rows.slice(0, 1);
      },
      /address_conflicts\[0\]: an address conflict holds two rows or more/,
    ],
    [
      "an address conflict in no map subnet",
      (d) => {
        d.address_conflicts[0].subnet = "net:ghost";
      },
      /address_conflicts\[0\]: no map node "net:ghost"/,
    ],
    [
      "an unknown use",
      (d) => {
        d.nodes[0].use = "loaned";
      },
      /nodes\[0\]\.use: must be one of/,
    ],
  ];
  for (const [what, edit, message] of cases)
    it(`refuses ${what}`, () => {
      const d = edited(edit);
      expect(() => parseModel(d)).toThrow(ModelError);
      expect(() => parseModel(d)).toThrow(message);
    });
});
