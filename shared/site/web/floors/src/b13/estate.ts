// SPDX-License-Identifier: GPL-3.0-or-later
// B13's estate (ADR-122 Amendment 4): a seeded, deterministic floor_model/1
// document at full granularity, hundreds of nodes per floor, for the
// usability check that fixes B11's collapse threshold. It is a stimulus, not
// a fixture: nothing gates on its numbers but the tests that keep it well
// formed. The producer-side generator (shared/kb/tests/estate_gen) writes org
// text through ingest for the benchmark; it predates the inventory fields and
// cannot run in a browser, which a session route must.
//
// The shape, per room: racks of servers, each server with its uplink to the
// rack's switch through the rack's patch panel and a bridge its VMs state; a
// core switch the racks' switches uplink to. Every name is invented; no
// address is written.
//
// The noise a reader meets in a real estate, seeded:
// - a few servers whose own row does not state their uplink (the switch's
//   does: one side), and
// - one patch position per room that two connections claim (in conflict).

import { rng } from "./rng";

/** The estate's shape. */
export interface EstateShape {
  seed: number;
  rooms: number;
  racksPerRoom: number;
  /** Servers per rack, ±2 by seed, at least 2; 2U each, at most 19 in a 42U rack. */
  serversPerRack: number;
  /** VMs per host, 1 to twice this less one, by seed. */
  vmsPerHost: number;
}

/** B13's estate: about 245 nodes on the physical floor and 770 on the hosts floor. */
export const B13_SHAPE: EstateShape = {
  seed: 1,
  rooms: 4,
  racksPerRoom: 6,
  serversPerRack: 8,
  vmsPerHost: 3,
};

/** The KB the document says it came from: invented. */
const KB = "0b130000-0000-4000-8000-000000000013";
const RACK_UNITS = 42;
const SWITCH_PORTS = 48;

const pad = (n: number) => String(n).padStart(2, "0");
const letter = (n: number) => String.fromCharCode(97 + n);

type Row = Record<string, unknown> & { port: string };
type End = { node: string; port: string };

