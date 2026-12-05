/** mulberry32: a small seeded PRNG, uniform on [0, 1). */
export declare function rng(seed: number): () => number;
/** A seeded Fisher–Yates shuffle into a new array. */
export declare function shuffled<T>(xs: readonly T[], next: () => number): T[];
