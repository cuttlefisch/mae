//! The floors view's test estate generator (ADR-122 "The generator").
//!
//! A seeded, deterministic writer of the estate's shape: a company with
//! sites, racks, servers, hypervisors, VMs, VLANs, subnets, addresses, a
//! handful of services, and runbook procedures composed of steps. It writes
//! org text, one file per kind, so what it makes goes through the same
//! ingest as any KB.
//!
//! - The committed estate (`tests/fixtures/floor-estate`) is this generator
//!   at [`Params::BASE`], plus hand-written `seeds.org` files that add every
//!   seeded case and its near miss. Only that estate's hand-written oracle
//!   gates (`floor_estate.rs`); this generator never does.
//! - At size (150 to 20,000 nodes) it feeds the benchmark job and the
//!   stability tests.
//!
//! Every name is invented, and every address is in an RFC 5737
//! documentation range (192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24). The
//! three ranges hold 762 addresses; past that, components are left without
//! one rather than given a duplicate, so the generator never makes an
//! address conflict by accident (one is a seeded case).

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The estate's shape.
#[derive(Debug, Clone, Copy)]
pub struct Params {
    pub sites: usize,
    pub racks_per_site: usize,
    pub servers_per_rack: usize,
    pub vms_per_host: usize,
    pub vlans: usize,
    pub procedures: usize,
    pub seed: u64,
}

impl Params {
    /// The committed estate's shape (about 150 nodes with the seeds).
    pub const BASE: Params = Params {
        sites: 2,
        racks_per_site: 2,
        servers_per_rack: 2,
        vms_per_host: 3,
        vlans: 6,
        procedures: 4,
        seed: 1,
    };

    /// A shape of about `nodes` map nodes, for the benchmark.
    pub fn sized(nodes: usize) -> Params {
        // Per server: itself, a hypervisor and 3 VMs, plus their 4
        // addresses while the 762 documentation addresses last.
        const ADDRS: usize = 762;
        let servers = if nodes <= ADDRS / 4 * 9 {
            nodes / 9
        } else {
            // ... and about one more for its share of racks, PDUs,
            // switches, VLANs and subnets.
            (nodes - ADDRS) / 6
        }
        .max(4);
        let sites = (servers / 64).clamp(2, 26);
        let racks_per_site = (servers / sites / 8).max(1);
        let servers_per_rack = servers.div_ceil(sites * racks_per_site);
        Params {
            sites,
            racks_per_site,
            servers_per_rack,
            vms_per_host: 3,
            vlans: (servers / 16).clamp(6, 4000),
            procedures: (servers / 8).max(4),
            seed: 1,
        }
    }
}

/// KB directory -> file name -> org text.
pub type Estate = BTreeMap<&'static str, BTreeMap<String, String>>;

/// One node as a headline: title, id, kind, then drawer properties.
fn node(out: &mut String, title: &str, id: &str, kind: &str, props: &[(&str, String)]) {
    let _ = write!(out, "* {title}\n:PROPERTIES:\n:ID: {id}\n:KIND: {kind}\n");
    for (k, v) in props {
        let _ = writeln!(out, ":{k}: {v}");
    }
    out.push_str(":END:\n\n");
}

fn link(id: &str, label: &str) -> String {
    format!("[[id:{id}][{label}]]")
}

/// The `n`th documentation address (0-based), or none past the 762.
fn address(n: usize) -> Option<String> {
    let nets = ["192.0.2", "198.51.100", "203.0.113"];
    let (net, host) = (n / 254, n % 254 + 1);
    nets.get(net).map(|p| format!("{p}.{host}"))
}

/// A small deterministic generator (an LCG): the same seed, the same estate.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

fn site_name(s: usize) -> char {
    (b'a' + s as u8) as char
}

/// Ids the generated estate holds, for the parts that refer across kinds.
#[derive(Default)]
struct Ids {
    servers: Vec<String>,
    hypervisors: Vec<String>,
    vms: Vec<String>,
    switches: Vec<String>,
    vlans: Vec<String>,
}

