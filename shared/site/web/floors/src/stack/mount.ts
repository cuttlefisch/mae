// SPDX-License-Identifier: GPL-3.0-or-later
// The solid floors view (ADR-122 Amendment 1): the layouts, the selection as
// data and the renderer, joined. Every word and every hit target is DOM, on an
// overlay over the canvas; the renderer draws pixels only.

import { parseModel, type FloorModel } from "../model";
import type { Filters } from "../selection";
import {
  DEFAULT_LAYOUT,
  DEFAULT_REST_LINKS,
  FLOOR_GAP,
  LAYOUTS,
  SLAB_THICKNESS,
  shapeOf,
  type LayoutName,
  type P3,
  type Paint,
  type Renderer,
  type RestLinks,
  type Scene,
  type StackCamera,
  type StackTheme,
} from "./contract";
import { layoutFor } from "./layouts";
import { paintFor } from "./lit";
import { placeLabels } from "./labels-grid";
import { createThreeRenderer } from "./three-renderer";
import { createHere } from "./here-dom";
import {
  createHereToggle,
  createLayoutSwitch,
  createRestLinksToggle,
  loadChoice,
  saveChoice,
} from "./switches";
import { mountFocusedFloor, quartzVarsFrom, type FocusGraph } from "./focus-graph";

export interface StackOptions {
  /** "host": the page draws the layout switch, the pin toggle and the lists; the view draws only the stack. */
  controls?: "own" | "host";
  /** The layout to open on. Default: the reader's stored choice (own controls), else DEFAULT_LAYOUT. */
  layout?: LayoutName;
  /** CSS custom properties set on the view's root (see `THEME_VARS`). */
  theme?: Record<string, string>;
  /** "es…" for Spanish words, anything else English. Default: the document's lang. */
  locale?: string;
  /** The elements that carry «Estás aquí» (the page the view opened from). */
  here?: string[] | null;
  /** Whether the pin shows (default: the stored choice with own controls, else true). */
  showHere?: boolean;
  /**
   * The links of elements not highlighted (A5): "faint" (the graph views'
   * way) or "hidden". Default: the stored choice with own controls, else
   * "faint".
   */
  restLinks?: RestLinks;
  filters?: Filters;
  onSelect?: (id: string | null) => void;
  onFocus?: (floor: string | null) => void;
  onLayout?: (layout: LayoutName) => void;
  /** Where a document the host lists sits on screen, for its tie lines; null when not visible. */
  anchorFor?: (id: string) => DOMRect | null;
  /**
   * The focused floor's graph view: quartz-chord-graph's mount(), which the
   * host vendors and passes in (this module carries no copy). Without it, a
   * focused floor is shown in the stack only.
   */
  focusGraph?: FocusGraph;
  /** The renderer; a test passes a fake. Default: three.js (throws FloorsWebGLUnavailable without WebGL). */
  renderer?: (canvas: HTMLCanvasElement) => Renderer;
}

export interface StackHandle {
  select(id: string | null): void;
  focus(floor: string | null): void;
  setLayout(layout: LayoutName): void;
  setTheme(theme?: Record<string, string>): void;
  /** Mark elements without selecting them (the host's rail hover); null clears. */
  highlight(ids: string[] | null): void;
  setHere(ids: string[] | null): void;
  showHere(on: boolean): void;
  setRestLinks(mode: RestLinks): void;
  zoomBy(factor: number): void;
  resetView(): void;
  setCamera(camera: Partial<StackCamera>): void;
  destroy(): void;
}

/** The theme's CSS custom properties, with their defaults (light). */
export const THEME_VARS: Record<keyof StackTheme, [string, string]> = {
  background: ["--floors-background", "#f7f7f5"],
  ink: ["--floors-ink", "#56606e"],
  accent: ["--floors-accent", "#d9480f"],
  neighbour: ["--floors-neighbour", "#1c7ed6"],
  slab: ["--floors-slab", "#e9ebef"],
  rim: ["--floors-rim", "#9aa3b0"],
};

