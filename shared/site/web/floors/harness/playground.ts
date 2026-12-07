// SPDX-License-Identifier: GPL-3.0-or-later
// A playground for the floors view's default rendering (ADR-122 B11): a
// seeded fictional estate (B13's generator), or a model inlined at build time
// for a local look, mounted with a choice of focused floor, theme, label halo
// and link opacity, to compare them by eye. One self-contained file:// page;
// nothing is fetched and nothing leaves the browser.

import { mount, parseModel, type StackHandle } from "../src/stack/index";
import { scaleEstate } from "../src/b13/index";
import { groupTree } from "../src/stack/group-tree";
import { sceneFor } from "../src/stack/mount";
import type { Scene } from "../src/stack/contract";
import { DEFAULT_MERGE, mergeLayers, type Merge } from "../src/stack/l2merge";
import { inspectNode, type InspectedItem, type KindGroup } from "../src/inspect-node";
import type { FloorModel } from "../src/model";

/**
 * The sliders: each drives a theme variable live, and starts at each theme's
 * default for it (floors3d.css's value).
 */
const SLIDERS = {
  links: { cssVar: "--floors-link-rest-opacity", defaults: { light: "0.1", dark: "0.15" } },
  blocks: { cssVar: "--floors-region-opacity", defaults: { light: "0.8", dark: "0.8" } },
} as const;
type Slider = keyof typeof SLIDERS;
const SLIDER_IDS = Object.keys(SLIDERS) as Slider[];
/** Every control, in the order the URL hash keeps them. */
const CONTROLS = [
  "rooms",
  "racks",
  "fit",
  "floor",
  "vlans",
  "theme",
  "halo",
  ...SLIDER_IDS,
] as const;

/** The data link floor: folded into network (VLANs enclosing or linked), or kept apart. */
function mergeChoice(): Merge | null {
  const v = value("vlans");
  return v === "apart" ? null : { ...DEFAULT_MERGE, vlans: v === "links" ? "links" : "enclose" };
}

type Fit = "stack" | "floor";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const value = (id: string) => $<HTMLInputElement>(id).value;

/** The floor B focuses: the picker's, else one named physical, else the first. */
function pickedFloor(scene: Scene): string | undefined {
  const sel = $<HTMLSelectElement>("floor");
  const ids = scene.floors.map((f) => f.id);
  if (sel.options.length !== ids.length || [...sel.options].some((o, i) => o.value !== ids[i])) {
    const was = sel.value || new URLSearchParams(location.hash.slice(1)).get("floor");
    sel.replaceChildren(...scene.floors.map((f) => new Option(f.label, f.id)));
    sel.value = ids.includes(was ?? "")
      ? was!
      : (ids.find((i) => /physical/.test(i)) ?? ids[0] ?? "");
  }
  return sel.value || undefined;
}

let handle: StackHandle | undefined;

/** An element with text, never markup: the labels are the model's. */
function el<K extends keyof HTMLElementTagNameMap>(tag: K, text?: string, cls?: string) {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text;
  if (cls) e.className = cls;
  return e;
}

/** The sidebar for a selection: where it is, what it contains and links to, by type. */
function side(model: FloorModel, id: string | null) {
  const aside = $<HTMLElement>("side");
  const x = id === null ? null : inspectNode(model, id);
  // always there, so the stage keeps its size and the camera its frame
  aside.replaceChildren();
  if (!x) {
    aside.append(el("div", "Click a room, rack, subnet or host.", "kind"));
    return;
  }
  const name = (i: InspectedItem) => {
    const b = el("button", i.label);
    b.title = `${i.kind} \u00b7 ${i.id}`;
    b.addEventListener("click", () => handle?.select(i.id));
    return b;
  };
  const groups = (gs: KindGroup[], open = 8) => {
    const out = document.createDocumentFragment();
    for (const g of gs) {
      const d = el("details");
      d.open = g.items.length <= open;
      d.append(el("summary", `${g.kind || "?"} \u00b7 ${g.items.length}`));
      const ul = el("ul");
      for (const i of g.items) {
        const li = el("li");
        li.append(name(i));
        if (i.via?.length) li.append(" ", el("span", i.via.join(", "), "via"));
        ul.append(li);
      }
      d.append(ul);
      out.append(d);
    }
    return out;
  };
  const count = (gs: KindGroup[]) => gs.reduce((n, g) => n + g.items.length, 0);
  aside.append(el("h2", x.label), el("div", x.kind, "kind"));
  if (x.where.length) {
    aside.append(el("h3", "In"));
    const p = el("div");
    x.where.forEach((w, k) => p.append(...(k ? [" \u203a ", name(w)] : [name(w)])));
    aside.append(p);
  }
  if (x.contains.length)
    aside.append(el("h3", `Contains (${count(x.contains)})`), groups(x.contains));
  if (x.attached.length) aside.append(el("h3", `On it (${count(x.attached)})`), groups(x.attached));
  for (const l of x.links)
    aside.append(
      el("h3", l.dir === "out" ? `${l.rel} \u2192` : `\u2190 ${l.rel}`),
      groups(l.groups),
    );
  if (x.cables.length) aside.append(el("h3", `Port links (${count(x.cables)})`), groups(x.cables));
}

