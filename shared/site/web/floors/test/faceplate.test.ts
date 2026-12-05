// SPDX-License-Identifier: GPL-3.0-or-later
// A device's faceplate (ADR-122 B12): grids, cell states, layout and the path
// through a port, on the fictional estate and on seeded random port tables.
import { describe, expect, it } from "vitest";
import {
  CELL_STATES,
  FACEPLATE_COLUMNS,
  cellState,
  faceplate,
  onFaceplate,
  portNumber,
  portPath,
  type CellState,
  type PortPathStep,
} from "../src/faceplate";
import type { InspectedRow } from "../src/inspect";
import type { FloorModel, PortLink, PortRow } from "../src/model";
import { inventory, rng } from "./inventory";

const cells = (m: FloorModel, id: string) => {
  const f = faceplate(m, id);
  return new Map(f.grids.flatMap((g) => g.cells).map((c) => [c.port, c]));
};

describe("a cell's state", () => {
  it("is the first of conflict, disabled, confirmed, stated, model, empty that holds", () => {
    const link = (by: string[]): PortLink => ({
      a: { node: "n", port: "p" },
      b: { node: "m", port: "q" },
      stated_by: by,
    });
    // every combination of the six facts, each against the order
    for (let bits = 0; bits < 64; bits++) {
      const has = (i: number) => (bits & (1 << i)) !== 0;
      const r: InspectedRow = {
        row: {
          port: "p",
          ...(has(1)
            ? { status: "disabled" as const }
            : has(4)
              ? { status: "in-use" as const }
              : {}),
          ...(has(5) ? { from: "model" as const } : {}),
          ...(has(3) ? { peer: ["m"] } : {}),
        },
        links: [...(has(2) ? [link(["n", "m"])] : []), ...(has(3) ? [link(["n"])] : [])],
        conflicts: has(0) ? [{ node: "n", port: "p", claims: [] }] : [],
      };
      const holds: Record<CellState, boolean> = {
        conflict: has(0),
        disabled: has(1),
        confirmed: has(2),
        stated: has(3) || (has(4) && !has(1)),
        model: has(5),
        empty: true,
      };
      expect(cellState(r), `bits ${bits}`).toBe(CELL_STATES.find((s) => holds[s]));
    }
    // a link one side states twice is still one side
    const twice: InspectedRow = { row: { port: "p" }, links: [link(["n", "n"])], conflicts: [] };
    expect(cellState(twice)).toBe("stated");
  });

  it("names the estate's ports as their tables and connections say", () => {
    const m = inventory();
    const s1 = cells(m, "sw:s1");
    expect(s1.get("ge-1")?.state).toBe("confirmed");
    expect(s1.get("ge-4")?.state).toBe("empty");
    expect(cells(m, "dev:array-2").get("b-fc1")?.state).toBe("disabled");
    const core = cells(m, "stk:core");
    expect(core.get("3/ge-4")?.state).toBe("conflict");
    expect(core.get("3/sfp-1")?.state).toBe("conflict");
    expect(core.get("1/nm-1")?.state).toBe("model");
    expect(cells(m, "dev:host-1").get("ipmi")?.state).toBe("stated");
  });
});

describe("which rows are on a faceplate", () => {
  it("a port with a cable, or no type and no parent; never a logical interface", () => {
    for (const type of ["physical", "wireless", "console", "mgmt"] as const)
      expect(onFaceplate({ port: "p", type })).toBe(true);
    for (const type of ["lag", "virtual", "loopback", "tunnel", "other"] as const)
      expect(onFaceplate({ port: "p", type } as PortRow)).toBe(false);
    expect(onFaceplate({ port: "eno1" })).toBe(true);
    expect(onFaceplate({ port: "vmbr0", attrs: { parent: "eno1" } })).toBe(false);
  });
});

