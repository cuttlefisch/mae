// SPDX-License-Identifier: GPL-3.0-or-later
// The link paint (ADR-122 Amendment 2, B7), and the link colours' contrast
// against the slab in both themes (WCAG 1.4.11), read from floors3d.css itself.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { parseModel, type FloorModel, type PortLink } from "../src/model";
import { drawnLinks, groupTree } from "../src/stack/group-tree";
import { LINK_PAINT_VARS, LINK_REST_OPACITY_VAR, linkPaint } from "../src/stack/link-paint";
import { inventory } from "./inventory";

/** A hand-written estate with ports: two switches, a server, a VLAN and a subnet. */
function ported(): FloorModel {
  const node = (id: string, floor: string, kind: string) => ({ id, kind, label: id, floor });
  return parseModel({
    schema: "floor_model/1",
    kb: "t",
    floors: [
      { id: "phys", label: "Physical", order: 1 },
      { id: "dl", label: "Data link", order: 2 },
      { id: "net", label: "Network", order: 3 },
    ],
    nodes: [
      node("sw-a", "dl", "switch"),
      node("sw-b", "dl", "switch"),
      node("srv", "phys", "device"),
      node("vlan-100", "dl", "vlan"),
      node("vlan-200", "dl", "vlan"),
      node("net-1", "net", "subnet"),
    ],
    links: [
      { from: "sw-a", to: "sw-b", rel: "stacked-with" },
      { from: "srv", to: "net-1", rel: "uses" },
    ],
    ports: {
      "sw-a": [
        { port: "ge-1", peer: ["srv"], peer_port: "eno1", attrs: { vlan: ["vlan-100"] } },
        { port: "ge-2", peer: ["sw-b"], peer_port: "ge-2", attrs: { vlans: ["vlan-200"] } },
        // near miss: a text cell spelling the VLAN's id is not a link
        { port: "ge-3", peer: ["sw-b"], peer_port: "ge-3", attrs: { note: "vlan-100" } },
      ],
      srv: [{ port: "eno1", attrs: { subnet: ["net-1"], ip: "192.0.2.10" } }],
    },
    port_links: [
      { a: { node: "srv", port: "eno1" }, b: { node: "sw-a", port: "ge-1" }, stated_by: ["sw-a"] },
      { a: { node: "sw-a", port: "ge-2" }, b: { node: "sw-b", port: "ge-2" }, stated_by: ["sw-a"] },
      { a: { node: "sw-a", port: "ge-3" }, b: { node: "sw-b" }, stated_by: ["sw-a"] },
    ],
  });
}

function paintOf(m: FloorModel, selected: string | null) {
  const links = drawnLinks(m, groupTree(m));
  return { links, port: m.port_links, paint: linkPaint(links, m.port_links, m.ports, selected) };
}

describe("linkPaint", () => {
  it("paints every link at rest when nothing is selected", () => {
    for (const m of [inventory(), ported()]) {
      const { links, paint } = paintOf(m, null);
      expect(links.length).toBeGreaterThan(0);
      expect(new Set(paint.links)).toEqual(new Set(["rest"]));
      expect(paint.ports.every((p) => p === "rest")).toBe(true);
    }
  });

  it("colours exactly a selected node's links, on the slab and between floors, for every node", () => {
    const m = inventory();
    for (const n of m.nodes) {
      const { links, paint } = paintOf(m, n.id);
      links.forEach((l, i) =>
        expect(paint.links[i], `${n.id}: ${l.from} → ${l.to}`).toBe(
          l.from === n.id || l.to === n.id ? "selected" : "rest",
        ),
      );
    }
    // the selection reaches across floors (sw:s1 and fw:edge sit in rack:s1 from
    // the floors above), while its own contents on its floor are a region, not links
    const { links, paint } = paintOf(m, "rack:s1");
    const lit = links.filter((_, i) => paint.links[i] === "selected").map((l) => l.from);
    expect(lit).toEqual(["fw:edge", "sw:s1"]);
  });

  it("colours a region's links when the region is selected", () => {
    const m = inventory();
    const { links, paint } = paintOf(m, "room:lab");
    const lit = links.filter((_, i) => paint.links[i] === "selected");
    expect(lit.map((l) => `${l.from} ${l.to}`)).toEqual(["dev:bench-1 room:lab"]);
  });

  it("colours a node's port links, and its peers' sides too", () => {
    const m = ported();
    expect(paintOf(m, "srv").paint.ports).toEqual(["selected", "rest", "rest"]);
    expect(paintOf(m, "sw-b").paint.ports).toEqual(["rest", "selected", "selected"]);
    expect(paintOf(m, "sw-a").paint.ports).toEqual(["selected", "selected", "selected"]);
  });

  it("colours the port links whose port names a selected VLAN or subnet, and no others", () => {
    const m = ported();
    // vlan-100 is named by sw-a ge-1 only; ge-3's text cell spelling it does not count
    expect(paintOf(m, "vlan-100").paint.ports).toEqual(["selected", "rest", "rest"]);
    expect(paintOf(m, "vlan-200").paint.ports).toEqual(["rest", "selected", "rest"]);
    // the subnet is named on the server's side of the first link
    expect(paintOf(m, "net-1").paint.ports).toEqual(["selected", "rest", "rest"]);
    // near miss: a port the link does not use naming the VLAN lights nothing
    const other: PortLink[] = [
      { a: { node: "sw-a", port: "ge-9" }, b: { node: "sw-b" }, stated_by: ["sw-a"] },
    ];
    expect(linkPaint([], other, m.ports, "vlan-100").ports).toEqual(["rest"]);
  });

  it("keeps the unselected links at rest, never a third, fainter paint", () => {
    const { paint } = paintOf(inventory(), "sw:s1");
    expect(new Set([...paint.links, ...paint.ports])).toEqual(new Set(["rest", "selected"]));
  });
});

