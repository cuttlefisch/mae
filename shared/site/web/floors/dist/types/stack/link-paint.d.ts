import type { Link, PortLink, PortRow } from "../model";
/** How one link is drawn. */
export type LinkPaint = "rest" | "selected";
/** The theme variable for each paint (floors3d.css defines them for light and dark). */
export declare const LINK_PAINT_VARS: Readonly<Record<LinkPaint, string>>;
/** The rest paint's opacity variable: a translucent link is decoration (WCAG 1.4.11). */
export declare const LINK_REST_OPACITY_VAR = "--floors-link-rest-opacity";
/** A paint per drawn link and per port link, index for index. */
export interface LinkPaints {
    links: LinkPaint[];
    ports: LinkPaint[];
}
/** The paint of every drawn link and port link for a selection (B7). */
export declare function linkPaint(links: readonly Link[], portLinks: readonly PortLink[], ports: Readonly<Record<string, readonly PortRow[]>>, selected: string | null): LinkPaints;