describe("port numbering", () => {
  it("is a name's last number and its family the rest", () => {
    expect(portNumber("ge-24")).toEqual({ family: "ge-", n: 24 });
    expect(portNumber("1/ge-24")).toEqual({ family: "1/ge-", n: 24 });
    expect(portNumber("1/0/7")).toEqual({ family: "1/0/", n: 7 });
    expect(portNumber("eth0")).toEqual({ family: "eth", n: 0 });
    expect(portNumber("1/mgmt")).toEqual({ family: "/mgmt", n: 1 });
    expect(portNumber("wan")).toBeUndefined();
  });
});

/** A seeded random port table: families, lone ports, repeats, names with no number. */
function randomRows(seed: number, given: boolean): PortRow[] {
  const r = rng(seed);
  const pick = <T>(xs: readonly T[]) => xs[Math.floor(r() * xs.length)]!;
  const rows: PortRow[] = [];
  const names = new Set<string>();
  const n = 1 + Math.floor(r() * 60);
  for (let i = 0; i < n; i++) {
    const name = pick([
      () => `ge-${1 + Math.floor(r() * 48)}`,
      () => `sfp-${1 + Math.floor(r() * 4)}`,
      () => `eth${Math.floor(r() * 4)}`,
      () => pick(["mgmt", "con", "wan", "1/mgmt"]),
      () => `xe-0/0/${Math.floor(r() * 24)}`,
    ])();
    if (names.has(name)) continue;
    names.add(name);
    const type = pick(["physical", "physical", "mgmt", "lag", undefined] as const);
    const attrs: Record<string, string> = {};
    if (given) [attrs.row, attrs.col] = [String(1 + (i % 3)), String(1 + Math.floor(i / 3))];
    else if (r() < 0.1) attrs.row = "2";
    rows.push({ port: name, ...(type ? { type } : {}), attrs });
  }
  return rows;
}

