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
view.setCamera({ yaw: -45, tilt: 45 }); // tilt is clamped to 0..75
view.zoomBy(1.5); // zoom the focused floor about the stage centre (no-op unfocused)
view.resetView(); // back to the whole focused floor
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
- Labels (D7a, `src/labels.ts`) are drawn camera-facing on the 2D overlay at
  a fixed 12 px, as `<text class="mae-floors-tag" data-for="ID">`, never on a
  floor scaled with the stack. Only the focused floor and the selection's tie
  chain are labelled. A pure greedy pass places them in priority order
  (selection, chain, focused floor) at the first of four positions that
  overlaps no placed label and no focused circle, measured as the browser
  renders them. So no two visible labels overlap, however dense the floor; a
  node without room keeps its hover `<title>` and `aria-label`. Names past 18
  characters are cut with an ellipsis. A group (a node with a quantity) is
  drawn as a stacked ring behind its dot, a shape and not text; its count is
  in the label and the aria-label, so no text is ever drawn on a floor. Set `--floors-halo` to the page
  background for dark mode, and `--floors-focus-plane` to the focused floor's
  fill (opaque enough that the floors below are only a hint).
- Floor planes take no pointer events; nodes do, and while a floor is
  focused only its nodes take clicks, so a plane stacked above never
  swallows a click. The context floors are then `inert`: out of the tab order
  and the accessibility tree too, so no input reaches a node the mouse cannot.
- The stage is square (min 28rem, max 85vh) and the root is a size container:
  below 56rem the rail and the aside move under the stage. A focused floor is
  framed on its own, filling the stage's width.
- Opacity is per element (D7a): `opacity(model, selected, focus, filters)` is
  exported pure, with the tiers in `TIERS`.
- Labels are set with `textContent`, never `innerHTML`.
- Keys: PageUp/PageDown move the focused floor, Escape clears the selection,
  Enter or Space on a focused node selects it, and `+`, `-` and `0` zoom in,
  out and back while a floor is focused.
- Pointer: with no floor focused, a drag orbits. With a floor focused, the
  wheel or a pinch zooms (1 to 8 times) about the pointer, a drag pans
  (`src/zoom.ts`), and labels are placed again at every step. The focused
  view is orthographic, so zooming about the pointer is exact. A drag is never
  also a click, so ending one keeps the selection. Changing the focused floor
  starts from the whole floor again.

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
