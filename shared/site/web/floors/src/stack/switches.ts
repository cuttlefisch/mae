// SPDX-License-Identifier: GPL-3.0-or-later
// The reader's two switches (ADR-122 Amendment 1): the per-floor layout (A2)
// and the «Estás aquí» pin (A7), and keeping both choices per browser.
//
// The layout switch is an ARIA radio group: one tab stop (the checked radio),
// arrow keys move the choice and the focus together, Home and End go to the
// ends. The pin's switch is a button with role="switch". Labels are text
// only (textContent), so the strict CSP and Trusted Types hold.
//
// Storage may be absent, may throw on access (a sandboxed frame, a private
// window, a full quota) and may hold anything: every access is caught, and a
// stored value is used only when it is one this code would have written.

import { DEFAULT_LAYOUT, LAYOUTS, type LayoutName } from "./contract";
import { hereWording } from "./here";

/** The storage key of the layout choice. */
export const LAYOUT_KEY = "mae-floors-layout";
/** The storage key of the pin's switch. */
export const HERE_KEY = "mae-floors-here";
/** The storage key of the rest-links switch: on is "faint", off is "hidden" (A5). */
export const REST_KEY = "mae-floors-rest-links";

export type ChoiceStorage = Pick<Storage, "getItem" | "setItem">;

const isEs = (locale: string): boolean => locale.trim().toLowerCase().startsWith("es");

/** The layouts' names in the reader's language (A2: Cuerdas, Anillos, Globos). */
export function layoutLabel(name: LayoutName, locale: string): string {
  const es = isEs(locale);
  switch (name) {
    case "chords":
      return es ? "Cuerdas" : "Chords";
    case "rings":
      return es ? "Anillos" : "Rings";
    case "bubbles":
      return es ? "Globos" : "Bubbles";
  }
}

export function isLayout(v: unknown): v is LayoutName {
  return typeof v === "string" && (LAYOUTS as readonly string[]).includes(v);
}

function defaultStorage(): ChoiceStorage | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

/**
 * The stored choice under `key`, or `fallback` when there is none, it is not
 * a valid value, or storage is absent or throws. A layout fallback that is
 * not itself a layout gives DEFAULT_LAYOUT. Never throws.
 */
export function loadChoice(
  key: typeof LAYOUT_KEY,
  fallback: LayoutName,
  storage?: ChoiceStorage | null,
): LayoutName;
export function loadChoice(
  key: typeof HERE_KEY | typeof REST_KEY,
  fallback: boolean,
  storage?: ChoiceStorage | null,
): boolean;
export function loadChoice(
  key: string,
  fallback: LayoutName | boolean,
  storage: ChoiceStorage | null = defaultStorage(),
): LayoutName | boolean {
  const safe = key === LAYOUT_KEY ? (isLayout(fallback) ? fallback : DEFAULT_LAYOUT) : fallback;
  let raw: string | null = null;
  try {
    raw = storage ? storage.getItem(key) : null;
  } catch {
    return safe;
  }
  if (key === LAYOUT_KEY) return isLayout(raw) ? raw : safe;
  if (key === HERE_KEY || key === REST_KEY) return raw === "1" ? true : raw === "0" ? false : safe;
  return safe;
}

/**
 * Keep a choice. Returns whether it was stored; storage that is absent or
 * throws is not an error, and a value that is not valid for its key is not
 * written.
 */
export function saveChoice(
  key: typeof LAYOUT_KEY,
  value: LayoutName,
  storage?: ChoiceStorage | null,
): boolean;
export function saveChoice(
  key: typeof HERE_KEY | typeof REST_KEY,
  value: boolean,
  storage?: ChoiceStorage | null,
): boolean;
export function saveChoice(
  key: string,
  value: LayoutName | boolean,
  storage: ChoiceStorage | null = defaultStorage(),
): boolean {
  let raw: string;
  if (key === LAYOUT_KEY && isLayout(value)) raw = value;
  else if ((key === HERE_KEY || key === REST_KEY) && typeof value === "boolean")
    raw = value ? "1" : "0";
  else return false;
  try {
    if (!storage) return false;
    storage.setItem(key, raw);
    return true;
  } catch {
    return false;
  }
}

export interface LayoutSwitch {
  /** Show `value` as chosen, without calling onChange. An unknown value is ignored. */
  set(value: LayoutName): void;
  destroy(): void;
}

