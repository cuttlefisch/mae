# ADR-122: The system map's floors view: flat 2D floors, stacked in 2.5D, with documents beside the stack

**Status:** Proposed (design). Nothing here is built. The owner's decisions of 2026-11-28 are recorded in D1, D5a,
D6, D7, D7a and D10.

**Depends on:**
- ADR-121 D16 and its read contract `floor_model/1`, the seam. This ADR reads that contract and never edits ADR-121.
- ADR-119, the web core's graph module, where the view lives.
- ADR-113 Amendment 5, which governs what a reader receives.

## Context

A KB type declared `:MAP: in` (ADR-121 D16) is a system map: its nodes sit on **floors**, one per value of an ordered
facet, such as physical, network, platform and service. Types declared `:MAP: tied` (procedures, guides, installation
instructions, designs, records, and platforms or projects) refer to the map without being part of it. ADR-121 supplies
one read contract for this and leaves the drawing to the graph module.

The owner's direction for the drawing (2026-11-28):
- the layers are flat 2D maps, stacked in 2.5D and moved through like a game's minimap, never a free 3D cloud;
- the projection is isometric, and the reader orbits it;
- documents sit **outside** the stack, with their links reaching in to the components they cover, "so users can see
  what parts of the system those procedures and documentation etc links to";
- the design is grounded and tested on an invented estate, as the KB-type work was.

### Prior art each part rests on

| Part | Rests on |
|---|---|
| Stacked 2D planes as one view among several, judged by tasks | McGee et al., "The State of the Art in Multilayer Network Visualization", *Computer Graphics Forum* 38(6), 2019, for the juxtaposed, superimposed and stacked taxonomy. Feyer et al., "2D, 2.5D, or 3D? An Exploratory Study on Multilayer Network Visualisations in Virtual Reality", *IEEE TVCG* 30(1), 2024: no arrangement wins every task. |
| Floors aligned to one another | Brandes, Dwyer and Schreiber, "Visual understanding of metabolic pathways across organisms using layout in two and a half dimensions", *Journal of Integrative Bioinformatics*, 2004: related 2D layouts stacked and computed together so shared structure lines up. |
| Links between planes, revealed by interaction | Collins and Carpendale, "VisLink: Revealing Relationships Amongst Visualizations", *IEEE TVCG* 13(6), 2007. |
| Live rotation | Ware and Franck, "Evaluating Stereo and Motion Cues for Visualizing Information Nets in Three Dimensions", *ACM TOG* 15(2), 1996: motion helps reading 3D networks. |
| The camera moves, nodes don't; layouts stable under edits | Misue, Eades, Lai and Sugiyama, "Layout Adjustment and the Mental Map", *Journal of Visual Languages and Computing*, 1995. |
| The focused floor read top-down | Li and Giudice, on 2D and 3D maps of multi-level indoor spaces, 2013: top-down 2D maps gave higher accuracy than 3D bird's-eye maps. |
| One floor sharp, its neighbours as context | Furnas, "Generalized fisheye views", CHI 1986. |
| Bundled links | Holten, "Hierarchical Edge Bundles", *IEEE TVCG* 12(5), 2006. |
| Address ranges as space-filling maps | Hilbert-curve address maps: neighbouring addresses stay together, and a /24 is a 16 × 16 square. |

## Decision

### D1. One view among linked views

The stacked view is one view of a map type's model. The 2D views share its **selection**:
- a single floor alone;
- a table;
- the graph module's existing layouts.

The reader moves between them without losing it, since no arrangement wins every task. A keyboard order and the table
view are the accessible fallback, and give the same answers.

### D2. A floor is a flat 2D plane, and a vocabulary value

- **A floor is a value of the map facet,** and each value is a note: an atom of the facet's vocabulary (ADR-121 D4).
  Selecting a floor's label opens that note.
- **The floors' order is the vocabulary's `:ORDER:`,** as `floor_model/1`'s `floors` ships it. The view never picks
  an order.
- **Every node sits on exactly one floor,** at 2D coordinates from that floor's layout. Nothing is placed in free 3D
  space. The third dimension only stacks floors.

### D3. What sits on a floor, and what never does

The view reads each note's **role** (source, atom, molecule, hub) and its **kind** (its type's), which are independent
axes.

**On a floor:**
- **One thing, one node.** A node on a floor is an atom of an in-map kind with an implied floor value. A device with
  several layer roles is several atoms, one per floor, joined by a placement relation.
- **The floor's own hierarchy** is made by the placement relations within the layer (a room holds racks, a VLAN holds
  its subnet). The graph module's existing layouts lay it out.
- **A group atom** (`quantity`) is one node with a count badge, for units nobody models one by one.
- **A modelled set is a region, never a node** (`regions`): a hull around its members, so the same members are never
  drawn twice.

**Never on a floor:**

| Role or kind | Where it appears | Why |
|---|---|---|
| Molecules of a tied type (procedures, guides, designs, records) | The off-stack groups (D6), linked in by the type's `:COVERS:` path | A synthesis about components is not a component. |
| Composed molecules (a procedure made of steps) | One entry off the stack; its steps listed in its inspector | Coverage derives through composition, and `tie_links.via` names the step. |
| Atoms of a tied type (one step, one check) | Under their molecule; alone only when no molecule includes them | They are part of a document, not of the system. |
| Hubs | Never drawn. A stored hub may be offered as a starting selection. | The view is itself a generated hub. |
| Sources | In a node's inspector, behind each fact they back | Provenance is read per fact, not drawn. |
| Aspects (a grant, a backup tier, a certificate) | Overlays on the focused floor (`overlays`) | An aspect attaches to any layer. |
| Proposed nodes (ADR-121 D15) | On their floor, marked proposed, **for editors only**. A reader's model holds none (ADR-113 Amendment 5). | Not yet accepted. |

**Several KBs.** In-map KBs share the floors: two sites' racks are two labelled regions of one floor. Tied KBs form
the off-stack groups. Every cross-KB link resolves under the reader's access, and only `some_hidden` says that
something is missing, with no count and no floor.

### D4. Layout: each floor laid out over the one below

The layout is a **pure, deterministic function**:

`layoutFloors(model: FloorModel, options) -> FloorLayout`

It returns 2D coordinates per node per floor. The contract never ships coordinates, so layout is this view's single
job.

- **Bottom-up, in `:ORDER:`.** A node with `anchors` (its placement links one hop down) is given an anchor: the
  centroid of what it rests on, projected onto its own floor. The floor's layout keeps its hierarchy and honours each
  anchor as a soft constraint. So a VM sits over its host, and a VLAN over its switch.
- **Unanchored nodes** go where their floor's layout puts them, and are **listed** as a model gap ("a VM on no host").
  A floor whose nodes rest on nothing declares `"placement": "none"` (an organisation floor: teams, roles), and
  its nodes are never gaps; the lowest floor's are not either, since nothing is below them.
- **Deterministic:** the same model gives byte-identical coordinates.
- **Stable:** adding one node moves no other node by more than a stated bound, and the bound is a test.
- **Vertical landmarks:** a column that supports several floors (a rack) runs straight up through them.

### D5. Links between floors are revealed, not drawn

- **Nothing between floors is drawn by default.** Selecting a node shows its links between floors: down to what it
  rests on, and up to what rests on it or uses it.
- **The floors those links reach light up in the minimap,** and one key follows a link to its floor.
- **Links are bundled,** so a rack's twenty servers send one strand.
- **A link that breaks the model's binding rules is drawn as a defect.** Two examples: a placement pointing up, or a
  service spanning layers it should not. The map shows the model's defects; it never hides them.
- **Crossing edges (`crossing`)** are fetched on demand through ADR-121 D8, never shipped whole.

### D5a. A component that spans layers is a column (owner's decision)

A service or component realised on several floors (a `realises` chain, one atom per layer role, ADR-121's
model unchanged) is drawn **as one column through those floors**: a disc on each floor it spans, joined
through their axis.

- **The discs are floor geometry,** in each floor's SVG at the atom's coordinates.
- **The column is drawn on the overlay** (D11), camera-facing, between the discs' projected centres: the same
  mechanism as the links between floors. A shape crossing the CSS-transformed planes would be sliced by them
  and flatten under orbit, as a prototype showed.
- **The model is unchanged.** The view derives the column from the chain and never stores one.

### D6. Documents and systems beside the stack; their placement is a strategy (owner's decision)

