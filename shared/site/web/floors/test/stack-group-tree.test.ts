// SPDX-License-Identifier: GPL-3.0-or-later
// The group tree and the containment rule (ADR-122 Amendment 2, B3).
import { describe, expect, it } from "vitest";
import type { FloorModel } from "../src/model";
import { drawnLinks, groupTree, type FloorTree, type TreeRegion } from "../src/stack/group-tree";
import { inventory, randomModel, rng, tiny } from "./inventory";

const SEEDS = Array.from({ length: 200 }, (_, i) => i + 1);

function walk(r: TreeRegion, f: (r: TreeRegion) => void): void {
  f(r);
  r.children.forEach((c) => walk(c, f));
}

function all(t: FloorTree): TreeRegion[] {
  const out: TreeRegion[] = [];
  [...t.regions, ...t.unplaced].forEach((r) => walk(r, (x) => out.push(x)));
  return out;
}

function floorOf(trees: FloorTree[], floor: string): FloorTree {
  return trees.find((t) => t.floor === floor)!;
}

/** The region or bucket holding `id` as a leaf, or whose child region is `id`. */
function holder(trees: FloorTree[], id: string): TreeRegion | undefined {
  for (const t of trees)
    for (const r of all(t))
      if (r.members.includes(id) || r.children.some((c) => c.role === "region" && c.id === id))
        return r;
  return undefined;
}

/**
 * The oracle for the containment rule, written apart from the code: a node's
 * same-floor ancestors through single placement. A node on a placement cycle
 * has no parent, so a chain that reaches a cycle stops at the first node of it
 * (which still contains the chain below it). A stack's members are never its
 * placement; a member one same-floor stack lists rests in it, and the stack
 * rests where its members would (B10). The estate has no stack the guards
 * refuse; the hand-written cases test those.
 */
function sameFloorAncestors(m: FloorModel, id: string): Set<string> {
  const floor = new Map(m.nodes.map((n) => [n.id, n.floor]));
  const lists = (x: string) => Object.keys(m.members).filter((s) => m.members[s]!.includes(x));
  const placed = (x: string) => {
    const t = [
      ...new Set((m.anchors[x] ?? []).filter((y) => floor.has(y) && !m.members[x]?.includes(y))),
    ];
    return t.length === 1 ? t[0] : undefined;
  };
  const parentOf = (x: string): string | undefined => {
    const s = lists(x);
    if (s.length === 1 && floor.get(s[0]!) === floor.get(x)) return s[0];
    const ms = m.members[x] ?? [];
    return placed(x) ?? (ms.length > 0 ? placed(ms[0]!) : undefined);
  };
  const seq = [id];
  for (let cur = parentOf(id); cur !== undefined && !seq.includes(cur); cur = parentOf(cur))
    seq.push(cur);
  const last = parentOf(seq.at(-1)!);
  const cycle = last === undefined ? [] : seq.slice(seq.indexOf(last));
  if (cycle.includes(id)) return new Set();
  const out = new Set<string>();
  for (const x of seq.slice(1)) {
    if (floor.get(x) !== floor.get(id)) break;
    out.add(x);
    if (cycle.includes(x)) break;
  }
  return out;
}

