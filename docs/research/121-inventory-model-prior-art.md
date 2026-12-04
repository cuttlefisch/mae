# ADR-121/122 prior art: an infrastructure inventory at full granularity

Date: 2026-12-04. Briefed for refutation: what do the established inventory models and network views do
that ADR-121's port tables and ADR-122's floors do not, and does the difference matter?

Marks: **[S]** a sourced fact (link in §6), **[C]** read from MAE's ADRs or fixtures in this checkout,
**[I]** my inference.

The owner wants the map at full granularity: every VM on its host, every port on its switch, every NIC on
its host. ADR-122 rests its drawing on research (§"Prior art each part rests on"). ADR-121's inventory form
(Amendments 1 and 2) cites none, and nothing yet says how to draw it at that granularity. This note fills
both gaps. Its proposals became ADR-121 Amendment 3 and ADR-122 Amendment 4. The owner took its
recommendation on every open question (§7).

Every example uses the fictional inventory estate (`shared/kb/tests/fixtures/floor-inventory`) or
invented names.

---

## 1. Summary verdict

**The authoring form holds up.** A connection is stated on a port row, from either side, and the model
derives one link that records which sides said so (ADR-121 E1, E3) [C]. That shape is the one the
discovery standards report:
- an LLDP neighbour record is one side's view of one local port, and a port may have several [S];
- openDCIM stores the peer as columns on the port row (`ConnectedDeviceID`, `ConnectedPort`), with a
  unique key on the far end [S].

It also suits notes written by people. A port's facts are written where the device is described, and a
second statement is confirmation, not duplication. NetBox's alternative, a cable object between two
terminations, needs one record per physical hop, so two or three per patched path [S]. It is the right
model for a cabling database, and the wrong authoring burden for a KB in which most links are known from
one end.

**The defects are in what a row can say, not in how links are formed.** Seven points need an answer
before the real inventory is entered.

1. **A stack is not two switches with a link between them.** A stack shares one control plane (NetBox:
   "a set of devices which share a common control plane") [S]. Its port-channels span members, and its
   ports are named member/module/port. ADR-121 has only `stacked-with` between switch notes, each with its
   own table, and `lag` names a port of the same table [C]. So a port-channel with a leg on each member
   cannot be written. The fixture shows the gap: `sw:s1` and `sw:s2` each have their own `ae1`. That is
   an inter-switch LAG, not a stack [C]. (§3.3)
2. **No interface type.** Every model surveyed types its interfaces. RFC 8343 makes `type` mandatory,
   from the IANA ifType registry [S]. NetBox derives behaviour from the type: "Only physical interfaces
   may be connected via cables" [S]. Without a type, a tunnel, an SVI and a physical port look alike, and
   a tunnel's far end cannot be told apart from a cable's. (§3.4)
3. **No hardware model.** NetBox's device type defines a model's components once, and each device built
   from it gets them [S]. The real need is an unmanaged switch whose port count is known only from its
   datasheet, and a faceplate drawn with its empty ports. ADR-121 has partial tables only, so the ports
   nobody wrote down do not exist [C]. (§3.5)
4. **No module or slot.** A host's NICs come from onboard ports, a mezzanine card, PCIe cards and the BMC. A
   storage array has two controllers. A switch has an uplink module that may or may not be fitted. NetBox
   models module bays and nested modules [S]. ADR-121 has no place to say which card a port is on, or
   that a slot is empty or unknown [C]. (§3.5)
5. **Patch panels are text.** `patch` and `jack` are free-text attributes [C]. The fixture already racks
   a patch-panel item at four Us (`dev:panels-l4`) [C], but no port row can point at it. So "what is on
   panel position 12" has no answer, and two links through one panel position are not caught. (§3.2)
6. **No status and no provenance per fact.** The real inventory holds these states:
   - read live, from a datasheet, or provisional;
   - a spare, a template VM, or a retired host still on record;
   - leased or borrowed equipment.

   NetBox has a status on devices and cables, and `mark_connected` [S]. ADR-122 promises sources
   "behind each fact" in the inspector [C], but a port row has no way to name its source. (§3.6)
7. **VMs cannot rest on a cluster.** NetBox lets a VM sit in a cluster, on a device, or both, and the
   device must be one of the cluster's hosts [S]. ADR-121's `hosted-on` takes a hypervisor only [C]. A VM
   whose host is unknown is already handled: ADR-122 D4 lists it as a gap. (§3.7)

**Things that are already right, and why:**
- **One device with several layer roles is several atoms joined by placement** (ADR-122 D3) [C]. This is
  CIM's split between a `PhysicalElement` and the `LogicalDevice` that `Realizes` it [S].
