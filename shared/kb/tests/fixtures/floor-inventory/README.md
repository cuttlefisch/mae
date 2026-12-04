# The inventory estate (ADR-121 Amendment 1, ADR-122 Amendment 2)

An invented company's whole inventory in one map KB (`map/`, `:KB_ID:` `1a7e…0001`, type
`type:inventory-map`). Every name is invented. Every address is in an RFC 5737 documentation range.
It is hand-written, and the oracle in `tests/floor_inventory.rs` is written by hand from these files.

## The floors, bottom first

| Floor | What is on it |
|---|---|
| Physical | a site, a building, two areas, the server room (2 racks), the lab (4 racks), the open-plan office (4 desks), two meeting rooms, UPS units, servers, a NAS on a shelf, a screen, a laptop |
| Data link | three switches (two stacked across racks), two access points, three VLANs |
| Network | three subnets, the edge firewall, a lab router |
| Hosts | two hypervisors on their servers, four VMs, a bare-metal OS |
| Services and applications | one service with two instances (a region), three applications |
| Organisation | a team and a person |

Containment is placement at every depth (`located-in`, `installed-in`, `runs-on`, `hosted-on`,
all `0..1`). Devices with ports carry a `ports` record table.

## Seeded cases, each with its near miss

| Case | Seed | Near miss |
|---|---|---|
| A link between a region and its own contents | `rack:l1` `powered-by` `ups:l1`, which is in `rack:l1` | `dev:s1-1` `powered-by` `ups:s1`: both in `rack:s1`, neither contains the other |
| Two placement targets | `dev:bench-1` in `rack:l3` and `room:lab` | `dev:nas-1` in `room:lab` only, in no rack |
| Placed in a room, not a rack | `ap:orion` in `room:orion` | `sw:s1` in `rack:s1` |
| Unplaced | `dev:laptop-1` | `desk:1` in `room:open-plan` |
| A service on two hosts | `svc:web`, a region over `inst:web-a` and `inst:web-b` | `app:db`, one node on one VM |
| A port conflict | `sw:s2` `ge-4` names `dev:l2-1` `eno1`, which names `sw:l1` `ge-1` | `sw:l1` `ge-1` and `dev:l2-1` `eno1` name each other |
| One-sided | `sw:s2` `ge-3` names `dev:s2-1` `eno2`, whose peer is empty | `sw:s2` `ge-1` and `dev:s2-1` `eno1`, confirmed |
| A shared port | `dev:s1-1` `vmbr0` lists two VMs; each VM's `net0` names it | `ap:orion` `wlan0` and the laptop's `wifi`, neither naming the other's port |
| A bond | `dev:s1-2` `eno1` and `eno2` in `bond0`, which has no peer | `sw:s1`/`sw:s2` `ge-7`/`ge-8` in `ae1` |
| Logical interfaces | `fw:edge` `port1.10` on `port1`; `port2`, `port3` and `internal.30` on `internal` | `wan1`, a physical port with no parent |
| Two items on one U (E6) | `dev:array-l4` and `ups:l4` both on U04–05: listed in a conflict, neither drawn at a U | `sw:s1` on U42 over `fw:edge` on U41: touching, on different floors, no conflict |
| One item on several Us | `dev:panels-l4` on U28, 25, 22 and 14 | `dev:s1-1` on one span, U20–19 |
| In a rack, on no U | `dev:modem-s2` on the shelf; `dev:tower-l4` free-standing | `dev:nas-1` on a shelf in the lab, in no rack: no position at all |
| Items sharing a shelf on Us | `dev:media-1` and `dev:media-2` both on the shelf at U10–9 | `dev:array-l4` and `ups:l4` on U04–05 as plain Us: a conflict |
| Position unstated | `dev:kvm-l4`, in `rack:l4` with no `RACK_U`: not an error | `dev:bench-1` states U10 but rests on two things: `not-in-elevation` |
| Rack heights | `rack:l1` and `rack:l2` state 24 | the other racks state none and take the type's 42 |
