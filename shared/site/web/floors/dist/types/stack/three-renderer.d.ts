import { type Renderer } from "./contract";
/** The three.js renderer. Throws FloorsWebGLUnavailable when the browser gives no WebGL. */
/**
 * Whether the browser gives a WebGL2 context, asked on a throwaway canvas:
 * three.js logs a console error before it throws when there is none, and a
 * host whose checks fail on any console error must get the typed error alone.
 * A null context and a throwing getContext both mean no.
 */
export declare function hasWebGL2(doc: Document): boolean;
export declare function createThreeRenderer(canvas: HTMLCanvasElement): Renderer;
