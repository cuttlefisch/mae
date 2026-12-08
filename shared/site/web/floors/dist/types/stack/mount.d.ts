import { type FloorModel } from "../model";
import { type FaceplateStrings } from "../faceplate-dom";
import type { Filters } from "../selection";
import { type Renderer, type Role, type Scene, type ShapeName, type StackCamera, type StackTheme } from "./contract";
import { type FloorTree } from "./group-tree";
import { type Merge } from "./l2merge";
import { type FocusGraph } from "./focus-graph";
/** The view's words, for a locale this module does not carry. */
export interface StackStrings {
    /** The canvas's accessible name. */
    canvas: string;
    /** The canvas's short keyboard hint (its accessible description). */
    hint: string;
    /** The Reset view control. */
    reset: string;
    /** The overlay's name: the group of element buttons. */
    elements: string;
    /** Said of an item two claims in a rack contest (B9), before its Us. */
    conflict: string;
    /** On a rack's label while its devices are too small to click (B9): what double-click does. */
    showDevices: string;
    /** On a region collapsed to a count (B11): what double-click does. */
    showMembers: string;
    /** On a device with a port table (B12): what double-click does. */
    showFaceplate: string;
    /** The faceplate panel's close button (B12). */
    closeFaceplate: string;
}
/** A U span as a rack label reads it, top U first: "U5–4", or "U7" for one U. */
export declare function formatU([lo, hi]: readonly [number, number]): string;
/** The words for a locale ("es…" Spanish, anything else English), with a host's overrides. */
export declare function stringsFor(locale: string, over?: Partial<StackStrings>): StackStrings;
export interface StackOptions {
    /** "host": the page draws the pin toggle and the lists; the view draws the stack and its layer labels. */
    controls?: "own" | "host";
    /** CSS custom properties set on the view's root (see `THEME_VARS`). */
    theme?: Record<string, string>;
    /** "es…" for Spanish words, anything else English. Default: the document's lang. */
    locale?: string;
    /** Words to use instead of the locale's. */
    strings?: Partial<StackStrings>;
    /** The elements that carry «Estás aquí» (the page the view opened from). */
    here?: string[] | null;
    /** Whether the pin shows (default: the stored choice with own controls, else true). */
    showHere?: boolean;
    filters?: Filters;
    /**
     * The camera to open on: a plain JSON object, as `onCamera` gave it. It is
     * clamped on the way in, so a stale, edited or hostile one never breaks the
     * view. Default: Home.
     */
    camera?: unknown;
    /** Called when a gesture settles (a drag ends, a wheel or key step, a reset), with a copy. */
    onCamera?: (camera: StackCamera) => void;
    onSelect?: (id: string | null) => void;
    onFocus?: (floor: string | null) => void;
    /**
     * The floor to open focused on (a floor id), framed at Home; the others are
     * drawn as faint context. An id the model does not hold is ignored. Default:
     * no floor focused, Home framing the whole stack.
     */
    focus?: string;
    /** Where a document the host lists sits on screen, for its tie lines; null when not visible. */
    anchorFor?: (id: string) => DOMRect | null;
    /**
     * The focused floor's graph view: quartz-chord-graph's mount(), which the
     * host vendors and passes in (this module carries no copy). Without it, a
     * focused floor is shown in the stack only.
     */
    focusGraph?: FocusGraph;
    /**
     * Where a device's faceplate (B12) shows when it is double-clicked or
     * `centreOn` or `faceplate` is called on it: "own" (the default), in the
     * view's panel beside the stage; "host", nowhere, the host drawing it on
     * `onFaceplate` (renderFaceplate draws the same).
     */
    faceplate?: "own" | "host";
    /** A device's faceplate opened (its id) or closed (null), in either mode. */
    onFaceplate?: (id: string | null) => void;
    /** Words for the view's own faceplate panel, instead of the locale's. */
    faceplateStrings?: Partial<FaceplateStrings>;
    /**
     * A floor folded into another (Amendment 5): its nodes drawn on the other,
     * and it gone. Default: the data link floor into the network floor, each
     * VLAN drawn as a region enclosing the subnet it holds (from the port
     * tables), when the model has both floors; `vlans: "links"` draws those as
     * links instead. Null keeps every floor (the owner's decision, 2026-12-07:
     * the two floors held nearly the same things twice).
     */
    merge?: Merge | null;
    /**
     * Whether a region whose contents are too small on screen to click
     * collapses into a chip with their count, hiding them (B11). Default false:
     * every element is drawn at every zoom, and only names drop out where they
     * would overlap (the owner's decision, 2026-12-07: elements and colours that
     * vanish on zooming out were distracting). True restores B11.
     */
    collapseSmall?: boolean;
    /**
     * Experimental (B13): how far apart, as a multiple of a target's size, two
     * targets' centres must be on screen before a region stays open; plus a
     * pixel a browser may snap. Default 0.5, today's rule. Larger collapses
     * sooner. A usability check runs several values; B13 fixes the default.
     */
    collapseClearance?: number;
    /**
     * At Home and further out, a room holding this many leaves of one kind or
     * more is folded into its count (`crowdedRegions`); zooming in past Home
     * opens it. Default 0: nothing folds this way, and a region folds only when
     * what it holds is too small on screen to click (the owner's decision,
     * 2026-12-07: folding hid too much at Home). FOLD_ALIKE (4) is the value
     * that was the default. A value that is not a whole number from 0 up is 0.
     */
    foldAlike?: number;
    /** The renderer; a test passes a fake. Default: three.js (throws FloorsWebGLUnavailable without WebGL). */
    renderer?: (canvas: HTMLCanvasElement) => Renderer;
}
export interface StackHandle {
    select(id: string | null): void;
    focus(floor: string | null): void;
    setTheme(theme?: Record<string, string>): void;
    /** Mark elements without selecting them (the host's rail hover); null clears. */
    highlight(ids: string[] | null): void;
    setHere(ids: string[] | null): void;
    showHere(on: boolean): void;
    zoomBy(factor: number): void;
    resetView(): void;
    /** Any part of a camera, target included; the result is clamped. */
    setCamera(camera: Partial<StackCamera>): void;
    /**
     * Centre the view on a node or region (what double-click does). On a rack
     * whose devices are too small to click, also zoom in until they are not
     * (B9); on a region collapsed to a count, or an element hidden in one,
     * until it opens (B11). On a device with a port table, also open its
     * faceplate (B12). An unknown id does nothing.
     */
    centreOn(id: string): void;
    /**
     * Take the reader to an element (Amendment 6): focus the floor it is drawn
     * on (in the merged model), select it, and frame at the Home angles its own
     * region, or else the innermost region around it (its room or rack), and
     * then centre on the element itself when it is inside that region. On a
     * stage too small for that framing to open the element's collapsed region,
     * it zooms in further until it opens (or the zoom's limit). It never opens
     * a faceplate. An id the view does not draw does nothing: the selection and
     * the camera stay as they were.
     */
    reveal(id: string): void;
    /**
     * Open a device's faceplate (B12), or close it with null: in the view's
     * panel, or by `onFaceplate` with `faceplate: "host"`. An id with no port
     * table closes it.
     */
    faceplate(id: string | null): void;
    /**
     * Whether a rack's devices are too small to click at the current camera:
     * some item drawn in its elevation is thinner on screen than MIN_BLOCK_HIT.
     * False for anything that is not a rack with drawn items. Cheap: the rack's
     * items only. A host can offer `centreOn(rack)` while it holds.
     */
    thinIn(rackId: string): boolean;
    /**
     * Whether a region collapsed to a count at the current camera (B11) folds
     * what the reader can see of an element. An id can be drawn more than
     * once (a rack's node, and its group on another floor); `floor` asks about
     * that floor only. False when any appearance is shown: a node, an open
     * region, or a group's chip (it names the id). Else "self" when a region
     * of its own is drawn as a chip, else "inside" when every appearance is
     * hidden in one. False for an unknown id or floor. Both strings are
     * truthy. `centreOn` zooms in until the element shows.
     */
    collapsed(id: string, floor?: string): "self" | "inside" | false;
    /**
     * Whether one region, by its floor and its key (an element's `data-floor`
     * and `data-region`), is drawn as a chip ("self"), hidden inside another
     * collapsed region ("inside"), or open (false). Unlike `collapsed`, a
     * group's or a bucket's chip is "self": this asks about the region, not
     * the id it is named after. False for an unknown pair.
     */
    regionFolded(floor: string, region: string): "self" | "inside" | false;
    /**
     * Experimental (B13): change `collapseClearance` without remounting; null
     * restores the default. A value that is not a positive finite number is
     * ignored.
     */
    setCollapseClearance(k: number | null): void;
    /**
     * Do what double-click on a region's label or chip does: centre it where it
     * stands, and if it is collapsed or hidden in a collapsed region, zoom in by
     * steps until it opens. A group opens where it stands, not at its parent.
     * False, doing nothing, for an unknown floor and key.
     */
    openRegion(floor: string, region: string): boolean;
    destroy(): void;
}
/** The theme's CSS custom properties, with their defaults (light). */
export declare const THEME_VARS: Record<keyof StackTheme, [string, string]>;
/** The opening angles (Home): the ISO view. */
export declare const ISO: {
    readonly yaw: 32;
    readonly tilt: 66;
    readonly zoom: 1;
};
/**
 * Each label's font, as floors3d.css draws it, so a label is measured as wide
 * as it is drawn. Region and layer labels are bold: measured at the regular
 * weight, they were cut too little and drawn over a neighbour's hit target.
 * A test holds these to the stylesheet.
 */
