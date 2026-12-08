// SPDX-License-Identifier: GPL-3.0-or-later
// The data link floor folded into the network floor (ADR-122 Amendment 5).
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { parseModel, type FloorModel } from "../src/model";
import { DEFAULT_MERGE, VLAN_SUBNET_REL, mergeLayers, subnetVlans } from "../src/stack/l2merge";
import { sceneFor } from "../src/stack/mount";

const raw = () =>
  JSON.parse(
    readFileSync(
      resolve(
        process.cwd(),
        "../../../kb/tests/fixtures/floor-inventory/expected/floor_model.json",
      ),
      "utf8",
    ),
  ) as { ports: Record<string, { port: string; attrs?: Record<string, unknown> }[]> } & Record<
    string,
    unknown
  >;
const estate = (): FloorModel => parseModel(raw());
const plain = (m: Map<string, Set<string>>) =>
  Object.fromEntries([...m].map(([k, v]) => [k, [...v].sort()]));

describe("subnetVlans", () => {
  it("reads each subnet's VLAN from ports naming one VLAN and a subnet", () => {
    expect(plain(subnetVlans(estate()))).toEqual({
      "net:lab": ["vlan:30"],
      "net:office": ["vlan:20"],
      "net:servers": ["vlan:10"],
    });
  });

  it("never from a trunk's vlans, a port naming two VLANs, or an id of the wrong kind", () => {
    const d = raw();
    d.ports["sw:l1"]!.push(
      { port: "t1", attrs: { vlans: ["vlan:20"], subnet: ["net:lab"] } },
      { port: "t2", attrs: { vlan: ["vlan:10", "vlan:20"], subnet: ["net:lab"] } },
      { port: "t3", attrs: { vlan: ["sw:s1"], subnet: ["net:lab"] } },
      { port: "t4", attrs: { vlan: ["vlan:20"], subnet: ["vlan:30"] } },
    );
    expect(plain(subnetVlans(parseModel(d)))).toEqual(plain(subnetVlans(estate())));
  });
});

describe("mergeLayers", () => {
  it("folds data link into network: the floor gone, its nodes on network, nothing lost", () => {
    const m = estate();
    const out = mergeLayers(m, DEFAULT_MERGE);
    expect(out.floors.map((f) => f.id)).toEqual(
      m.floors.map((f) => f.id).filter((f) => f !== "layer:datalink"),
    );
    expect(out.nodes.map((n) => n.id)).toEqual(m.nodes.map((n) => n.id));
    for (const [a, b] of m.nodes.map((n, i) => [n, out.nodes[i]!] as const))
      expect(b.floor, a.id).toBe(a.floor === "layer:datalink" ? "layer:network" : a.floor);
    expect(out.nodes.some((n) => n.floor === "layer:datalink")).toBe(false);
    // the input is not changed
    expect(m.floors.some((f) => f.id === "layer:datalink")).toBe(true);
  });

  it("encloses each subnet in its one VLAN: drawn as a region around it on the network floor", () => {
    const out = mergeLayers(estate(), DEFAULT_MERGE);
    expect(out.anchors["net:servers"]).toEqual(["vlan:10"]);
    expect(out.links.filter((l) => l.rel === VLAN_SUBNET_REL)).toEqual([]);
    const scene = sceneFor(out);
    const vlan = scene.regions.find((r) => r.key === "r:vlan:10")!;
    expect(vlan.floor).toBe("layer:network");
    const net = scene.nodes.find((n) => n.id === "net:servers")!;
    const [x, , z] = net.base;
    expect(x > vlan.x && x < vlan.x + vlan.w && z > vlan.z && z < vlan.z + vlan.d).toBe(true);
  });

  it("with links, draws a link per VLAN and subnet and encloses nothing", () => {
    const m = estate();
    const out = mergeLayers(m, { ...DEFAULT_MERGE, vlans: "links" });
    expect(out.anchors).toEqual(m.anchors);
    expect(
      out.links
        .filter((l) => l.rel === VLAN_SUBNET_REL)
        .map((l) => `${l.from}>${l.to}`)
        .sort(),
    ).toEqual(["vlan:10>net:servers", "vlan:20>net:office", "vlan:30>net:lab"]);
  });

  it("links a subnet on two VLANs to both, and never moves one already placed", () => {
    const d = raw();
    d.ports["sw:l1"]!.push({ port: "x", attrs: { vlan: ["vlan:20"], subnet: ["net:lab"] } });
    const m = parseModel(d);
    m.anchors["net:office"] = ["vlan:30"];
    const out = mergeLayers(m, DEFAULT_MERGE);
    expect(out.anchors["net:lab"]).toBeUndefined();
    expect(out.anchors["net:office"]).toEqual(["vlan:30"]);
    expect(
      out.links
        .filter((l) => l.rel === VLAN_SUBNET_REL)
        .map((l) => `${l.from}>${l.to}`)
        .sort(),
    ).toEqual(["vlan:20>net:lab", "vlan:20>net:office", "vlan:30>net:lab"]);
  });

  it("changes nothing without a merge, with a floor missing, or onto itself", () => {
    const m = estate();
    expect(mergeLayers(m, null)).toBe(m);
    expect(mergeLayers(m, { from: "layer:none", into: "layer:network" })).toBe(m);
    expect(mergeLayers(m, { from: "layer:network", into: "layer:network" })).toBe(m);
  });
});
