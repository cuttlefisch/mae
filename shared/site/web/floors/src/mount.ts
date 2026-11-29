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
import { labelOrder, labelText, placeLabels, type Box, type Candidate } from "./labels";
import { HOME, panBy, zoomAt, type View } from "./zoom";
import { clampCamera, fit, ISOMETRIC, projectedBounds, type Camera } from "./camera";

const SVG = "http://www.w3.org/2000/svg";
/** Pixels per grid cell on a floor. */
const CELL = 96;
/** Pixels between floors in the stack. */
const GAP = 96;
/** Space kept around each label's rendered box, in screen pixels. */
const TAG_GAP = 2;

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
  /** Zoom the focused floor by `factor` about the stage centre (no-op unfocused). */
  zoomBy(factor: number): void;
  /** Back to the whole focused floor: zoom 1, no pan. */
  resetView(): void;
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
  // Zoom and pan of the focused floor (zoom.ts); HOME whenever the focus changes.
  let framing: View = HOME;
  let lastFit = { dx: 0, dy: 0 };

  // The root is a size container, so the grid inside can rearrange itself for
  // the space the page gives it rather than the viewport's.
  const view = el("div", "mae-floors");
  for (const [k, v] of Object.entries(options.theme ?? {})) view.style.setProperty(k, v);
  const body = el("div", "mae-floors-body");
  view.append(body);
  const stage = el("div", "mae-floors-stage");
  const stack = el("div", "mae-floors-stack");
  const overlay = svg("svg", { class: "mae-floors-overlay", "aria-hidden": "true" });
  const nav = el("nav", "mae-floors-list");
  const rail = el("div", "mae-floors-rail");
  const aside = el("aside", "mae-floors-aside");
  stage.append(stack, overlay);
  body.append(nav, stage, rail, aside);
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
        role: "button",
        "aria-label": n.quantity ? `${n.label} ×${n.quantity}` : n.label,
      });
      g.dataset.id = n.id;
      g.dataset.kind = n.kind;
      if (n.status) g.dataset.status = n.status;
      if (n.proposed) g.dataset.proposed = "true";
      // A group of identical things (a quantity) is drawn as a stack: a
      // second ring behind the dot, a shape and not text, so every visible
      // word is on the overlay (labels.ts) and measurable. The count itself
      // is in the label and the aria-label.
      if (n.quantity) {
        g.append(svg("circle", { class: "mae-floors-stacked", r: 14, cx: 5, cy: -5 }));
      }
      g.append(svg("circle", { class: "mae-floors-dot", r: 14 }));
      // The name is on the overlay, camera-facing (labels.ts); here only as a
      // hover title, which has no box, so the group's box is the circle.
      const title = svg("title", {});
      title.textContent = n.label;
      g.append(title);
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
    const r = (e.querySelector(".mae-floors-dot") ?? e).getBoundingClientRect();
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
    drawTags();
  }

  /**
   * Each label's rendered box, by node id, measured once (the text never
   * changes): its size, and where it sits relative to the text's anchor point.
   * The engine's own box, halo stroke and font ascent included, is what
   * placement uses, so what is placed is exactly what any check measures.
   */
  interface TagSize {
    w: number;
    h: number;
    left: number;
    top: number;
  }
  const sizes = new Map<string, TagSize>();
  const tagText = (id: string) => {
    const n = model.nodes.find((x) => x.id === id);
    return n ? labelText(n.label, n.quantity) : id;
  };
  const sizeOf = (id: string, text: string): TagSize => {
    const known = sizes.get(id);
    if (known !== undefined) return known;
    const t = svg("text", { class: "mae-floors-tag", x: 0, y: 0 });
    t.textContent = text;
    overlay.append(t);
    const r = t.getBoundingClientRect();
    const o = overlay.getBoundingClientRect();
    t.remove();
    // A DOM without layout (tests) measures 0: estimate from the length.
    const size =
      r.width > 0
        ? { w: r.width + TAG_GAP, h: r.height + TAG_GAP, left: r.left - o.left, top: r.top - o.top }
        : { w: [...text].length * 7 + TAG_GAP, h: 16 + TAG_GAP, left: 0, top: -12 };
    sizes.set(id, size);
    return size;
  };

  /** The labels, placed so none overlaps another or a focused circle (labels.ts). */
  function drawTags(): void {
    const o = stage.getBoundingClientRect();
    const circle = (id: string): Box | null => {
      const c = nodeEls.get(id)?.querySelector(".mae-floors-dot");
      if (!c) return null;
      const r = c.getBoundingClientRect();
      return { x: r.left - o.left, y: r.top - o.top, w: r.width, h: r.height };
    };
    const order = labelOrder(model, selected, focused);
    const candidates: Candidate[] = [];
    for (const id of order) {
      const b = circle(id);
      if (!b) continue;
      const text = tagText(id);
      candidates.push({
        id,
        cx: b.x + b.w / 2,
        cy: b.y + b.h / 2,
        r: Math.max(b.w, b.h) / 2,
        w: sizeOf(id, text).w,
        h: sizeOf(id, text).h,
      });
    }
    const obstacles = [
      ...new Set([...order, ...model.nodes.filter((n) => n.floor === focused).map((n) => n.id)]),
    ]
      .map(circle)
      .filter((b): b is Box => b !== null);
    const bounds = { x: 0, y: 0, w: stage.clientWidth, h: stage.clientHeight };
    for (const p of placeLabels(candidates, obstacles, bounds)) {
      const t = svg("text", {
        class: "mae-floors-tag",
        // Anchor the text so its rendered box lands on the placed box.
        x: p.box.x + TAG_GAP / 2 - sizeOf(p.id, tagText(p.id)).left,
        y: p.box.y + TAG_GAP / 2 - sizeOf(p.id, tagText(p.id)).top,
      });
      t.dataset.for = p.id;
      t.textContent = tagText(p.id);
      overlay.append(t);
    }
  }

  function apply(): void {
    const c = clampCamera(camera);
    // The focused floor eases towards top-down while the reader works in it.
    const turned = { yaw: c.yaw, tilt: focused === null ? c.tilt : c.tilt * 0.4 };
    // A focused floor is framed on its own, as large as the stage allows, and
    // brought to depth 0 first: zooming then scales a floor in the picture
    // plane, so perspective does not slide it out from under the pointer. The
    // context floors, faded, may run past the stage.
    const lift = focused === null ? 0 : (depths[rank.get(focused) ?? 0] ?? 0);
    const framed = focused === null ? depths : [0];
    const f = fit(projectedBounds(turned, w, h, framed), stage.clientWidth, stage.clientHeight);
    lastFit = { dx: f.dx, dy: f.dy };
    const z = focused === null ? HOME : framing;
    // Orthographic while a floor is focused (floors.css), so zooming about the
    // pointer is exact and the picture matches fit()'s projection.
    view.classList.toggle("is-focusing", focused !== null);
    stack.style.transform =
      `translate(${f.dx + z.panX}px, ${f.dy + z.panY}px) scale(${f.scale * z.zoom}) ` +
      `rotateX(${turned.tilt}deg) rotateZ(${turned.yaw}deg) translateZ(${-lift}px)`;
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
      const context = focused !== null && focused !== id;
      plane.classList.toggle("is-context", context);
      // A context floor is a hint only: inert takes its nodes out of the tab
      // order, the accessibility tree and pointer events together, so no
      // input reaches a node the mouse cannot (floors.css keeps the
      // pointer-events rule as a fallback).
      plane.toggleAttribute("inert", context);
    }
    for (const b of nav.querySelectorAll<HTMLElement>(".mae-floors-floor-button")) {
      b.classList.toggle("is-focused", b.dataset.floor === focused);
      b.classList.toggle("is-reached", reach.has(b.dataset.floor ?? ""));
    }
    drawOverlay();
  }

  const stageSize = () => ({ w: stage.clientWidth, h: stage.clientHeight });
  /** A stage point relative to the stage's centre. */
  const fromCentre = (x: number, y: number) => {
    const r = stage.getBoundingClientRect();
    return { x: x - (r.left + r.width / 2), y: y - (r.top + r.height / 2) };
  };
  /** Apply a change at once, without the eased transition, and commit it. */
  const instantly = (change: () => void) => {
    view.classList.add("is-instant");
    change();
    apply();
    void getComputedStyle(stack).transform;
    if (!drag) view.classList.remove("is-instant");
  };
  const zoomAround = (factor: number, x: number, y: number) => {
    if (focused === null) return;
    instantly(() => (framing = zoomAt(framing, factor, x, y, lastFit, stageSize())));
  };

  // Drag on the stage: on a focused floor it pans, otherwise it turns the
  // camera. Two pointers pinch-zoom. A drag is never also a click.
  const pointers = new Map<number, { x: number; y: number }>();
  let drag: { x: number; y: number; cam: Camera; moved: boolean } | null = null;
  let pinch = 0;
  // Set when a drag ends, so the click that follows it is not a click.
  let dragged = false;
  const down = (e: PointerEvent) => {
    dragged = false;
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    drag = { x: e.clientX, y: e.clientY, cam: camera, moved: false };
    // A drag follows the pointer directly; the eased transition is for jumps.
    view.classList.add("is-instant");
  };
  const move = (e: PointerEvent) => {
    if (!drag || !pointers.has(e.pointerId)) return;
    const last = pointers.get(e.pointerId)!;
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (Math.hypot(e.clientX - drag.x, e.clientY - drag.y) > 3) drag.moved = true;
    if (pointers.size === 2) {
      const [p, q] = [...pointers.values()] as [{ x: number; y: number }, { x: number; y: number }];
      const d = Math.hypot(p.x - q.x, p.y - q.y);
      if (pinch > 0 && d > 0) {
        const c = fromCentre((p.x + q.x) / 2, (p.y + q.y) / 2);
        zoomAround(d / pinch, c.x, c.y);
      }
      pinch = d;
      return;
    }
    if (focused !== null) {
      framing = panBy(framing, e.clientX - last.x, e.clientY - last.y, stageSize());
    } else {
      camera = clampCamera({
        yaw: drag.cam.yaw + (e.clientX - drag.x) * 0.4,
        tilt: drag.cam.tilt - (e.clientY - drag.y) * 0.3,
      });
    }
    apply();
  };
  const up = (e: PointerEvent) => {
    pointers.delete(e.pointerId);
    pinch = 0;
    if (pointers.size > 0) return;
    dragged = drag?.moved ?? false;
    drag = null;
    view.classList.remove("is-instant");
  };
  const wheel = (e: WheelEvent) => {
    if (focused === null) return; // unfocused, the page scrolls as usual
    e.preventDefault();
    const c = fromCentre(e.clientX, e.clientY);
    zoomAround(Math.exp(-e.deltaY * 0.0015), c.x, c.y);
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
    else if (e.key === "+" || e.key === "=") handle.zoomBy(1.25);
    else if (e.key === "-") handle.zoomBy(0.8);
    else if (e.key === "0") handle.resetView();
  };
  stage.addEventListener("pointerdown", down);
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", up);
  stage.addEventListener("wheel", wheel, { passive: false });
  view.addEventListener("keydown", key);
  // A click that ends a drag is swallowed before it reaches a node or the
  // stage; any other click on the stage (not on a node) clears the selection.
  stage.addEventListener(
    "click",
    (e) => {
      if (!dragged) return;
      dragged = false;
      e.stopPropagation();
    },
    true,
  );
  stage.addEventListener("click", () => handle.select(null));

  const handle: FloorsHandle = {
    select(id) {
      selected = id;
      apply();
      options.onSelect?.(id);
    },
    focus(floor) {
      if (floor !== focused) framing = HOME;
      focused = floor;
      apply();
    },
    zoomBy(factor) {
      zoomAround(factor, 0, 0);
    },
    resetView() {
      instantly(() => (framing = HOME));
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
      window.removeEventListener("pointercancel", up);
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
