// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { opacity, ties, TIERS } from "../src/selection";
import { parseModel } from "../src/model";
import { example } from "./fixture";

/** A small model: `floors` floors, one node per id on the floor named, and the given anchors and links. */
function small(
  floors: number,
  nodes: [string, number][],
  anchors: Record<string, string[]>,
  links: [string, string][] = [],
) {
  return parseModel({
    schema: "floor_model/1",
    kb: "k",
    floors: Array.from({ length: floors }, (_, i) => ({ id: `f${i}`, label: `F${i}`, order: i })),
    nodes: nodes.map(([id, f]) => ({ id, kind: "thing", label: id, floor: `f${f}` })),
    anchors,
    links: links.map(([from, to]) => ({ from, to, rel: "uses" })),
  });
}

describe("ties", () => {
  it("nothing selected reveals nothing", () => {
    expect(ties(example(), null).stairs).toEqual([]);
  });

  it("a component's stairs go down to what it rests on and up to what rests on it", () => {
    const t = ties(example(), "m:vm-db");
    expect(t.ids).toContain("m:hv-2");
    expect(t.ids).toContain("m:svc-db");
    expect(
      t.stairs.some((s) => s.kind === "anchor" && s.from === "m:vm-db" && s.to === "m:hv-2"),
    ).toBe(true);
  });

  it("selecting lights the whole placement chain down: how it is mounted", () => {
    const t = ties(example(), "m:svc-db");
    for (const id of ["m:vm-db", "m:hv-2", "i:srv-2", "i:rack-1", "i:room-a"]) {
      expect(t.ids, id).toContain(id);
    }
    const chain = t.stairs.filter((s) => s.kind === "anchor").map((s) => `${s.from}>${s.to}`);
    expect(chain).toEqual([
      "m:svc-db>m:vm-db",
      "m:vm-db>m:hv-2",
      "m:hv-2>i:srv-2",
      "i:srv-2>i:rack-1",
      "i:rack-1>i:room-a",
    ]);
  });

  it("up the chain stays one hop, so a host does not light everything above it", () => {
    const t = ties(example(), "m:hv-2");
    for (const id of ["m:vm-web", "m:vm-db", "m:vm-mon"]) expect(t.ids, id).toContain(id);
    for (const id of ["m:svc-web", "m:svc-db", "m:svc-mon"]) expect(t.ids, id).not.toContain(id);
    // ...while its own way down is still followed to the room.
    expect(t.ids).toContain("i:room-a");
    // And from the room, only what rests on it directly.
    const room = ties(example(), "i:room-a");
    expect([...room.ids].sort()).toEqual(["i:rack-1", "i:rack-2", "i:room-a"]);
  });

  it("a cycle in a malformed model ends, and draws each edge once", () => {
    // More floors than the cycle has nodes, so only the visit guard can stop it.
    const m = small(
      6,
      [
        ["a", 1],
        ["b", 0],
      ],
      { a: ["b"], b: ["a"] },
    );
    const t = ties(m, "a");
    expect([...t.ids].sort()).toEqual(["a", "b"]);
    expect(t.stairs.map((s) => `${s.from}>${s.to}`).sort()).toEqual(["a>b", "b>a"]);
  });

  it("no chain is followed further than the stack has floors", () => {
    const m = small(
      2,
      [
        ["n1", 1],
        ["n2", 1],
        ["n3", 0],
        ["n4", 0],
      ],
      { n1: ["n2"], n2: ["n3"], n3: ["n4"] },
    );
    const t = ties(m, "n1");
    expect(t.ids).toContain("n3");
    expect(t.ids).not.toContain("n4");
  });

  it("links stay one hop, whichever way they point", () => {
    const m = small(
      1,
      [
        ["a", 0],
        ["b", 0],
        ["c", 0],
      ],
      {},
      [
        ["a", "b"],
        ["b", "c"],
      ],
    );
    expect([...ties(m, "a").ids].sort()).toEqual(["a", "b"]);
    expect([...ties(m, "c").ids].sort()).toEqual(["b", "c"]);
  });

  it("a document's ties keep their honesty: covers and links-to stay apart", () => {
    const covers = ties(example(), "p:restore-db").stairs.map((s) => s.kind);
    expect(new Set(covers)).toEqual(new Set(["covers"]));
    const weak = ties(example(), "d:web-design").stairs.map((s) => s.kind);
    expect(weak).toEqual(["links-to"]);
  });

  it("a role answering for many components shows each as a stair, only when selected", () => {
    const t = ties(example(), "r:sys-owner");
    expect(t.stairs.filter((s) => s.rel === "answers-for").length).toBe(5);
    expect(ties(example(), "m:svc-web").stairs.filter((s) => s.rel === "answers-for").length).toBe(
      1,
    );
  });

  it("a column ties its members; an aspect its subjects", () => {
    expect(ties(example(), "m:perimeter").ids).toContain("m:svc-web");
    expect(ties(example(), "a:backups").ids).toContain("m:svc-db");
    expect(ties(example(), "m:svc-db").ids).toContain("a:backups");
  });
});

describe("opacity", () => {
  it("with nothing selected and no floor focused, everything is opaque", () => {
    for (const v of opacity(example(), null, null).values()) expect(v).toBe(TIERS.selected);
  });

  it("the selection and its ties are opaque on every floor, the focused floor next, context faded", () => {
    const m = example();
    const op = opacity(m, "m:vm-db", "f:platform");
    expect(op.get("m:vm-db")).toBe(TIERS.selected);
    expect(op.get("m:svc-db")).toBe(TIERS.selected); // tied, on another floor
    expect(op.get("i:srv-2")).toBe(TIERS.selected); // on its placement chain, two floors down
    expect(op.get("i:srv-1")).toBe(TIERS.context); // neither tied nor focused
    expect(op.get("m:vm-dns")).toBe(TIERS.focused); // focused floor, not tied
  });

  it("is decided per element, never per floor: a tied node on a faded floor stays opaque", () => {
    const op = opacity(example(), "m:vm-db", "f:site");
    expect(op.get("m:hv-2")).toBe(TIERS.selected);
    expect(op.get("m:hv-1")).toBe(TIERS.context);
  });

  it("a filtered element is nearly transparent but still drawn", () => {
    const op = opacity(example(), null, null, { hideStatuses: new Set(["planned"]) });
    expect(op.get("m:vm-new")).toBe(TIERS.filtered);
    expect(op.has("m:vm-new")).toBe(true);
  });

  it("orders the tiers as D7a does", () => {
    expect(TIERS.selected).toBeGreaterThan(TIERS.focused);
    expect(TIERS.focused).toBeGreaterThan(TIERS.context);
    expect(TIERS.context).toBeGreaterThan(TIERS.filtered);
    expect(TIERS.filtered).toBeGreaterThan(0);
  });
});