// ---- the colours: from floors3d.css, light and dark ---------------------------

const css = readFileSync(resolve(process.cwd(), "src/stack/floors3d.css"), "utf8");

/** The custom properties of the first rule whose selector is exactly `selector`. */
function block(selector: string): Map<string, string> {
  const at = css.indexOf(`${selector} {`);
  expect(at, selector).toBeGreaterThanOrEqual(0);
  const body = css.slice(css.indexOf("{", at) + 1, css.indexOf("}", at));
  const out = new Map<string, string>();
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out.set(m[1]!, m[2]!.trim());
  return out;
}

/** A variable's colour in a theme: the theme's block over the light one, var() resolved. */
function colour(theme: Map<string, string>, name: string): string {
  const light = block(".mae-floors3d");
  let v = theme.get(name) ?? light.get(name);
  for (let i = 0; v !== undefined && v.startsWith("var(") && i < 8; i++) {
    const ref = /^var\((--[\w-]+)\)$/.exec(v)![1]!;
    v = theme.get(ref) ?? light.get(ref);
  }
  expect(v, name).toMatch(/^#[0-9a-f]{6}$/i);
  return v!;
}

/** WCAG 2 relative luminance of a #rrggbb colour. */
function luminance(hex: string): number {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const lin = c.map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * lin[0]! + 0.7152 * lin[1]! + 0.0722 * lin[2]!;
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi! + 0.05) / (lo! + 0.05);
}

describe("the link colours in floors3d.css", () => {
  const themes = {
    light: block(".mae-floors3d"),
    dark: block(':root[data-mode="dark"] .mae-floors3d'),
    "dark by preference": block(":root:not([data-mode]) .mae-floors3d"),
  };

  it("computes contrast as WCAG does", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 6);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
  });

  it("defines every link variable in every theme", () => {
    for (const [name, t] of Object.entries(themes)) {
      for (const v of [...Object.values(LINK_PAINT_VARS), LINK_REST_OPACITY_VAR])
        expect(t.has(v), `${name} ${v}`).toBe(true);
    }
  });

  it("gives a selected link at least 3:1 against the slab in both themes", () => {
    for (const [name, t] of Object.entries(themes)) {
      const c = contrast(colour(t, LINK_PAINT_VARS.selected), colour(t, "--floors-slab"));
      expect(c, name).toBeGreaterThanOrEqual(3);
    }
  });

  it("keeps the rest paint translucent: decoration, not a second accent", () => {
    for (const t of Object.values(themes)) {
      const o = Number(t.get(LINK_REST_OPACITY_VAR));
      expect(o).toBeGreaterThan(0);
      expect(o).toBeLessThan(1);
    }
  });

  it("gives a rack's conflict mark at least 3:1 against the slab, never the accent (B9)", () => {
    for (const [name, t] of Object.entries(themes)) {
      const c = colour(t, "--floors-conflict");
      expect(contrast(c, colour(t, "--floors-slab")), name).toBeGreaterThanOrEqual(3);
      expect(c.toLowerCase(), name).not.toBe(colour(t, "--floors-accent").toLowerCase());
    }
  });

  it("gives the two dark rules the same values", () => {
    expect([...themes["dark by preference"]]).toEqual([...themes.dark]);
  });
});
