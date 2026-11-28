// SPDX-License-Identifier: GPL-3.0-or-later
// The floors view's mount (ADR-122): flat SVG floors stacked under CSS 3D, the
// selection's stairs and the spanning columns on one 2D overlay, the off-stack
// groups (the rail) and the aspects beside the stack. The camera turns the stack
// and never moves a node. Elements are built with createElement, setAttribute and
// textContent only, never innerHTML, so no label can inject markup.

import { parseModel, type FloorModel } from "./model";
import { layoutFloors, type FloorLayout } from "./layout";
import { opacity, ties, type Filters } from "./selection";
import { fixedColumn, type RailStrategy } from "./rail";
import { clampCamera, fit, ISOMETRIC, projectedBounds, type Camera } from "./camera";

const SVG = "http://www.w3.org/2000/svg";
/** Pixels per grid cell on a floor. */
const CELL = 96;
/** Pixels between floors in the stack. */
const GAP = 120;

export interface FloorsOptions {
  onSelect?: (id: string | null) => void;
  /** CSS custom properties set on the root, e.g. {"--floors-accent": "#06c"}. */
  theme?: Record<string, string>;
  railStrategy?: RailStrategy;
  filters?: Filters;
}

export interface FloorsHandle {
  select(id: string | null): void;
  focus(floor: string | null): void;
  setCamera(camera: Camera): void;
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

function svg(tag: string, attrs: Record<string, string | number>): SVGElement {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  return e;
}

/**
 * Mount the floors view of `doc` in `root`. `doc` is the floor_model/1 JSON as
 * read (or an already parsed model): it is admitted through `parseModel` here,
 * so a document with an unknown schema or a dangling id throws a ModelError and
 * nothing is drawn.
 */
export function mount(root: HTMLElement, doc: unknown, options: FloorsOptions = {}): FloorsHandle {
  const model: FloorModel = parseModel(doc);
  const layout: FloorLayout = layoutFloors(model);
  const floors = [...model.floors].sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : 1));
  let selected: string | null = null;
  let focused: string | null = null;
  let camera = ISOMETRIC;

  const view = el("div", "mae-floors");
  for (const [k, v] of Object.entries(options.theme ?? {})) view.style.setProperty(k, v);
  const stage = el("div", "mae-floors-stage");
  const stack = el("div", "mae-floors-stack");
  const overlay = svg("svg", { class: "mae-floors-overlay", "aria-hidden": "true" });
  const nav = el("nav", "mae-floors-list");
  const rail = el("div", "mae-floors-rail");
  const aside = el("aside", "mae-floors-aside");
  stage.append(stack, overlay);
  view.append(nav, stage, rail, aside);
  root.append(view);

  const nodeEls = new Map<string, SVGElement>();
  const floorEls = new Map<string, HTMLElement>();
  const sideEls = new Map<string, HTMLElement>();
  const w = layout.width * CELL;
  const h = layout.height * CELL;

  // Floors are spaced by rank, not by `order`, so a gap in the orders leaves no gap.
  const rank = new Map(floors.map((f, i) => [f.id, i]));
  const depths = floors.map((_, i) => (i - (floors.length - 1) / 2) * GAP);
  for (const f of floors) {
    const plane = el("div", "mae-floors-floor");
    plane.dataset.floor = f.id;
    plane.style.width = `${w}px`;
    plane.style.height = `${h}px`;
    // Centred on the stack's origin, in the plane and in depth, so the camera
    // turns the stack about its middle and the stage never clips one end.
    plane.style.left = `${-w / 2}px`;
    plane.style.top = `${-h / 2}px`;
    plane.style.transform = `translateZ(${(rank.get(f.id)! - (floors.length - 1) / 2) * GAP}px)`;
    const s = svg("svg", { width: w, height: h, viewBox: `0 0 ${w} ${h}` });
    for (const r of model.regions.filter((x) => x.floor === f.id)) {
      const cs = r.members.map((m) => layout.cells.get(m)).filter((c) => c !== undefined);
      if (cs.length === 0) continue;
      const x0 = Math.min(...cs.map((c) => c.x)) * CELL;
      const y0 = Math.min(...cs.map((c) => c.y)) * CELL;
      const x1 = (Math.max(...cs.map((c) => c.x)) + 1) * CELL;
      const y1 = (Math.max(...cs.map((c) => c.y)) + 1) * CELL;
      const hull = svg("rect", {
        class: "mae-floors-region",
        x: x0 + 4,
        y: y0 + 4,
        width: x1 - x0 - 8,
        height: y1 - y0 - 8,
        rx: 12,
      });
      hull.dataset.id = r.id;
      s.append(hull);
    }
    for (const n of model.nodes.filter((x) => x.floor === f.id)) {
      const c = layout.cells.get(n.id);
      if (!c) continue;
      const g = svg("g", {
        class: "mae-floors-node",
        transform: `translate(${c.x * CELL + CELL / 2} ${c.y * CELL + CELL / 2})`,
        tabindex: 0,
      });
      g.dataset.id = n.id;
      g.dataset.kind = n.kind;
      if (n.status) g.dataset.status = n.status;
      if (n.proposed) g.dataset.proposed = "true";
      g.append(svg("circle", { r: 14 }));
      if (n.quantity) {
        const badge = svg("text", { class: "mae-floors-badge", x: 12, y: -10 });
        badge.textContent = `×${n.quantity}`;
        g.append(badge);
      }
      const label = svg("text", { class: "mae-floors-label", y: 28, "text-anchor": "middle" });
      label.textContent = n.label;
      g.append(label);
      g.addEventListener("click", (e) => {
        e.stopPropagation();
        handle.select(n.id);
      });
      g.addEventListener("keydown", (e) => {
        if (e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        e.stopPropagation();
        handle.select(n.id);
      });
      nodeEls.set(n.id, g);
      s.append(g);
    }
    plane.append(s);
    stack.append(plane);
    floorEls.set(f.id, plane);
  }

  // The floors' list is the minimap: focus a floor; the ones a selection reaches light up.
  for (const f of [...floors].reverse()) {
    const b = el("button", "mae-floors-floor-button", f.label);
    b.type = "button";
    b.dataset.floor = f.id;
    b.addEventListener("click", () => handle.focus(focused === f.id ? null : f.id));
    nav.append(b);
  }

  const strategy = options.railStrategy ?? fixedColumn;
  for (const p of strategy(model.tied, { floors: floors.length })) {
    const item = el("button", "mae-floors-rail-entry", p.entry.label);
    item.type = "button";
    item.dataset.id = p.entry.id;
    item.dataset.group = p.entry.group;
    item.style.gridColumn = String(p.column + 1);
    item.style.gridRow = String(p.row + 1);
    item.addEventListener("click", () => handle.select(p.entry.id));
    rail.append(item);
    sideEls.set(p.entry.id, item);
  }
  for (const a of model.aspects) {
    const item = el("button", "mae-floors-aspect", a.label);
    item.type = "button";
    item.dataset.id = a.id;
    item.addEventListener("click", () => handle.select(a.id));
    aside.append(item);
    sideEls.set(a.id, item);
  }
  const gaps = layout.unanchored;
  if (gaps.length > 0) {
    const list = el("ul", "mae-floors-unanchored");
    for (const id of gaps) {
      const n = model.nodes.find((x) => x.id === id);
      const why = model.unanchored.find((u) => u.node === id);
      list.append(el("li", "", why ? `${n?.label ?? id} (on ${why.host})` : (n?.label ?? id)));
    }
    aside.append(list);
  }

  // A node's centre is its circle's, not its group's: the group's box takes in
  // the label under the circle, and a stair must end on the circle.
  const centre = (e: Element): { x: number; y: number } => {
    const r = (e.querySelector("circle") ?? e).getBoundingClientRect();
    const o = stage.getBoundingClientRect();
    return { x: r.left + r.width / 2 - o.left, y: r.top + r.height / 2 - o.top };
  };

  function drawOverlay(): void {
    while (overlay.firstChild) overlay.firstChild.remove();
    for (const c of model.columns) {
      const pts = c.members
        .map((m) => nodeEls.get(m))
        .filter((e) => e !== undefined)
        .map(centre);
      if (pts.length < 2) continue;
      overlay.append(
        svg("polyline", {
          class: "mae-floors-column",
          points: pts.map((p) => `${p.x},${p.y}`).join(" "),
        }),
      );
    }
    for (const s of ties(model, selected).stairs) {
      const a = nodeEls.get(s.from) ?? sideEls.get(s.from);
      const b = nodeEls.get(s.to) ?? sideEls.get(s.to);
      if (!a || !b) continue;
      const p = centre(a);
      const q = centre(b);
      const line = svg("line", {
        class: `mae-floors-stair mae-floors-stair-${s.kind}`,
        x1: p.x,
        y1: p.y,
        x2: q.x,
        y2: q.y,
      });
      line.dataset.rel = s.rel;
      line.dataset.from = s.from;
      line.dataset.to = s.to;
      overlay.append(line);
    }
  }

  function apply(): void {
    const c = clampCamera(camera);
    // The focused floor eases towards top-down while the reader works in it.
    const turned = { yaw: c.yaw, tilt: focused === null ? c.tilt : c.tilt * 0.4 };
    const f = fit(projectedBounds(turned, w, h, depths), stage.clientWidth, stage.clientHeight);
    stack.style.transform =
      `translate(${f.dx}px, ${f.dy}px) scale(${f.scale}) ` +
      `rotateX(${turned.tilt}deg) rotateZ(${turned.yaw}deg)`;
    const op = opacity(model, selected, focused, options.filters ?? {});
    const reach = new Set(
      [...ties(model, selected).ids]
        .map((id) => model.nodes.find((n) => n.id === id)?.floor)
        .filter((f) => f !== undefined),
    );
    for (const [id, e] of nodeEls) {
      e.setAttribute("opacity", String(op.get(id) ?? 1));
      e.classList.toggle("is-selected", id === selected);
    }
    for (const [id, e] of sideEls) {
      e.style.opacity = String(op.get(id) ?? 1);
      e.classList.toggle("is-selected", id === selected);
    }
    for (const [id, plane] of floorEls) {
      // Labels only on the focused floor (or on every floor when none is focused).
      plane.classList.toggle("is-focused", focused === id);
      plane.classList.toggle("is-context", focused !== null && focused !== id);
    }
    for (const b of nav.querySelectorAll<HTMLElement>(".mae-floors-floor-button")) {
      b.classList.toggle("is-focused", b.dataset.floor === focused);
      b.classList.toggle("is-reached", reach.has(b.dataset.floor ?? ""));
    }
    drawOverlay();
  }

  // Orbit: drag on the stage turns the camera, live.
  let drag: { x: number; y: number; cam: Camera } | null = null;
  const down = (e: PointerEvent) => {
    drag = { x: e.clientX, y: e.clientY, cam: camera };
    // A drag follows the pointer directly; the eased transition is for jumps.
    view.classList.add("is-instant");
  };
  const move = (e: PointerEvent) => {
    if (!drag) return;
    camera = clampCamera({
      yaw: drag.cam.yaw + (e.clientX - drag.x) * 0.4,
      tilt: drag.cam.tilt - (e.clientY - drag.y) * 0.3,
    });
    apply();
  };
  const up = () => {
    drag = null;
    view.classList.remove("is-instant");
  };
  // The stack's transform eases (floors.css), so while it moves the stairs are
  // redrawn every frame from where the nodes are, and once more when it stops.
  let frame = 0;
  const follow = () => {
    drawOverlay();
    frame = requestAnimationFrame(follow);
  };
  const settle = () => {
    cancelAnimationFrame(frame);
    frame = 0;
    drawOverlay();
  };
  stack.addEventListener("transitionrun", () => {
    if (frame === 0) frame = requestAnimationFrame(follow);
  });
  stack.addEventListener("transitionend", settle);
  stack.addEventListener("transitioncancel", settle);
  const resized = typeof ResizeObserver === "function" ? new ResizeObserver(() => apply()) : null;
  resized?.observe(stage);
  const key = (e: KeyboardEvent) => {
    const i = focused === null ? -1 : floors.findIndex((f) => f.id === focused);
    if (e.key === "PageUp") handle.focus(floors[Math.min(floors.length - 1, i + 1)]?.id ?? null);
    else if (e.key === "PageDown") handle.focus(i <= 0 ? null : (floors[i - 1]?.id ?? null));
    else if (e.key === "Escape") handle.select(null);
  };
  stage.addEventListener("pointerdown", down);
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  view.addEventListener("keydown", key);
  stage.addEventListener("click", () => handle.select(null));

  const handle: FloorsHandle = {
    select(id) {
      selected = id;
      apply();
      options.onSelect?.(id);
    },
    focus(floor) {
      focused = floor;
      apply();
    },
    setCamera(c) {
      camera = clampCamera(c);
      apply();
    },
    destroy() {
      cancelAnimationFrame(frame);
      resized?.disconnect();
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      view.remove();
    },
  };
  // The first pose is applied without the transition, then committed by a style
  // read, so a fresh mount never animates up from a flat stack (apply's own
  // layout read flushes style while the transform is still unset).
  view.classList.add("is-instant");
  apply();
  void getComputedStyle(stack).transform;
  view.classList.remove("is-instant");
  return handle;
}
