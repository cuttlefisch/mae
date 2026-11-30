// SPDX-License-Identifier: GPL-3.0-or-later
// The focused floor is the graph view (ADR-122 Amendment 1, A6): one floor's
// nodes and same-floor links handed to quartz-chord-graph's host-neutral
// mount(), in the layout the floors view has chosen, with the shared selection
// as the graph's current note.
//
// The data is derived purely (floorGraphData), so the grouping, the slugs and
// the links are tested as data; mountFocusedFloor only wires it to the graph.

import type { FloorModel } from "../model";

/*
 * The graph is the host's (option B): quartz-chord-graph's host-neutral
 * mount(), which the host vendors and passes in as `focusGraph`. These are
 * its shapes, declared structurally so neither package depends on the other.
 */

/** One note of the graph: the fields of Quartz's contentIndex that it reads. */
export interface GraphEntry {
  slug: string;
  title: string;
  links: string[];
  tags?: string[];
}
/** Keyed by slug. */
export type GraphData = Record<string, GraphEntry>;
/** mount()'s options (its MountOptions). */
export interface FocusGraphOptions {
  data: GraphData | Promise<GraphData>;
  /** The current note's slug; "" for none (no note is current, every link shows). */
  current: string;
  /** The reader opened a note: here a selection, never a page change. */
  navigate: (slug: string) => void;
  /** The graph's own options (its ChordGraphOptions). */
  options?: Record<string, unknown>;
  locale?: string;
}
/** mount()'s handle (its GraphHandle). */
export interface GraphHandle {
  update(current: string, data?: GraphData | Promise<GraphData>): void;
  destroy(): void;
}
/** quartz-chord-graph's mount(), as the host passes it. */
export type FocusGraph = (el: HTMLElement, o: FocusGraphOptions) => GraphHandle;
import type { LayoutName } from "./contract";

/** The graph's view for each of the floors view's layouts (A2). */
const GRAPH_LAYOUT = {
  chords: "chord",
  rings: "sunburst",
  bubbles: "balloon",
} as const satisfies Record<LayoutName, "chord" | "sunburst" | "balloon">;

/** A slug segment is at most this long, so one long label cannot make an unwieldy URL. */
const SEGMENT_MAX = 48;

/**
 * The graph normalises a slug ending in "/index" to its folder (Quartz's own
 * folder pages) and reads "index" as the root, so a segment must never be
 * "index": it would merge a node into its folder and lose it.
 */
const RESERVED = ["index"];

export interface FloorGraph {
  /** slug -> entry, in the shape the graph reads. */
  data: GraphData;
  /** Every node on the floor -> its slug. */
  slugOf: Map<string, string>;
  /** The inverse of slugOf. */
  idOf: Map<string, string>;
}

/** A label as a URL-safe ASCII segment ([a-z0-9] runs joined by "-"), possibly empty. */
function asciiSegment(label: string): string {
  return label
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, SEGMENT_MAX)
    .replace(/-+$/, "");
}

/**
 * The first free segment for `label` among `used`: its ASCII form (or
 * `fallback` when that is empty: an empty or wholly non-Latin label), then
 * "-2", "-3", ... Callers visit names in a fixed order, so the result is
 * stable; the used set makes it unique even when two labels normalise alike
 * or a label already reads like a suffixed one ("a", "a", "a-2").
 */
function claim(label: string, fallback: string, used: Set<string>): string {
  const base = asciiSegment(label) || fallback;
  let seg = base;
  for (let k = 2; used.has(seg); k++) seg = `${base}-${k}`;
  used.add(seg);
  return seg;
}

/** The label of any id a model may anchor to: a node, aspect, tied node, region or floor. */
function labelsOf(model: FloorModel): Map<string, string> {
  const out = new Map<string, string>();
  for (const f of model.floors) out.set(f.id, f.label);
  for (const r of model.regions) out.set(r.id, r.label);
  for (const g of model.tied) for (const n of g.nodes) out.set(n.id, n.label);
  for (const a of model.aspects) out.set(a.id, a.label);
  for (const n of model.nodes) out.set(n.id, n.label);
  return out;
}