/**
 * The note shown when the model withholds items (some_hidden): the same words
 * as the vendoring site's own callout, agreed with it and pinned by tests on
 * both sides. English is the default; Spanish for an "es" locale.
 */
export const SOME_HIDDEN = {
  en: "Some items are in KBs you can't read.",
  es: "Algunos elementos están en KBs que no puedes leer.",
} as const;

export const ISO: StackCamera = { yaw: 32, tilt: 66, zoom: 1 };
const TILT_MIN = 0;
const TILT_MAX = 80;
const ZOOM_MIN = 0.5;
const ZOOM_MAX = 8;
/** One step of + / −, as the graph views use. */
const ZOOM_STEP = 1.25;
/** A label's box, estimated from its text (measured boxes would cost a layout per frame). */
const CHAR_W = 6.8;
const LABEL_H = 16;
/** A node's hit target on screen, in CSS px. */
const HIT = 22;
/** How far a press may move, in CSS px, and still be a click rather than an orbit. */
const DRAG_SLOP = 4;

const KEYS = {
  layout: "mae-floors-layout",
  here: "mae-floors-here",
  rest: "mae-floors-rest-links",
} as const;
const isLayout = (v: unknown): v is LayoutName => LAYOUTS.includes(v as LayoutName);

function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** The scene for a model under one layout: floors stacked bottom-up in `:ORDER:`. */
export function sceneFor(model: FloorModel, layout: LayoutName): Scene {
  const plans = layoutFor(layout)(model);
  const floors = [...model.floors].sort((a, b) => a.order - b.order);
  const y = new Map(floors.map((f, i) => [f.id, (i - (floors.length - 1) / 2) * FLOOR_GAP]));
  const nodes: Scene["nodes"] = [];
  for (const n of model.nodes) {
    const p = plans.get(n.floor)?.positions.get(n.id);
    const fy = y.get(n.floor);
    if (!p || fy === undefined) continue;
    nodes.push({
      id: n.id,
      floor: n.floor,
      shape: shapeOf(n.kind),
      base: [p.x, fy + SLAB_THICKNESS / 2, p.z],
      scale: n.kind === "team" ? 1.3 : n.quantity ? 1.15 : 1,
    });
  }
  return {
    floors: floors.map((f) => ({ id: f.id, label: f.label, y: y.get(f.id)! })),
    nodes,
    plans: new Map(
      [...plans].map(([id, p]) => [id, { decos: p.decos, bend: p.bend, nodeScale: p.nodeScale }]),
    ),
  };
}