function render() {
  const fit = value("fit") as Fit;
  document.documentElement.dataset.mode = value("theme");
  const stage = $<HTMLDivElement>("stage");
  stage.dataset.halo = value("halo");
  handle?.destroy();
  stage.replaceChildren();
  const given = (globalThis as { __FLOORS_MODEL__?: Record<string, unknown> }).__FLOORS_MODEL__;
  const doc =
    given ?? scaleEstate({ rooms: Number(value("rooms")), racksPerRoom: Number(value("racks")) });
  for (const id of ["rooms", "racks"]) {
    const l = $(id).closest("label");
    if (l) l.style.display = given ? "none" : "";
  }
  const model = parseModel(doc);
  const merge = mergeChoice();
  const drawn = mergeLayers(model, merge);
  const floorId = pickedFloor(sceneFor(drawn, groupTree(drawn)));
  side(drawn, null);
  handle = mount(stage, model, {
    merge,
    // the sidebar reads the model the view draws, so its rooms match the screen's
    onSelect: (id) => side(drawn, id),
    theme: Object.fromEntries(SLIDER_IDS.map((id) => [SLIDERS[id].cssVar, value(id)])),
    ...(fit === "floor" && floorId ? { focus: floorId } : {}),
    // a floor label clicked in the view: the controls follow it
    onFocus: (f) => {
      if (f === null) $<HTMLSelectElement>("fit").value = "stack";
      else {
        $<HTMLSelectElement>("floor").value = f;
        $<HTMLSelectElement>("fit").value = "floor";
      }
      saveHash();
    },
  });
  saveHash();
}

function saveHash() {
  location.hash = new URLSearchParams(CONTROLS.map((id) => [id, value(id)])).toString();
}

function restore() {
  const q = new URLSearchParams(location.hash.slice(1));
  for (const id of CONTROLS) {
    const v = q.get(id);
    // the floor's options exist only once a model is read: pickedFloor reads it from the hash
    if (v !== null && id !== "floor") $<HTMLInputElement>(id).value = v;
  }
  // a hash from before option C was dropped
  if (!["stack", "floor"].includes(value("fit"))) $<HTMLSelectElement>("fit").value = "floor";
}

/** A slider's number beside it. */
const show = (id: Slider) => {
  $(`${id}-value`).textContent = Number(value(id)).toFixed(2);
};
/** A slider back to the theme's default. */
const reset = (id: Slider) => {
  const d = SLIDERS[id].defaults;
  $<HTMLInputElement>(id).value = value("theme") === "dark" ? d.dark : d.light;
  show(id);
};

restore();
for (const id of SLIDER_IDS) {
  if (!new URLSearchParams(location.hash.slice(1)).has(id)) reset(id);
  show(id);
}
for (const id of ["rooms", "racks", "fit", "halo", "vlans"])
  $(id).addEventListener("change", render);
// a theme brings its own defaults
$("theme").addEventListener("change", () => {
  SLIDER_IDS.forEach(reset);
  render();
});
// picking a floor focuses it: from the whole stack, that is "one floor"
$("floor").addEventListener("change", () => {
  $<HTMLSelectElement>("fit").value = "floor";
  render();
});
// live: the view reads its theme variables again
for (const id of SLIDER_IDS)
  $(id).addEventListener("input", () => {
    show(id);
    handle?.setTheme({ [SLIDERS[id].cssVar]: value(id) });
    saveHash();
  });
render();