const byCode = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

/**
 * One floor as the graph's data. Pure and deterministic.
 *
 * - Folders are the stack's groups (A2): a node's folder is its first anchor
 *   target (labelled with that target's label), or its kind when it rests on
 *   nothing. Group keys are "a:<id>" / "k:<kind>", as the layouts' decos.
 * - A slug is "<folder>/<note>", both segments [a-z0-9-], from the labels.
 *   Groups are visited by key and members by id, so the same model gives the
 *   same slugs whatever the order of its arrays. Collisions, empty or
 *   non-Latin labels and "index" are resolved by `claim`; "/" in a label is
 *   just another separator, so a slug holds exactly one "/".
 * - links: every model link whose two ends are on this floor, listed on its
 *   source (the graph draws a chord either way); self-links and repeats are
 *   dropped, and each list is sorted.
 * - A floor the model does not hold gives empty data.
 */
export function floorGraphData(model: FloorModel, floorId: string): FloorGraph {
  const labels = labelsOf(model);
  const nodes = model.nodes.filter((n) => n.floor === floorId);
  const groups = new Map<string, { label: string; fallback: string; members: string[] }>();
  for (const n of nodes) {
    const anchor = model.anchors[n.id]?.[0];
    const key = anchor !== undefined ? `a:${anchor}` : `k:${n.kind}`;
    const label = anchor !== undefined ? (labels.get(anchor) ?? anchor) : n.kind;
    let g = groups.get(key);
    if (!g)
      groups.set(key, (g = { label, fallback: anchor !== undefined ? "g" : "k", members: [] }));
    g.members.push(n.id);
  }

  const slugOf = new Map<string, string>();
  const idOf = new Map<string, string>();
  const folders = new Set<string>(RESERVED);
  for (const key of [...groups.keys()].sort(byCode)) {
    const g = groups.get(key)!;
    const folder = claim(g.label, g.fallback, folders);
    const notes = new Set<string>(RESERVED);
    for (const id of g.members.sort(byCode)) {
      const slug = `${folder}/${claim(labels.get(id) ?? id, "n", notes)}`;
      slugOf.set(id, slug);
      idOf.set(slug, id);
    }
  }

  const out = new Map<string, Set<string>>();
  for (const l of model.links) {
    const from = slugOf.get(l.from);
    const to = slugOf.get(l.to);
    if (from === undefined || to === undefined || from === to) continue;
    let s = out.get(from);
    if (!s) out.set(from, (s = new Set()));
    s.add(to);
  }

  const data: GraphData = {};
  for (const n of nodes) {
    const slug = slugOf.get(n.id)!;
    data[slug] = { slug, title: n.label, links: [...(out.get(slug) ?? [])].sort(byCode) };
  }
  return { data, slugOf, idOf };
}

/**
 * The Quartz variables the vendored stylesheet reads, from the floors theme:
 * - --floors-background: the page surface -> --light;
 * - --floors-ink: text and notes -> --darkgray, --dark; mixed into the
 *   background for --lightgray (borders) and --gray (muted text);
 * - --floors-accent: mixed into the background for --highlight;
 * - --floors-neighbour: accepted for symmetry with the stack's roles; Quartz
 *   has no variable for it (the graph's own neighbour colour is its
 *   `colors` option, hex only);
 * - --floors-font (optional) -> --bodyFont, else "inherit" (the host's font).
 * A variable the theme lacks is left unset, never set to a placeholder.
 */
export function quartzVarsFrom(floorsTheme: Record<string, string>): Record<string, string> {
  const get = (k: string): string | undefined => {
    const v = floorsTheme[k]?.trim();
    return v ? v : undefined;
  };
  const bg = get("--floors-background");
  const ink = get("--floors-ink");
  const accent = get("--floors-accent");
  const out: Record<string, string> = { "--bodyFont": get("--floors-font") ?? "inherit" };
  if (bg) out["--light"] = bg;
  if (ink) {
    out["--darkgray"] = ink;
    out["--dark"] = ink;
    out["--lightgray"] = bg ? `color-mix(in srgb, ${ink} 15%, ${bg})` : ink;
    out["--gray"] = bg ? `color-mix(in srgb, ${ink} 55%, ${bg})` : ink;
  }
  if (accent) out["--highlight"] = bg ? `color-mix(in srgb, ${accent} 18%, ${bg})` : accent;
  return out;
}

