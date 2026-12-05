// SPDX-License-Identifier: GPL-3.0-or-later
// A device's faceplate in the DOM (ADR-122 Amendment 4, B12): what the view's
// own panel draws, for a host to draw in its own place (`faceplate: "host"`)
// with the same look. The readings are faceplate.ts's; this file only copies
// them into elements.
//
// - Each cell is a button: its state is a mark as well as a colour (WCAG
//   1.4.1), and its accessible name is "port, state". A grid is one tab stop:
//   the arrow keys move within it, Home and End go to its ends, and Enter or
//   Space picks the cell (WCAG 2.1.1). Focus is drawn (floors3d.css).
// - Picking a cell marks it, marks this device's cells on its path, lists
//   the path, and tells the host (`onPick`), which may light the path's
//   nodes in the view (the view's own panel does). Picking it again clears.

import {
  CELL_STATES,
  faceplate,
  portNumber,
  portPath,
  type CellState,
  type FaceplateCell,
  type PortPathStep,
} from "./faceplate";
import type { FloorModel } from "./model";

/** The faceplate's words. */
export interface FaceplateStrings {
  conflict: string;
  disabled: string;
  confirmed: string;
  stated: string;
  model: string;
  empty: string;
  /** A grid with no member or module. */
  chassis: string;
  /** The strip of logical interfaces. */
  logical: string;
  /** The list of a picked port's path. */
  path: string;
  /** The key to the marks. */
  legend: string;
  /** Before a panel position in a path ("position 12"), and in a position's name. */
  position: string;
  /** A patch panel's grid of positions. */
  positions: string;
}

const STRINGS: Record<"en" | "es", FaceplateStrings> = {
  en: {
    conflict: "in conflict",
    disabled: "disabled",
    confirmed: "confirmed by both sides",
    stated: "stated by one side",
    model: "from the model only",
    empty: "empty",
    chassis: "Chassis",
    logical: "Logical interfaces",
    path: "Path",
    legend: "Key",
    position: "position",
    positions: "Patch positions",
  },
  es: {
    conflict: "en conflicto",
    disabled: "deshabilitado",
    confirmed: "confirmado por ambos lados",
    stated: "declarado por un lado",
    model: "solo del modelo",
    empty: "vacío",
    chassis: "Chasis",
    logical: "Interfaces lógicas",
    path: "Ruta",
    legend: "Leyenda",
    position: "posición",
    positions: "Posiciones de parcheo",
  },
};

/** The words for a locale ("es…" Spanish, anything else English), with a host's overrides. */
export function faceplateStrings(
  locale: string,
  over: Partial<FaceplateStrings> = {},
): FaceplateStrings {
  const base = locale.trim().toLowerCase().startsWith("es") ? STRINGS.es : STRINGS.en;
  const out = { ...base };
  for (const k of Object.keys(base) as (keyof FaceplateStrings)[]) {
    const v = over[k];
    if (typeof v === "string" && v.trim() !== "") out[k] = v;
  }
  return out;
}

/** Each state's mark: never colour alone (WCAG 1.4.1). An empty port has none. */
export const STATE_MARKS: Record<CellState, string> = {
  conflict: "✕",
  disabled: "⊘",
  confirmed: "●",
  stated: "◐",
  model: "○",
  empty: "",
};

/** What was picked: a port and the path through it. */
export interface FaceplatePick {
  node: string;
  port: string;
  path: PortPathStep[];
}

export interface FaceplateOptions {
  /** "es…" for Spanish words, anything else English. Default: the document's lang. */
  locale?: string;
  strings?: Partial<FaceplateStrings>;
  /** A cell was picked, or the pick cleared (null). */
  onPick?: (pick: FaceplatePick | null) => void;
  /**
   * The heading level of the grids' titles, 2 to 6 (default 3), to sit under
   * the host's own heading (WCAG 1.3.1). Anything else is the default.
   */
  headingLevel?: number;
}