describe("the layout", () => {
  const withTable = (rows: PortRow[]): FloorModel => {
    const m = inventory();
    return { ...m, ports: { ...m.ports, "dev:odd-1": rows }, port_links: [], port_conflicts: [] };
  };

  it("puts every row exactly once, no two cells in one place, in rows of 12 per family", () => {
    for (let seed = 1; seed <= 300; seed++) {
      const rows = randomRows(seed, false);
      const f = faceplate(withTable(rows), "dev:odd-1");
      const placed = f.grids.flatMap((g) => g.cells);
      // every row once: the grid's cells and the strip, nothing lost or doubled
      expect([...placed, ...f.logical].map((c) => c.port).sort()).toEqual(
        rows.map((r) => r.port).sort(),
      );
      expect(f.logical.map((c) => c.port)).toEqual(
        rows.filter((r) => !onFaceplate(r)).map((r) => r.port),
      );
      for (const g of f.grids) {
        const at = g.cells.map((c) => `${c.row} ${c.col}`);
        expect(new Set(at).size, `${seed}: two cells in one place`).toBe(at.length);
        for (const c of g.cells) {
          expect(c.row).toBeGreaterThanOrEqual(1);
          expect(c.col).toBeGreaterThanOrEqual(1);
          expect(c.col).toBeLessThanOrEqual(FACEPLATE_COLUMNS);
        }
        expect(g.rows).toBe(Math.max(...g.cells.map((c) => c.row)));
        expect(g.cols).toBe(Math.max(...g.cells.map((c) => c.col)));
        // a family's numbers keep their columns: n and n + 12 stand one above the other
        const ge = g.cells.filter((c) => /^ge-\d+$/.test(c.port));
        if (ge.length >= 2)
          for (const c of ge) {
            const n = Number(c.port.slice(3));
            expect(c.col, `${seed}: ${c.port}`).toBe(((n - 1) % FACEPLATE_COLUMNS) + 1);
          }
      }
    }
  });

  it("uses the model's row and col when every cell of a grid has them", () => {
    for (let seed = 1; seed <= 50; seed++) {
      const rows = randomRows(seed, true);
      const f = faceplate(withTable(rows), "dev:odd-1");
      for (const c of f.grids.flatMap((g) => g.cells)) {
        const a = rows.find((r) => r.port === c.port)!.attrs!;
        expect([c.row, c.col], c.port).toEqual([Number(a.row), Number(a.col)]);
      }
    }
    // one cell without them: the grid is numbered instead
    const f = faceplate(
      withTable([
        { port: "ge-1", type: "physical", attrs: { row: "2", col: "5" } },
        { port: "ge-2", type: "physical" },
      ]),
      "dev:odd-1",
    );
    expect(f.grids[0]!.cells.map((c) => [c.port, c.row, c.col])).toEqual([
      ["ge-1", 1, 1],
      ["ge-2", 1, 2],
    ]);
  });

  it("lays the estate out as its hardware prints it", () => {
    const m = inventory();
    // a 24-port switch with five ports recorded: ge-24 ends the second row
    const l1 = cells(m, "sw:l1");
    expect([l1.get("ge-24")?.row, l1.get("ge-24")?.col]).toEqual([2, 12]);
    expect([l1.get("ge-3")?.row, l1.get("ge-3")?.col]).toEqual([1, 3]);
    // eth0 and eth1 start at the first place
    const host = cells(m, "dev:host-1");
    expect([host.get("eth0")?.col, host.get("eth1")?.col]).toEqual([1, 2]);
    // lone ports share one row, in table order, rather than a staircase
    const fw = faceplate(m, "fw:edge").grids[0]!;
    expect(fw.cells.map((c) => [c.port, c.row, c.col])).toEqual([
      ["wan1", 1, 1],
      ["port1", 1, 2],
      ["internal", 1, 3],
    ]);
  });

  it("is a grid per stack member, then per module, then the chassis, logical rows apart", () => {
    const m = inventory();
    const core = faceplate(m, "stk:core");
    const order = core.grids.map((g) => [g.member ?? "", g.module ?? ""]);
    const members = m.members["stk:core"]!;
    const rank = order.map(([mem]) => members.indexOf(mem!));
    expect(rank.filter((x) => x >= 0)).toEqual(
      [...rank.filter((x) => x >= 0)].sort((a, b) => a - b),
    );
    // within a member, its module before its chassis
    expect(order.slice(0, 2)).toEqual([
      ["sw:c1", "1/nm"],
      ["sw:c1", ""],
    ]);
    expect(core.logical.map((c) => c.port)).toContain("po1");
    // modules in the modules table's order
    const host = faceplate(m, "dev:host-1").grids.map((g) => g.module);
    const slots = m.modules["dev:host-1"]!.map((x) => x.slot);
    // a module the table does not list (slot-9) follows the ones it does
    expect(host).toEqual(["slot-1", "onboard", "bmc", "slot-9"]);
    expect(slots.indexOf("slot-1")).toBeLessThan(slots.indexOf("onboard"));
    expect(slots).not.toContain("slot-9");
    expect(faceplate(m, "dev:host-1").logical.map((c) => c.port)).toEqual(["bond0"]);
    // no table, no faceplate
    expect(faceplate(m, "nope")).toEqual({ node: "nope", grids: [], logical: [] });
  });
});

