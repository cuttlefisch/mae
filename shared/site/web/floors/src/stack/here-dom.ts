// SPDX-License-Identifier: GPL-3.0-or-later
// The «Estás aquí» pin's DOM (ADR-122 Amendment 1, A7): a ring on each target,
// a label (the wording, then the target's title) placed by `placeHere`, and a
// leader line when the label could not go beside the ring.
//
// Strict CSP and Trusted Types: elements are built with createElement(NS),
// text goes in through textContent, geometry through the CSSOM (never a
// `style` attribute) or SVG presentation attributes. The pin is decoration:
// all of it is aria-hidden, because the node buttons already carry the names.
// Colours and type are floors.css's (`.mae-floors-here*`); only geometry and
// the few properties the placement depends on are set here.

import { HERE_GAP, hereWording, placeHere, type Box } from "./here";

const SVG = "http://www.w3.org/2000/svg";

/**
 * A title longer than this many characters is cut, with an ellipsis, so one
 * long name cannot make a label that fits nowhere.
 */
export const HERE_MAX_TITLE_CHARS = 40;
/**
 * The label's size when the browser cannot measure it (not yet laid out, or a
 * test DOM): a character's width and a line's height at the label's type size,
 * and the label's padding, in CSS px. Over-estimating is the safe side: the
 * box placed is then at least as large as what is drawn.
 */
export const HERE_EST_CHAR_PX = 7.5;
export const HERE_EST_LINE_PX = 16;
export const HERE_EST_PAD_PX = 6;

export interface HereTarget {
  x: number;
  y: number;
  r: number;
  title: string;
}

export interface Here {
  /** Show one pin per target, placed clear of the obstacles and of each other. */
  update(
    targets: readonly HereTarget[],
    obstacles: readonly Box[],
    viewport: { w: number; h: number },
  ): void;
  hide(): void;
  destroy(): void;
}

/** A title cut to HERE_MAX_TITLE_CHARS characters, counting characters, not code units. */
export function hereTitle(title: string): string {
  const chars = [...title.trim()];
  return chars.length > HERE_MAX_TITLE_CHARS
    ? `${chars.slice(0, HERE_MAX_TITLE_CHARS - 1).join("")}…`
    : chars.join("");
}

interface Pin {
  ring: HTMLDivElement;
  label: HTMLDivElement;
  title: HTMLSpanElement;
  leader: SVGLineElement;
}

const px = (v: number): string => `${Math.round(v * 10) / 10}px`;

function mark(el: Element, cls: string): void {
  el.setAttribute("class", cls);
  el.setAttribute("data-floors-here", "");
  el.setAttribute("aria-hidden", "true");
}

function place(el: HTMLElement | SVGElement, b: Box): void {
  el.style.setProperty("position", "absolute");
  el.style.setProperty("left", px(b.x));
  el.style.setProperty("top", px(b.y));
  el.style.setProperty("width", px(b.w));
  el.style.setProperty("height", px(b.h));
}

/** Create the pin layer on the overlay. Nothing shows until `update`. */
export function createHere(overlay: HTMLElement, locale: string): Here {
  const doc = overlay.ownerDocument;
  const wording = hereWording(locale);
  const root = doc.createElement("div");
  mark(root, "mae-floors-here");
  root.style.setProperty("position", "absolute");
  root.style.setProperty("inset", "0");
  root.style.setProperty("pointer-events", "none");
  root.hidden = true;
  const lines = doc.createElementNS(SVG, "svg");
  mark(lines, "mae-floors-here-leaders");
  lines.style.setProperty("position", "absolute");
  lines.style.setProperty("left", "0");
  lines.style.setProperty("top", "0");
  lines.style.setProperty("overflow", "visible");
  root.append(lines);
  overlay.append(root);

  const pins: Pin[] = [];
  let dead = false;

  const addPin = (): Pin => {
    const ring = doc.createElement("div");
    mark(ring, "mae-floors-here-ring");
    ring.style.setProperty("border-radius", "50%");
    ring.style.setProperty("box-sizing", "border-box");
    const label = doc.createElement("div");
    mark(label, "mae-floors-here-label");
    label.style.setProperty("box-sizing", "border-box");
    label.style.setProperty("white-space", "nowrap");
    const text = doc.createElement("span");
    mark(text, "mae-floors-here-text");
    text.textContent = wording;
    const title = doc.createElement("span");
    mark(title, "mae-floors-here-title");
    title.style.setProperty("display", "block");
    label.append(text, title);
    const leader = doc.createElementNS(SVG, "line");
    mark(leader, "mae-floors-here-leader");
    root.append(ring, label);
    lines.append(leader);
    const pin = { ring, label, title, leader };
    pins.push(pin);
    return pin;
  };

  const measure = (pin: Pin, title: string): { w: number; h: number } => {
    const r = pin.label.getBoundingClientRect();
    if (r.width > 0 && r.height > 0) return { w: Math.ceil(r.width), h: Math.ceil(r.height) };
    const chars = Math.max([...wording].length, [...title].length);
    return {
      w: Math.ceil(chars * HERE_EST_CHAR_PX + 2 * HERE_EST_PAD_PX),
      h: Math.ceil(2 * HERE_EST_LINE_PX + 2 * HERE_EST_PAD_PX),
    };
  };

  return {
    update(targets, obstacles, viewport) {
      if (dead) return;
      while (pins.length > targets.length) {
        const p = pins.pop()!;
        p.ring.remove();
        p.label.remove();
        p.leader.remove();
      }
      while (pins.length < targets.length) addPin();
      lines.setAttribute("width", String(Math.max(0, viewport.w)));
      lines.setAttribute("height", String(Math.max(0, viewport.h)));
      // Each pin's ring and label become obstacles for the next, so two pins
      // never cover each other or each other's element.
      const taken: Box[] = [...obstacles];
      for (const t of targets) taken.push({ x: t.x - t.r, y: t.y - t.r, w: 2 * t.r, h: 2 * t.r });
      targets.forEach((t, i) => {
        const pin = pins[i]!;
        const title = hereTitle(t.title);
        pin.title.textContent = title;
        const ring = { x: t.x - t.r, y: t.y - t.r, w: 2 * t.r, h: 2 * t.r };
        place(pin.ring, ring);
        // Measure the label at its natural size, then place it.
        pin.label.style.removeProperty("width");
        pin.label.style.removeProperty("height");
        const others = taken.filter((_, j) => j !== obstacles.length + i);
        const p = placeHere(t, measure(pin, title), others, viewport, HERE_GAP);
        place(pin.label, p.box);
        pin.label.setAttribute("data-where", p.where);
        taken.push(p.box);
        if (p.leader) {
          const [x1, y1, x2, y2] = p.leader;
          pin.leader.setAttribute("x1", String(x1));
          pin.leader.setAttribute("y1", String(y1));
          pin.leader.setAttribute("x2", String(x2));
          pin.leader.setAttribute("y2", String(y2));
          pin.leader.removeAttribute("visibility");
        } else {
          pin.leader.setAttribute("visibility", "hidden");
        }
      });
      root.hidden = targets.length === 0;
    },
    hide() {
      if (!dead) root.hidden = true;
    },
    destroy() {
      dead = true;
      pins.length = 0;
      root.remove();
    },
  };
}
