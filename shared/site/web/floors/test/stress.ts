// SPDX-License-Identifier: GPL-3.0-or-later
// A synthetic floor model at the real map's size: 140 nodes on 7 floors, 61 of
// them on one ("services"), each node anchored to one on the floor below,
// labels of varied length (some past the cut). Seeded, so every run and every
// engine draws the same map. No real names: every label is invented.

/** Nodes per floor, bottom-up. */
export const STRESS_FLOORS: [string, number][] = [
  ["site", 4],
  ["hardware", 14],
  ["network", 10],
  ["platform", 24],
  ["services", 61],
  ["apps", 18],
  ["people", 9],
];

export const DENSE_FLOOR = "f:services";

/** mulberry32: a small, fixed PRNG, so the fixture never changes. */
function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const WORDS = [
  "relay",
  "ledger",
  "beacon",
  "harbor",
  "quartz",
  "lumen",
  "vector",
  "atlas",
  "cedar",
  "orbit",
  "signal",
  "mosaic",
  "summit",
  "ember",
  "delta",
  "pixel",
  "tundra",
  "falcon",
];

export function stressDoc(seed = 122): Record<string, unknown> {
  const r = rng(seed);
  const pick = () => WORDS[Math.floor(r() * WORDS.length)]!;
  const floors = STRESS_FLOORS.map(([id], i) => ({ id: `f:${id}`, label: id, order: i }));
  const nodes: { id: string; kind: string; label: string; floor: string }[] = [];
  const anchors: Record<string, string[]> = {};
  const links: { from: string; to: string; rel: string }[] = [];
  let below: string[] = [];
  STRESS_FLOORS.forEach(([floor, count]) => {
    const here: string[] = [];
    for (let i = 0; i < count; i++) {
      const id = `${floor}-${String(i).padStart(2, "0")}`;
      const words = 1 + Math.floor(r() * 4); // 1 to 4 words: 5 to ~30 characters
      const label = Array.from({ length: words }, pick).join(" ");
      nodes.push({ id, kind: floor, label: `${label} ${i}`, floor: `f:${floor}` });
      if (below.length > 0) anchors[id] = [below[Math.floor(r() * below.length)]!];
      if (here.length > 0 && r() < 0.3) {
        links.push({ from: id, to: here[Math.floor(r() * here.length)]!, rel: "uses" });
      }
      here.push(id);
    }
    below = here;
  });
  return {
    schema: "floor_model/1",
    kb: "stress",
    floors,
    nodes,
    anchors,
    links,
    some_hidden: false,
  };
}
