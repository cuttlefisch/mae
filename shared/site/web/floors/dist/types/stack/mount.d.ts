import { type FloorModel } from "../model";
import type { Filters } from "../selection";
import { type LayoutName, type Renderer, type RestLinks, type Scene, type StackCamera, type StackTheme } from "./contract";
import { type FocusGraph } from "./focus-graph";
export interface StackOptions {
    /** "host": the page draws the layout switch, the pin toggle and the lists; the view draws only the stack. */
    controls?: "own" | "host";
    /** The layout to open on. Default: the reader's stored choice (own controls), else DEFAULT_LAYOUT. */
    layout?: LayoutName;
    /** CSS custom properties set on the view's root (see `THEME_VARS`). */
    theme?: Record<string, string>;
    /** "es…" for Spanish words, anything else English. Default: the document's lang. */
    locale?: string;
    /** The elements that carry «Estás aquí» (the page the view opened from). */
    here?: string[] | null;
    /** Whether the pin shows (default: the stored choice with own controls, else true). */
    showHere?: boolean;
    /**
     * The links of elements not highlighted (A5): "faint" (the graph views'
     * way) or "hidden". Default: the stored choice with own controls, else
     * "faint".
     */
    restLinks?: RestLinks;
    filters?: Filters;
    onSelect?: (id: string | null) => void;
    onFocus?: (floor: string | null) => void;
    onLayout?: (layout: LayoutName) => void;
    /** Where a document the host lists sits on screen, for its tie lines; null when not visible. */
    anchorFor?: (id: string) => DOMRect | null;
    /**
     * The focused floor's graph view: quartz-chord-graph's mount(), which the
     * host vendors and passes in (this module carries no copy). Without it, a
     * focused floor is shown in the stack only.
     */
    focusGraph?: FocusGraph;
    /** The renderer; a test passes a fake. Default: three.js (throws FloorsWebGLUnavailable without WebGL). */
    renderer?: (canvas: HTMLCanvasElement) => Renderer;
}
export interface StackHandle {
    select(id: string | null): void;
    focus(floor: string | null): void;
    setLayout(layout: LayoutName): void;
    setTheme(theme?: Record<string, string>): void;
    /** Mark elements without selecting them (the host's rail hover); null clears. */
    highlight(ids: string[] | null): void;
    setHere(ids: string[] | null): void;
    showHere(on: boolean): void;
    setRestLinks(mode: RestLinks): void;
    zoomBy(factor: number): void;
    resetView(): void;
    setCamera(camera: Partial<StackCamera>): void;
    destroy(): void;
}
/** The theme's CSS custom properties, with their defaults (light). */
export declare const THEME_VARS: Record<keyof StackTheme, [string, string]>;
/**
 * The note shown when the model withholds items (some_hidden): the same words
 * as the vendoring site's own callout, agreed with it and pinned by tests on
 * both sides. English is the default; Spanish for an "es" locale.
 */
export declare const SOME_HIDDEN: {
    readonly en: "Some items are in KBs you can't read.";
    readonly es: "Algunos elementos están en KBs que no puedes leer.";
};
export declare const ISO: StackCamera;
/** The scene for a model under one layout: floors stacked bottom-up in `:ORDER:`. */
export declare function sceneFor(model: FloorModel, layout: LayoutName): Scene;
export declare function mount(root: HTMLElement, json: unknown, options?: StackOptions): StackHandle;
