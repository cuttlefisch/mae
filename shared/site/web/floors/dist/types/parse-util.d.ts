/** Why a document is not a floor model this view can draw. */
export declare class ModelError extends Error {
    constructor(message: string);
}
export type Obj = Record<string, unknown>;
export interface Page {
    kb: string;
    node_id: string;
}
export declare function isObj(v: unknown): v is Obj;
export declare function str(o: Obj, k: string, where: string): string;
export declare function list(o: Obj, k: string, where: string, required?: boolean): unknown[];
export declare function strings(v: unknown, where: string): string[];
/** `{[k]: v}`, or no key at all when `v` is undefined (exactOptionalPropertyTypes). */
export declare function opt<K extends string, V>(k: K, v: V | undefined): Partial<Record<K, V>>;
export declare function page(v: unknown, where: string): Page | undefined;
