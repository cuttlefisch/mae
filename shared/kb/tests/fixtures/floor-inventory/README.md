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
