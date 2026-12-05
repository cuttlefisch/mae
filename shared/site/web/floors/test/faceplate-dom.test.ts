// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// renderFaceplate (ADR-122 B12): the faceplate's cells as buttons, a state as
// a mark and a word as well as a colour, one tab stop per grid with the
// arrow keys within it, and a pick that lists the path and tells the host.
import { afterEach, describe, expect, it } from "vitest";
import { CELL_STATES, faceplate, portPath } from "../src/faceplate";
import {
  STATE_MARKS,
  faceplateStrings,
  renderFaceplate,
  type FaceplatePick,
} from "../src/faceplate-dom";
import { inventory } from "./inventory";

afterEach(() => {
  document.body.textContent = "";
});

const open = (id: string, onPick?: (p: FaceplatePick | null) => void, locale = "en") => {
  const host = document.createElement("div");
  document.body.append(host);
  const m = inventory();
  const h = renderFaceplate(host, m, id, { locale, ...(onPick ? { onPick } : {}) });
  return { host, m, h };
};
const cell = (host: HTMLElement, port: string) =>
  host.querySelector<HTMLButtonElement>(`.mae-faceplate-cell[data-port="${port}"]`)!;
const key = (b: Element, k: string) =>
  b.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));

describe("renderFaceplate", () => {
  it("draws each grid's cells where the faceplate puts them, named with their state", () => {
    const { host, m } = open("stk:core");
    const f = faceplate(m, "stk:core");
    const grids = [...host.querySelectorAll<HTMLElement>(".mae-faceplate-grid")];
    expect(grids).toHaveLength(f.grids.length);
    f.grids.forEach((g, i) => {
      const bs = [...grids[i]!.querySelectorAll<HTMLButtonElement>(".mae-faceplate-cell")];
      expect(bs.map((b) => b.dataset.port)).toEqual(g.cells.map((c) => c.port));
      for (const c of g.cells) {
        const b = cell(host, c.port);
        expect([
          b.style.getPropertyValue("grid-row"),
          b.style.getPropertyValue("grid-column"),
        ]).toEqual([String(c.row), String(c.col)]);
        expect(b.dataset.state).toBe(c.state);
        expect(b.getAttribute("aria-label")).toBe(`${c.port}, ${faceplateStrings("en")[c.state]}`);
        // a mark as well as a colour, for every state but empty
        expect(b.querySelector(".mae-faceplate-mark")!.textContent).toBe(STATE_MARKS[c.state]);
      }
      expect(grids[i]!.getAttribute("role")).toBe("group");
    });
    // the member's name labels its grid; the logical strip is apart
    expect(grids[0]!.getAttribute("aria-label")).toContain("1/nm");
    const strip = host.querySelector(".mae-faceplate-strip")!;
    expect(
      [...strip.querySelectorAll<HTMLElement>(".mae-faceplate-cell")].map((b) => b.dataset.port),
    ).toEqual(f.logical.map((c) => c.port));
    // every state's mark is distinct and only empty has none
    const marks = CELL_STATES.map((s) => STATE_MARKS[s]);
    expect(new Set(marks).size).toBe(marks.length);
    expect(CELL_STATES.filter((s) => STATE_MARKS[s] === "")).toEqual(["empty"]);
    // the key lists every state, each drawn as a cell in that state
    const keys = [...host.querySelectorAll<HTMLElement>(".mae-faceplate-key")];
    expect(
      keys.map((k) => k.querySelector<HTMLElement>(".mae-faceplate-swatch")!.dataset.state),
    ).toEqual([...CELL_STATES]);
    expect(keys.map((k) => k.textContent)).toEqual(
      CELL_STATES.map((s) => STATE_MARKS[s] + faceplateStrings("en")[s]),
    );
  });

  it("speaks Spanish, and takes a host's words", () => {
    const { host } = open("sw:s1", undefined, "es-ES");
    expect(cell(host, "ge-4").getAttribute("aria-label")).toBe("ge-4, vacío");
    expect(faceplateStrings("es", { empty: "libre", path: " " }).empty).toBe("libre");
    expect(faceplateStrings("es", { path: " " }).path).toBe("Ruta");
  });

  it("is one tab stop per grid, the arrow keys moving within it by place", () => {
    const { host } = open("sw:l1");
    const bs = [
      ...host.querySelectorAll<HTMLButtonElement>(".mae-faceplate-grid .mae-faceplate-cell"),
    ];
    expect(bs.filter((b) => b.tabIndex === 0).map((b) => b.dataset.port)).toEqual(["ge-1"]);
    const at = () => (document.activeElement as HTMLElement).dataset.port;
    cell(host, "ge-1").focus();
    key(cell(host, "ge-1"), "ArrowRight");
    expect(at()).toBe("ge-2");
    expect(cell(host, "ge-2").tabIndex).toBe(0);
    expect(cell(host, "ge-1").tabIndex).toBe(-1);
    // down from row 1 to the nearest cell on the next row: ge-24, at column 12
    key(cell(host, "ge-2"), "ArrowDown");
    expect(at()).toBe("ge-24");
    key(cell(host, "ge-24"), "ArrowUp");
    expect(at()).toBe("ge-4");
    key(cell(host, "ge-4"), "Home");
    expect(at()).toBe("ge-1");
    key(cell(host, "ge-1"), "End");
    expect(at()).toBe("ge-24");
    // past the end nothing moves
    key(cell(host, "ge-24"), "ArrowRight");
    expect(at()).toBe("ge-24");
    // still one tab stop
    expect(bs.filter((b) => b.tabIndex === 0)).toHaveLength(1);
  });

  it("picks a cell: marks it and its path, lists the path, and tells the host; again clears", () => {
    const picks: (FaceplatePick | null)[] = [];
    const { host, m } = open("dev:host-1", (p) => picks.push(p));
    cell(host, "eth0").click();
    const path = portPath(m, "dev:host-1", "eth0");
    expect(picks).toEqual([{ node: "dev:host-1", port: "eth0", path }]);
    expect(cell(host, "eth0").getAttribute("aria-pressed")).toBe("true");
    // this device's other ports on the path are marked, and only they
    const on = [...host.querySelectorAll<HTMLElement>('[data-on-path="true"]')].map(
      (b) => b.dataset.port,
    );
    expect(on.sort()).toEqual(["bond0", "eth1"]);
    const list = host.querySelector<HTMLElement>(".mae-faceplate-path")!;
    expect(list.hidden).toBe(false);
    const labelOf = (id: string) => m.nodes.find((n) => n.id === id)?.label ?? id;
    expect([...list.children].map((li) => li.textContent)).toEqual(
      path.map((s) => ("node" in s ? `${labelOf(s.node)} · ${s.port}` : "?")),
    );
    cell(host, "eth0").click();
    expect(picks.at(-1)).toBeNull();
    expect(list.hidden).toBe(true);
    expect(host.querySelectorAll('[aria-pressed="true"], [data-on-path="true"]')).toHaveLength(0);
  });

  it("names a panel position in a path, and picks by handle", () => {
    const picks: (FaceplatePick | null)[] = [];
    const { host, h } = open("sw:cab", (p) => picks.push(p));
    h.pick("c1");
    const items = [...host.querySelectorAll(".mae-faceplate-step")].map((li) => li.textContent);
    expect(items[1]).toMatch(/ · position 1$/);
    // the picked cell becomes its group's tab stop
    h.pick("c3");
    expect(cell(host, "c3").tabIndex).toBe(0);
    expect(cell(host, "c1").tabIndex).toBe(-1);
    h.pick("nope");
    expect(picks.at(-1)).toBeNull();
    h.pick(null);
    expect(picks.at(-1)).toBeNull();
  });

  it("draws a patch panel's positions, named as positions, with the path through one", () => {
    const picks: (FaceplatePick | null)[] = [];
    const { host, m } = open("pp:a", (p) => picks.push(p));
    expect(host.querySelector(".mae-faceplate-title")!.textContent).toBe("Patch positions");
    expect(cell(host, "2").getAttribute("aria-label")).toBe("position 2, in conflict");
    expect(cell(host, "2").dataset.state).toBe("conflict");
    expect(cell(host, "1").getAttribute("aria-label")).toBe("position 1, stated by one side");
    cell(host, "1").click();
    expect(picks).toEqual([{ node: "pp:a", port: "1", path: portPath(m, "pp:a", "1") }]);
    const labelOf = (id: string) => m.nodes.find((n) => n.id === id)!.label;
    expect([...host.querySelectorAll(".mae-faceplate-step")].map((li) => li.textContent)).toEqual([
      `${labelOf("dev:cab-1")} · eth0`,
      `${labelOf("pp:a")} · position 1`,
      `${labelOf("sw:cab")} · c1`,
    ]);
    // in Spanish
    const es = open("pp:a", undefined, "es");
    expect(es.host.querySelector(".mae-faceplate-title")!.textContent).toBe(
      "Posiciones de parcheo",
    );
    expect(cell(es.host, "2").getAttribute("aria-label")).toBe("posición 2, en conflicto");
  });

  it("titles its grids at the heading level a host asks for, else 3", () => {
    const levels = (headingLevel?: number) => {
      const host = document.createElement("div");
      document.body.append(host);
      renderFaceplate(
        host,
        inventory(),
        "stk:core",
        headingLevel === undefined ? {} : { headingLevel },
      );
      const titles = [...host.querySelectorAll(".mae-faceplate-title")];
      expect(titles.length).toBeGreaterThan(1);
      return [...new Set(titles.map((t) => t.tagName))];
    };
    expect(levels()).toEqual(["H3"]);
    expect(levels(4)).toEqual(["H4"]);
    expect(levels(2)).toEqual(["H2"]);
    expect(levels(6)).toEqual(["H6"]);
    for (const bad of [1, 7, 2.5, Number.NaN]) expect(levels(bad), String(bad)).toEqual(["H3"]);
  });

  it("draws nothing for a node with no table, and destroy removes what it drew", () => {
    const { host, h } = open("room:server");
    expect(host.querySelectorAll(".mae-faceplate-cell")).toHaveLength(0);
    h.pick("x");
    h.destroy();
    expect(host.children).toHaveLength(0);
    const again = open("sw:s1");
    again.h.destroy();
    expect(again.host.children).toHaveLength(0);
  });
});