/// Write the estate for `p`.
pub fn estate(p: Params) -> Estate {
    let mut ids = Ids::default();
    let (mut site, mut hw, mut platform) = (String::new(), String::new(), String::new());
    for s in 0..p.sites {
        site_and_hardware(&mut site, &mut hw, &mut platform, &mut ids, p, s);
    }
    let mut net = String::new();
    network(&mut net, &mut ids, p);
    let mut vms = String::new();
    virtual_machines(&mut vms, &mut ids, p);
    let mut addrs = String::new();
    addresses(&mut addrs, &ids);
    let mut svc = String::new();
    services(&mut svc, &ids);
    let mut map = BTreeMap::new();
    for (name, text) in [
        ("site.org", site),
        ("hardware.org", hw),
        ("platform.org", platform),
        ("network.org", net),
        ("vms.org", vms),
        ("addresses.org", addrs),
        ("services.org", svc),
    ] {
        map.insert(name.to_string(), text);
    }
    let mut runbooks = BTreeMap::new();
    runbooks.insert("procedures.org".to_string(), procedures(&ids, p));
    BTreeMap::from([("map", map), ("runbooks", runbooks)])
}

fn site_and_hardware(
    site: &mut String,
    hw: &mut String,
    platform: &mut String,
    ids: &mut Ids,
    p: Params,
    s: usize,
) {
    let c = site_name(s);
    let up = c.to_ascii_uppercase();
    let room = format!("room:{c}");
    node(site, &format!("Room {up}"), &room, "room", &[]);
    for r in 1..=p.racks_per_site {
        let (rack, pdu) = (format!("rack:{c}{r}"), format!("pdu:{c}{r}"));
        node(
            site,
            &format!("PDU {up}{r}"),
            &pdu,
            "pdu",
            &[("IN_ROOM", link(&room, "room"))],
        );
        node(
            site,
            &format!("Rack {up}{r}"),
            &rack,
            "rack",
            &[
                ("IN_ROOM", link(&room, "room")),
                ("POWERED_BY", link(&pdu, "pdu")),
            ],
        );
        let sw = format!("sw:{c}{r}");
        node(
            hw,
            &format!("Switch {up}{r}"),
            &sw,
            "switch",
            &[("IN_RACK", link(&rack, "rack"))],
        );
        ids.switches.push(sw);
        for k in 1..=p.servers_per_rack {
            let (srv, hv) = (format!("srv:{c}{r}-{k}"), format!("hv:{c}{r}-{k}"));
            node(
                hw,
                &format!("Server {up}{r}-{k}"),
                &srv,
                "server",
                &[("IN_RACK", link(&rack, "rack"))],
            );
            node(
                platform,
                &format!("Hypervisor {up}{r}-{k}"),
                &hv,
                "hypervisor",
                &[("HOSTED_ON", link(&srv, "server"))],
            );
            ids.servers.push(srv);
            ids.hypervisors.push(hv);
        }
    }
    let rack1 = format!("rack:{c}1");
    node(
        hw,
        &format!("Firewall {up}"),
        &format!("fw:{c}"),
        "firewall",
        &[("IN_RACK", link(&rack1, "rack"))],
    );
    node(
        hw,
        &format!("Access switches {up}"),
        &format!("acc:{c}"),
        "access-switches",
        &[("IN_RACK", link(&rack1, "rack")), ("COUNT", "20".into())],
    );
}

fn network(out: &mut String, ids: &mut Ids, p: Params) {
    for v in 1..=p.vlans {
        let vlan = format!("vlan:{v}");
        let sw = &ids.switches[(v - 1) % ids.switches.len()];
        node(
            out,
            &format!("VLAN {v}"),
            &vlan,
            "vlan",
            &[("CARRIED_BY", link(sw, "switch"))],
        );
        node(
            out,
            &format!("Subnet {v}"),
            &format!("subnet:{v}"),
            "subnet",
            &[("IN_VLAN", link(&vlan, "vlan"))],
        );
        ids.vlans.push(vlan);
    }
}

