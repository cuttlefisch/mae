import type { FloorModel } from "../model";
export type TaskKind = "uplink" | "panel";
/** What a participant answers: a node, and for an uplink its port. */
export interface Answer {
    node: string;
    port?: string;
}
export interface Task {
    id: string;
    kind: TaskKind;
    question: {
        en: string;
        es: string;
    };
    answer: Answer;
}
/** A task and the collapse clearance its session runs at. */
export interface Assigned {
    task: Task;
    variant: number;
}
/** B11's candidate clearances, in units of the hit size. */
export declare const B13_VARIANTS: readonly number[];
/**
 * `count` tasks drawn by `seed`, the kinds alternating (uplink first).
 * Throws when the model has too few of a kind.
 */
export declare function tasks(model: FloorModel, { seed, count }?: {
    seed?: number | undefined;
    count?: number | undefined;
}): Task[];
/** Whether `got` answers `task`: the node, and for an uplink the port too. */
export declare function check(task: Task, got: Answer | null | undefined): boolean;
/**
 * Each task with its variant, rotated by the participant's place in the
 * schedule (0, 1, 2, …): a Latin square, so every participant sees every
 * variant about equally often, and across `variants.length` consecutive
 * participants every task is seen at every variant once.
 */
export declare function assign(ts: readonly Task[], order: number, variants?: readonly number[]): Assigned[];
