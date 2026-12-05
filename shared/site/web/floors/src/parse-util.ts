// SPDX-License-Identifier: GPL-3.0-or-later
// The parser's shared checks: each refuses a field of the wrong shape, naming
// where it is, so the view never meets a malformed document.

/** Why a document is not a floor model this view can draw. */
export class ModelError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ModelError";
  }
}

export type Obj = Record<string, unknown>;

export interface Page {
  kb: string;
  node_id: string;
}

export function isObj(v: unknown): v is Obj {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

export function str(o: Obj, k: string, where: string): string {
  const v = o[k];
  if (typeof v !== "string" || v === "")
    throw new ModelError(`${where}: "${k}" must be a non-empty string`);
  return v;
}

export function list(o: Obj, k: string, where: string, required = false): unknown[] {
  const v = o[k];
  if (v === undefined && !required) return [];
  if (!Array.isArray(v)) throw new ModelError(`${where}: "${k}" must be an array`);
  return v;
}

export function strings(v: unknown, where: string): string[] {
  if (!Array.isArray(v) || v.some((x) => typeof x !== "string")) {
    throw new ModelError(`${where}: must be an array of strings`);
  }
  return v as string[];
}

/** `{[k]: v}`, or no key at all when `v` is undefined (exactOptionalPropertyTypes). */
export function opt<K extends string, V>(k: K, v: V | undefined): Partial<Record<K, V>> {
  return v === undefined ? {} : ({ [k]: v } as Record<K, V>);
}

export function page(v: unknown, where: string): Page | undefined {
  if (v === undefined) return undefined;
  if (!isObj(v)) throw new ModelError(`${where}: "page" must be {kb, node_id}`);
  return { kb: str(v, "kb", `${where}.page`), node_id: str(v, "node_id", `${where}.page`) };
}