fn virtual_machines(out: &mut String, ids: &mut Ids, p: Params) {
    let mut n = 0;
    for hv in ids.hypervisors.clone() {
        for _ in 0..p.vms_per_host {
            n += 1;
            let vm = format!("vm:{n:03}");
            node(
                out,
                &format!("VM {n:03}"),
                &vm,
                "vm",
                &[("HOSTED_ON", link(&hv, "hypervisor"))],
            );
            ids.vms.push(vm);
        }
    }
    let first = ids.servers.first().cloned().unwrap_or_default();
    node(
        out,
        "Container host",
        "ctr:1",
        "container-host",
        &[("HOSTED_ON", link(&first, "server"))],
    );
    let site_a: Vec<String> = ids
        .hypervisors
        .iter()
        .filter(|h| h.starts_with("hv:a"))
        .map(|h| link(h, "hv"))
        .collect();
    node(
        out,
        "Production cluster",
        "cluster:prod",
        "cluster",
        &[("HAS_MEMBER", site_a.join(" "))],
    );
}

/// One address per server and VM, while the documentation ranges last.
fn addresses(out: &mut String, ids: &Ids) {
    let vlans = ids.vlans.len().max(1);
    for (n, target) in ids.servers.iter().chain(&ids.vms).enumerate() {
        let Some(addr) = address(n) else { break };
        node(
            out,
            &addr,
            &format!("addr:{}", n + 1),
            "address",
            &[
                (
                    "IN_SUBNET",
                    link(&format!("subnet:{}", n % vlans + 1), "subnet"),
                ),
                ("ASSIGNED_TO", link(target, "host")),
            ],
        );
    }
}

fn services(out: &mut String, ids: &Ids) {
    let vm = |i: usize| ids.vms.get(i).cloned().unwrap_or_default();
    let on = |v: String| vec![("RUNS_ON", link(&v, "vm"))];
    node(out, "DNS 1", "svc:dns-1", "service", &on(vm(0)));
    node(out, "DNS 2", "svc:dns-2", "service", &on(vm(1)));
    node(out, "Directory", "svc:directory", "service", &on(vm(2)));
    node(out, "Object storage", "svc:storage", "service", &on(vm(3)));
    node(out, "Database", "svc:db", "service", &on(vm(4)));
    node(
        out,
        "Web application",
        "svc:web",
        "service",
        &[
            ("RUNS_ON", link(&vm(5), "vm")),
            (
                "USES",
                format!("{} {}", link("svc:db", "db"), link("svc:dns-1", "dns")),
            ),
        ],
    );
    node(
        out,
        "Monitoring",
        "svc:monitoring",
        "service",
        &[("RUNS_ON", link("ctr:1", "ctr"))],
    );
}

/// Procedures, each of two steps; each step covers one component, chosen
/// by the seed among servers, VMs and VLANs.
fn procedures(ids: &Ids, p: Params) -> String {
    let mut rng = Rng(p.seed);
    let pool: Vec<&String> = ids
        .servers
        .iter()
        .chain(&ids.vms)
        .chain(&ids.vlans)
        .collect();
    let mut out = String::new();
    for i in 1..=p.procedures {
        let steps: Vec<String> = (1..=2).map(|k| format!("step:{i}-{k}")).collect();
        let has = steps
            .iter()
            .map(|s| link(s, "step"))
            .collect::<Vec<_>>()
            .join(" ");
        node(
            &mut out,
            &format!("Procedure {i}"),
            &format!("proc:{i}"),
            "procedure",
            &[("HAS_STEP", has)],
        );
        for s in &steps {
            let target = pool[rng.below(pool.len())];
            node(
                &mut out,
                &format!("Step {s}"),
                s,
                "step",
                &[("COVERS", link(target, "target"))],
            );
        }
    }
    out
}
