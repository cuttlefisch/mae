import type { FloorModel } from "../model";
import { type Filters } from "../selection";
import type { Paint } from "./contract";
/**
 * The paint for a selection, a focused floor and the filters.
 *
 * - With a selection, ONLY its links are drawn, all lit: one hop along every
 *   relation, the placement chain all the way down, one hop up (D5, as
 *   `ties`). A same-floor link is a curve on the slab like any other lit link.
 * - With none, only same-floor links are drawn, faint (`rest`), and only the
 *   focused floor's when one is focused. Links between floors are revealed by
 *   selection, never drawn at rest (D5).
 * - A link whose end is not on a floor (a document, an aspect) is not here:
 *   the overlay draws those toward the host's anchor (`anchorFor`).
 * - One link per unordered pair and kind of drawing, so a placement that is
 *   also a typed link is drawn once.
 */
export declare function paintFor(model: FloorModel, selected: string | null, focus: string | null, filters?: Filters): Paint;