Tied KBs are drawn **beside** the stack, in the off-stack groups that `tied[].group` (`:MAP_GROUP:`) names, for
example a documents column and a systems column. The view never infers a group.

- **Selecting an entry** draws its `tie_links` from its point beside the stack to each component it covers, on
  whatever floor, and lights those floors up in the minimap.
- **Selecting a component** lists every entry that covers it (`covered_by`), across the tied KBs the reader may read.
- **Only the declared `:COVERS:` path draws.** A body link or passing mention never does.
- **Coverage gaps are visible.** The components on the focused floor that nothing covers can be highlighted: the map's
  answer to "what has no procedure".

**Placement is a strategy, not a constant** (the owner: "architect for this to be something not written in stone").

- **The contract.** A placement strategy is a pure function:

  `placeGroups(groups, derivedFacets, stackGeometry) -> positions`

  It maps the off-stack groups, each entry's derived facet set and the stack's geometry to a position per entry. It
  never touches the floors' layout or the contract.
- **Two strategies ship:**
  - **the fixed column**, the default, at a fixed position relative to the stack so that it turns with the stack;
  - **level with the floors**: each entry beside the floor it mostly covers.
- **More can be added** without touching the floors' layout or the contract.
- **Chosen per view.** The strategy is part of the shared selection (D10).
- **Tested:** each shipped strategy gives deterministic positions, stable under one added entry.

### D7. The camera turns; nodes never move (owner's decision)

- **Isometric by default.** The reader orbits the stack live: yaw freely, and tilt from top-down (0°) to a steep side
  view (about 75°).
- **The camera turns, never a node.** Every node keeps its floor and coordinates at every angle, and the oracle tests
  that.
- **Focus and context.** One floor is in focus, full size and fully labelled. The floors above and below are dimmed,
  unlabelled context that shows outlines and where the selection's links land.
- **The focused floor eases towards top-down while the reader works in it,** and back to the chosen angle when they
  move between floors.
- **Moving between floors:** scroll, PageUp/PageDown, the floor list, or the minimap. The camera glides and keeps the
  point under the reader's eye.
- **Labels** face the camera and keep a minimum size.
- **Presets:** isometric, top-down onto the focused floor, and side view. Yaw snaps to 90° steps when released near
  one.

### D7a. Opacity follows attention, per element (owner's decision)

As the reader moves through the map, elements grow more opaque or more transparent by their relevance. This is
a pure function of the selection, the focused floor and the filters, tested as data. The order, most opaque
first:
1. the selection and everything it is tied to (links, columns, covering entries), opaque on every floor;
2. the focused floor's other elements;
3. the context floors' elements, faded;
4. elements a filter excludes, nearly transparent but never removed, so the layout never shifts.

Opacity is decided **per element, never per floor**: fading a whole floor would fade the selection on it, as
the prototype showed.

### D8. Floor renderers by kind: the address map

A floor draws with the graph module's 2D renderers. A kind may name a specialised floor renderer. The first is the
**address map**:
- each VLAN is a disc over its switch;
- inside each disc, its subnet is a Hilbert map, one cell per address (a /24 is 16 × 16);
- an occupied cell links up to the host that holds it;
- two holders in one cell are drawn as a conflict, and a reserved range is shaded.

A renderer is chosen by kind, never by a KB's name.

### D9. One model, several states

A **plateau** control shows the model at a lifecycle position: planned, active or retiring. It reads the plateau
attributes that `floor_model/1` carries on nodes and edges. "As is" and "to be" are one map at two positions, so a
change can be shown before it is made.

### D10. A shared selection carries the whole picture (owner's decision)

A selection is plain, serialisable data that two people can exchange to see the same picture:
- the KB, type and facet;
- the focused floor;
- the selected nodes;
- the camera (yaw, tilt, zoom, target);
- the placement strategy (D6);
- the plateau position (D9).

It travels in the URL fragment, and every linked view (D1) reads it.

### D11. Rendering: SVG floors under CSS 3D, layout off the main thread

- **Each floor is the existing 2D renderer's SVG,** placed with CSS 3D transforms: a `translateZ` per floor, and one
  camera rotation and perspective on the container. The browser composites it, so there is no 3D engine.
- **Layout runs in a Web Worker.** The layouts are pure, with no DOM, so they move as they are. Layout never blocks
  the page.
- **Level of detail is aggregation, not only culling.** At the whole view everything is in view, so culling alone
  saves nothing.
  - Context floors carry no labels.
  - A rack is one glyph until zoomed into.
  - A subnet's address map is one image per subnet, not one element per address.
- **Links between floors and off-stack links** are drawn on one overlay. Their endpoints are projected through the
  same matrix (`DOMMatrix`), recomputed per camera move, and only for the selection.
- **Text under rotation.** A browser composites 3D-transformed layers as rasters, so text can soften mid-rotation. If
  a real GPU shows it, the focused floor's SVG is redrawn at its scale when the camera comes to rest.
- **WebGL only if a measured case needs it.**

### D12. Access

- **The model is served under the KB's ordinary access check** (`floor_model/1`). A reader of a review-enabled KB gets
  a model derived from published revisions only (ADR-113 Amendment 5).
- **A tied KB or link the reader cannot read** is never listed, and sets `some_hidden`.
- **The view computes nothing a reader could not compute** from what it was served.

## Performance

A gut check of the graph module's stack (headless Chromium without a GPU, so these are main-thread floors and not a
verdict):

| Nodes | Measurement |
|---|---|
| 5,000 | Layout takes 0.3–0.5 s and the floors build in under 0.15 s. Orbiting holds 60 fps, with occasional frames of 24–63 ms. |
| 20,000 | Layout takes 1.6–2.3 s on the main thread. The worst frames are 100–180 ms. |

Layout grows at about N^1.2, which should be profiled before it matters.

The conclusion is the stack in D11: pure TypeScript layouts, SVG and CSS 3D, with no library change.

All of this lives in the **non-gating benchmark job**, never in a gating test:
- layout time, the links drawn per selection, and memory;
- sizes of 2,000, 5,000 and 20,000 nodes from the estate generator;
- runs on real GPUs in Firefox and Chromium, measuring presented frames and text legibility at angles.

## The test estate

The view gets its own invented world, built the way ADR-121's test KB is: hand-written files, an oracle beside them,
and a generator for scale. Every name is invented, and every address is in an RFC 5737 documentation range
(192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24).

### The estate (about 150 nodes)

The estate is a company with two sites, in several KBs:
- **In-map:**
  - two sites (rooms, racks, power);
  - hardware (servers, switches, a firewall pair, out-of-band controllers, and one group atom);
  - network (six VLANs, with subnets and assigned addresses);
  - platform (hypervisors, about twenty VMs, a container host, and a cluster as a region);
  - services (DNS, directory, object storage, a web application and its database, monitoring).
- **Tied:**
  - runbooks (procedures composed of step atoms);
  - designs (two design molecules and an installation guide).
- **A restricted in-map KB** the test reader cannot read: it holds the out-of-band network and one host that a
  readable VM rests on.

### Seeded cases, each with a near miss that must stay silent

| Case | The seed | The near miss |
|---|---|---|
| A placement pointing up | a server hosted on a VM | a VM hosted on a hypervisor |
| A service spanning two layers | an application calling the physical floor directly | an application using DNS |
| An unanchored node | a VM resting on nothing | a VM resting on a host in the restricted KB (anchored, and `some_hidden`) |
| An address conflict | two hosts on one address | two addresses on one host |
| A passing mention | a design mentioning a host in its body | the same design covering it by the declared relation |
| Coverage through composition | a procedure whose steps cover three components | a procedure with direct covers and no steps |
| Members drawn twice | a cluster also listed as a node | a cluster as a region only |
| A proposed node | a proposed VM | an accepted VM with a proposed property |

### The oracle

- `floor_model.json` for the estate, under the test reader's access, from ADR-121's golden fixtures.
- **Layout properties as tests, not pictures:**
  - determinism (byte-identical coordinates);
  - alignment (each anchored node within a stated offset of its anchor);
  - stability (one added VM moves nothing else beyond the bound);
  - rotation (2D coordinates identical at every camera angle);
  - access (nothing from the restricted KB appears, and `some_hidden` is true);
  - each placement strategy's positions (deterministic, stable under one added entry);
  - opacity (for a given selection, focus and filters, each element's tier is as D7a orders it, and the
    selection is opaque on every floor).
