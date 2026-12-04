import type { FloorModel } from "../model";
import { type Filters } from "../selection";
import type { Paint } from "./contract";
import { type FloorTree } from "./group-tree";
/**
 * The paint for a selection, a focused floor and the filters.
 *
 * - Every link is drawn (B7): the model's links except containment, which is
 *   drawn as regions (B3, `drawnLinks`), and every port link. With no
 *   selection all are `rest`; with one, exactly its links are `selected`
 *   (`linkPaint`) and the rest keep their style.
 * - Node roles follow the selection's ties (D5): the selection, what it ties
 *   to, and the faded rest.
 * - One drawn link per unordered pair and kind of drawing, so a placement
 *   between floors that is also a typed link, or a bond's two member links,
 *   draw once; it is `selected` if any of them is.
 */
export declare function paintFor(model: FloorModel, trees: readonly FloorTree[], selected: string | null, focus: string | null, filters?: Filters): Paint;