describe("groupTree on the inventory estate", () => {
  const m = inventory();
  const trees = groupTree(m);

  it("names dev:bench-1 ambiguous with both parents, and keeps it in the unplaced devices", () => {
    const phys = floorOf(trees, "layer:physical");
    expect(phys.ambiguous).toEqual([
      { id: "dev:bench-1", reason: "two-parents", parents: ["rack:l3", "room:lab"] },
    ]);
    expect(holder(trees, "dev:bench-1")?.key).toBe("u:device");
  });

  it("puts dev:laptop-1 in the unplaced devices without calling it ambiguous", () => {
    const phys = floorOf(trees, "layer:physical");
    expect(holder(trees, "dev:laptop-1")?.key).toBe("u:device");
    expect(phys.ambiguous.map((a) => a.id)).not.toContain("dev:laptop-1");
    // near miss: desk:1 rests on its room, so it is inside it
    expect(holder(trees, "desk:1")?.key).toBe("r:room:open-plan");
  });

  it("groups sw:s1 by its rack, with the path server room › rack S1", () => {
    const g = holder(trees, "sw:s1")!;
    expect(g.key).toBe("g:rack:s1");
    expect(g.path.map((s) => s.id)).toEqual([
      "site:north",
      "building:one",
      "area:ground",
      "room:server",
      "rack:s1",
    ]);
    expect(g.path.slice(-2).map((s) => s.label)).toEqual(["Server room", "Rack S1"]);
  });

  it("groups svc:web's instances by their VMs, each VM's path through its host", () => {
    const a = holder(trees, "inst:web-a")!;
    const b = holder(trees, "inst:web-b")!;
    expect([a.key, b.key]).toEqual(["g:vm:web-1", "g:vm:web-2"]);
    expect(a.path.map((s) => s.id).slice(-3)).toEqual(["dev:s1-1", "hv:s1-1", "vm:web-1"]);
    expect(b.path.map((s) => s.id).slice(-3)).toEqual(["dev:s2-1", "hv:s2-1", "vm:web-2"]);
    // near miss: app:db is one node on one VM
    expect(holder(trees, "app:db")?.key).toBe("g:vm:db-1");
  });

  it("places ap:orion in its room's group, not a rack's", () => {
    const g = holder(trees, "ap:orion")!;
    expect(g.key).toBe("g:room:orion");
    expect(g.path.at(-1)?.id).toBe("room:orion");
  });

  it("nests the physical estate at every depth, site › … › rack › device", () => {
    const phys = floorOf(trees, "layer:physical");
    expect(phys.regions.map((r) => r.key)).toEqual(["r:site:north"]);
    const lab = all(phys).find((r) => r.id === "room:lab")!;
    // a rack holding nothing on this floor is a solid, not a region (rack:l3's
    // only device is ambiguous)
    expect(lab.children.map((c) => c.id)).toEqual(["rack:l1", "rack:l2", "rack:l4"]);
    expect(lab.members).toEqual(["dev:nas-1", "rack:l3"]);
    expect(all(phys).find((r) => r.id === "rack:l1")!.members).toEqual(["ups:l1"]);
    expect(holder(trees, "rack:l1")?.id).toBe("room:lab");
  });

  it("draws a hypervisor as a region of its VMs inside its device's group", () => {
    const g = holder(trees, "hv:s1-1")!;
    expect(g.key).toBe("g:dev:s1-1");
    const hv = g.children.find((c) => c.id === "hv:s1-1")!;
    expect(hv.members).toEqual(["vm:db-1", "vm:web-1"]);
  });

  it("drops every link between a region and its contents at any depth, and only those", () => {
    const drawn = drawnLinks(m, trees);
    const key = (l: { from: string; to: string; rel: string }) => `${l.from} ${l.rel} ${l.to}`;
    const dropped = m.links.filter((l) => !drawn.includes(l)).map(key);
    for (const l of m.links) {
      const joins =
        sameFloorAncestors(m, l.from).has(l.to) || sameFloorAncestors(m, l.to).has(l.from);
      expect(drawn.includes(l), key(l)).toBe(!joins);
    }
    expect(dropped).toContain("rack:l1 powered-by ups:l1");
    expect(drawn.map(key)).toContain("dev:s1-1 powered-by ups:s1");
    expect(drawn.map(key)).toContain("sw:s1 installed-in rack:s1");
    expect(drawn.map(key)).toContain("dev:bench-1 installed-in rack:l3");
    expect(dropped).toContain("rack:s1 installed-in room:server");
    // a stack's links to its members are containment; one to a member it
    // shares with another stack (sw:c6, contested) is drawn
    expect(dropped).toContain("stk:core stacks sw:c1");
    expect(dropped).toContain("stk:edge stacks sw:c7");
    expect(drawn.map(key)).toContain("stk:edge stacks sw:c6");
  });

  it("draws a stack as a region over its members, in their place (B10)", () => {
    const dl = floorOf(trees, "layer:datalink");
    const room = all(dl).find((r) => r.key === "g:room:server")!;
    const core = room.children.find((c) => c.id === "stk:core")!;
    expect(core.key).toBe("r:stk:core");
    expect(core.members).toEqual(["sw:c1", "sw:c2", "sw:c3", "sw:c4", "sw:c5"]);
    expect(core.path.map((s) => s.id).slice(-2)).toEqual(["room:server", "stk:core"]);
    expect(room.children.find((c) => c.id === "stk:edge")!.members).toEqual(["sw:c7"]);
    // the contested switch stays in the room, in no stack
    expect(room.members).toContain("sw:c6");
    // neither stack is ambiguous, nor left in an unplaced bucket
    expect(dl.ambiguous).toEqual([]);
    expect(dl.unplaced.map((u) => u.key)).not.toContain("u:stack");
  });
});