/** B13's estate as a floor_model/1 document (JSON-ready). */
export function scaleEstate(over: Partial<EstateShape> = {}): Record<string, unknown> {
  const s: EstateShape = { ...B13_SHAPE, ...over };
  for (const [k, v] of Object.entries(s))
    if (!Number.isInteger(v) || v < (k === "seed" ? 0 : 1))
      throw new RangeError(`scaleEstate: ${k} must be a positive integer`);
  const r = rng(s.seed);
  const nodes: Record<string, unknown>[] = [];
  const anchors: Record<string, string[]> = {};
  const links: { from: string; to: string; rel: string }[] = [];
  const ports: Record<string, Row[]> = {};
  const portLinks: Record<string, unknown>[] = [];
  const panels: Record<string, { patch_port: string; a: End; b: End }[]> = {};
  const regions: Record<string, unknown>[] = [];

  const node = (
    id: string,
    kind: string,
    label: string,
    floor: string,
    extra: Record<string, unknown> = {},
  ) =>
    nodes.push({
      id,
      kind,
      label,
      floor,
      facets: { layer: [floor] },
      page: { kb: KB, node_id: id },
      ...extra,
    });
  const anchor = (id: string, to: string, rel: string) => {
    anchors[id] = [to];
    links.push({ from: id, to, rel });
  };
  const row = (n: string, x: Row) => (ports[n] ??= []).push(x);
  /** A connection both rows state, or only `b`'s when `oneSided`. */
  const connect = (a: End, b: End, kind: string, oneSided = false) =>
    portLinks.push({
      a,
      b,
      stated_by: oneSided ? [b.node] : [a.node, b.node],
      kind,
    });

  const [P, D, N, H] = ["layer:physical", "layer:datalink", "layer:network", "layer:hosts"];
  node("site:b13", "site", "Test campus", P);
  node("building:b13", "building", "Test building", P);
  anchor("building:b13", "site:b13", "located-in");

  for (let room = 1; room <= s.rooms; room++) {
    const roomId = `room:r${room}`;
    node(roomId, "room", `Server room ${room}`, P);
    anchor(roomId, "building:b13", "located-in");
    const subnet = `net:r${room}`;
    node(subnet, "subnet", `Room ${room} servers`, N);
    const core = `sw:core-${room}`;
    const cluster: string[] = [];
    const positions: { panel: string; at: number }[] = [];

    for (let rack = 1; rack <= s.racksPerRoom; rack++) {
      const tag = `${room}-${rack}`;
      const rackId = `rack:${tag}`;
      node(rackId, "rack", `Rack ${tag}`, P, { elevation: { units: RACK_UNITS } });
      anchor(rackId, roomId, "located-in");
      const sw = `sw:${tag}`;
      node(sw, "switch", `Switch ${tag}`, D, { position: { mount: "u", u: [[42, 42]] } });
      anchor(sw, rackId, "installed-in");
      const panel = `pp:${tag}`;
      node(panel, "patch-panel", `Panel ${tag}`, P);
      anchor(panel, roomId, "located-in");
      panels[panel] = [];

      const servers = Math.min(19, Math.max(2, s.serversPerRack + Math.floor(r() * 5) - 2));
      const swRows = new Map<number, Row>();
      for (let i = 1; i <= servers; i++) {
        const dev = `dev:${tag}-${pad(i)}`;
        node(dev, "device", `Server ${tag}-${pad(i)}`, P, {
          position: { mount: "u", u: [[2 * i - 1, 2 * i]] },
        });
        anchor(dev, rackId, "installed-in");
        const swPort = `ge-${i}`;
        // a few servers' own rows leave the uplink unstated; the switch states it
        const oneSided = r() < 0.08;
        row(dev, {
          port: "eno1",
          type: "physical",
          iftype: "ethernetCsmacd",
          ...(oneSided ? {} : { peer: [sw], peer_port: swPort }),
        });
        row(dev, { port: "eno2", type: "physical", iftype: "ethernetCsmacd" });
        swRows.set(i, {
          port: swPort,
          type: "physical",
          iftype: "ethernetCsmacd",
          peer: [dev],
          peer_port: "eno1",
          panel,
          patch_port: String(i),
        });
        connect({ node: dev, port: "eno1" }, { node: sw, port: swPort }, "physical", oneSided);
        panels[panel]!.push({
          patch_port: String(i),
          a: { node: dev, port: "eno1" },
          b: { node: sw, port: swPort },
        });
        positions.push({ panel, at: i });

        // the host and its VMs, each VM's NIC stating its bridge
        const hv = `hv:${tag}-${pad(i)}`;
        node(hv, "hypervisor", `Host ${tag}-${pad(i)}`, H);
        anchor(hv, dev, "runs-on");
        cluster.push(hv);
        const vms: string[] = [];
        const count = 1 + Math.floor(r() * (2 * s.vmsPerHost - 1));
        for (let j = 0; j < count; j++) {
          const vm = `vm:${tag}-${pad(i)}${letter(j)}`;
          node(vm, "vm", `VM ${tag}-${pad(i)}${letter(j)}`, H);
          anchor(vm, hv, "hosted-on");
          cluster.push(vm);
          vms.push(vm);
          row(vm, {
            port: "net0",
            type: "virtual",
            iftype: "propVirtual",
            peer: [dev],
            peer_port: "vmbr0",
            attrs: { subnet: [subnet] },
          });
          connect({ node: dev, port: "vmbr0" }, { node: vm, port: "net0" }, "logical");
        }
        row(dev, { port: "vmbr0", peer: vms, attrs: { parent: "eno1", subnet: [subnet] } });
      }
      // the switch: its servers, its free ports, and its uplink on the last port
      for (let p = 1; p <= SWITCH_PORTS; p++) {
        const used = swRows.get(p);
        if (used) row(sw, used);
        else if (p === SWITCH_PORTS)
          row(sw, {
            port: `ge-${p}`,
            type: "physical",
            iftype: "ethernetCsmacd",
            peer: [core],
            peer_port: `ge-${rack}`,
          });
        else row(sw, { port: `ge-${p}`, type: "physical", iftype: "ethernetCsmacd" });
      }
      connect(
        { node: sw, port: `ge-${SWITCH_PORTS}` },
        { node: core, port: `ge-${rack}` },
        "physical",
      );
    }
    // the core switch, in the room's first rack
    node(core, "switch", `Core switch ${room}`, D, { position: { mount: "u", u: [[41, 41]] } });
    anchor(core, `rack:${room}-1`, "installed-in");
    for (let p = 1; p <= Math.max(24, s.racksPerRoom); p++)
      row(
        core,
        p <= s.racksPerRoom
          ? {
              port: `ge-${p}`,
              type: "physical",
              iftype: "ethernetCsmacd",
              peer: [`sw:${room}-${p}`],
              peer_port: `ge-${SWITCH_PORTS}`,
            }
          : { port: `ge-${p}`, type: "physical", iftype: "ethernetCsmacd" },
      );
    // one patch position per room claimed twice: a second panel row on a used position
    const clash = positions[Math.floor(r() * positions.length)]!;
    const other = positions.find((x) => x.panel === clash.panel && x.at !== clash.at);
    if (other) {
      const tagOf = clash.panel.slice(3);
      panels[clash.panel]!.push({
        patch_port: String(clash.at),
        a: { node: `dev:${tagOf}-${pad(other.at)}`, port: "eno2" },
        b: { node: `sw:${tagOf}`, port: `ge-${other.at}` },
      });
    }
    regions.push({
      id: `cl:r${room}`,
      kind: "cluster",
      label: `Cluster ${room}`,
      floor: H,
      members: cluster,
    });
  }

  return {
    schema: "floor_model/1",
    type: "type:inventory-map",
    kb: KB,
    facet: "layer",
    floors: [
      { id: P, label: "Physical", order: 1 },
      { id: D, label: "Data link", order: 2 },
      { id: N, label: "Network", order: 3 },
      { id: H, label: "Hosts", order: 4 },
    ].map((f) => ({ ...f, page: { kb: KB, node_id: f.id } })),
    nodes,
    regions,
    anchors,
    links,
    crossing: [
      { name: "hosted-on", inverse: "hosts" },
      { name: "installed-in" },
      { name: "located-in" },
      { name: "runs-on", inverse: "runs" },
    ],
    ports,
    port_links: portLinks,
    panels,
    some_hidden: false,
  };
}
