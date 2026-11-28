# mae-site-floors

The system map's floors view (ADR-122): each floor is a flat 2D plan, and the
floors are stacked under CSS 3D, so a node sits straight over what it rests on.
The selection's stairs and the columns that span floors are drawn on one 2D
overlay. The off-stack groups (the rail) and the aspects sit beside the stack.
The model, layout, selection and rail code is pure TypeScript with no DOM
(`src/{model,layout,selection,rail}.ts`); `src/mount.ts` draws it.

## Interface

```ts
import { mount, fixedColumn } from "mae-site-floors";
import "mae-site-floors/src/floors.css";

const view = mount(container, json, {
  onSelect: (id) => showPanel(id), // id, or null when the selection clears
  theme: { "--floors-accent": "#06c" }, // CSS custom properties on the root
  railStrategy: fixedColumn, // optional: where the off-stack groups go
  filters: { hideStatuses: new Set(["retired"]) }, // optional
});

view.select("svc-db"); // or null
view.focus("floor-id"); // or null for every floor
view.setCamera({ yaw: -45, tilt: 55 }); // tilt is clamped to 0..75
view.destroy(); // removes the view and its window listeners
```

- `json` is the floor_model/1 document as read (the one `#+begin_src json` block
  of the `floor-model` node; see `docs/verification/fixtures/floor-model/`).
  `mount` runs it through `parseModel` itself: an unknown `schema`, a field of
  the wrong shape or a dangling id throws a `ModelError`, and nothing is drawn.
- The caller refuses a node read whose `body_truncated` is true before it gets
  here: a truncated document is not valid JSON, and the view never guesses.
- The stack is scaled (never above 1) and centred to fit its stage, from the
  pure `fit(projectedBounds(camera, w, h, depths), stageW, stageH)`, and refits
  when the stage resizes. A fresh mount is drawn in its final pose at once;
  later camera and focus changes ease, and the stairs follow them each frame.
- A selection lights its whole placement chain down (what it rests on, and
  so on, to the bottom floor), but only one hop up and one hop along every
  other relation, so a host does not light everything above it.
- Opacity is per element (D7a): `opacity(model, selected, focus, filters)` is
  exported pure, with the tiers in `TIERS`.
- Labels are set with `textContent`, never `innerHTML`.
- Keys: PageUp/PageDown move the focused floor, Escape clears the selection,
  and Enter or Space on a focused node selects it. Dragging the stage orbits.

## Testing

```sh
npm install
npm test          # vitest; test/mount.test.ts runs under happy-dom
npm run typecheck # tsc --noEmit
npm run lint      # eslint
npm run format    # prettier --check
```

The tests read the contract's synthetic example from
`docs/verification/fixtures/floor-model/example.json`. `tsconfig.json` sets
`exactOptionalPropertyTypes`, as consumers' configs may.

`browser/` holds the one named browser flow: the real fixture in real Chromium
and Firefox (puppeteer-core, system browsers; `MAE_CHROMIUM` and `MAE_FIREFOX`
override the paths). It checks what happy-dom cannot: the stack fits its stage,
the floors really separate in depth, every stair ends on its two circles at the
default camera, after a turn and after a focus, and the stairs stop redrawing
once the stack settles. It saves a screenshot per engine to `browser/out/`.

```sh
cd browser && npm install && npm test
```

Like the export's browser suite, it is not run in CI yet.

## Not yet built

- No bundle: consumers vendor `src/` as they do `mae-site-graph`.
- Labels lie on their floor and turn with it; at a steep tilt they are hard to
  read. Billboarded labels are later work.