describe("groupTree on hand-written cases", () => {
  it("drops a link from a device to its site three levels up, and keeps one to another site", () => {
    const m = tiny(
      [
        ["site", "p"],
        ["site2", "p"],
        ["room", "p"],
        ["rack", "p"],
        ["dev", "p"],
      ],
      { room: ["site"], rack: ["room"], dev: ["rack"] },
      [
        ["dev", "site"],
        ["dev", "site2"],
      ],
    );
    const drawn = drawnLinks(m, groupTree(m));
    expect(drawn.map((l) => l.to)).toEqual(["site2"]);
  });

  it("names a cycle and a self-anchor, and keeps what rests on a cycle inside it", () => {
    const m = tiny(
      [
        ["a", "p"],
        ["b", "p"],
        ["s", "p"],
        ["c", "p"],
      ],
      { a: ["b"], b: ["a"], s: ["s"], c: ["a"] },
      [["c", "a"]],
    );
    const trees = groupTree(m);
    const t = trees[0]!;
    expect(t.ambiguous.map((x) => [x.id, x.reason])).toEqual([
      ["a", "cycle"],
      ["b", "cycle"],
      ["s", "cycle"],
    ]);
    const bucket = t.unplaced.find((u) => u.id === "device")!;
    expect(bucket.members).toEqual(["b", "s"]);
    expect(bucket.children.map((c) => [c.id, c.members])).toEqual([["a", ["c"]]]);
    expect(drawnLinks(m, trees)).toEqual([]);
  });

  it("names a cycle across floors, and groups nothing under it", () => {
    const m = tiny(
      [
        ["a", "p"],
        ["b", "q"],
      ],
      { a: ["b"], b: ["a"] },
    );
    const trees = groupTree(m);
    expect(trees.flatMap((t) => t.ambiguous.map((x) => x.id))).toEqual(["a", "b"]);
    expect(trees.flatMap((t) => t.regions)).toEqual([]);
  });

  it("ignores a placement target that is not a map node", () => {
    const m = tiny([["a", "p"]], { a: ["p"] });
    expect(groupTree(m)[0]!.unplaced[0]!.members).toEqual(["a"]);
  });
});

describe("groupTree properties (seeded random models)", () => {
  it("places every node exactly once, on its own floor", () => {
    for (const seed of SEEDS) {
      const m = randomModel(seed);
      const trees = groupTree(m);
      const seen: string[] = [];
      for (const t of trees)
        for (const r of all(t)) {
          r.members.forEach((id) => seen.push(`${t.floor}/${id}`));
          if (r.role === "region") seen.push(`${t.floor}/${r.id}`);
        }
      expect(seen.sort(), `seed ${seed}`).toEqual(m.nodes.map((n) => `${n.floor}/${n.id}`).sort());
    }
  });

  it("is deterministic under any order of the input", () => {
    for (const seed of SEEDS.slice(0, 60)) {
      const m = randomModel(seed);
      const r = rng(seed * 7919);
      const shuffle = <T>(xs: T[]) =>
        xs
          .map((x) => [r(), x] as const)
          .sort((a, b) => a[0] - b[0])
          .map((p) => p[1]);
      const anchors = Object.fromEntries(
        shuffle(Object.entries(m.anchors)).map(([k, v]) => [k, shuffle([...v])]),
      );
      const shuffled = { ...m, nodes: shuffle([...m.nodes]), anchors };
      expect(groupTree(shuffled), `seed ${seed}`).toEqual(groupTree(m));
    }
  });

  it("drops exactly the links joining a region and something inside it", () => {
    for (const seed of SEEDS) {
      const m = randomModel(seed);
      const drawn = new Set(drawnLinks(m, groupTree(m)));
      for (const l of m.links) {
        const joins =
          sameFloorAncestors(m, l.from).has(l.to) || sameFloorAncestors(m, l.to).has(l.from);
        expect(drawn.has(l), `seed ${seed}: ${l.from} → ${l.to}`).toBe(!joins);
      }
    }
  });
});

