// SPDX-License-Identifier: GPL-3.0-or-later
// The selection as data (ADR-122 Amendment 1, A5).
import { describe, expect, it } from "vitest";
import { parseModel, type FloorModel } from "../src/model";
import { paintFor } from "../src/stack/lit";

function model(): FloorModel {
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
  });
}

describe("paintFor", () => {
  it("lights a selection's same-floor link and its stair, and draws nothing else", () => {
    const p = paintFor(model(), "s1", null, {}, "hidden");
    const drawn = p.links
      .map((l) => `${l.from}-${l.to}:${l.sameFloor ? "same" : "stair"}:${l.style}`)
      .sort();
    // s1-s2 on the slab, s1-h1 a stair (the typed link and the placement are one drawing);
    // s2-s3 is not the selection's, so it is not drawn at all.
    expect(drawn).toEqual(["s1-h1:stair:lit", "s1-s2:same:lit"]);
  });

  it("gives the selection, its ties and the rest their roles", () => {
    const p = paintFor(model(), "s1", null);
    expect(p.roles.get("s1")).toBe("selected");
    expect(p.roles.get("s2")).toBe("tied");
    expect(p.roles.get("h1")).toBe("tied");
    expect(p.roles.get("s3")).toBe("faded");
    expect(p.roles.get("h2")).toBe("faded");
  });

  it("with faint rest links, keeps the other same-floor links beside a selection, dim, and never a stair", () => {
    const p = paintFor(model(), "s1", null, {}, "faint");
    const drawn = p.links.map((l) => `${l.from}-${l.to}:${l.style}`).sort();
    expect(drawn).toEqual(["s1-h1:lit", "s1-s2:lit", "s2-s3:dim"]);
    // a pair the selection shares with the rest is drawn once, lit
    expect(p.links.filter((l) => [l.from, l.to].sort().join() === "s1,s2")).toHaveLength(1);
  });

  it("with hidden rest links, draws nothing at rest", () => {
    expect(paintFor(model(), null, null, {}, "hidden").links).toEqual([]);
  });

  it("at rest draws only same-floor links, faint, and only the focused floor's", () => {
    const all = paintFor(model(), null, null);
    expect(all.links.every((l) => l.sameFloor && l.style === "rest")).toBe(true);
    expect(all.links).toHaveLength(2);
    const low = paintFor(model(), null, "f:low");
    expect(low.links).toHaveLength(0);
    expect(low.roles.get("h1")).toBe("rest");
    expect(low.roles.get("s1")).toBe("faded");
  });

  it("filters before anything else, even the selection's ties", () => {
    const p = paintFor(model(), "s1", null, { hideKinds: new Set(["machine"]) });
    expect(p.roles.get("h1")).toBe("filtered");
  });
});