describe("the path through a port", () => {
  const isPort = (s: PortPathStep): s is { node: string; port?: string } => "node" in s;
  const key = (s: PortPathStep) =>
    isPort(s) ? `${s.node} ${s.port ?? ""}` : `panel ${s.panel} ${s.patch_port ?? ""}`;

  it("passes each port once, from the start, along stated steps only", () => {
    const m = inventory();
    const edge = (a: { node: string; port?: string }, b: { node: string; port?: string }) => {
      const row = (n: string, p?: string) => m.ports[n]?.find((r) => r.port === p);
      const ra = row(a.node, a.port);
      const rb = row(b.node, b.port);
      if (a.node === b.node)
        return (
          [ra?.attrs?.parent, ra?.attrs?.lag].includes(b.port) ||
          [rb?.attrs?.parent, rb?.attrs?.lag].includes(a.port)
        );
      return m.port_links.some(
        (l) =>
          (l.a.node === a.node &&
            l.a.port === a.port &&
            l.b.node === b.node &&
            l.b.port === b.port) ||
          (l.b.node === a.node &&
            l.b.port === a.port &&
            l.a.node === b.node &&
            l.a.port === b.port),
      );
    };
    for (const [node, rows] of Object.entries(m.ports))
      for (const r of rows) {
        const p = portPath(m, node, r.port);
        const keys = p.map(key);
        expect(new Set(keys).size, `${node} ${r.port}: ${keys.join(" | ")}`).toBe(keys.length);
        expect(keys.filter((k) => k === `${node} ${r.port}`)).toHaveLength(1);
        // consecutive ports are a stated step; a panel position only between two ends
        for (let i = 0; i + 1 < p.length; i++) {
          const [a, b] = [p[i]!, p[i + 1]!];
          if (isPort(a) && isPort(b)) expect(edge(a, b), `${key(a)} → ${key(b)}`).toBe(true);
          if (!isPort(a)) expect(i > 0 && isPort(p[i - 1]!) && isPort(b)).toBe(true);
        }
      }
    expect(portPath(m, "sw:s1", "nope")).toEqual([]);
    expect(portPath(m, "nope", "ge-1")).toEqual([]);
  });

  it("runs from a host's NIC across its LAG and to the switch, a panel position between two ends", () => {
    const m = inventory();
    expect(portPath(m, "sw:cab", "c1").map(key)).toEqual([
      "sw:cab c1",
      "panel pp:a 1",
      "dev:cab-1 eth0",
    ]);
    // a LAG's members meet again on the stack: the loop is walked once
    expect(portPath(m, "dev:host-1", "eth0").map(key)).toEqual([
      "dev:host-1 eth0",
      "dev:host-1 bond0",
      "dev:host-1 eth1",
      "stk:core 2/ge-1",
      "stk:core po1",
      "stk:core 1/ge-1",
    ]);
    // a bridge over its NIC
    expect(portPath(m, "dev:node-1", "vmbr0").map(key)).toEqual([
      "dev:node-1 vmbr0",
      "dev:node-1 eno1",
    ]);
    // the estate's VM on a bridge two VMs share: up through the bridge to the switch
    expect(portPath(m, "vm:db-1", "net0").map(key)).toEqual([
      "vm:db-1 net0",
      "dev:s1-1 vmbr0",
      "dev:s1-1 eno1",
      "sw:s1 ge-1",
    ]);
    // from the switch port in, down to the bridge, where its VMs fork
    expect(portPath(m, "sw:s1", "ge-1").map(key)).toEqual([
      "sw:s1 ge-1",
      "dev:s1-1 eno1",
      "dev:s1-1 vmbr0",
    ]);
  });

  it("joins a VM's NIC to a bridge only when it is stated, and goes up through a shared bridge", () => {
    const m = inventory();
    // the estate's VMs name no bridge: nothing is inferred from hosting or subnets
    expect(portPath(m, "vm:c-1", "net0").map(key)).toEqual(["vm:c-1 net0"]);
    const vm = (id: string): PortLink => ({
      a: { node: id, port: "net0" },
      b: { node: "dev:node-1", port: "vmbr0" },
      stated_by: [id],
    });
    const one = { ...m, port_links: [...m.port_links, vm("vm:c-1")] };
    expect(portPath(one, "vm:c-1", "net0").map(key)).toEqual([
      "vm:c-1 net0",
      "dev:node-1 vmbr0",
      "dev:node-1 eno1",
    ]);
    // three VMs on one bridge: from a VM the path still goes up through it;
    // from the bridge, up only (its VMs are a fork)
    const three = { ...m, port_links: [...m.port_links, vm("vm:c-1"), vm("vm:c-2"), vm("vm:c-3")] };
    expect(portPath(three, "vm:c-2", "net0").map(key)).toEqual([
      "vm:c-2 net0",
      "dev:node-1 vmbr0",
      "dev:node-1 eno1",
    ]);
    expect(portPath(three, "dev:node-1", "vmbr0").map(key)).toEqual([
      "dev:node-1 vmbr0",
      "dev:node-1 eno1",
    ]);
  });
});

