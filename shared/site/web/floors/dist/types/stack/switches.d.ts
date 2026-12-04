/** The storage key of the pin's switch. */
export declare const HERE_KEY = "mae-floors-here";
export type ChoiceStorage = Pick<Storage, "getItem" | "setItem">;
/**
 * The stored pin choice, or `fallback` when there is none, it is not "1" or
 * "0", or storage is absent or throws. Never throws.
 */
export declare function loadHere(fallback: boolean, storage?: ChoiceStorage | null): boolean;
/** Keep the pin choice. Returns whether it was stored; absent or throwing storage is not an error. */
export declare function saveHere(value: boolean, storage?: ChoiceStorage | null): boolean;
export interface HereToggle {
    /** Show the switch on or off, without calling onChange. */
    set(on: boolean): void;
    destroy(): void;
}
/** The pin's switch: a button with role="switch", named by the pin's wording. */
export declare function createHereToggle(parent: HTMLElement, locale: string, initial: boolean, onChange: (on: boolean) => void): HereToggle;