export function mount(root: HTMLElement, json: unknown, options: StackOptions = {}): StackHandle {
  const model = parseModel(json);
  const own = options.controls !== "host";
  const locale = options.locale ?? document.documentElement.lang ?? "en";
  const es = locale.toLowerCase().startsWith("es");

  const view = h("div", "mae-floors3d");
  const stage = h("div", "mae-floors3d-stage");
  const canvas = h("canvas", "mae-floors3d-canvas");
  canvas.setAttribute("aria-hidden", "true");
  // The renderer first: without WebGL it throws before anything is attached.
  const renderer = (options.renderer ?? createThreeRenderer)(canvas);

  const overlay = h("div", "mae-floors3d-overlay");
  overlay.setAttribute("role", "group");
  overlay.setAttribute("aria-label", es ? "Elementos del mapa" : "Map elements");
  const ties = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  ties.setAttribute("class", "mae-floors3d-ties");
  ties.setAttribute("aria-hidden", "true");
  stage.append(canvas, ties, overlay);
  const controls = h("div", "mae-floors3d-controls");
  const focusPanel = h("div", "mae-floors3d-focus");
  focusPanel.hidden = true;
  view.append(stage, focusPanel);
  if (own) view.append(controls);
  // The model withholds some items the reader cannot read (floor_model/1's
  // some_hidden). A host with its own controls shows its own note instead,
  // so it is never shown twice.
  if (own && model.some_hidden) {
    const note = h("p", "mae-floors3d-hidden-note", es ? SOME_HIDDEN.es : SOME_HIDDEN.en);
    note.setAttribute("role", "note");
    view.append(note);
  }
  root.append(view);

  // ---- state ------------------------------------------------------------------
  let layout: LayoutName =
    options.layout ?? (own ? loadChoice(KEYS.layout, DEFAULT_LAYOUT) : DEFAULT_LAYOUT);
  let selected: string | null = null;
  let focused: string | null = null;
  let camera: StackCamera = { ...ISO };
  let highlighted = new Set<string>();
  let here: string[] = options.here ?? [];
  let hereOn = options.showHere ?? (own ? loadChoice(KEYS.here, true) : true);
  let scene = sceneFor(model, layout);
  let restLinks: RestLinks =
    options.restLinks ??
    (own
      ? loadChoice(KEYS.rest, DEFAULT_REST_LINKS === "faint")
        ? "faint"
        : "hidden"
      : DEFAULT_REST_LINKS);
  let paint: Paint = paintFor(model, null, null, options.filters, restLinks);
  const byId = new Map(model.nodes.map((n) => [n.id, n]));
  const sceneNode = new Map<string, Scene["nodes"][number]>();
  const indexScene = () => {
    sceneNode.clear();
    for (const n of scene.nodes) sceneNode.set(n.id, n);
  };
  indexScene();

  // ---- theme --------------------------------------------------------------------
  const readTheme = (): StackTheme => {
    const cs = getComputedStyle(view);
    const out = {} as StackTheme;
    for (const [k, [name, fallback]] of Object.entries(THEME_VARS) as [
      keyof StackTheme,
      [string, string],
    ][]) {
      out[k] = cs.getPropertyValue(name).trim() || fallback;
    }
    return out;
  };
  const applyTheme = (vars?: Record<string, string>) => {
    for (const [k, v] of Object.entries(vars ?? {})) view.style.setProperty(k, v);
    const t = readTheme();
    renderer.setTheme(t);
    for (const [k, v] of Object.entries(
      quartzVarsFrom({
        "--floors-background": t.background,
        "--floors-ink": t.ink,
        "--floors-accent": t.accent,
        "--floors-neighbour": t.neighbour,
      }),
    ))
      focusPanel.style.setProperty(k, v);
  };

  // ---- the overlay: one button per visible node, labels where they fit -----------
  const buttons = new Map<string, HTMLButtonElement>();
  const labels = new Map<string, HTMLElement>();
  for (const n of model.nodes) {
    const b = h("button", "mae-floors3d-node");
    b.type = "button";
    b.dataset.id = n.id;
    b.dataset.floor = n.floor;
    b.setAttribute("aria-label", n.quantity ? `${n.label} ×${n.quantity}` : n.label);
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      handle.select(n.id);
    });
    buttons.set(n.id, b);
    const l = h("span", "mae-floors3d-label", n.quantity ? `${n.label} ×${n.quantity}` : n.label);
    l.setAttribute("aria-hidden", "true");
    labels.set(n.id, l);
    overlay.append(b, l);
  }
  const pin = createHere(overlay, locale);

  const visible = (id: string) => {
    const role = paint.roles.get(id);
    if (role === undefined || role === "filtered") return false;
    if (role === "selected" || role === "tied") return true;
    return focused === null ? selected === null : byId.get(id)?.floor === focused;
  };

  function layoutOverlay(): void {
    const w = stage.clientWidth;
    const hgt = stage.clientHeight;
    const candidates = [];
    const top = new Map<string, { x: number; y: number }>();
    for (const n of model.nodes) {
      const b = buttons.get(n.id)!;
      const sn = sceneNode.get(n.id);
      const role = paint.roles.get(n.id) ?? "rest";
      b.dataset.selected = String(role === "selected");
      b.dataset.tied = String(role === "tied");
      b.dataset.highlighted = String(highlighted.has(n.id));
      const show = sn !== undefined && visible(n.id);
      b.hidden = !show;
      if (!show || !sn) {
        labels.get(n.id)!.hidden = true;
        continue;
      }
      const plan = scene.plans.get(sn.floor);
      const height = renderer.solidHeight(sn.shape, sn.scale * (plan?.nodeScale ?? 1));
      const base = renderer.project(sn.base);
      const tip = renderer.project([sn.base[0], sn.base[1] + height, sn.base[2]] as P3);
      if (!base || !tip) {
        b.hidden = true;
        labels.get(n.id)!.hidden = true;
        continue;
      }
      const cx = (base.x + tip.x) / 2;
      const cy = (base.y + tip.y) / 2;
      b.style.setProperty("left", `${cx - HIT / 2}px`);
      b.style.setProperty("top", `${cy - HIT / 2}px`);
      top.set(n.id, tip);
      const text = labels.get(n.id)!.textContent ?? "";
      const lw = text.length * CHAR_W + 8;
      candidates.push({
        id: n.id,
        x: tip.x - lw / 2,
        y: tip.y - LABEL_H - 4,
        w: lw,
        h: LABEL_H,
        priority: role === "selected" ? 3 : role === "tied" ? 2 : 1,
        force: role === "selected",
      });
    }
    const placed = placeLabels(candidates, w, hgt);
    const placedIds = new Set(placed.map((p) => p.id));
    const boxes = placed.map((p) => ({ x: p.x, y: p.y, w: p.w, h: p.h }));
    for (const c of candidates) {
      const l = labels.get(c.id)!;
      l.hidden = !placedIds.has(c.id);
      if (!l.hidden) {
        l.style.setProperty("left", `${c.x}px`);
        l.style.setProperty("top", `${c.y}px`);
      }
    }
    // «Estás aquí»: a pin per here element, clear of the labels and hit targets.
    if (hereOn && here.length) {
      const targets = here
        .map((id) => {
          const sn = sceneNode.get(id);
          const p = sn && renderer.project(sn.base);
          return p ? { x: p.x, y: p.y, r: HIT / 2 + 4, title: byId.get(id)?.label ?? id } : null;
        })
        .filter((t): t is NonNullable<typeof t> => t !== null);
      const obstacles = [
        ...boxes,
        // every hit target but the pinned elements' own (their ring covers them)
        ...[...top]
          .filter(([id]) => !here.includes(id))
          .map(([, p]) => ({ x: p.x - HIT / 2, y: p.y - HIT / 2, w: HIT, h: HIT })),
      ];
      pin.update(targets, obstacles, { w, h: hgt });
    } else pin.hide();
    drawDocumentTies(w, hgt);
  }

  /** A selected document's tie lines run from the host's list entry to each tied element. */
  function drawDocumentTies(w: number, hgt: number): void {
    while (ties.firstChild) ties.firstChild.remove();
    ties.setAttribute("viewBox", `0 0 ${w} ${hgt}`);
    if (selected === null || byId.has(selected) || !options.anchorFor) return;
    const r = options.anchorFor(selected);
    if (!r) return;
    const o = stage.getBoundingClientRect();
    for (const [id, role] of paint.roles) {
      if (role !== "tied") continue;
      const sn = sceneNode.get(id);
      const p = sn && renderer.project(sn.base);
      if (!p) continue;
      const x1 = Math.min(Math.max(p.x, r.left - o.left), r.right - o.left);
      const y1 = Math.min(Math.max(p.y, r.top - o.top), r.bottom - o.top);
      const line = document.createElementNS("http://www.w3.org/2000/svg", "line");
      line.setAttribute("class", "mae-floors3d-tie");
      line.setAttribute("x1", String(x1));
      line.setAttribute("y1", String(y1));
      line.setAttribute("x2", String(p.x));
      line.setAttribute("y2", String(p.y));
      ties.append(line);
    }
  }

  let frame = 0;
  // After destroy() the handle is inert: no frame is queued against the
  // disposed renderer or the removed DOM, and destroy itself runs once.
  let dead = false;
  const draw = () => {
    frame = 0;
    if (dead) return;
    renderer.render();
    layoutOverlay();
  };
  const schedule = () => {
    if (!dead && frame === 0) frame = requestAnimationFrame(draw);
  };
  const repaint = () => {
    paint = paintFor(model, selected, focused, options.filters, restLinks);
    renderer.paint(paint);
    view.dataset.selected = selected ?? "";
    schedule();
  };
  const resize = () => {
    renderer.resize(stage.clientWidth, stage.clientHeight);
    schedule();
  };

  // ---- the focused floor: the graph view -------------------------------------------
  let graph: ReturnType<typeof mountFocusedFloor> | null = null;
  const openFocus = () => {
    graph?.destroy();
    graph = null;
    const body = focusPanel.querySelector(".mae-floors3d-graph");
    body?.remove();
    const panel = focused !== null && options.focusGraph !== undefined;
    focusPanel.hidden = !panel;
    view.classList.toggle("is-focusing", panel);
    if (!panel || focused === null || !options.focusGraph) return;
    const title =
      focusPanel.querySelector(".mae-floors3d-focus-title") ??
      focusPanel.appendChild(h("h2", "mae-floors3d-focus-title"));
    title.textContent = model.floors.find((f) => f.id === focused)?.label ?? focused;
    const g = h("div", "mae-floors3d-graph");
    focusPanel.append(g);
    graph = mountFocusedFloor(g, model, focused, {
      graph: options.focusGraph,
      layout,
      selected,
      locale,
      onSelect: (id) => handle.select(id),
    });
  };

  // ---- input: orbit by drag, zoom by wheel and keys, floors by PageUp/PageDown ------
  // A press that moves further than DRAG_SLOP is an orbit, and the click the
  // browser fires on release must not then clear the selection.
  let drag: { x: number; y: number; cam: StackCamera } | null = null;
  let dragged = false;
  canvas.addEventListener("pointerdown", (e) => {
    drag = { x: e.clientX, y: e.clientY, cam: { ...camera } };
    dragged = false;
    canvas.setPointerCapture?.(e.pointerId);
  });
  canvas.addEventListener("pointermove", (e) => {
    if (!drag) return;
    if (Math.hypot(e.clientX - drag.x, e.clientY - drag.y) > DRAG_SLOP) dragged = true;
    if (!dragged) return;
    handle.setCamera({
      yaw: drag.cam.yaw + (e.clientX - drag.x) * 0.4,
      tilt: drag.cam.tilt + (e.clientY - drag.y) * 0.3,
    });
  });
  const endDrag = () => {
    drag = null;
  };
  canvas.addEventListener("pointerup", endDrag);
  canvas.addEventListener("pointercancel", endDrag);
  canvas.addEventListener("click", () => {
    if (dragged) {
      dragged = false;
      return;
    }
    handle.select(null);
  });
  stage.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      handle.zoomBy(e.deltaY < 0 ? ZOOM_STEP : 1 / ZOOM_STEP);
    },
    { passive: false },
  );
  const floorsInOrder = () => [...model.floors].sort((a, b) => a.order - b.order).map((f) => f.id);
  view.addEventListener("keydown", (e) => {
    // Keys typed into a field inside the view (the graph's search) are text.
    const t = e.target as HTMLElement | null;
    if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
    const order = floorsInOrder();
    switch (e.key) {
      case "Escape":
        if (selected !== null) handle.select(null);
        else if (focused !== null) handle.focus(null);
        else return;
        break;
      case "+":
      case "=":
        handle.zoomBy(ZOOM_STEP);
        break;
      case "-":
        handle.zoomBy(1 / ZOOM_STEP);
        break;
      case "0":
        handle.resetView();
        break;
      case "PageUp":
      case "PageDown": {
        const i = focused === null ? -1 : order.indexOf(focused);
        const next = e.key === "PageUp" ? Math.min(order.length - 1, i + 1) : i <= 0 ? -1 : i - 1;
        handle.focus(next < 0 ? null : order[next]!);
        break;
      }
      default:
        return;
    }
    e.preventDefault();
  });

  // ---- own controls ----------------------------------------------------------------
  const layoutSwitch = own
    ? createLayoutSwitch(controls, locale, layout, (v) => handle.setLayout(v))
    : null;
  const hereToggle = own
    ? createHereToggle(controls, locale, hereOn, (on) => handle.showHere(on))
    : null;
  const restToggle = own
    ? createRestLinksToggle(controls, locale, restLinks === "faint", (on) =>
        handle.setRestLinks(on ? "faint" : "hidden"),
      )
    : null;

  // ---- the handle ------------------------------------------------------------------
  const ro = typeof ResizeObserver === "function" ? new ResizeObserver(resize) : null;
  ro?.observe(stage);

  const handle: StackHandle = {
    select(id) {
      const next =
        id !== null &&
        (byId.has(id) ||
          model.aspects.some((a) => a.id === id) ||
          model.tied.some((g) => g.nodes.some((n) => n.id === id)))
          ? id
          : null;
      if (next === selected) return;
      selected = next;
      repaint();
      graph?.select(selected);
      options.onSelect?.(selected);
    },
    focus(floor) {
      const next = floor !== null && model.floors.some((f) => f.id === floor) ? floor : null;
      if (next === focused) return;
      focused = next;
      openFocus();
      repaint();
      resize();
      options.onFocus?.(focused);
    },
    setLayout(next) {
      if (!isLayout(next) || next === layout) return;
      layout = next;
      scene = sceneFor(model, layout);
      indexScene();
      renderer.setScene(scene);
      renderer.paint(paint);
      graph?.setLayout(layout);
      layoutSwitch?.set(layout);
      if (own) saveChoice(KEYS.layout, layout);
      options.onLayout?.(layout);
      schedule();
    },
    setTheme(vars) {
      applyTheme(vars);
      schedule();
    },
    highlight(ids) {
      highlighted = new Set(ids ?? []);
      schedule();
    },
    setHere(ids) {
      here = ids ?? [];
      schedule();
    },
    showHere(on) {
      hereOn = on;
      hereToggle?.set(on);
      if (own) saveChoice(KEYS.here, on);
      schedule();
    },
    setRestLinks(mode) {
      if (mode !== "faint" && mode !== "hidden") return;
      restLinks = mode;
      restToggle?.set(mode === "faint");
      if (own) saveChoice(KEYS.rest, mode === "faint");
      repaint();
    },
    zoomBy(factor) {
      handle.setCamera({ zoom: camera.zoom * factor });
    },
    resetView() {
      handle.setCamera({ ...ISO });
    },
    setCamera(c) {
      camera = {
        yaw: c.yaw ?? camera.yaw,
        tilt: Math.min(TILT_MAX, Math.max(TILT_MIN, c.tilt ?? camera.tilt)),
        zoom: Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, c.zoom ?? camera.zoom)),
      };
      renderer.setCamera(camera);
      schedule();
    },
    destroy() {
      if (dead) return;
      dead = true;
      if (frame) cancelAnimationFrame(frame);
      ro?.disconnect();
      graph?.destroy();
      pin.destroy();
      layoutSwitch?.destroy();
      hereToggle?.destroy();
      restToggle?.destroy();
      renderer.destroy();
      view.remove();
    },
  };

  renderer.setScene(scene);
  applyTheme(options.theme);
  renderer.setCamera(camera);
  renderer.resize(stage.clientWidth, stage.clientHeight);
  repaint();
  return handle;
}