- **The VM to bridge to NIC chain needs no new concept.** The fixture's VMs name `dev:s1-1`'s `vmbr0`,
  whose `parent` is `eno1`, whose peer is `sw:s1`'s `ge-1` [C]. That is RFC 8345's
  supporting-termination-point layering, authored rather than discovered [S]. (§3.7)
- **Containment by placement at every depth** matches the site › location › rack › device chain of
  NetBox, CIM's `ChassisInRack` (with a `BottomU`) and Ralph [S].
- **Shared ports** are how RFC 8345 handles a multipoint segment, through a pseudonode [S]. ADR-121 lists
  several peers on one row [C]. Both work, and ours is simpler to write.

**On drawing: no study tests stacked 2.5D views at hundreds of items per plane.** The best recent study
used 30 nodes per layer [S]. The network tools that draw whole topologies advise against the global map
at scale: LibreNMS says "a large map draws slowly and responds slowly" and points users to per-device and
per-group maps [S]. The answer is the one ADR-122 already points at, made explicit for ports:
- overview first, then zoom and filter, then details on demand (Shneiderman) [S];
- semantic zoom (Pad, Pad++) [S] and aggregation (Elmqvist and Fekete) [S];
- **ports never sit on a floor.** They live in the inspector and in a new device zoom drawn as a
  faceplate grid. Where they are dense, a matrix beats node-link for every task except path finding
  (Ghoniem et al.) [S], so a path is lit on selection, never drawn as a standing web. (§4)

---

## 2. What ADR-121 has today [C]

| Concept | ADR-121 form |
|---|---|
| Site › area › room › rack › device | Placement relations (`located-in`, `installed-in`), cardinality 0..1, acyclic (E4) |
| Rack position | `RACK_U` spans, shelf, free-standing; conflicts and errors (E6) |
| Interface | A row of the `:PORTS:` record table; only `port` required (E1) |
| Connection | `peer` + `peer_port` on a row, from either side; `port_links` with `stated_by`; conflicts (E3) |
| Shared segment | Several `peer`s on one row (E1) |
| Bond / LAG | `lag` names a row of the same table (E1) |
| Subinterface, bridge, switch member | `parent` names a row of the same table (E1) |
| 802.1Q | `mode` (access/trunk), `vlan`, `vlans`, `native` links (E1) |
| Addresses | `mac`, `ip`, `ssid` text; `subnet` link; addresses only in port tables (E1) |
| Patch / wall jack | `patch`, `jack` free text (E1) |
| Stack | `stacked-with`, an ordinary relation between switch notes (E4, E5) |
| Power | `powered-by`, an ordinary relation (E4) |
| VM on host | `hosted-on` a hypervisor; hypervisor `runs-on` its device (E5) |
| A logical service on several hosts | A region over instances (E4) |
| Status, provenance, model, module, cable | Absent |

---

## 3. The data model, concept by concept

Each entry gives what the reference models do, what ADR-121 has, whether the difference matters, and
what to do about it.

### 3.1 A cable as its own object, versus peer columns

**What the references do:**
- **NetBox:** "A cable represents a direct physical connection between two sets of endpoints (A and B)."
  A cable has a status (active, planned, decommissioning), type, label, colour and length, and an optional
  profile mapping connector positions [S]. Tracing follows cables "until it encounters a non-pass-through
  or unconnected termination point" [S]. Nautobot, a NetBox fork, documents the same front- and rear-port model [S].
- **RackTables:** one `Link` row per connection (`porta`, `portb`, a cable id). The project's own design
  page asks for physical and logical link types, and warns that "users shouldn't be forced to define both
  physical and logical links between ports" [S]. That page is a proposal, not a record of shipped
  behaviour.
- **openDCIM:** the peer is stored on the port row (`ConnectedDeviceID`, `ConnectedPort`). A unique key
  on that pair stops two ports claiming one far end [S].
- **RFC 8345:** a link is an object with a source and a destination. "Links are point-to-point and
  unidirectional", a bidirectional connection is a pair, and a multipoint one goes through a pseudonode [S].
- **LLDP-MIB:** each neighbour record hangs off a local port. The agent "may choose to maintain multiple
  lldpRemEntries for the same local port" [S].
- **CIM:** `ConnectedTo` links "two or more PhysicalConnectors", and `PhysicalLink` is a class of its own
  [S].

**What ADR-121 has:** peer columns, stated from either side, and a derived `port_link` that names who
stated it. Disagreement is a conflict, and no side is picked (E3) [C].

