// SPDX-License-Identifier: GPL-3.0-or-later
// What lies outside the estate is drawn beside its floor's slab (ADR-122
// Amendment 5): an external site, what stands in it, and a bucket of an
// external kind. The inventory estate with three invented externals added.
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { parseModel, type FloorModel } from "../src/model";
import { sceneFor } from "../src/stack/mount";
import { splitAway } from "../src/stack/away";
import { groupTree } from "../src/stack/group-tree";
import { stackBounds } from "../src/stack/batches";

const PHYS = "layer:physical";
const NET = "layer:network";
const doc = () =>
  JSON.parse(
    readFileSync(
      resolve(
        process.cwd(),
        "../../../kb/tests/fixtures/floor-inventory/expected/floor_model.json",
      ),
      "utf8",
    ),
  ) as Record<string, unknown> & {
    nodes: Record<string, unknown>[];
    anchors: Record<string, string[]>;
    links: Record<string, unknown>[];
  };

/** The estate plus: a vault site holding a device, a lone home, and the Internet. */
function withAway(): FloorModel {
  const d = doc();
  const node = (id: string, kind: string, floor: string, external: boolean) => ({
    id,
    kind,
    label: id,
    floor,
    facets: { layer: [floor] },
    ...(external ? { external: true } : {}),
  });
  d.nodes.push(
    node("site:vault", "external-site", PHYS, true),
    node("dev:vault-1", "device", PHYS, false),
    node("site:home", "external-site", PHYS, true),
    node("net:internet", "provider-network", NET, true),
  );
  d.anchors["dev:vault-1"] = ["site:vault"];
  d.links.push({ from: "dev:vault-1", to: "site:vault", rel: "installed-in" });
  return parseModel(d);
}

describe("splitAway", () => {
  it("takes a region by its root, a bucket only when all it holds is external", () => {
    const m = withAway();
    const ext = new Set(m.nodes.filter((n) => n.external).map((n) => n.id));
    const phys = groupTree(m).find((t) => t.floor === PHYS)!;
    const { estate, away } = splitAway(phys, (id) => ext.has(id));
    expect(away!.regions.map((r) => r.key)).toEqual(["r:site:vault"]);
    expect(away!.unplaced.flatMap((r) => r.members)).toEqual(["site:home"]);
    // the estate keeps everything else, in order
    const all = [...phys.regions, ...phys.unplaced].map((r) => r.key);
    const kept = [...estate.regions, ...estate.unplaced].map((r) => r.key);
    expect(kept).toEqual(all.filter((k) => !["r:site:vault", "u:external-site"].includes(k)));
  });

  it("splits nothing off a floor with no external node", () => {
    const phys = groupTree(parseModel(doc())).find((t) => t.floor === PHYS)!;
    const { estate, away } = splitAway(phys, () => false);
    expect(away).toBeNull();
    expect(estate).toEqual(phys);
  });

  it("a bucket holding one external among others stays on the slab", () => {
    const phys = groupTree(withAway()).find((t) => t.floor === PHYS)!;
    const bucket = phys.unplaced.find((r) => r.members.length > 1)!;
    const one = bucket.members[0]!;
    const { away } = splitAway(phys, (id) => id === one);
    expect(away?.unplaced ?? []).not.toContainEqual(bucket);
  });
});

describe("the away pad", () => {
  const scene = sceneFor(withAway());
  const plain = sceneFor(parseModel(doc()));

  it("stands every external node, and what is in one, off its slab, on the pad", () => {
    for (const id of ["site:home", "dev:vault-1", "net:internet"]) {
      const n = scene.nodes.find((x) => x.id === id)!;
      const f = scene.floors.find((x) => x.id === n.floor)!;
      const [x, , z] = n.base;
      expect(Math.abs(x) > f.width / 2 || Math.abs(z) > f.depth / 2, id).toBe(true);
      const a = f.away!;
      expect(x > a.x && x < a.x + a.w && z > a.z && z < a.z + a.d, id).toBe(true);
    }
    const vault = scene.regions.find((r) => r.key === "r:site:vault")!;
    expect(vault.external).toBe(true);
    expect(scene.regions.filter((r) => r.external).length).toBeGreaterThan(0);
  });

  it("leaves the estate's slab and places as they were", () => {
    expect(scene.floors.map((f) => [f.id, f.width, f.depth])).toEqual(
      plain.floors.map((f) => [f.id, f.width, f.depth]),
    );
    const at = new Map(plain.nodes.map((n) => [n.id, n.base]));
    for (const n of scene.nodes) if (at.has(n.id)) expect(n.base, n.id).toEqual(at.get(n.id));
    // floors with nothing external get no pad
    expect(scene.floors.filter((f) => f.away).map((f) => f.id)).toEqual([PHYS, NET]);
  });

  it("is framed with the stack", () => {
    const b = stackBounds(scene);
    expect(scene.floors.some((f) => f.away)).toBe(true);
    for (const f of scene.floors.filter((x) => x.away)) {
      const far = f.away!.x + f.away!.w;
      expect(b.radius).toBeGreaterThan(Math.hypot(far, f.away!.z));
      expect(b.hull!.some(([x]) => x === far)).toBe(true);
    }
  });
});