export interface FocusedFloorOptions {
  /** The host's graph mount (`focusGraph`). */
  graph: FocusGraph;
  layout: LayoutName;
  /** The shared selection, on this floor or not. */
  selected: string | null;
  /** The graph's strings ("es-ES", "en-US"); by default the document's lang. */
  locale?: string;
  /** The floors theme's variables (see quartzVarsFrom), set on `el` through the CSSOM. */
  theme?: Record<string, string>;
  /**
   * The reader opened a node in the graph. A request: the host owns the
   * shared selection and calls select() back to make it so.
   */
  onSelect(id: string): void;
}

export interface FocusedFloorHandle {
  /** The shared selection changed. */
  select(id: string | null): void;
  /** The floors view switched layouts: the graph is re-mounted on the same current note. */
  setLayout(layout: LayoutName): void;
  /** Removes the graph's markup and listeners, and the variables set on `el`. */
  destroy(): void;
}

/**
 * Mount the graph view of one floor into `el`.
 *
 * - Only the chosen layout is offered (`layouts` is not passed): the floors
 *   view owns the layout switch, so the graph shows none of its own.
 * - The current note is the selection when it is on this floor; otherwise
 *   (nothing selected, or a node on another floor, a document or an aspect)
 *   there is none ("") and no pin is drawn: every link shows (A5 at rest),
 *   and A7 pins only the selection.
 *   Moving between "pinned" and "unpinned" re-mounts, since the marker is a
 *   mount option; any other move is the graph's own update().
 */
export function mountFocusedFloor(
  el: HTMLElement,
  model: FloorModel,
  floorId: string,
  opts: FocusedFloorOptions,
): FocusedFloorHandle {
  const g = floorGraphData(model, floorId);
  const vars = opts.theme ? quartzVarsFrom(opts.theme) : {};
  for (const [k, v] of Object.entries(vars)) el.style.setProperty(k, v);

  let layout = opts.layout;
  let pinned = false;
  let current = "";
  let handle: GraphHandle | null = null;

  const resolve = (id: string | null): { slug: string; pin: boolean } => {
    const slug = id === null ? undefined : g.slugOf.get(id);
    // Nothing of this floor selected: no current note, so every link shows (A5 at rest).
    return slug === undefined ? { slug: "", pin: false } : { slug, pin: true };
  };
  const open = () => {
    handle = opts.graph(el, {
      data: g.data,
      current,
      navigate: (slug) => {
        const id = g.idOf.get(slug);
        if (id !== undefined) opts.onSelect(id);
      },
      // markVisited off: no page is visited here, and the graph would key its
      // localStorage marks by these slugs, which repeat across maps and floors.
      options: {
        layout: GRAPH_LAYOUT[layout],
        hereMarker: pinned ? "pin" : "none",
        markVisited: false,
      },
      ...(opts.locale === undefined ? {} : { locale: opts.locale }),
    });
  };
  const close = () => {
    handle?.destroy();
    handle = null;
  };

  ({ slug: current, pin: pinned } = resolve(opts.selected));
  open();

  return {
    select(id) {
      if (!handle) return;
      const next = resolve(id);
      if (next.pin !== pinned) {
        close();
        current = next.slug;
        pinned = next.pin;
        open();
      } else if (next.slug !== current) {
        current = next.slug;
        handle.update(current);
      }
    },
    setLayout(next) {
      if (!handle || next === layout) return;
      close();
      layout = next;
      open();
    },
    destroy() {
      close();
      for (const k of Object.keys(vars)) el.style.removeProperty(k);
    },
  };
}