export interface FaceplateHandle {
  /** Pick a port (as a click does), or clear with null; an unknown port clears. */
  pick(port: string | null): void;
  destroy(): void;
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** A cell's short face: its number, or its name when it has none. */
function face(port: string): string {
  const p = portNumber(port);
  return p ? String(p.n) : port;
}

/**
 * Draw a device's faceplate into `host` (emptied first): its grids, its
 * logical strip, a key to the marks, and a picked port's path. A node with
 * no port table draws nothing.
 */
export function renderFaceplate(
  host: HTMLElement,
  model: FloorModel,
  id: string,
  options: FaceplateOptions = {},
): FaceplateHandle {
  const words = faceplateStrings(
    options.locale ?? document.documentElement.lang ?? "en",
    options.strings,
  );
  const f = faceplate(model, id);
  const lv = options.headingLevel;
  const heading =
    `h${typeof lv === "number" && Number.isInteger(lv) && lv >= 2 && lv <= 6 ? lv : 3}` as
      "h2" | "h3" | "h4" | "h5" | "h6";
  const labelOf = (n: string) => model.nodes.find((x) => x.id === n)?.label ?? n;
  /** A cell's name: "port, state", or on a panel "position N, state". */
  const said = (c: FaceplateCell, panel = false) =>
    `${panel ? `${words.position} ${c.port}` : c.port}, ${words[c.state]}`;
  host.replaceChildren();
  const root = el("div", "mae-faceplate");
  root.dataset.node = id;
  host.append(root);
  if (f.grids.length === 0 && f.logical.length === 0) {
    return { pick: () => {}, destroy: () => root.remove() };
  }

  const buttons = new Map<string, HTMLButtonElement>();
  const groups: HTMLButtonElement[][] = [];
  const cellButton = (c: FaceplateCell, panel: boolean): HTMLButtonElement => {
    const b = el("button", "mae-faceplate-cell");
    b.type = "button";
    b.dataset.port = c.port;
    b.dataset.state = c.state;
    b.setAttribute("aria-label", said(c, panel));
    b.setAttribute("aria-pressed", "false");
    b.title = said(c, panel);
    b.append(
      el("span", "mae-faceplate-mark", STATE_MARKS[c.state]),
      el("span", "mae-faceplate-face", face(c.port)),
    );
    b.querySelector(".mae-faceplate-mark")!.setAttribute("aria-hidden", "true");
    b.querySelector(".mae-faceplate-face")!.setAttribute("aria-hidden", "true");
    b.addEventListener("click", () => handle.pick(picked === c.port ? null : c.port));
    buttons.set(c.port, b);
    return b;
  };
  /** A group of cells: one tab stop, the arrow keys within it. */
  const group = (
    label: string,
    cells: FaceplateCell[],
    grid: boolean,
    panel = false,
  ): HTMLElement => {
    const g = el("div", grid ? "mae-faceplate-grid" : "mae-faceplate-strip");
    g.setAttribute("role", "group");
    g.setAttribute("aria-label", label);
    const list = cells.map((c) => {
      const b = cellButton(c, panel);
      if (grid) {
        b.style.setProperty("grid-row", String(c.row));
        b.style.setProperty("grid-column", String(c.col));
      }
      b.tabIndex = -1;
      g.append(b);
      return { c, b };
    });
    // reading order, row by row
    const order = grid ? [...list].sort((x, y) => x.c.row - y.c.row || x.c.col - y.c.col) : list;
    order[0]!.b.tabIndex = 0;
    groups.push(order.map((x) => x.b));
    g.addEventListener("keydown", (e) => {
      const i = order.findIndex((x) => x.b === document.activeElement);
      if (i < 0) return;
      const here = order[i]!.c;
      const nearest = (rows: (r: number) => boolean) =>
        order
          .filter((x) => rows(x.c.row))
          .sort(
            (x, y) =>
              Math.abs(x.c.row - here.row) - Math.abs(y.c.row - here.row) ||
              Math.abs(x.c.col - here.col) - Math.abs(y.c.col - here.col),
          )[0];
      const to =
        e.key === "ArrowRight"
          ? order[i + 1]
          : e.key === "ArrowLeft"
            ? order[i - 1]
            : e.key === "ArrowDown"
              ? grid
                ? nearest((r) => r > here.row)
                : order[i + 1]
              : e.key === "ArrowUp"
                ? grid
                  ? nearest((r) => r < here.row)
                  : order[i - 1]
                : e.key === "Home"
                  ? order[0]
                  : e.key === "End"
                    ? order[order.length - 1]
                    : undefined;
      if (!to) return;
      e.preventDefault();
      order[i]!.b.tabIndex = -1;
      to.b.tabIndex = 0;
      to.b.focus();
    });
    return g;
  };

  for (const g of f.grids) {
    const slot = g.module
      ? (() => {
          const m = (model.modules[id] ?? []).find((x) => x.slot === g.module);
          return m?.type ? `${g.module} (${m.type})` : g.module;
        })()
      : undefined;
    const name = [g.member ? labelOf(g.member) : undefined, slot].filter(Boolean).join(" · ");
    const label = g.panel ? words.positions : name || words.chassis;
    const section = el("section", "mae-faceplate-section");
    section.append(el(heading, "mae-faceplate-title", label));
    const grid = group(label, g.cells, true, g.panel === true);
    grid.style.setProperty("grid-template-columns", `repeat(${g.cols}, var(--faceplate-cell))`);
    section.append(grid);
    root.append(section);
  }
  if (f.logical.length > 0) {
    const section = el("section", "mae-faceplate-section");
    section.append(el(heading, "mae-faceplate-title", words.logical));
    section.append(group(words.logical, f.logical, false));
    root.append(section);
  }
  // the key: every state with its mark and its word
  const legend = el("ul", "mae-faceplate-legend");
  legend.setAttribute("aria-label", words.legend);
  for (const s of CELL_STATES) {
    const li = el("li", "mae-faceplate-key");
    li.dataset.state = s;
    // a small cell, drawn as a cell in that state is
    const swatch = el("span", "mae-faceplate-swatch");
    swatch.dataset.state = s;
    swatch.setAttribute("aria-hidden", "true");
    swatch.append(el("span", "mae-faceplate-mark", STATE_MARKS[s]));
    li.append(swatch, document.createTextNode(words[s]));
    legend.append(li);
  }
  root.append(legend);
  const path = el("ol", "mae-faceplate-path");
  path.setAttribute("aria-label", words.path);
  path.setAttribute("aria-live", "polite");
  path.hidden = true;
  root.append(path);

  let picked: string | null = null;
  const step = (s: PortPathStep) =>
    "node" in s
      ? s.port !== undefined
        ? `${labelOf(s.node)} · ${s.port}`
        : labelOf(s.node)
      : s.patch_port !== undefined
        ? `${labelOf(s.panel)} · ${words.position} ${s.patch_port}`
        : labelOf(s.panel);
  const handle: FaceplateHandle = {
    pick(port) {
      const next = port !== null && buttons.has(port) ? port : null;
      picked = next;
      const steps = next === null ? [] : portPath(model, id, next);
      const mine = new Set(
        steps.flatMap((s) => ("node" in s && s.node === id && s.port ? [s.port] : [])),
      );
      for (const [p, b] of buttons) {
        b.setAttribute("aria-pressed", String(p === next));
        b.dataset.picked = String(p === next);
        b.dataset.onPath = String(p !== next && mine.has(p));
      }
      // the picked cell is its group's tab stop
      const b = next === null ? undefined : buttons.get(next);
      const g = b && groups.find((x) => x.includes(b));
      if (b && g) for (const x of g) x.tabIndex = x === b ? 0 : -1;
      path.replaceChildren(...steps.map((s) => el("li", "mae-faceplate-step", step(s))));
      path.hidden = steps.length === 0;
      options.onPick?.(next === null ? null : { node: id, port: next, path: steps });
    },
    destroy() {
      root.remove();
    },
  };
  return handle;
}
