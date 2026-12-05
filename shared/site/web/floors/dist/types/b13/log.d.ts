import type { EstateShape } from "./estate";
import { type Answer, type Assigned } from "./tasks";
export declare const LOG_SCHEMA = "floors_b13_log/1";
/** A participant code: letters, digits and hyphens, at most eight. */
export declare const PARTICIPANT: RegExp;
export interface Entry {
    task: string;
    variant: number;
    /** "skipped" when the participant gave up on it. */
    outcome: "right" | "wrong" | "skipped";
    ms: number;
}
export interface VariantSummary {
    variant: number;
    tasks: number;
    right: number;
    wrong: number;
    skipped: number;
    /** Median time of the right answers; null when there are none. */
    medianMs: number | null;
}
export interface SessionLog {
    schema: typeof LOG_SCHEMA;
    participant: string;
    shape: EstateShape;
    /** The task draw's seed. */
    taskSeed: number;
    startedAt: string;
    entries: Entry[];
}
export interface Log {
    /** Records one task's outcome; `answer` null or undefined is a skip. */
    record(a: Assigned, answer: Answer | null | undefined, ms: number): Entry;
    summary(): VariantSummary[];
    toJSON(): SessionLog;
}
export declare function createLog(opts: {
    participant: string;
    shape: EstateShape;
    taskSeed: number;
    startedAt: Date;
}): Log;