**Does it matter?** Only where the cable itself carries facts: a label on the cable, its colour or
length, a planned cable, or a path through panels. Everything the floors view draws is a connection
between two device ports, and the derived `port_link` is exactly that. Peer columns also fit how evidence
arrives: LLDP and a switch's MAC table each report one side, a datasheet reports neither, and a cabling
note may report both [I].

**Proposal:** keep peer columns as the only way to write a connection. Add one optional column, `cable`,
holding a text label. Two rows that name the same `cable` must describe the same connection; otherwise it
is a conflict. Cable nodes, with colour and length, wait until someone needs them. A planned connection is
covered by row status (§3.6), not by a cable object.

### 3.2 Patch panels

**What the references do:**
- **NetBox:** a panel is a device with front ports mapped to rear-port positions. "A single rear port may
  be mapped to multiple front ports" [S]. A patched path is cable, front port, rear port, cable, and the
  end-to-end connection is derived by tracing [S].
- **openDCIM:** front ports carry positive numbers and rear ports negative ones. `ConnectionPath` walks
  the path through them [S].
- **RackTables (design page):** intermediate ports are linked twice and end ports once, so recursion can
  follow the path [S].

**What ADR-121 has:** `peer` is the logical end device, and `patch` and `jack` are text (E1) [C].

**Does it matter?** Yes, for two questions the owner's inventory raises:
- What is on a panel's position 12?
- Do two connections claim one panel position?

The fixture already racks a panel item [C], yet no row can point at it.

**Proposal:** keep the connection end to end, as the person who patched it knows it. Let `patch` be a link
to the panel's node, and add `patch_port` (text). The model then derives the panel's occupancy from the
connections. That inverts NetBox's tracing: NetBox derives the connection from the hops, and we derive the
hops from the connection. One fact still states one connection (D5.7). Two connections through one
`(panel, patch_port)` are a `port_conflict`. A text `patch` stays legal text, so the change is additive.
Paths through two panels in a row (a cross-connect between rooms) are out of scope until an estate needs
them: `jack` already holds the far wall position.

### 3.3 Stacks, and a logical switch made of members

**What the references do:**
- **NetBox virtual chassis:**
  - Each member is its own device with a position and a priority.
  - "If a VC master is defined, interfaces from all VC members are displayed when navigating to its device
    interfaces view." [S]
  - Interfaces stay on the member that has them. Chassis with line cards are modules, not virtual chassis
    [S].
- **CIM:** physical elements realise one logical device (`Realizes`) [S].

**What ADR-121 has:** two switch notes joined by `stacked-with`, each with its own table, and a `lag` that
must name a row of the same table [C].

**Does it matter?** Yes, it is the largest gap.
- A stack's configuration is one table, as `show interfaces` prints it. The ports are named
  member/module/port, and port-channels and SVIs belong to the stack, not to a member.
- Each member still has its own rack position and serial number, and a spare of the same model sits at
  its own U.
- With ADR-121 as it is, a port-channel with one leg per member cannot be written.

**Proposal:**
- **The logical switch is one node with one port table**, written as its operating system shows it.
- **Each member is a node `member-of` the stack**, placed at its own U. A member is a rack item and
  carries no ports of its own.
- **A new `member` column** on the stack's rows links to the member a physical port is on. That is how
  the faceplate and the rack zoom find a port physically. `lag` and `parent` stay inside the one table, so
  a port-channel across members is written as normal.
- **A member that is `instance-of` a model (§3.5)** adds the model's rows to the stack's table. Their names
  take the member's `STACK_POSITION` where the template says `{member}`, as NetBox's module names take
  their bay's position [S].
- **Checks:**
  - a `member` cell must name a node that is `member-of` this stack;
  - only a row that is physical (§3.4) may carry one.