/** The layout switch: a radio group of the three layouts, `initial` checked. */
export function createLayoutSwitch(
  parent: HTMLElement,
  locale: string,
  initial: LayoutName,
  onChange: (value: LayoutName) => void,
): LayoutSwitch {
  const doc = parent.ownerDocument;
  const ac = new AbortController();
  const group = doc.createElement("div");
  group.className = "mae-floors-layout-switch";
  group.setAttribute("role", "radiogroup");
  group.setAttribute("aria-label", isEs(locale) ? "Disposición" : "Layout");
  group.setAttribute("data-floors-layout-switch", "");
  const radios = LAYOUTS.map((name) => {
    const b = doc.createElement("button");
    b.type = "button";
    b.className = "mae-floors-layout-option";
    b.setAttribute("role", "radio");
    b.setAttribute("data-layout", name);
    b.textContent = layoutLabel(name, locale);
    group.append(b);
    return b;
  });
  let current: LayoutName = isLayout(initial) ? initial : DEFAULT_LAYOUT;

  const show = (value: LayoutName): void => {
    current = value;
    radios.forEach((b, i) => {
      const on = LAYOUTS[i] === value;
      b.setAttribute("aria-checked", String(on));
      b.tabIndex = on ? 0 : -1;
    });
  };
  const choose = (value: LayoutName, focus: boolean): void => {
    const changed = value !== current;
    show(value);
    if (focus) radios[LAYOUTS.indexOf(value)]!.focus();
    if (changed) onChange(value);
  };
  show(current);

  group.addEventListener(
    "click",
    (e) => {
      const b = (e.target as Element | null)?.closest?.("[data-layout]");
      const name = b?.getAttribute("data-layout");
      if (isLayout(name)) choose(name, false);
    },
    { signal: ac.signal },
  );
  group.addEventListener(
    "keydown",
    (e) => {
      const i = LAYOUTS.indexOf(current);
      const n = LAYOUTS.length;
      let next: number;
      switch (e.key) {
        case "ArrowRight":
        case "ArrowDown":
          next = (i + 1) % n;
          break;
        case "ArrowLeft":
        case "ArrowUp":
          next = (i - 1 + n) % n;
          break;
        case "Home":
          next = 0;
          break;
        case "End":
          next = n - 1;
          break;
        default:
          return;
      }
      e.preventDefault();
      choose(LAYOUTS[next]!, true);
    },
    { signal: ac.signal },
  );
  parent.append(group);

  return {
    set(value) {
      if (isLayout(value)) show(value);
    },
    destroy() {
      ac.abort();
      group.remove();
    },
  };
}

export interface HereToggle {
  /** Show the switch on or off, without calling onChange. */
  set(on: boolean): void;
  destroy(): void;
}

/** A button with role="switch", named by `label`; the pin's and the rest-links' switches. */
function createSwitch(
  parent: HTMLElement,
  label: string,
  cls: string,
  initial: boolean,
  onChange: (on: boolean) => void,
): HereToggle {
  const doc = parent.ownerDocument;
  const ac = new AbortController();
  const b = doc.createElement("button");
  b.type = "button";
  b.className = cls;
  b.setAttribute("role", "switch");
  b.setAttribute(`data-${cls.replace(/^mae-/, "")}`, "");
  b.textContent = label;
  let on = initial === true;
  const show = (v: boolean): void => {
    on = v;
    b.setAttribute("aria-checked", String(v));
  };
  show(on);
  b.addEventListener(
    "click",
    () => {
      show(!on);
      onChange(on);
    },
    { signal: ac.signal },
  );
  parent.append(b);
  return {
    set(v) {
      show(v === true);
    },
    destroy() {
      ac.abort();
      b.remove();
    },
  };
}

/** The pin's switch: a button with role="switch", named by the pin's wording. */
export function createHereToggle(
  parent: HTMLElement,
  locale: string,
  initial: boolean,
  onChange: (on: boolean) => void,
): HereToggle {
  return createSwitch(parent, hereWording(locale), "mae-floors-here-toggle", initial, onChange);
}

/** The rest-links switch (A5): on draws the links of unselected elements faint, off hides them. */
export function createRestLinksToggle(
  parent: HTMLElement,
  locale: string,
  initial: boolean,
  onChange: (on: boolean) => void,
): HereToggle {
  const label = isEs(locale) ? "Enlaces tenues" : "Faint links";
  return createSwitch(parent, label, "mae-floors-rest-toggle", initial, onChange);
}
