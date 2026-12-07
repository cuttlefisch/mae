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

/** The links' rest opacity: the theme variable the slider drives. */
const LINKS_VAR = "--floors-link-rest-opacity";
/** Each theme's default for the slider: floors3d.css's value for it. */
const LINKS_DEFAULT: Record<string, string> = { light: "0.1", dark: "0.15" };
/** Every control, in the order the URL hash keeps them. */
const CONTROLS = ["rooms", "racks", "fit", "floor", "theme", "halo", "links"] as const;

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
  const floorId = pickedFloor(sceneFor(model, groupTree(model)));
  handle = mount(stage, model, {
    theme: { [LINKS_VAR]: value("links") },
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

/** The slider's number beside it. */
const showLinks = () => {
  $("links-value").textContent = Number(value("links")).toFixed(2);
};

restore();
if (!new URLSearchParams(location.hash.slice(1)).has("links"))
  $<HTMLInputElement>("links").value = LINKS_DEFAULT[value("theme")] ?? "0.1";
showLinks();
for (const id of ["rooms", "racks", "fit", "halo"]) $(id).addEventListener("change", render);
// a theme brings its own default link opacity
$("theme").addEventListener("change", () => {
  $<HTMLInputElement>("links").value = LINKS_DEFAULT[value("theme")] ?? "0.1";
  showLinks();
  render();
});
// picking a floor focuses it: from the whole stack, that is "one floor"
$("floor").addEventListener("change", () => {
  $<HTMLSelectElement>("fit").value = "floor";
  render();
});
// the links' rest opacity, live: the view reads its theme variable again
$("links").addEventListener("input", () => {
  showLinks();
  handle?.setTheme({ [LINKS_VAR]: value("links") });
  saveHash();
});
render();