describe("a patch panel's faceplate (E10)", () => {
  it("is one grid of its positions, a position two connections claim in conflict", () => {
    const m = inventory();
    const uses = m.panels["pp:a"]!;
    const f = faceplate(m, "pp:a");
    expect(f.logical).toEqual([]);
    expect(f.grids).toHaveLength(1);
    const g = f.grids[0]!;
    expect(g.panel).toBe(true);
    // one cell per position stated, in its number's place; none for a use with no position
    const positions = [...new Set(uses.flatMap((u) => (u.patch_port ? [u.patch_port] : [])))];
    expect(g.cells.map((c) => c.port).sort()).toEqual(positions.sort());
    expect(uses.some((u) => u.patch_port === undefined)).toBe(true);
    for (const c of g.cells) {
      const here = uses.filter((u) => u.patch_port === c.port);
      expect(c.uses).toEqual(here);
      expect(c.state, c.port).toBe(here.length > 1 ? "conflict" : "stated");
      expect([c.row, c.col]).toEqual([
        Math.floor((Number(c.port) - 1) / FACEPLATE_COLUMNS) + 1,
        ((Number(c.port) - 1) % FACEPLATE_COLUMNS) + 1,
      ]);
      expect(c.inspected).toBeUndefined();
    }
    // the fixture's two claims on position 2
    expect(g.cells.find((c) => c.port === "2")!.state).toBe("conflict");
    expect(g.cells.find((c) => c.port === "1")!.state).toBe("stated");
    // a node no panel names has no panel grid
    expect(faceplate(m, "sw:cab").grids.some((x) => x.panel)).toBe(false);
  });

  it("has a path through a position: its two ends, or the position alone when two claim it", () => {
    const m = inventory();
    expect(portPath(m, "pp:a", "1")).toEqual([
      { node: "dev:cab-1", port: "eth0" },
      { panel: "pp:a", patch_port: "1" },
      { node: "sw:cab", port: "c1" },
    ]);
    expect(portPath(m, "pp:a", "2")).toEqual([{ panel: "pp:a", patch_port: "2" }]);
    expect(portPath(m, "pp:a", "99")).toEqual([]);
    // every position one connection claims agrees with the path from the end that names
    // the panel: the same panel position, between the same two ports
    const same = (s: PortPathStep) => JSON.stringify(s);
    let checked = 0;
    for (const [panel, uses] of Object.entries(m.panels))
      for (const u of uses) {
        if (!u.patch_port || uses.filter((x) => x.patch_port === u.patch_port).length > 1) continue;
        const through = portPath(m, panel, u.patch_port);
        for (const end of [u.a, u.b]) {
          const row = (m.ports[end.node] ?? []).find((r) => r.port === end.port);
          if (row?.panel !== panel) continue;
          const from = portPath(m, end.node, end.port!).map(same);
          const at = from.indexOf(same(through[1]!));
          expect(at, `${panel} ${u.patch_port}`).toBeGreaterThan(0);
          expect(new Set([from[at - 1], from[at + 1]])).toEqual(
            new Set([same(through[0]!), same(through[2]!)]),
          );
          checked++;
        }
      }
    expect(checked).toBeGreaterThan(0);
  });

  it("keeps a port's own path when a panel also has a port table", () => {
    const m = inventory();
    m.ports["pp:a"] = [{ port: "1", type: "mgmt" } as PortRow];
    expect(portPath(m, "pp:a", "1")).toEqual([{ node: "pp:a", port: "1" }]);
    const f = faceplate(m, "pp:a");
    expect(f.grids.map((g) => g.panel === true)).toEqual([false, true]);
  });
});
