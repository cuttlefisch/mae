// SPDX-License-Identifier: GPL-3.0-or-later
// The contract's synthetic example (docs/verification/fixtures/floor-model).
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { parseModel, type FloorModel } from "../src/model";

// vitest runs in the package directory (shared/site/web/floors).
const path = resolve(
  process.cwd(),
  "../../../../docs/verification/fixtures/floor-model/example.json",
);

export function exampleDoc(): Record<string, unknown> {
  return JSON.parse(readFileSync(path, "utf8")) as Record<string, unknown>;
}

export function example(): FloorModel {
  return parseModel(exampleDoc());
}
