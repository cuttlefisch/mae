import type { Link, PortLink, PortRow } from "../model";
/** How one link is drawn. */
export type LinkPaint = "rest" | "selected";
/** The theme variable for each paint (floors3d.css defines them for light and dark). */
export declare const LINK_PAINT_VARS: Readonly<Record<LinkPaint, string>>;
/** The rest paint's opacity variable: a translucent link is decoration (WCAG 1.4.11). */
export declare const LINK_REST_OPACITY_VAR = "--floors-link-rest-opacity";
/** The rest links' opacity when the theme's variable is not a number in 0..1. */
export declare const REST_OPACITY_FALLBACK = 0.35;
/**
 * The rest links' opacity from the theme's variable: a number in 0..1, else
 * REST_OPACITY_FALLBACK, so a hostile or broken theme value never makes the
 * rest links opaque (they would then read as selected) or invisible.
 */
export declare function restOpacity(css: string): number;
/** A paint per drawn link and per port link, index for index. */
export interface LinkPaints {
    links: LinkPaint[];
    ports: LinkPaint[];
}
/** The paint of every drawn link and port link for a selection (B7). */
export declare function linkPaint(links: readonly Link[], portLinks: readonly PortLink[], ports: Readonly<Record<string, readonly PortRow[]>>, selected: string | null): LinkPaints;
