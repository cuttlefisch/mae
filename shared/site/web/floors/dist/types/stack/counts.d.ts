import { type End } from "./batches";
import type { DrawnLink, P3 } from "./contract";
/** One count label: the link's pair key, its text and where it is written. */
export interface CountLabel {
    /** The link's unordered pair, `from\0to` in order: the overlay's key for it. */
    key: string;
    from: string;
    to: string;
    text: string;
    at: P3;
}
/** The pair key a link is drawn under: one link per unordered pair. */
export declare function pairKey(a: string, b: string): string;
/** A count label per drawn link that stands for two or more port links and whose ends are placed. */
export declare function countLabels(links: readonly DrawnLink[], ends: ReadonlyMap<string, End>): CountLabel[];
