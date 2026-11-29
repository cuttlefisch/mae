import { type Renderer } from "./contract";
/** The three.js renderer. Throws FloorsWebGLUnavailable when the browser gives no WebGL. */
export declare function createThreeRenderer(canvas: HTMLCanvasElement): Renderer;
