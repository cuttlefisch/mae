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
`docs/verification/fixtures/floor-model/example.json`.

## Not yet built

- No bundle: consumers vendor `src/` as they do `mae-site-graph`.
- No browser end-to-end test yet (one named flow is planned).
