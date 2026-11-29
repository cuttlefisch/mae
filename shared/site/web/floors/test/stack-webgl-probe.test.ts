// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// Without WebGL the renderer throws the typed error before three.js is
// touched, so the page logs nothing (ADR-122 A4; hosts fail on console errors).
import { afterEach, describe, expect, it, vi } from "vitest";
import { FloorsWebGLUnavailable } from "../src/stack/contract";
import { createThreeRenderer, hasWebGL2 } from "../src/stack/three-renderer";

afterEach(() => vi.restoreAllMocks());

describe("the WebGL2 probe", () => {
  it("throws FloorsWebGLUnavailable without WebGL, and logs nothing", () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(hasWebGL2(document)).toBe(false); // happy-dom has no WebGL
    expect(() => createThreeRenderer(document.createElement("canvas"))).toThrow(
      FloorsWebGLUnavailable,
    );
    expect(error).not.toHaveBeenCalled();
    expect(warn).not.toHaveBeenCalled();
  });

  it("reads a getContext that throws as no WebGL", () => {
    const doc = {
      createElement: () => ({
        getContext: () => {
          throw new Error("blocked");
        },
      }),
    } as unknown as Document;
    expect(hasWebGL2(doc)).toBe(false);
  });

  it("reads a WebGL2 context as yes, and releases it", () => {
    const lose = vi.fn();
    const doc = {
      createElement: () => ({
        getContext: () => ({ getExtension: () => ({ loseContext: lose }) }),
      }),
    } as unknown as Document;
    expect(hasWebGL2(doc)).toBe(true);
    expect(lose).toHaveBeenCalledOnce();
  });
});
