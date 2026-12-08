import type { P3, SceneRegion } from "./contract";
/** The region to frame for `id` standing at `point` on `floor`, or undefined for none. */
export declare function revealRegion(regions: readonly SceneRegion[], floor: string, id: string, point: P3): SceneRegion | undefined;