export declare const LABEL_FONTS: {
    /** `.mae-floors3d-label` */
    readonly node: "400 12px system-ui, sans-serif";
    /** `button.mae-floors3d-region` */
    readonly region: "600 12px system-ui, sans-serif";
    /** `span.mae-floors3d-region`: an unplaced bucket's kind */
    readonly kind: "italic 400 12px system-ui, sans-serif";
    /** `.mae-floors3d-layer` */
    readonly layer: "600 12px system-ui, sans-serif";
};
/**
 * How wide a region's or a floor's label is drawn, from its text's width:
 * padding and border on both sides. A test holds these, and `LABEL_H`, to
 * floors3d.css.
 */
export declare const LABEL_WIDTH: {
    readonly region: (text: number) => number;
    readonly layer: (text: number) => number;
};
/** A label's drawn height, for the same test. */
export declare const LABEL_HEIGHT = 16;
/**
 * Label priorities (B8): layer labels, then the selection, a collapsed
 * region lit because what it hides is tied (its chip is the only sign of the
 * tie, B11), other regions collapsed to a count (each stands for what it
 * hides), regions, tied nodes, the rest. A link's count yields to every name
 * (B10).
 */
export declare const PRIORITY: {
    readonly layer: 7;
    readonly selected: 6;
    readonly tiedChip: 5;
    readonly collapsed: 4;
    readonly region: 3;
    readonly tied: 2;
    readonly rest: 1;
    readonly count: 0;
};
/**
 * The scene for a model: its group tree packed per floor (B4), each slab
 * centred on the Y axis, floors stacked bottom-up in `:ORDER:`. A region is
 * an outline, not a solid; a link to it ends at the centre of its rectangle.
 */
