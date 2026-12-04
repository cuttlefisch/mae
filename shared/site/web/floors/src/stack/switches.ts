// SPDX-License-Identifier: GPL-3.0-or-later
// The reader's switch for the «Estás aquí» pin (ADR-122 Amendment 1, A7), and
// keeping its choice per browser. There is no layout switch: every floor is
// drawn as nested regions (Amendment 2, B4).
//
// The pin's switch is a button with role="switch". Its label is text only
// (textContent), so the strict CSP and Trusted Types hold.
//
// Storage may be absent, may throw on access (a sandboxed frame, a private
// window, a full quota) and may hold anything: every access is caught, and a
// stored value is used only when it is one this code would have written.

import { hereWording } from "./here";

/** The storage key of the pin's switch. */
export const HERE_KEY = "mae-floors-here";

export type ChoiceStorage = Pick<Storage, "getItem" | "setItem">;

function defaultStorage(): ChoiceStorage | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

/**
 * The stored pin choice, or `fallback` when there is none, it is not "1" or
 * "0", or storage is absent or throws. Never throws.
 */
export function loadHere(
  fallback: boolean,
  storage: ChoiceStorage | null = defaultStorage(),
): boolean {
  let raw: string | null = null;
  try {
    raw = storage ? storage.getItem(HERE_KEY) : null;
  } catch {
    return fallback;
  }
  return raw === "1" ? true : raw === "0" ? false : fallback;
}

/** Keep the pin choice. Returns whether it was stored; absent or throwing storage is not an error. */
export function saveHere(
  value: boolean,
  storage: ChoiceStorage | null = defaultStorage(),
): boolean {
  if (typeof value !== "boolean") return false;
  try {
    if (!storage) return false;
    storage.setItem(HERE_KEY, value ? "1" : "0");
    return true;
  } catch {
    return false;
  }
}

export interface HereToggle {
  /** Show the switch on or off, without calling onChange. */
  set(on: boolean): void;
  destroy(): void;
}

/** The pin's switch: a button with role="switch", named by the pin's wording. */
export function createHereToggle(
  parent: HTMLElement,
  locale: string,
  initial: boolean,
  onChange: (on: boolean) => void,
): HereToggle {
  const doc = parent.ownerDocument;
  const ac = new AbortController();
  const b = doc.createElement("button");
  b.type = "button";
  b.className = "mae-floors-here-toggle";
  b.setAttribute("role", "switch");
  b.setAttribute("data-floors-here-toggle", "");
  b.textContent = hereWording(locale);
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