describe("a stack over its members (B10)", () => {
  /** A tiny model with stacks, the producer's anchors on members, and racks given a height. */
  function stacked(
    nodes: [string, string, string?][],
    anchors: Record<string, string[]>,
    members: Record<string, string[]>,
    racks: string[] = [],
  ): FloorModel {
    const m = tiny(
      nodes,
      Object.fromEntries(
        [...new Set([...Object.keys(anchors), ...Object.keys(members)])].map((id) => [
          id,
          [...(anchors[id] ?? []), ...(members[id] ?? [])],
        ]),
      ),
    );
    return {
      ...m,
      members,
      nodes: m.nodes.map((n) => (racks.includes(n.id) ? { ...n, elevation: { units: 42 } } : n)),
    };
  }
  const where = (m: FloorModel, id: string) => {
    for (const t of groupTree(m)) {
      const found = all(t).find(
        (r) => r.members.includes(id) || r.children.some((c) => c.id === id),
      );
      if (found) return found.key;
    }
    return undefined;
  };
  const noAmbiguity = (m: FloorModel) =>
    expect(groupTree(m).flatMap((t) => t.ambiguous.map((a) => a.id))).toEqual([]);

  it("gathers members that share a place, and takes that place", () => {
    const m = stacked(
      [
        ["room", "p", "room"],
        ["a", "d", "switch"],
        ["b", "d", "switch"],
        ["s", "d", "stack"],
      ],
      { a: ["room"], b: ["room"] },
      { s: ["a", "b"] },
    );
    expect(where(m, "a")).toBe("r:s");
    expect(where(m, "b")).toBe("r:s");
    expect(where(m, "s")).toBe("g:room");
    noAmbiguity(m);
  });

  it("makes a stack whose members rest on nothing a region of its own floor", () => {
    const m = stacked(
      [
        ["a", "d", "switch"],
        ["b", "d", "switch"],
        ["s", "d", "stack"],
      ],
      {},
      { s: ["a", "b"] },
    );
    const t = groupTree(m)[0]!;
    expect(t.regions.map((r) => [r.key, r.members])).toEqual([["r:s", ["a", "b"]]]);
    noAmbiguity(m);
  });

  // Each refusal leaves the members where their own placement puts them and
  // the stack in its unplaced bucket: a link from the stack to each member is
  // then drawn, never hidden as containment.
  const refusals: [string, FloorModel][] = [
    [
      "members split between two places",
      stacked(
        [
          ["r1", "p", "room"],
          ["r2", "p", "room"],
          ["a", "d", "switch"],
          ["b", "d", "switch"],
          ["s", "d", "stack"],
        ],
        { a: ["r1"], b: ["r2"] },
        { s: ["a", "b"] },
      ),
    ],
    [
      "a member on another floor",
      stacked(
        [
          ["a", "d", "switch"],
          ["b", "p", "switch"],
          ["s", "d", "stack"],
        ],
        {},
        { s: ["a", "b"] },
      ),
    ],
    [
      "a member two stacks list",
      stacked(
        [
          ["a", "d", "switch"],
          ["b", "d", "switch"],
          ["s", "d", "stack"],
          ["t", "d", "stack"],
        ],
        {},
        { s: ["a", "b"], t: ["b"] },
      ),
    ],
    [
      "members in a rack given a height",
      stacked(
        [
          ["rack", "p", "rack"],
          ["a", "d", "switch"],
          ["b", "d", "switch"],
          ["s", "d", "stack"],
        ],
        { a: ["rack"], b: ["rack"] },
        { s: ["a", "b"] },
        ["rack"],
      ),
    ],
    [
      "a stack placed elsewhere than its members",
      stacked(
        [
          ["r1", "p", "room"],
          ["r2", "p", "room"],
          ["a", "d", "switch"],
          ["b", "d", "switch"],
          ["s", "d", "stack"],
        ],
        { a: ["r1"], b: ["r1"], s: ["r2"] },
        { s: ["a", "b"] },
      ),
    ],
  ];
  it.each(refusals)("leaves members in place: %s", (_, m) => {
    for (const x of ["a", "b"]) expect(where(m, x)).not.toBe("r:s");
    const links = m.members.s!.map((x) => ({ from: "s", to: x, rel: "stacks" }));
    const drawn = drawnLinks({ ...m, links }, groupTree(m));
    expect(drawn).toEqual(links);
    noAmbiguity(m);
  });

  it("never moves a stack under itself", () => {
    // the members rest on x, and x rests on the stack
    const m = stacked(
      [
        ["x", "d", "room"],
        ["a", "d", "switch"],
        ["b", "d", "switch"],
        ["s", "d", "stack"],
      ],
      { a: ["x"], b: ["x"], x: ["s"] },
      { s: ["a", "b"] },
    );
    const t = groupTree(m)[0]!;
    expect(where(m, "a")).toBe("r:x");
    expect(where(m, "x")).toBe("r:s");
    expect(t.regions.map((r) => r.key)).toEqual(["r:s"]);
  });

  it("keeps a stack placed where its members are", () => {
    const m = stacked(
      [
        ["room", "p", "room"],
        ["a", "d", "switch"],
        ["s", "d", "stack"],
      ],
      { a: ["room"], s: ["room"] },
      { s: ["a"] },
    );
    expect(where(m, "a")).toBe("r:s");
    expect(where(m, "s")).toBe("g:room");
  });
});