- **Tasks with known answers** (ADR-121 D13):
  - which VMs stop if this rack loses power;
  - is any address used twice;
  - which procedures cover this database;
  - what on the network floor has no procedure;
  - what changes when the planned firewall goes live.

### The generator

A seeded, deterministic script, whose parameters are sites, racks per site, servers per rack, VMs per host, VLANs
and procedures. It writes the same estate shape at 150 to 20,000 nodes. It feeds the benchmark job and the stability
tests at size. It never gates: only the hand-written estate's oracle gates.

## Phases (each starts with a test that fails)

- **F0.** The estate, its oracle and the generator, with `floor_model/1` (ADR-121's own phase).
- **F1.** `layoutFloors`: per-floor layouts, anchors, unanchored listing, determinism and the stability bound, in a
  Web Worker.
- **F2.** The stacked view:
  - floors under CSS 3D;
  - the camera (D7), focus and context, and the minimap;
  - the shared selection (D10) and the linked 2D views (D1), with the table as the accessible fallback.
- **F3.** Links between floors (D5), spanning columns (D5a), per-element opacity (D7a), and the off-stack groups with
  both shipped placement strategies (D6), including the coverage-gap highlight.
- **F4.** The address-map floor renderer (D8) and the plateau control (D9).
- **F5.** The benchmark job on real GPUs, and re-rasterizing at rest if text blurs.

## Consequences

- **What's settled.** The seam is ADR-121's `floor_model/1`, and this view adds nothing to it. When the view needs
  data the contract lacks, it asks for it there, as the anchors, regions and counts were asked for.
- **What the view must keep.** Every view behaviour stays a pure function of the model, the options and the
  selection, which keeps it testable as data.
- **What's left open.** Whether a service offered to people is a map node or a tied node stays with ADR-121's
  structure experiment. The view draws both.

## Rejected

- **A free 3D node cloud.** The owner ruled it out, and the evidence favours stacked 2D planes for reading structure.
- **A 3D engine (WebGL) up front.** No measured case needs it yet. SVG under CSS 3D held 60 fps at the sizes
  measured.
- **Drawing every link between floors.** It is unreadable at the estate's size. Links are revealed by selection
  instead.
- **A fixed position for the off-stack groups.** That would be a constant where the owner asked for a strategy.
- **Inferring placement, groups or regions from content.** Only declarations place, as in ADR-121 D16.

## Amendment 1 (2026-11-29): solid floors, three layouts, an orthographic camera, WebGL

The owner looked at the first build on the live map and at prototypes of the same map. Four of his findings
overturn D2, D4, D7 and D11. Grids flattened the structure. Flat discs vanished when seen edge-on. The scale
changed while orbiting. The focused floor did not read as a graph. Everything else stands: D1, D3, D5, D5a,
D6, D7a, D9, D10 and D12.

- **A1. Solids and slabs (replaces D2's "flat plane").**
  - A floor is a round slab with thickness and a rim.
  - A node is a lit solid standing on it. The solid's shape tells its broad kind:
    - cylinder: a service or data store;
    - hexagonal prism: a component;
    - box: a machine;
    - tall rack: network or physical gear;
    - sphere: a person, role or team (a team drawn larger);
    - pyramid: a site.
    An unknown kind is a component.
  - Colour never tells kind. Colour tells role (A5). A legend names the shapes.
- **A2. Three layouts per floor (replaces D4's single layout).** Each floor's nodes are grouped by their anchor
  parent (what they rest on), or by kind when they rest on nothing.
  - **Cuerdas** (chords): one ring, with groups as arcs and same-floor links as chords. It is the default.
  - **Anillos** (rings): a sunburst, with the groups as an inner band and the nodes on the outer ring.
  - **Globos** (bubbles): one packed bubble per group.

  Each layout is a pure function. It is deterministic, and stable: one added node moves nothing on another floor,
  and moves nodes on its own floor by no more than a bound its tests state. The reader switches layouts; the
  choice is kept per browser, and the selection and camera survive a switch. D4's soft anchoring is now the
  grouping by anchor parent.
- **A3. An orthographic camera (replaces D7's perspective).**
  - The scale is fitted once to the stack's bounding sphere. Orbiting never changes it; only the reader's zoom
    does. D7's angles, presets and "the camera turns, never a node" stand.
  - Labels are DOM, at a constant screen size, projected through the camera. They are placed by one grid pass
    and shown only where they do not collide.
  - Hit targets are DOM: one button per visible node.
  - With `prefers-reduced-motion`, nothing tweens.
- **A4. WebGL through one renderer interface (replaces D11's "no 3D engine").** D11's own escape clause is met:
  solids, slabs and an orthographic camera are the measured case. The renderer sits behind one interface
  (`Renderer`), so the engine can change without touching layouts, selection or the overlay.
  - Route A, three.js, is what ships. Measured: 137 KB gzip tree-shaken. It contains no eval, `new Function`,
    innerHTML, worker, blob or fetch, and it ran under the site's CSP with Trusted Types and no violation.
  - Route B, our own WebGL2, stays the replacement if size or ownership calls for it.
  - Without WebGL, `mount` throws `FloorsWebGLUnavailable`, and the host mounts the 2D view.
  - D11's Web Worker is dropped: the layouts are linear-time, and the 1,500-node bench is the tripwire.
- **A5. The selection lights only its own links.**
  - With a selection, only its links are drawn, in the accent:
    - same-floor links as curves on the slab;
    - links between floors as stairs.
    Everything untied fades. A document's tied elements carry a mark and their label. At rest, only same-floor
    links are drawn, faint.
  - Roles, not kinds, give colour: selected (the accent), tied (a second hue), rest (one ink), faded, and
    filtered. The paint is a pure function of the model, the selection, the focus and the filters, tested
    as data.
- **A6. The focused floor is the graph view.** Focusing a floor opens quartz-chord-graph's host-neutral `mount()`
  on that floor's nodes and links, in the matching layout. The host passes that `mount()` in as `focusGraph`, so
  this module carries no copy of the package; the types are declared structurally, so neither package depends on
  the other. Without it, a focused floor is shown in the stack only. Its labels, hover, search, zoom, keyboard and «Estás
  aquí» marker come with it, and its selection is the shared one.
- **A7. «Estás aquí».** When the view opens from a page, or with a node in the shared selection, that element
  carries the pin: a ring on its solid and a label, «Estás aquí» plus its title. The label is placed beside the
  element, or else in the nearest free space with a leader line. It never covers a solid, a name or a control,
  and it is re-placed when the camera settles. A switch shows or hides the pin; the choice is kept per browser,
  and the host may own the button.

**Consequences.**
- The module's first runtime dependency, three.js 0.170.0, MIT, is bundled and pinned in a committed `dist/`.
  CI checks that the committed `dist/` equals a rebuild.
- Labels and hit targets stay DOM, so contrast, overlap and keyboard tests keep working on text.
- The 1,500-node bench runs in the non-gating performance job.

## Amendment 2 (2026-12-04): one grouped layout, sized slabs, containment as regions, labels in the scene, standard navigation

The owner looked at Amendment 1's build on the real map. His findings:
- the floor list beside the scene should be labels in the scene;
- chords and rings are not useful, and grouping is;
- the groups must follow real containment, from the physical estate up through hosts and VMs;
- a room and its racks were drawn side by side with a line between them, which misreads what the map is for;
- slabs should differ in size with their contents;
- navigation should be the standard 3D mapping;
- links should always be visible, as in the 2D graph views, with the selection's links in colour.

This amendment overturns A1's round slab, A2's three layouts, A5's "only the selection's links", and D7's
preset-only camera. Everything else stands. ADR-121 Amendment 1 adds the inventory this view draws (port
tables, `port_links`) and makes containment placement.

- **B1. Layer labels in the scene.**
  - Each slab's name is drawn beside its slab: a DOM label at a constant screen size, anchored to the slab's
    left rim as projected.
  - It is a button; click or Enter focuses that floor.
  - It never covers the slab's contents. It is placed first in the label pass, at the highest priority, and
    moves along the rim before it would collide.
  - There is no floor list beside the scene, in either `controls` mode.
- **B2. One layout: grouped (replaces A2).** Chords and rings are removed from the code, the API, the UI and
  the docs, together with the layout switch and its stored choice.
- **B3. Containment is drawn as regions, never as links.**
  - On each floor, a node's group is its placement parent from `anchors`.
    - **Parent on the same floor:** the node is drawn inside its parent. A node that contains others is a
      region: an outline with its label, selectable by that label. A node that contains nothing is a solid.
      This holds at every depth: site › area › room › rack › device.
    - **Parent on a lower floor:** the node sits in a group named after that parent, which repeats the
      parent's containment path (room › rack). So a floor's groups mirror where things physically are. A
      switch is grouped by its rack inside its room, a VM by its hypervisor, and a service by its VM inside
      the VM's host.
    - **No parent:** the node goes in an "unplaced" group by kind.
    - **Two parents, or a cycle:** the node goes in "unplaced" and is named there.
  - **A same-floor placement edge is never drawn as a link.** Neither is any other link whose two ends are a
    region and something inside it, at any depth: the region already says it.
  - **A placement edge between floors** (a switch to its rack) is drawn as a link between floors, like any
    other. The group path on the upper floor names the same place.
  - Nothing is inferred from content (ADR-121 D16).
- **B4. Slabs sized by their contents (replaces A1's round slab).**
  - A slab is a rounded rectangle. Its width and depth are its packed regions' extent plus a margin,
    independently, so slabs differ.
  - Packing is nested rectangles (owner's decision): a region's leaves (the VMs on a host, the devices in a
    rack, the desks in a room) sit in a regular grid, in aligned rows and columns at an even pitch, never
    scattered in a circle. Sibling regions are packed in shelves. Both use one stable order: declared order,
    else label, else id, never size. A new leaf is appended to its grid without moving the others.
  - Properties, tested as data:
    - every child lies inside its parent;
    - siblings never overlap;
    - the result is deterministic;
    - adding one node moves nothing on another floor. On its own floor it moves only the regions after its
      own in shelf order, by at most that region's growth.
- **B5. Inventory tied to where it is.**
  - Selecting a node with ports colours its `port_links`, to each peer's solid, across floors. The inspector
    lists its ports, with each peer and peer port as links. In host mode, the host's panel lists them from
    `model.ports`.
  - Selecting a VLAN or a subnet colours the devices whose ports name it.
  - Ports are not drawn on the solids.
- **B6. Standard 3D navigation (extends D7).** The camera gains a pan target. One pure reducer,
  `step(camera, gesture, view) → camera`, does the work, with clamps on tilt (top-down to side-on) and zoom.
  The mapping is three.js OrbitControls':
  - **Mouse:**
    - left-drag orbits;
    - right-drag, Shift+left-drag and Ctrl+left-drag pan;
    - the wheel zooms toward the pointer, so the world point under the cursor stays put;
    - middle-drag zooms.
  - **Touch:** one finger orbits; two fingers pinch to zoom and drag to pan.
  - **Double-click** on a node or region centres on it.
  - **Keyboard,** only while the canvas has focus: arrows orbit, Shift+arrows pan, +/− zoom, Home resets.
  - **A drag never selects.** The 4 px movement threshold stays.
  - **One click selects.** With A selected, one click on B selects B, with one `onSelect(B)` and no
    `onSelect(null)` before it. Every drawn node keeps its hit target whatever the selection; Amendment 1's
    build hid untied nodes' targets, so the first click fell through to the canvas and cleared. A click on
    empty space clears, and a click on the selected node clears it.
  - **Reset view** is a visible control.
  - With `prefers-reduced-motion`, there is no inertia and no tween.
- **B7. Links are always drawn (replaces A5's link rule).**
  - Every link is drawn at rest, translucent, as in the 2D graph views: same-floor links, links between
    floors, and `port_links`. Nothing hides them, and there is no switch to.
  - A selected element's links are drawn opaque, in the theme's accent, as the 2D graph highlights a
    neighbourhood. The other links stay translucent and are not faded further.
  - Colours come from theme variables. A coloured link has at least 3:1 contrast against the slab in both
    themes (non-text contrast, WCAG 1.4.11). A translucent link is decoration.
  - Containment is never a link (B3).
- **B8. A tighter design.**
  - The label pass places labels by priority (layer labels, then the selection, regions, nodes) and shows
    them only where they do not collide.
  - A label is cut by its measured width at its placed size, never by a character count. The full name goes
    in its accessible name and tooltip.
  - Rims are quiet and spacing is even. The themes and their contrast tests are unchanged.

**The module's API.**

| Item | Change |
|---|---|
| `LayoutName`, `LAYOUTS`, `DEFAULT_LAYOUT` | removed |
| `StackOptions.layout`, `onLayout`, `StackHandle.setLayout` | removed |
| `StackCamera` | `{yaw, tilt, zoom, target: [x, y, z]}`; `target` defaults to the stack's centre |
| `StackOptions.camera`, `onCamera` | the opening camera, and a callback when a gesture settles. A plain JSON object both ways; a stored camera is clamped on the way in, so a stale or edited one never breaks the view |
| `StackHandle.setCamera` | also takes `target`, clamped the same way |
| `StackHandle.centreOn(id)` | new: what double-click does |
| `groupTree(model)` | new, pure, no WebGL: per floor, the nested regions (id, label, path, members) and the unplaced and ambiguous lists. A host's phone list and no-WebGL fallback render the same tree as text |
| `parseModel` | types `ports`, `port_links`, `port_conflicts`; absent means none |
| `onSelect(id)` | also fires for a region, with its node id |
| `here: null`, `showHere(false)` | nothing pin-related is drawn |
| keyboard | the canvas has an accessible name and a short keyboard hint, from `locale` (en, es) or a `strings` option |
| `controls: "own"` | draws Reset view and the pin toggle; no layout switch and no floor list |
| `controls: "host"` | the layer labels are still drawn: they are the view, not a control |

**Tests.** None of this is high-risk under the owner's testing rule (no stored data, auth, crypto, sync or live
host), so there are no hand-declared mutants. Logic lives in pure functions with unit and property tests:
- the group tree: rack-or-room placement, instances under their service's region, unplaced, two parents,
  a cycle;
- the containment rule on the fictional estate: no drawn link joins a region and anything inside it, at any
  depth;
- the packing, against B4's four properties, and the slab extents. A region's leaves share row and column
  coordinates at an equal pitch, in the stable order, and a new leaf moves none of the others;
- the selection: A selected, one click on B selects B with one `onSelect(B)`; empty space clears; the
  selected node clears;
- the camera reducer: each gesture, the clamps, zoom toward the pointer keeping the world point, the drag
  threshold, and the JSON round trip with hostile stored values (NaN, a huge zoom, a tilt past side-on);
- the link paint: with no selection, every drawn link is translucent; with a selection, exactly its links
  are coloured and the rest keep the translucent style; both colours come from theme variables, and the
  coloured one meets 3:1 against the slab in both themes;
- the label pass: priorities and cutting by measured width;
- in Rust: the port derivation (ADR-121 Amendment 1, E3) and `max_model_ports`.

A few named browser tests:
- left-drag orbits, right-drag pans, the wheel zooms;
- a drag does not select, and a click does; with one node selected, one click on another selects it;
- the layer labels sit beside their slabs and focus a floor on click;
- there is no floor list.

## Amendment 3 (2026-12-04): racks drawn as elevations

The owner asked for the lab inventory's racks to show their contents row by row. ADR-121 Amendment 2 (E6)
adds the positions to the model; this amendment draws them. Everything else in Amendment 2 stands. The grid
stays for every other region.

- **B9. A rack the model gives a height is an elevation.**
  - **One column**, at the top of the rack's region or group, two leaf pitches wide, one `U_PITCH` deep per
    U, with the top U at the back. Its depth comes from the rack's height alone, so filling a free U moves
    nothing.
  - **Every U is in exactly one row, top-down:**
    - *item*: a block as deep as its span, one block per span, all selecting the same id;
    - *shelf*: the items on one shelf span, side by side in its row;
    - *ghost*: held by an item on another floor, drawn as a faint plate. So a gap always means a free U, on
      the rack's own floor and in an upper floor's group named after the rack;
    - *conflict*: held by an item in one of the rack's conflicts (or by two holders the model failed to
      list), drawn as a plate in `--floors-conflict`. That colour is never the accent, which means the
      selection, and keeps 3:1 against the slab in both themes;
    - *free*: nothing drawn.
  - **Under the column,** as a leaf grid in the tree's order: the items in a conflict (drawn at no U, their
    hit targets naming the contested Us), then the bare shelf, the free-standing, and the unstated (with
    the unreadable). An item whose span is past the top holds no U and is listed unstated, never half drawn.
  - **Clearance:** the column starts half a leaf pitch under the rack's label, so an item in the top U stands
    as far below the label as a grid's first leaf. The label's button then never covers that item's target.
  - **Hit targets:** a rack item's target is its top block on screen, a 1 px button stretched by a CSS
    matrix onto the parallelogram its mid-height section projects to. The camera is orthographic, so
    two items' targets never overlap. Fixed round targets did overlap: a click on one item selected
    its neighbour. A target thinner than 4 px on screen takes no pointer events, because both engines
    hit-test about a pixel off there (measured). It keeps keyboard focus, and zooming in makes it
    clickable. Its state is a fill, since a transformed ring would be stretched.
  - **Zooming to a rack:** while any of a rack's items is too thin to click, its label says what
    double-click does (title and `aria-description`, `StackStrings.showDevices`). Double-clicking
    the label, or `centreOn(rack)`, centres on the rack and zooms in, capped at the maximum, until
    the thinnest item is clickable, since screen size is linear in zoom. It never zooms out. A
    single click still selects the rack. `thinIn(rack)` tells a host when to offer the same thing as
    a visible control, which is easier to find than a tooltip.
  - **`groupTree`** carries the elevation on the rack's region or group: `units`, `rows` (top-down, `u` as
    `[low, high]` numbers, ghosts with their floors), `conflicts`, `conflicted`, `shelf`, `freeStanding`,
    `unstated` and the model's `errors`. It holds numbers and never formatted labels, so a host's phone
    list renders the same rows and localises them.

**The module's API.**

| Item | Change |
|---|---|
| `TreeRegion.elevation` | new, optional: the rack's rows and lists (`RackElevation`) |
| `elevationOf`, `belowColumn` | new, pure |
| `formatU` | new: a span as the view labels it, top U first (`U5–4`) |
| `parseModel` | types `position`, `elevation`, `position_conflicts`, `position_errors`; refuses unsorted or overlapping spans, a shelf on two spans, an unknown mount and a height outside 1–100 |
| theme | `--floors-conflict` (`THEME_VARS.conflict`) |
| `StackStrings.conflict` | new: said of an item in a conflict, before its Us |
| `StackHandle.thinIn(rack)` | new: whether any of a rack's items is too thin to click at the current camera |
| `centreOn(rack)` | now also zooms in until the rack's items are clickable |
| `MIN_BLOCK_HIT`, `StackStrings.showDevices` | new |
| `ties` | now also exported from the solid view's entry, so a host lists a selection's ties as the view lights them |

**Tests.** Not high-risk under the owner's testing rule, so there are no hand-declared mutants.
- Pure: the rows on a hand-written rack, with every kind of row and list; an upper floor's ghosts; two
  holders the model names in no conflict; a span past the top. On the inventory estate: rack L4's overlap
  and four-U set, rack S1's ghosts, the shared shelf, a 24U rack. A seeded property over random racks holds
  every U once, top-down, each member once, and a gap only where nothing is.
- Packing: the column's depth, each block's depth and order, the shelf side by side, marks for ghosts and
  conflicts, the top-U clearance, and that filling a free U moves nothing.
- In Rust: the grammar with hostile input, conflicts across floors, shared shelves, every error reason,
  and that a hidden item is never named.
- Browser, in both engines: rack S1's items read top-down at Home, and the conflict is named. At 1200
  px and 1900 px, and zoomed in on rack S1, a click at any clickable node's target lands on that
  node. Each of the two fixes below, reverted, fails this check.

**Labels and targets (B8, corrected with B9).** Each label is measured in the font it is drawn in.
Region and layer labels are bold, and measuring them at the regular weight cut them too little. A
test holds `LABEL_FONTS` to floors3d.css. A region's label is a button, so the label pass also keeps
it off every node's hit target unless it is the selection. Before this, a region label could take
the click meant for the element under it.

## Amendment 4 (2026-12-04, decided by the owner): drawing the inventory at full granularity

**Status: decided (design), 2026-12-04; B10–B12 built, and B13's instrument (2026-12-05), whose check has
not yet run.** This amendment draws ADR-121
Amendment 3. The evidence is
`docs/research/121-inventory-model-prior-art.md` §4. In short:
- overview first, then details on demand (Shneiderman);
- semantic zoom (Pad, Pad++);
- hierarchical aggregation (Elmqvist and Fekete);
- matrices beat node-link on dense graphs except for path finding (Ghoniem et al.);
- network tools steer users from a global map to per-device and per-group maps (LibreNMS).

No study tests stacked 2.5D views at hundreds of items per plane. The largest stimulus found had 30 per
layer (Feyer et al.), so B13 is a test this design owes.

- **B10. Ports never sit on a floor.**
  - A floor draws one node per device, logical switch, VLAN, subnet, host, VM and service (D3).
  - The links between two devices are drawn as one link, with a count when several ports join them: a LAG
    of two is one link marked ×2. They are revealed on selection (D5).
  - A logical link (ADR-121 E7) is drawn dashed, and never as a cable.
  - A stack (E8) is one node on its data-link floor, anchored over its members' centroid. D4's anchor
    extends from placement to `member-of`. On the physical floor it is a region over its members.
- **B11. A region too small on screen collapses to a count.**
  - Rooms, racks, clusters and a host's VMs follow the rule #1163 applies to a rack: when the region's
    members would be drawn too small to read or click, the region draws one node with a count.
  - Opening it, or zooming until it fits, shows the members. This is semantic zoom per region, never a
    filter: a collapsed region's members still light up when selected elsewhere.
- **B12. A device zoom draws a faceplate.**
  - Double-clicking a device, or `centreOn` on it, opens its faceplate: a grid per member or module, laid
    out from the model's `row` and `col` (E9), and otherwise from the port names' numbering.
  - **Each port is a cell coloured by its state:**
    - confirmed by both sides;
    - stated by one side;
    - from the model only;
    - in conflict;
    - disabled;
    - empty.
  - Selecting a cell lights its peer and the one path through it: VM NIC, then bridge, then uplink, then
    switch port, then panel position. A path is drawn only when asked for, never as a standing web.
  - The inspector shows the port table as written, with the model's rows marked, and each row's source and
    status. The table view (D1) lists every port of a selection, as the accessible form.
- **B13. A usability check at full granularity, before the thresholds are fixed.**
  - The estate generator builds a map with hundreds of nodes per floor.
  - A stated task (find a VM's uplink port; find what is on a panel position) is run on it, with a stated
    success rate.
  - It runs in the form of ADR-121 D13, and is not a timing budget in a gating suite.
  - B11's collapse is by on-screen size (decided). Its threshold is fixed from this check's result.

### Amendment 4: as built (B10)

- **The parse.** `parseModel` reads ADR-121 Amendment 3's inventory fields. These are: a node's `use` and
  `source`; a row's interface type, status, source, member, module, combo, panel position, `filled` and
  `model_source`; a link's kind and sources; a conflict's reason; and `members`, `modules`, `panels`,
  `address_conflicts`, `sources` (each with its evidence) and `inventory_errors`. It refuses a reference to a node or source the document does not hold. A document
  from before the amendment reads as empty inventory.
- **Links.** All the links between two nodes are drawn as one link. `DrawnLink.ports` counts the port
  links it stands for. At two or more, a `×N` label is drawn at its middle while both ends are visible.
  The label has the lowest priority, so it yields to every name. A link is drawn dashed
  (`DrawnLink.logical`, every other curve segment, in the same batch) only when every port link it
  stands for is logical: one typed or cabled link between the pair makes it solid.
- **Stacks.** The producer anchors a stack on its members, and that anchor is membership, never
  placement. A stack is drawn as a region over its members when every member is on its floor and they
  share one place. The stack then takes that place. A link to the stack ends at its rectangle's centre,
  over its members, and its `stacks` links count as containment, so they are not drawn.

  The stack is not drawn as a region if:
  - its members are split between places;
  - a member is on another floor;
  - a member is listed by two stacks;
  - the members sit in a rack with a stated height, since their U blocks come first;
  - the stack is placed somewhere other than its members.

  In those cases each member stays where its own placement puts it, the stack stays where its own
  placement puts it, and its links to its members are drawn. The 2D layout places a node anchored on its
  own floor after the rest, so a stack sits over its members' centroid whatever its id. **Not built:**
  a region on the physical floor over members that sit on another floor than the stack. The test estate
  has none, and it waits for one.
- **Inspector helpers.**
  - `inspectPorts(model, id)` returns a node's rows as written. Each row carries its links and the
    conflicts that name it, at the row itself or in a claim on it. Each row also carries its own source
    and, for the cells it took from its model, the model's source.
  - `inspectPorts` also returns the unused rows: cabled or untyped rows with no peer, no link and no
    conflict, which an inspector folds into one line. It returns the node's modules and a stack's
    members too.
  - `linksBetween(model, a, b)` lists the port links that one drawn `×N` link stands for.

**Also built in the same change: Home framing and floor labels, from a host's report.**

These apply Amendment 2 (B2, B6).

- **Home frames the stack.** Home is still the ISO angles. Its zoom and target now fit the slabs' projected
  corners to the canvas: as large as fits, and centred. The fit leaves a margin and the floor labels' room
  at the left.
  - A3 still holds. The base scale is the sphere fit, and Home's zoom is an ordinary zoom on top of it, which
    orbiting never changes.
  - Until the reader or the host moves the camera, a resize frames Home again.
  - Before, Home was zoom 1, aimed at the sphere's centre. That left a flat stack small and low, with the top
    floor's label at 31% of the stage's height.
- **A floor's label stands clear of every slab.** It stays on the row of its own slab's leftmost corner and
  stands left of every floor's outline on that row, not only its own. A lower, wider floor reaches out under
  an upper floor's corner, so a label placed beside its own slab alone sat on that lower floor's contents.
  - When the canvas leaves no room on the left, the label stands inside its own slab's rim and says so
    (`data-side`).

### Amendment 4, continued: as built (B11)

- **What collapses.** A region collapses when a click at one of its leaves' targets could land on another.
  The view then draws the region's outline and one chip at its centre, reading "Label · N", where N counts
  what the region hides on its floor: leaves and the regions inside it. Only the outermost collapsed region
  is drawn.
  - **The provisional threshold.** Two targets are told apart when their centres are at least half a target
    (`HIT/2`) plus one pixel apart on one screen axis. The pixel is room for a browser snapping a box to whole
    pixels when it hit-tests: Chromium sent a click 0.58 px outside a target's box to that target. This is
    the browser test's invariant, that a click at any visible target's centre lands on it, kept as the view
    zooms out. B13 fixes the threshold.
  - **Within a grid,** the threshold is checked on the neighbours a grid has: none for one leaf, those across
    for one row, and across, down and both diagonals past that. With the orthographic camera this depends on
    the camera and the grid's size only.
  - **Across grids,** two leaves still drawn on one floor that are that close collapse the innermost region
    of each, until none are. A region's only leaf has no neighbour in its grid, yet it stands only a header's
    width from the next region's leaves. The browser test found two such pairs covering each other. Another
    floor's target may be in front, by design, so floors are not compared.
  - **A region holding a collapsed region** stays open while that region's rectangle can hold a whole target
    on screen. Otherwise it collapses too.
  - **A rack given a height** keeps B9's rule (#1163) and never collapses. A region holding a rack too small
    to hold a target collapses round it.
  - **An unplaced bucket collapses like a region.** It names a kind, not a place, but its leaves are packed
    the same way and would overlap the same way. Its label is text, so while it is collapsed a chip button
    takes the label's place. One element stands for a region at a time, and a host re-finds it by its floor
    and region.
  - At a 1200 px Home on the test estate nothing collapses. Zooming out only ever hides more, and a property
    test over random models holds both rules.
- **Semantic zoom, never a filter.**
  - The model, the selection and the paint's roles are unchanged.
  - A hidden element's state attributes stay current while it is hidden: `data-selected`, `data-tied` and
    `data-highlighted` on a node, and `data-selected` on a region label. Only drawing is skipped. Hosts read
    these attributes, and a host found a node hidden in a chip still marked selected after the selection had
    moved on.
  - A link to a hidden node ends at its region's centre. A link inside one region is not drawn. Links that
    now join the same two ends merge as a pair does: ports add, it is dashed only if every link is logical,
    and it is selected if any link is.
  - The `×N` counts are rebuilt from the links drawn.
  - A chip is lit by the strongest of "selected" and "tied" among what it hides (`data-lit`), with a ring as
    well as a hue. A lit chip on an unfocused floor still shows.
  - A chip outranks an open region's name in the label pass, and yields to the selection and the layer labels.
    A chip that hides the selection is forced like the selection. A chip that hides something tied outranks
    every other chip, since it may be the only sign of the tie: a host found a tie line ending on a bare slab
    after the pass dropped such a chip for colliding with a plain one. A lit chip can still be dropped where
    it would cover a node's hit target or a forced label, or where it lies off screen.
- **Opening.**
  - Double-clicking a chip, or a keyboard press on a bucket's chip, centres the region where it stands. It
    then zooms in by steps of 1.25 until the region opens, so the first zoom that opens it is the one used.
  - A group's chip opens where the group stands. Its parent, which names it, stands on another floor.
  - `centreOn(id)` on an element hidden in a region, or on a region's own node, zooms until it shows, as
    well as B9's rack zoom.
  - `collapsed(id)` tells a host whether an element is drawn as, or hidden in, a collapsed region. Only a
    region's own node counts: a group's parent is drawn elsewhere, and a bucket's id is a kind.
  - The hint is a new string, `showMembers`.
- **Not covered.** A chip the label pass drops, because it collides, is not drawn (a lit one is ranked above
  the rest, as above). Its region's outline still
  is, and zooming in opens it. How often that happens at full granularity is for B13.

### Amendment 4, continued: as built (B12)

- **Where it shows.** Double-clicking a device, `centreOn(id)` on it, or the handle's `faceplate(id)` opens
  its faceplate. This works for any node with a port table; anything else closes it.
  - **`faceplate: "own"`** (the default): the view draws it in a panel beside the stage, before the focused
    floor's graph. The panel has a title and a close button. Escape closes it before it clears the
    selection, and focus left in the panel goes back to the canvas.
  - **`faceplate: "host"`**: the view draws nothing. The host draws the faceplate with the exported
    `renderFaceplate(el, model, id, {locale, strings, onPick})`, which builds the same cells as the panel.
  - **`onFaceplate(id | null)`** fires in both modes.
  - The pure readings `faceplate(model, id)` and `portPath(model, node, port)` are exported for a host that
    draws its own.
- **Grids.** One grid per stack member (E8), in member order, then per module (E9), in the modules table's
  order with unknown modules after, then the chassis.
  - A row with a cable type, or with no type and no parent, is a cell.
  - A logical row (a LAG, a bridge, a subinterface, a VM's NIC) goes in a strip below the grids, never on
    a grid.
- **Layout.** The model's `row` and `col` are used when every cell of a grid has both.
  - Otherwise, each family of two or more numbered ports is a band of rows of 12, with the number as its
    place and gaps kept. A family is the name without its last number (`ge-`, `sfp-`), and a family
    numbered from 0 starts at the first place. Bands keep `ge-24` and `sfp-1` apart.
  - A lone or unnumbered port, or one whose place is taken, follows in table order.
  - Twelve is a default, not a measurement; B13 may revise it.
- **State.** A cell takes the first state that holds:
  1. in conflict;
  2. disabled;
  3. confirmed (two distinct sides in `stated_by`);
  4. stated (a link, a peer, or in use);
  5. from the model only;
  6. empty.

  Each state has a distinct mark as well as a colour (WCAG 1.4.1); empty has none. A cell's accessible
  name is "port, state", and the panel carries a key. A test checks every combination of the six facts.
  The state colour is drawn on the border, which needs 3:1 (WCAG 1.4.11). The mark is a text glyph, which
  needs 4.5:1, and no state colour reaches that on every host palette, so the mark takes
  `--faceplate-mark`. That variable defaults to the text colour. No text sits on the disabled hatch: the
  mark and the port number have a solid backing. The browser suite measures all three, in both modes.
- **Keyboard.** Each grid, and the strip, is one tab stop.
  - The arrow keys move within it: Down and Up go to the nearest cell on the next or previous row.
  - Home and End go to its ends.
  - Enter or Space picks a cell, and a picked cell becomes its group's tab stop.
  - Focus is drawn with an outline.
  - Cells take the same box reset as the view's controls, so a host's `button` rule cannot resize them.
    The browser suite checks this with a hostile rule.
- **The path through a port** follows only what is stated: a row's parent, a LAG's members, and the
  model's connections. A connection through a panel puts the panel position between its two ends.
  - From the port, each next step is the one way up (to a parent, or from a LAG member to its LAG), else
    the only way on. A VM's NIC therefore reaches the uplink through a bridge that other VMs share, and a
    fork anywhere else ends the path.
  - At the start, a port with more than two ways out takes its ways up, then a lone connection or a lone
    way down.
  - A LAG's loop is walked once.
  - Picking a cell lists the path and marks this device's other ports on it. In the own panel it also lights
    the path's nodes in the view. That lighting is kept apart from the host's `highlight()`, so clearing one
    leaves the other. Picking the cell again, or closing the panel, clears it.
- **Nothing is inferred.** A VM's NIC joins its bridge only when one of the two rows states the connection
  (`vm:db-1` does). A VM NIC with no peer gives a path of the NIC alone (`vm:c-1`, whose host is unknown).
  Guessing the bridge from `hosted_on` plus a shared subnet could pick the wrong one on a host with two
  bridges in a subnet. The producer should report the gap instead: #1173.
- **A host opens one region by its floor and key** (an element's `data-floor` and `data-region`), without
  knowing the view's DOM.
  - `openRegion(floor, region)` does what double-click on that region's label or chip does. A group opens
    where it stands, which `centreOn(id)` cannot do, since it centres the id's own node.
  - `regionFolded(floor, region)` says whether that region is a chip (`"self"`, a group's or a bucket's
    included), hidden inside a collapsed region (`"inside"`), or open (false).
  - The host's rail needed both for a rack whose only visible copy was its group's chip.
- **Shift+Enter does what double-click does** on any element in the view: a node, a region's label, or a
  chip (WCAG 2.1.1). Before this, double-click had no keyboard form, so a keyboard reader could not open a
  collapsed region (B11), show a rack's devices (B9) or open a faceplate. Only an unplaced bucket's chip
  opened from the keyboard, and it still opens on a plain press. With Alt, Ctrl or Meta held as well, the view
  leaves the key alone. The key is handled before the button's own activation, so it never selects as well. The
  canvas hint says so. `showDevices` and `showMembers` now name both gestures, and a device with a
  faceplate carries the new `showFaceplate` as its description.
- **`collapsed(id, floor?)`** (B11) now answers for what the reader can see. An id can be drawn more than
  once: a rack's node inside a room, and its group (B3) on another floor.
  - It is false when any appearance is shown: a node, an open region, or a group's chip, which names the id.
  - Otherwise it is `"self"` when a region of the id's own is drawn as a chip, and `"inside"` when every
    appearance is hidden in a collapsed region.
  - `floor` asks about one floor only.
  - Both strings are truthy.
  - The single-answer version said a rack was hidden while its group was in plain view, and a host's rail
    offered to zoom in to a rack the reader had just clicked.
- **Not covered.**
  - B12's inspector, which shows the port table as written with each row's source and status, belongs to
    the host.
  - The table view's port listing (D1), the accessible form, is not built here.

### Amendment 4, continued: as built (B12 panels, B13's instrument)

- **A patch panel's faceplate (E10).** A panel has no port table; its `panels` uses are its ports.
  - It draws one grid of positions, numbered by `patch_port`, titled "Patch positions" ("Posiciones de
    parcheo"). Each cell is named "position N, state".
  - A position one use claims is stated; one that two or more claim is in conflict. A use with no
    `patch_port` has no place on the grid and is not drawn.
  - The path through a position is its two ends with the position between them: the same three steps the
    switch-side path gives through that position. A position in conflict is the position alone, since a
    fork ends a path.
  - On a node with a port table as well, a port the table names takes its path from the table; a position
    it does not name takes the panel's.
- **`renderFaceplate` takes `headingLevel`** (2 to 6, default 3) for its grids' and strip's titles, so they
  sit under the host's own heading (WCAG 1.3.1). Anything else is the default.
- **The collapse threshold is a host option,** `collapseClearance` (experimental), and
  `setCollapseClearance(k | null)` changes it without a remount. Two targets are told apart when their
  centres are `k × HIT + 1 px` apart (`HIT` is 22 px); the default `k` is 0.5, B11's provisional rule. An
  invalid value is ignored. The collision pass and the grid rule both read it; each masked a broken copy
  of the other in the unit suite, so the clash property now runs at three clearances and the grid rule is
  tested alone.
- **B13's instrument** is `dist/b13.js`, a build entry of its own (no three.js), so a host's production
  bundle never carries it.
  - `scaleEstate(shape)` writes a seeded floor_model/1 document at full granularity: about 245 nodes on
    the physical floor and 770 on the hosts floor at the default shape, with seeded noise (uplinks only the
    switch states, one patch position per room in conflict).
  - It is written in TypeScript rather than reusing the producer's generator (`estate_gen`), which writes
    org text through ingest for the benchmark: that generator predates the inventory fields, and the
    stimulus must load in a browser and pass `parseModel` there.
  - `tasks`, `check` and `assign` draw the questions, judge an answer from the model's rows (never from
    `portPath` or the faceplate) and rotate the clearances as a Latin square; `createLog` keeps a
    participant code and outcomes only.
  - `npm run dry-run` builds a self-contained page for rehearsals; real sessions run in the host's app.
  - The protocol, including the success rate and decision rule left to the owner, is
    `docs/verification/floors-b13-protocol.md`. Its result is recorded here when it has run.

### Amendment 4, continued: at full size (2026-12-06, the Home defaults decided by the owner)

Looking at a full-size map turned up three problems. Home looked small on a narrow stage. Desk names crowded out the network gear's names. Rooms of desks dominated the physical floor. There are three changes, each tested at the cheapest level that sees it:

- **When names collide, shape decides, and infrastructure goes first.** Before, input order decided between two plain names. Now, within a name's tier (plain or tied), the label pass ranks it by its shape (`nodePriority`): rack, machine, service, site, component, person. The rank is always under one, so it never lifts a name into the next tier. The selection is still forced.
- **Home's room for the floor labels is capped at 15% of the stage's width** (`HOME_LABEL_SHARE`). Uncapped, a 250 px floor name on a 600 px stage cost Home about 40% of its zoom. A label that doesn't fit stands just inside its slab's rim, which the layer-label placement already did, so no floor label is lost. A label that fits keeps its whole room.
- **At Home and further out, a crowded room folds into its count** (`crowdedRegions`, set by the host option `foldAlike`: default 4, 0 for none). A placed region folds whatever its grid (B11) when both hold:
  - four or more of its own leaves share a kind drawn as a component or a person;
  - it holds no network or physical gear: no leaf drawn as a rack, and no rack among the regions directly inside it.

  Groups, unplaced buckets and racks given a height never fold this way. Zooming in past Home opens a folded room, so zooming in still only shows more.
  - The rule is deliberately narrower than "four leaves of one kind". Read literally, that would also fold a server room of switches, a switch stack, every hypervisor with four VMs, and B13's rack rooms (six patch panels each). It would hide the gear the first change puts first, and change the estate B13's protocol runs on. Under the rule as built, B13's estate folds nothing.

## Amendment 5 (2026-12-07): blocks, edge labels, a picked click, places outside the estate, and where a node is

Looking at a real map again turned up the problems this amendment answers: region labels hard to
tie to their regions, clicks that took a neighbour at some angles, a data link floor that repeated the network
floor, a provider's datacentre drawn as if it were the estate's own, and no answer to "where is this, physically"
that agreed with the drawing. Every count below that came from a real map is a count only.

**Drawing**
- **A region is a block.** A place, a room, a rack, or a group named after a parent on another floor stands on its
  slab as a low tinted block, a step higher for each block it sits inside, tinted by what it is from theme
  variables (never the accent or the neighbour colour), at `--floors-region-opacity`. An unplaced bucket names a
  kind and stays an outline. Blocks stay under the lowest solid. A slab's sides are drawn denser than its top, and
  its rim at the top face only.
- **Floors are painted bottom-up** (slab, then blocks, then rims; ghosts and marks over every floor, links last).
  The camera never tilts below the horizon, so that order is back to front at every angle. three.js's own sort,
  by distance to an object's position, put a floor's blocks behind their own slab at some angles.
- **A floor fades as one.** Its slab, rims and blocks ease together over `FADE_MS` (240 ms). A context floor's
  blocks keep a fifth of their colour. With an element selected, what it is not tied to is drawn see-through and
  still takes its click.
- **Logical port links are dotted**, a dot every `DOT_GAP_PX` (7) along the curve at any length, spaced for the
  zoom snapped to steps of √2 so orbiting never rebuilds them. Dashing every other segment made a long link read
  as a broken cable.
- **Names get a crisp 1 px halo** in the slab's colour (`--floors-halo`), chosen by the owner over a blur.

**Labels**
- **A region's label is written along its block's front edge**, inside it, turned to the edge. Every region on
  a frame uses the same axis (`labelAxis`, chosen once per frame from a reference square), so neighbours never run
  at two angles near a 45° yaw. A label that is not free tries the edge's other end, then the same two places
  outside the block; a forced label never moves. The label pass stays equal to its brute-force reference with
  these alternatives. On a real map's densest floor this showed 7 of 9 region labels at Home, against 4 of 9
  for the first edge placement.
- **A floor's label is written along its slab's front edge**, turned with it, never over a node's target. Labels
  beside the stack could end up far from the slab they name. Home no longer keeps room for them, so
  `HOME_LABEL_SHARE` (Amendment 4, at full size) and the layer-place module are gone.

**Picking and folding**
- **A click picks what is drawn.** The renderer casts a ray through the pixel (`Renderer.pick`): the nearest node
  solid or rack item, else the region block; with a floor in focus, only that floor. The DOM targets stay for
  the keyboard and take no pointer events. A rack item's target is its top face, the part a reader sees.
- **Nothing collapses by default.** Every element is drawn at every zoom and only names drop out.
  `collapseSmall: true` restores B11's chips, and `foldAlike` now defaults to 0 (the owner's decision, 2026-12-07: Amendment
  4's default of 4 hid too much at Home). A collapsed region stands at its centre, not its corner.
- **`focus`** frames one floor at Home and draws the others as faint context.

**Places outside the estate.** A kind may declare `:EXTERNAL: true` (a provider's datacentre, a provider
network, an employee's home holding a backup copy). `floor_model/1` marks each node of such a kind `external`,
written only when true, and the schema gains the field. The view packs a floor's external top-level regions, and
buckets whose nodes are all external, on a pad beside the slab, drawn as an outline. The estate's slab is
unchanged, and Home frames the pads with the stack.

**The data link floor folded into the network floor** (`mergeLayers`, `DEFAULT_MERGE`). By default the view draws
the data link floor's nodes on the network floor and drops the empty floor. A subnet that exactly one VLAN holds
is placed in that VLAN, so the VLAN encloses it. The VLAN is read from port rows that name one VLAN and a subnet,
never a trunk's `vlans`. A subnet on several VLANs, or already placed, is linked to each. `merge: { vlans:
"links" }` draws every pair as a link, and `merge: null` keeps the floors apart. A host passes the merged model
to anything that must agree with the drawing.

**A cable on a stack's row is drawn to its member.** A switch stack has one port table (E8), each physical row
naming the member it is on. A port link's end is drawn at that member; an end with no port, or on a row with no
member (a LAG, an SVI), stays on the stack. One resolver (`endNode`) serves the drawing, the selection and the
sidebar.

**Where a node is, and where Home opens.** These are pure readings of the model, exported for a host's sidebar
and Home view:
- `whereIs(model, id)` gives the node's containers, root first and across floors, from the placement the group
  tree draws (a gathered stack's member is inside the stack), with its rack position when the model gives one
  (E6). A node with two parents or on a placement cycle is `AMBIGUOUS`, tested with `isAmbiguous`, and nothing
  picks a parent for it (ADR-121 Amendment 1, E4). A path stops at an ambiguous container. An id that is not a
  node gives `undefined`.
- `inspectNode` (the sidebar's reading: where, contains, attached, links, cables, each by kind) takes its `where`
  from `whereIs`. It previously followed the first placement target, which picked a parent for an ambiguous
  node.
- `homeFloor(model)` is the floor with the most racks given a height. On a tie, or with no such rack, there is
  none and the view opens on the whole stack. It is derived each time, never a fixed id, order or label, so a
  map that grows a second room of racks moves Home with it.

**Proven by:** `stack-batches` (blocks, tints, opacity, dotted links), `stack-render-order`, `stack-fade`,
`stack-edge-label`, `stack-labels-grid`, `stack-mount` (labels along one axis, a dense floor), `stack-away`,
`stack-l2merge`, `lit`, `inspect-node`, and `stack-where-home`, whose oracle for `whereIs` is
written apart from the code and agrees with it on every node of 200 seeded random models; the browser test
checks each click lands on its node. On the producer side, `floor_model_tests` covers `external`.

## Amendment 6 (2026-12-08): taking the reader to an element

A host's "Show on the map" (a node's page linking into the floors view) has to land on the machine itself.
`select` does not move the camera, and `focus` frames a whole floor, where a host in a dense room is still a few
pixels. The handle gains **`reveal(id)`**:

- It **focuses the floor the element is drawn on**, in the merged model (a data link node is on the network floor
  once Amendment 5 folds it), and **selects it**.
- It **frames a region at the Home angles**: the element's own region when it has one on that floor (a room, a
  rack), else the innermost region around where it stands (the rack or room a machine is in). The framing is
  `homeCamera` with that region's corners, from the slab's underside to the tallest solid, in place of the
  stack's. The smallest region holding the point is the innermost, because regions on one floor nest or stand
  apart and never cross; a test holds that on every fixture scene, merged and not.
- An element **inside** that region (a machine in its rack) then **ends in the middle of the stage**, at the
  same zoom.
- On a stage too small for that framing to open the element's collapsed region (B11, with `collapseSmall`), it
  **zooms on until it opens**, up to the zoom's limit, as `centreOn` does.
- It **never opens a faceplate**, and an id the view does not draw does **nothing**: the selection and the camera
  stay as they were. A host offers the link only when the merged model draws the id.

`centreOn`'s step that zooms until a rack's devices are clickable is not repeated: a rack revealed frames its own
region, which fills the stage, and with it removed every test still passed on every stage size tried.

**Proven by:** `stack-reveal` (the region choice as data, the nesting property, `rectCorners`) and
`stack-mount`'s `reveal` tests: a device's floor focused, the device selected and on the line of sight; a room's
own region centred and framed closer than its floor; a folded element opened on a 160 × 110 stage; an unknown id
changing nothing. Each was shown to fail with the step it guards removed.

## Amendment 7 (2026-12-08): a rack's devices, and floor names that are never lost

A host embedding the stack view found two regressions from Amendment 5. Both came from putting things on the
floor where they are drawn, and both are fixed without changing that.

- **Centring on a rack lands on its devices.** In the merged stack a rack's items stand in its group on their own
  floor (a switch on Network), not in its region on Physical. `thinIn(rack)` measured those items, but `centreOn`
  centred on the rack's own place, so "Show its devices" zoomed to the devices' click size over empty space. A
  rack is now centred on the middle of its drawn items on the floor of the thinnest. Its own place is used only
  when it has none drawn. A second call stays on the same items.
- **No floor name is lost.** Amendment 4 promised it. Amendment 5's front-edge placement kept floor names off
  nodes' targets and dropped one when all four of its places were taken. On a dense model that dropped Services
  at 1366 px and four of five names at 600 px. The label pass gains `keep`: a kept label with no free place takes
  its first place on screen clear of other labels, and else its first place on screen. A floor name is kept, so
  it can now cover a node's target. Only the screen's edge can still hide it.
- **A floor's name is placed as wide as it is drawn.** Its label has a 1 px border outside its padding, and the
  label pass measured it without the border: 2 px narrower than drawn. A name placed flush against it then
  overlapped it by up to 2 px along the edge. That is measured in the host's Chromium run: the label's rotated
  box solves to text + 18 by 16 px, against text + 16 assumed. Region and floor label widths now come from one
  function that both the view and a stylesheet test use.

**Proven by:**
- `stack-mount`'s cross-floor rack test, on the inventory estate with rack s1 holding only its switch: centring
  lands within the target clamp of the switch. The previous centring missed by 11 units.
- Every floor's name at Home at 1366, 900 and 600 px, under a fake that projects as the WebGL renderer does. It
  fails without `keep`.
- `stack-labels-grid`'s `keep` tests: a direct case, and a seeded property (never lost while a place is on screen,
  over labels only when no place is clear of them, equal to the brute-force pass). It fails without the fallback.
- `stack-label-fonts`' label-box test: a region's and a floor's label width and height equal the text plus the
  padding and border floors3d.css draws, read from the stylesheet. It fails on the old floor width (2 px short).
