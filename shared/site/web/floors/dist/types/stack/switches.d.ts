import { type LayoutName } from "./contract";
/** The storage key of the layout choice. */
export declare const LAYOUT_KEY = "mae-floors-layout";
/** The storage key of the pin's switch. */
export declare const HERE_KEY = "mae-floors-here";
/** The storage key of the rest-links switch: on is "faint", off is "hidden" (A5). */
export declare const REST_KEY = "mae-floors-rest-links";
export type ChoiceStorage = Pick<Storage, "getItem" | "setItem">;
/** The layouts' names in the reader's language (A2: Cuerdas, Anillos, Globos). */
export declare function layoutLabel(name: LayoutName, locale: string): string;
export declare function isLayout(v: unknown): v is LayoutName;
/**
 * The stored choice under `key`, or `fallback` when there is none, it is not
 * a valid value, or storage is absent or throws. A layout fallback that is
 * not itself a layout gives DEFAULT_LAYOUT. Never throws.
 */
export declare function loadChoice(key: typeof LAYOUT_KEY, fallback: LayoutName, storage?: ChoiceStorage | null): LayoutName;
export declare function loadChoice(key: typeof HERE_KEY | typeof REST_KEY, fallback: boolean, storage?: ChoiceStorage | null): boolean;
/**
 * Keep a choice. Returns whether it was stored; storage that is absent or
 * throws is not an error, and a value that is not valid for its key is not
 * written.
 */
export declare function saveChoice(key: typeof LAYOUT_KEY, value: LayoutName, storage?: ChoiceStorage | null): boolean;
export declare function saveChoice(key: typeof HERE_KEY | typeof REST_KEY, value: boolean, storage?: ChoiceStorage | null): boolean;
export interface LayoutSwitch {
    /** Show `value` as chosen, without calling onChange. An unknown value is ignored. */
    set(value: LayoutName): void;
    destroy(): void;
}
/** The layout switch: a radio group of the three layouts, `initial` checked. */
export declare function createLayoutSwitch(parent: HTMLElement, locale: string, initial: LayoutName, onChange: (value: LayoutName) => void): LayoutSwitch;
export interface HereToggle {
    /** Show the switch on or off, without calling onChange. */
    set(on: boolean): void;
    destroy(): void;
}
/** The pin's switch: a button with role="switch", named by the pin's wording. */
export declare function createHereToggle(parent: HTMLElement, locale: string, initial: boolean, onChange: (on: boolean) => void): HereToggle;
/** The rest-links switch (A5): on draws the links of unselected elements faint, off hides them. */
export declare function createRestLinksToggle(parent: HTMLElement, locale: string, initial: boolean, onChange: (on: boolean) => void): HereToggle;