- **The view:**
  - the stack is a region over its members on the physical floor (E4's form for a logical service);
  - on the data-link floor it is one node, anchored over its members' centroid. ADR-122 D4 anchors on
    placement one hop down, and this extends it to `member-of`.
- **`stacked-with` stays** for what it says today, two devices cabled as peers, and stops being the way
  to write a stack.

### 3.4 The interface type, and physical versus logical links

**What the references do:**
- **RFC 8343:** `type` is mandatory, an identityref into the IANA ifType registry. Layering is the
  read-only `higher-layer-if`/`lower-layer-if`, which matches IF-MIB's `ifStackTable` [S].
- **NetBox:** an interface is physical, virtual or wireless. "Only physical interfaces may be connected
  via cables", and LAGs "cannot be connected physically" [S].
- **RackTables (design page):** distinguishes physical from logical links [S].

**What ADR-121 has:** no type. `parent` and `lag` give the stacking, and everything else is inferred [C].

**Does it matter?** Yes, in three ways:
- a firewall's IPsec or SSL tunnel is an interface whose peer is logical;
- an SVI has no parent and is not physical;
- a peer on a LAG row, which the fixture rightly leaves empty, should be caught.

The real inventory has every one of these.

**Proposal:** add a `type` column with a small closed vocabulary:

| `type` | Meaning |
|---|---|
| `physical` | A port or NIC |
| `lag` | A bond or port-channel |
| `vlan` | A subinterface |
| `svi` | A VLAN interface |
| `bridge` | A software or hardware bridge, including a vSwitch and a port group |
| `tunnel` | A tunnel interface |
| `wireless` | A radio |
| `virtual` | An interface with no connector: a VM NIC, or a device's internal port to its hosted apps |
| `console` | A console port |
| `mgmt` | A BMC or out-of-band port |

Each maps to its IANA ifType name in the model's output.

**Inference when `type` is empty:**
- a row named in another row's `lag` is `lag`;
- a row in a VM's table is `virtual`;
- a row with no `parent`, which no row names as its `parent`, is `physical`;
- a row with a `parent`, or named as one, is **unspecified**.

E1 lets `parent` mean three things:
- a subinterface on its port;
- a bridge over its NIC (the fixture's `vmbr0` on `eno1`);
- a member of a hardware switch (the fixture's firewall `port2` on `internal`).

In the third case the child is a physical port. A rule such as "a row with a parent is a subinterface"
would mistype both fixture rows. The parent side is ambiguous too: `port1`, named as the parent of
`port1.10`, is physical, while `internal`, named by `port2` and `port3`, is not. Only a stated `type`
tells these cases apart. Today's tables keep their
meaning, and their parented rows read as unspecified until someone states a type.

**The model gives each `port_link` a `kind`:**
- `physical` between two rows that are physical, wireless or mgmt;
- `logical` when either end is a lag, vlan, svi, bridge, tunnel or virtual row;
- `unspecified` otherwise.

Logical links are never drawn as cables.

**New checks:**
- `physical-peer-on-lag`;
- `physical-peer-on-svi`.

### 3.5 Hardware models, modules and slots

**What the references do:**
- **NetBox:**
  - A device type defines components once, and a device "automatically" gets copies.
  - Module bays hold modules, and modules nest.
  - A module type's component names can carry the bay's position, so a module in bay 7 yields ports
    numbered for slot 7 [S].
  - Interfaces with removable optics are typed by the transceiver [S].
- **CIM:** `PhysicalPackage`, `Card` and `Slot` are physical elements, contained in a chassis [S].

**What ADR-121 has:** partial tables are normal, and a device's unwritten ports do not exist [C].

**Does it matter?** Yes, in three cases:
- **An unmanaged switch:** its port count is known only from the datasheet, and its links only from the
  other end.
- **A faceplate:** it needs the ports nobody wrote down, so it can draw them empty.
- **Where a port physically is:** a host's NIC onboard, on PCIe card 2 or on the BMC; a port on an
  array's controller A or B; a switch uplink on a module that may not be fitted.

**Proposal:**
- **A hardware model is a node** (kind `model`) carrying:
  - a template port table in the same form, with `port`, `type`, `media`, `module`, and faceplate row and
    column;
  - a `modules` table of its slots;
  - its height in U.
- **A device is `instance-of` its model.** The model derives each device's full table:
  - rows the device states win, by port name;
  - rows only the model has are added, marked `from: model`.

  The note itself never changes (D1: a type interprets, never shapes). A port count from a datasheet is a
  model with N rows.
- **A device's own `modules` table** (`slot`, `type`, `state`: `fitted` | `empty` | `unknown`,
  `serial`, `parent` for a slot inside a module) records what is fitted.
  - A port row's `module` column names a slot. It is checked like `lag`.
  - Rows of an `empty` slot are not derived from the model.
  - Rows of an `unknown` slot are derived and marked unknown.
- **A storage controller is a module.** Its management address is a `mgmt` row with `module` set.
  NetBox's device bay (a child with its own management plane) fits too. A module is the smaller change,
  and it keeps the array one rack item [I].
- **A dual-personality (combo) port is two rows**, one per medium, whose `combo` column names each other.
  If both carry a peer, that is a `port_conflict` (`combo-both-used`).

### 3.6 Status and provenance

**What the references do:**
- **NetBox:**
  - a device has a status;
  - a cable is `Active`, `Planned` or `Decommissioning`;
  - `mark_connected` says a port is in use when no cable is recorded [S].
- **Netdisco:** a manual topology file for uplinks that discovery missed [S]. Discovered and stated facts
  are mixed, and each tool records which is which in its own way.
- **ServiceNow's CMDB:** a NIC is a CI owned by its hardware, and an IP refers to the NIC [S].

**What ADR-121 has:**
- D15's proposal lifecycle, for proposed nodes;
- sources as nodes;
- ADR-122's promise of "sources behind each fact".

There is no field for any of these [C].

**Does it matter?** Yes. The inventory is built from evidence of uneven quality: a live read, a
datasheet, a cabling note, a provisional lab layout. The map must say which is which, not draw everything
with the same certainty.

**Proposal:**
- **Every in-map kind gains one `STATUS` property.** `floor_model/1` already carries a node `status`, a
  lifecycle enum (`planned`, `transitional`, `active`, `retiring`, `retired`), and a `state`, which says
  where each source of truth places the node. The view's parse refuses any other `status`. So the model
  splits one authored value across them:
  - lifecycle values go to `status`, with `decommissioned` read as `retired`;
  - `spare` and `template` go to a new `use` field;
  - `offline` (on record but not running, like a dead host) goes to `state` as declared but not
    observed.

  A VM template, a host on record but dead, and a racked spare are all written as a `STATUS`. Ownership
  (owned, leased, borrowed) is a free attribute, not a status.
- **Port rows gain `status`:** `active`, `planned`, `disabled`, and `in-use` for NetBox's
  `mark_connected`: a port known to be connected to something unrecorded.
- **A `source` column** links a row to a source node: a live read on a date, a datasheet, a cabling note.
  A device's `:SOURCE:` property is the default for its rows. The inspector shows the source per row.
- **A source declares its `:EVIDENCE:`:** `live`, `datasheet`, `record` or `provisional`. "Provisional"
  (known to be in flux) is how sure a fact is, not a state of the thing, so it lives on the source,
  never in `STATUS`.
- **The model reports evidence per derived fact**, ending the "same certainty" problem:
  - `stated_by` already gives one side or both;
  - `from: model` marks a row known from the model only;
  - a link with no source anywhere is marked `unsourced`.

  The view draws certainty, never hides it.

### 3.7 Virtual switching, VM NICs and clusters

**What the references do:**
- **vSphere:**
  - a standard switch reaches the network "only when one or more network adapters are attached";
  - attached adapters are "transparently teamed";
  - a port group has an optional VLAN ID, and 4095 passes every VLAN to the guests [S].
- **NetBox:**
  - VM interfaces "cannot have cables attached to them", and nothing links them to a host's physical
    interfaces;
  - a VM is assigned to a site, a cluster or a device, and "the device must be a registered host of the
    assigned cluster" [S].
- **RFC 8345:** layering is `supporting-node` and `supporting-termination-point`, between networks [S].

**What ADR-121 has:** a VM's row names the host's bridge row as its peer, and the bridge's `parent` is the
NIC. The fixture writes it this way [C]. That is more than NetBox records: the chain from VM NIC to uplink
to switch port is derivable.

**Does it matter?**
- **The chain:** no. It is already right. A port group is a `bridge` row with a `vlan` and with the
  vSwitch row as its `parent`.
- **Teamed uplinks:** a vSwitch sits on several uplinks, and `parent` is single. The uplinks are members
  of the team, which is what `lag` already says. A vSwitch over two NICs is a `lag` (or `bridge`) row
  named by both NICs' `lag` cells.
- **A cluster:** yes, it matters. A VM may be known to belong to a cluster before anyone knows its host.

**Proposal:**
- **A cluster is a region over its hosts** (`:REGION: has-host`).
- **`hosted-on` accepts a hypervisor or a cluster.**
  - If a VM is `hosted-on` a cluster, it sits inside the cluster's hull and has no host anchor.
  - If it names a host, that host must be in the cluster; otherwise it is a placement error.
- **A VM on no host and no cluster** stays ADR-122 D4's listed gap.
- **No derived `reaches` field ships.** The VM-to-uplink path is computed on selection, as D8 traversal,
  never shipped whole (ADR-122 D5).

### 3.8 Power, console, and IP addresses

- **Power.** NetBox models panel › feed › PDU power port › outlet › device power port, with allocated and
  maximum draw [S].
  - ADR-121's `powered-by` answers which UPS feeds which rack or device, and that is all the map needs.
  - **No change.** If outlets matter later, a `power` record table on the UPS or PDU, in E1's form,
    covers them.
- **Console.** A `console` row in the table, with `type: console`. No new concept.
- **Addresses.** NetBox has IP and prefix objects and VRFs.
  - ADR-121 keeps addresses as text on rows, with a `subnet` link, and that is enough to derive the
    floors.
  - **Proposal:** one derived check, `duplicate-address`, for the same `ip` on two rows within one subnet
    (excluding a row's own `lag` and `parent` chain). It is reported like a conflict.
  - VRFs wait for an estate that has them.
- **Rack face and depth.** NetBox's device face (front or rear) and full depth, and Ralph's back-mounted
  position 0 [S], let two half-depth items share a U.
  - **No change now.** E6 reports such a pair as a conflict, which is the safe default.
  - Add `face` when an estate needs it.

### 3.9 Ports as nodes, the CMDB alternative

A CMDB makes a NIC a configuration item: ServiceNow's network adapter is owned by its hardware, and an IP
address refers to it [S]. ADR-121 keeps ports as rows inside the device's note.

Rows are right for authoring and for the floors:
- a 48-port switch is one note, not 48;
- D3 keeps ports off the floors anyway.

The one thing nodes would give is a document that covers a single port: "this procedure re-patches port
12". **Proposal:** a tie (D16) may target `node#port`. That is resolved against the derived table, and a
missing port is reported dangling. This waits until a tied type needs it.

---

## 4. Drawing at full granularity

### 4.1 What the evidence says

- **Overview first, zoom and filter, then details on demand** (Shneiderman, 1996) [S].
- **Semantic zoom:** a zoomable surface whose objects change their representation with scale, not just
  their size (Perlin and Fox, 1993; Bederson and Hollan, 1994) [S]. #1163's rack zoom is the first case
  in MAE: a rack's items become clickable once there is room for them [C].
- **Hierarchical aggregation** keeps a node-link view legible by drawing aggregates that open on demand
  (Elmqvist and Fekete, 2010) [S]. ADR-122 already has the group atom with a count badge and bundled
  links [C]. Clutter reduction always trades a loss for a gain, and the taxonomy says which (Ellis and
  Dix, 2007) [S].
- **Matrices beat node-link diagrams on dense graphs beyond about twenty vertices, on every task except
  path finding** (Ghoniem, Fekete and Castagliola, 2004) [S]. A switch's ports are dense. A path, from a
  VM to an uplink to a core port, is exactly the exception.
- **Exploring from a focus** with degree of interest, instead of a global overview (van Ham and Perer,
  2009) [S].
- **2.5D at scale has not been studied.**
  - Feyer et al. generated 30 nodes per layer at 3 or 7 layers. They report that "the layer arrangement
    does not seem to impact scalability", and that larger networks cost time and movement [S].
  - Hundreds per floor is past every stimulus found.
  - ADR-122's own figures (5,000 nodes, 60 fps) measure rendering, not reading [C].
- **Network tools:**
  - LibreNMS builds its map from xDP, LLDP and MAC data. It warns that "a large map draws slowly and
    responds slowly", and recommends the neighbour map on a device's page or device-group maps [S].
  - Network Weathermap, a hand-placed map coloured by link load, no longer runs on supported PHP, and
    LibreNMS says to use its custom maps instead [S]. A hand layout is a second artefact to maintain.
    ADR-122's derived layout avoids that.
  - Netdisco takes topology from SNMP and lets the operator add the uplinks discovery missed [S].
- **Faceplates:** NetBox ships no faceplate view. Several community plugins add one [S]:
  - `netbox-device-view` uses a CSS grid or SVG from a YAML layout;
  - `netbox-interface-view` uses a grid of rows and columns ("for a 48-port switch with ports arranged in
    2 rows: set grid_rows = 2");
  - `netbox-cabinet-view` colours ports by state.

  Users keep asking for this, and a vendor-neutral grid, with no photos, is enough.

### 4.2 Where each thing goes

| Level | What is drawn | Why |
|---|---|---|
| **A floor** | Devices, logical switches, VLANs, subnets, hosts, VMs, services: one node per thing (D3). Ports never. A connection between two devices is one link, with a count when several ports join them (a LAG of two is one link marked ×2), revealed on selection (D5). | Overview; aggregation; ports would multiply a floor by tens. |
| **A region collapsed** | A region whose on-screen area is too small to show its members legibly draws as one node with a count. Opening it, or zooming until it fits, shows them. | Semantic zoom at the region level, the same test as #1163's rack zoom, applied to rooms, racks, clusters and a host's VMs. |
| **The inspector** | The port table as written, with the derived rows from the model marked, each row's source, status, the conflicts, the modules table. | Details on demand; the table is the accessible form (D1). |
| **A rack zoom** (built, #1160/#1163) | The elevation: items at their Us, patch panels among them. | Physical position. |
| **A device zoom** (new) | A faceplate grid per member or module: each port a cell coloured by state (connected and confirmed, stated one side, from the model only, conflict, disabled, empty). Selecting a cell lights the peer and the path (VM NIC › bridge › uplink › switch port › panel position). | Matrix for density; node-link only for the one path asked for. |
| **The table view** (D1) | All ports of a selection, sortable and searchable. | Lookup tasks, and the accessible fallback. |

### 4.3 What this means for scale

- **A floor's node count:**
  - one node per device, logical switch and VM;
  - never per port.
- **Hundreds per floor are reached only by VMs and end devices.** The region collapse keeps what is
  legible on screen in the tens, which is the range the studies tested.
- **That is an inference, so it needs a test of its own:** a usability check on the generated estate at
  hundreds per floor (ADR-121 D13's form), with a stated task and success rate, before the collapse
  thresholds are fixed. This is not a performance budget in a gating suite.

---

## 5. Coverage check against common shapes

These shapes turn up in almost any small estate. Each one is checked against the proposals.

| Shape | Covered by |
|---|---|
| A switch stack: one configuration, ports per member, port-channels across members, an SVI, and a spare of the same model | §3.3 the stack node and `member`; §3.4 `type: svi`; §3.6 `STATUS: spare` |
| Switches with combo copper/SFP ports and uplink module slots | §3.5 `combo` and `modules` |
| Unmanaged switches, known from their datasheet only | §3.5 a model with N rows; links stated from the managed end |
| A firewall with physical ports, VLAN subinterfaces, aggregates and tunnels | §3.4 `type` and logical links; E1 `parent` and `lag` |
| Servers whose NICs are onboard, on PCIe cards and on the BMC, not all of them cabled | §3.5 `module` and the model; `type: mgmt`; E1 partial tables |
| A storage array with two controllers, each with its own ports and management port | §3.5 modules with `parent`; `mgmt` rows |
| Hypervisors in a cluster and outside one; VM templates; retired hosts still on record | §3.7 a cluster region, `hosted-on`; §3.6 `STATUS` |
| A VM known by its address before its host is known | §3.7 a VM on no host (ADR-122 D4's gap), with `mac`, `ip` and `subnet` on its row |
| Access points and ISP equipment with one uplink each | E1 as it is |
| Rooms, desks, racks, shelves, UPS units feeding racks, and racks whose layout is still provisional | E4 and E6; §3.6 `STATUS: planned` |
| Evidence of uneven quality: live reads, datasheets, cabling notes, provisional layouts | §3.6 `source`, `from: model`, `stated_by` and status |

---

## 6. Sources

**Inventory models**
- NetBox, Cables: <https://netboxlabs.com/docs/netbox/models/dcim/cable/>
- NetBox, Front ports: <https://netboxlabs.com/docs/netbox/models/dcim/frontport/>
- NetBox, Interfaces: <https://netboxlabs.com/docs/netbox/models/dcim/interface/>
- NetBox, Virtual chassis: <https://netboxlabs.com/docs/netbox/models/dcim/virtualchassis/>
- NetBox, Modules: <https://netboxlabs.com/docs/netbox/models/dcim/module/>
- NetBox, Devices: <https://netboxlabs.com/docs/netbox/models/dcim/device/>
- NetBox, Racks: <https://netboxlabs.com/docs/netbox/models/dcim/rack/>
- NetBox, Devices and cabling: <https://netboxlabs.com/docs/netbox/features/devices-cabling/>
- NetBox, Power tracking: <https://netboxlabs.com/docs/netbox/features/power-tracking/>
- NetBox, VM interfaces: <https://netboxlabs.com/docs/netbox/models/virtualization/vminterface/>
- NetBox, Virtual machines: <https://netboxlabs.com/docs/netbox/models/virtualization/virtualmachine/>
- Nautobot, Front ports (the same model, forked from NetBox): <https://docs.nautobot.com/projects/core/en/next/user-guide/core-data-model/dcim/frontport/>
- RackTables, PortLinking (a design page, not shipped behaviour): <https://wiki.racktables.org/index.php/PortLinking>
- openDCIM, `create.sql` (`fac_Ports`), `classes/DevicePorts.class.php`, `classes/ConnectionPath.class.php`: <https://github.com/opendcim/openDCIM>
- Ralph, data-centre hierarchy, rack orientation, front and back views and parent assets. This comes from a
  secondary mirror of its documentation, <https://mintlify.wiki/allegro/ralph/user-guide/dcim>, because the
  project's own page could not be fetched. Weigh it accordingly.

**Standards**
- RFC 8345, A YANG Data Model for Network Topologies: <https://www.rfc-editor.org/rfc/rfc8345>
- RFC 8343, A YANG Data Model for Interface Management: <https://www.rfc-editor.org/rfc/rfc8343>
- IEEE 802.1AB LLDP-MIB: <http://ieee802.org/1/files/public/MIBs/LLDP-MIB-200505060000Z.mib>
- DMTF CIM 2.50, `CIM_ConnectedTo`: <https://schemas.dmtf.org/wbem/cim-html/2.50.0/CIM_ConnectedTo.html>
- DMTF CIM 2.50, `CIM_Realizes`: <https://schemas.dmtf.org/wbem/cim-html/2.50.0/CIM_Realizes.html>
- `CIM_ChassisInRack` (`BottomU`): <https://learn.microsoft.com/en-us/windows/win32/cimwin32prov/cim-chassisinrack>

**Virtualisation and CMDB**
- vSphere networking (standard switches, uplinks, teaming, port groups):
  <https://docs.vmware.com/en/VMware-vSphere/8.0/vsphere-networking/GUID-DAF824CD-104D-4ED7-8BA3-D769DF688CEB.html>.
  The page now redirects to Broadcom's TechDocs. The quoted sentences were read from the guide's text as
  search results returned it.
- Broadcom KB 311057, VLANs on a standard port group: <https://knowledge.broadcom.com/external/article/311057>
- ServiceNow, CI relationships in the CMDB: <https://www.servicenow.com/docs/bundle/yokohama-servicenow-platform/page/product/configuration-management/concept/c_CIRelationships.html>

**Visualisation**
- B. Shneiderman, "The Eyes Have It: A Task by Data Type Taxonomy for Information Visualizations",
  IEEE Symposium on Visual Languages, 1996. doi:10.1109/VL.1996.545307
- K. Perlin and D. Fox, "Pad: An Alternative Approach to the Computer Interface", SIGGRAPH 1993.
  doi:10.1145/166117.166125
- B. Bederson and J. Hollan, "Pad++: A Zooming Graphical Interface for Exploring Alternate Interface
  Physics", UIST 1994. doi:10.1145/192426.192435
- N. Elmqvist and J.-D. Fekete, "Hierarchical Aggregation for Information Visualization: Overview,
  Techniques, and Design Guidelines", IEEE TVCG 16(3), 2010. doi:10.1109/TVCG.2009.84
- G. Ellis and A. Dix, "A Taxonomy of Clutter Reduction for Information Visualisation", IEEE TVCG 13(6),
  2007. doi:10.1109/TVCG.2007.70535
- M. Ghoniem, J.-D. Fekete and P. Castagliola, "A Comparison of the Readability of Graphs Using Node-Link
  and Matrix-Based Representations", IEEE InfoVis 2004. doi:10.1109/INFOVIS.2004.1
- F. van Ham and A. Perer, "Search, Show Context, Expand on Demand: Supporting Large Graph Exploration
  with Degree-of-Interest", IEEE TVCG 15(6), 2009. doi:10.1109/TVCG.2009.108
- S. Feyer et al., "2D, 2.5D, or 3D? An Exploratory Study on Multilayer Network Visualisations in Virtual
  Reality", IEEE TVCG 30(1), 2024. <https://arxiv.org/abs/2307.10674> (stimuli: n = 30 nodes per layer,
  l = 3 or 7 layers; §6 "Scalability of MLN representations")
- LibreNMS, Network map: <https://docs.librenms.org/Extensions/Network-Map/>
- LibreNMS, Network Weathermap: <https://docs.librenms.org/Extensions/Weathermap>
- Netdisco (SNMP topology, manual uplinks file): <https://sourceforge.net/p/netdisco/code>
- NetBox community faceplate plugins: <https://pypi.org/project/netbox-device-view/>,
  <https://socket.dev/pypi/package/netbox-interface-view/overview/0.2.7>,
  <https://pypi.org/project/netbox-cabinet-view/>

---

## 7. The owner's decisions (2026-12-04, as recommended)

1. **Stacks (§3.3):** one logical switch node, with one table and a `member` column, and the members as
   rack items. It follows how the stack is configured and lets a port-channel span members. Each port's
   physical place stays derivable through `member`. The alternative, a table per member as in NetBox, was
   not taken.
2. **Hardware models (§3.5):** now, together with the inventory work.
   - An unmanaged switch is known only by its datasheet.
   - A faceplate needs the empty ports.
   - Writing every port of every switch by hand is the burden models remove.

   A device's own rows stay valid without a model.
3. **Provenance (§3.6):** a `source` per row, defaulting to the device's `:SOURCE:`. When one row has
   facts from two sources that disagree, they are two claims, and the model's conflict rules already cover
   that. Sources per cell were not taken.
4. **The region collapse (§4.2):** by on-screen size, the semantic-zoom rule that #1163's rack zoom
   already uses. The threshold is set from B13's usability check, not guessed.
