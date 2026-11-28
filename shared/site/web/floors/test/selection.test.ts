// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { opacity, ties, TIERS } from "../src/selection";
import { example } from "./fixture";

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
    expect(op.get("i:srv-2")).toBe(TIERS.context); // neither tied nor focused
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