export declare function sceneFor(model: FloorModel, trees?: readonly FloorTree[]): Scene;
/** How far the away pad stands from its slab's edge, in world units. */
export declare const AWAY_GAP: number;
/**
 * A region label's place in the label pass (B8, B11). It is forced, like the
 * selection, when the region is selected or its chip hides the selection. A
 * chip hiding something tied outranks every other chip and region, so the
 * tie stays visible when the label pass drops what collides.
 */
export declare function regionPriority(selected: boolean, lit: Role | undefined, folded: boolean): {
    priority: number;
    force: boolean;
};
/**
 * A node name's rank within its tier, by its shape: the gear a reader finds
 * their way by first (network and physical gear, then machines, services and
 * sites), then components (a desk, a device), then people. Under 1, so it
 * orders names within the tier and never lifts one past the next tier.
 */
export declare const SHAPE_RANK: Readonly<Record<ShapeName, number>>;
/**
 * A node name's place in the label pass: the selection is forced; a tied
 * name outranks every other name; within each tier, the shape's rank orders
 * the names, so when names collide a switch keeps its name before a desk does.
 */
export declare function nodePriority(role: Role, shape: ShapeName): {
    priority: number;
    force: boolean;
};
/**
 * What a click on a node's hit target selects (B6): the node, or nothing when
 * it is already the selection. A double-click's second click (`detail` 2 or
 * more) changes nothing, so double-click centres without toggling.
 */
export declare function clickSelects(id: string, selected: string | null, detail: number): string | null | undefined;
export declare function mount(root: HTMLElement, json: unknown, options?: StackOptions): StackHandle;
