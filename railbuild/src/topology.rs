//! The rail topology as the core sees it (topocore::fabric): names,
//! device ids, wiring and addresses from definitions.txt, and the
//! bring-up order.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use serde_json::Value;
use topocore::fabric::{End, Interface, Link, Router, Topology, Vars};
use topocore::plan::{self, CHUNK, Links, Part, PlanFile, RouterLinks, StepFile};
use topocore::settings::Ipv6Prefix;

use crate::sizing::Size;

/// Link classes.
pub const RAIL: &str = "rail";
pub const UPLINK: &str = "uplink";
pub const SERVER: &str = "server";

/// A node of the lab, numbered from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Node {
    /// NIC `rail` of server `server` in group `group` (role leaf).
    Nic { group: u32, server: u32, rail: u32 },
    /// The rail switch of `plane`, `group`, `rail` (role spine).
    Spine { plane: u32, group: u32, rail: u32 },
    /// Fabric router `number` of `plane` (role fabric).
    Fabric { plane: u32, number: u32 },
}

/// A server's id: [group][server], both padded (0103).
pub fn server_id(group: u32, server: u32) -> String {
    format!("{group:02}{server:02}")
}

impl Node {
    pub fn role(&self) -> &'static str {
        match self {
            Node::Nic { .. } => "leaf",
            Node::Spine { .. } => "spine",
            Node::Fabric { .. } => "fabric",
        }
    }

    /// le01031 -> 01031, sp1011 -> 1011, fa0101 -> 0101.
    pub fn device_id(&self) -> String {
        match *self {
            Node::Nic {
                group,
                server,
                rail,
            } => format!("{}{rail}", server_id(group, server)),
            Node::Spine { plane, group, rail } => format!("{plane}{group:02}{rail}"),
            Node::Fabric { plane, number } => format!("{plane:02}{number:02}"),
        }
    }

    pub fn name(&self) -> String {
        let prefix = match self {
            Node::Nic { .. } => "le",
            Node::Spine { .. } => "sp",
            Node::Fabric { .. } => "fa",
        };
        format!("{prefix}{}", self.device_id())
    }

    pub fn loopback_v4(&self) -> Ipv4Addr {
        let o = |n: u32| n as u8;
        match *self {
            Node::Nic {
                group,
                server,
                rail,
            } => Ipv4Addr::new(10, o(group), o(server), o(rail)),
            Node::Spine { plane, group, rail } => {
                Ipv4Addr::new(10, o(20 + plane), o(group), o(rail))
            }
            Node::Fabric { plane, number } => Ipv4Addr::new(10, 30, o(plane), o(number)),
        }
    }

    pub fn loopback_v6(&self, prefix: &Ipv6Prefix) -> String {
        match *self {
            Node::Nic {
                group,
                server,
                rail,
            } => format!(
                "{}:10:{}::{rail}",
                prefix.block(0x10),
                server_id(group, server)
            ),
            Node::Spine { .. } => {
                let d = self.device_id();
                format!("{}:11:{d}::{d}", prefix.block(0x11))
            }
            Node::Fabric { .. } => {
                let d = self.device_id();
                format!("{}:12:{d}::{d}", prefix.block(0x12))
            }
        }
    }

    /// Labels (containerlab, routers.json).
    pub fn labels(&self) -> Vec<(String, String)> {
        let l = |k: &str, v: String| (k.to_string(), v);
        let mut out = vec![l("role", self.role().to_string())];
        match *self {
            Node::Nic {
                group,
                server,
                rail,
            } => out.extend([
                l("group", group.to_string()),
                l("server", server_id(group, server)),
                l("rail", rail.to_string()),
            ]),
            Node::Spine { plane, group, rail } => out.extend([
                l("group", group.to_string()),
                l("rail", rail.to_string()),
                l("plane", plane.to_string()),
            ]),
            Node::Fabric { plane, .. } => out.push(l("plane", plane.to_string())),
        }
        out
    }

    /// What templates see of the node (and of it as a `peer`).
    pub fn vars(&self, prefix: &Ipv6Prefix) -> Vars {
        let mut v = Vars::new();
        let mut put = |k: &str, x: Value| {
            v.insert(k.to_string(), x);
        };
        put("name", self.name().into());
        put("role", self.role().into());
        put("device_id", self.device_id().into());
        match *self {
            Node::Nic {
                group,
                server,
                rail,
            } => {
                put("group", group.into());
                put("server", server.into());
                put("server_id", server_id(group, server).into());
                put("rail", rail.into());
            }
            Node::Spine { plane, group, rail } => {
                put("plane", plane.into());
                put("group", group.into());
                put("rail", rail.into());
            }
            Node::Fabric { plane, number } => {
                put("plane", plane.into());
                put("number", number.into());
            }
        }
        put("loopback_v4", self.loopback_v4().to_string().into());
        put("loopback_v6", self.loopback_v6(prefix).into());
        v
    }
}

/// Every node, in the order they are written: NICs, rail switches, fabric
/// routers.
pub fn nodes(size: &Size) -> Vec<Node> {
    let mut out = Vec::new();
    for group in 1..=size.groups {
        for server in 1..=size.servers {
            for rail in 1..=size.rails {
                out.push(Node::Nic {
                    group,
                    server,
                    rail,
                });
            }
        }
    }
    for plane in 1..=size.planes {
        for group in 1..=size.groups {
            for rail in 1..=size.rails {
                out.push(Node::Spine { plane, group, rail });
            }
        }
    }
    for plane in 1..=size.planes {
        for number in 1..=size.fabric {
            out.push(Node::Fabric { plane, number });
        }
    }
    out
}

/// One end of a planned link: node, port, address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedEnd {
    pub node: Node,
    pub port: u32,
    pub ipv6: String,
}

/// A link: its two ends (lower tier first) and class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedLink {
    pub a: PlannedEnd,
    pub b: PlannedEnd,
    pub class: &'static str,
}

/// Every link: NIC-rail switch, rail switch-fabric, then server links.
pub fn links(size: &Size, prefix: &Ipv6Prefix) -> Vec<PlannedLink> {
    let mut out = Vec::new();
    let end = |node: Node, port: u32, ipv6: String| PlannedEnd { node, port, ipv6 };
    // NIC port p -> plane p; rail switch port = server number.
    for group in 1..=size.groups {
        for server in 1..=size.servers {
            let sid = server_id(group, server);
            for rail in 1..=size.rails {
                let nic = Node::Nic {
                    group,
                    server,
                    rail,
                };
                for plane in 1..=size.planes {
                    let spine = Node::Spine { plane, group, rail };
                    let subnet = format!("{}:{}:{sid}::", prefix.block(0x1), spine.device_id());
                    out.push(PlannedLink {
                        a: end(nic, plane, format!("{subnet}{sid}:{rail}")),
                        b: end(spine, server, format!("{subnet}{}", spine.device_id())),
                        class: RAIL,
                    });
                }
            }
        }
    }
    // Rail switch port S + u -> fabric u; fabric port (group - 1) x R + rail.
    for plane in 1..=size.planes {
        for group in 1..=size.groups {
            for rail in 1..=size.rails {
                let spine = Node::Spine { plane, group, rail };
                for number in 1..=size.fabric {
                    let fabric = Node::Fabric { plane, number };
                    let (s, f) = (spine.device_id(), fabric.device_id());
                    let subnet = format!("{}:{s}:{f}::", prefix.block(0x2));
                    out.push(PlannedLink {
                        a: end(spine, size.servers + number, format!("{subnet}{s}")),
                        b: end(
                            fabric,
                            (group - 1) * size.rails + rail,
                            format!("{subnet}{f}"),
                        ),
                        class: UPLINK,
                    });
                }
            }
        }
    }
    // Every pair of NICs in a server, after the plane ports.
    if size.server_links {
        let port = |me: u32, other: u32| size.planes + if other < me { other } else { other - 1 };
        for group in 1..=size.groups {
            for server in 1..=size.servers {
                let sid = server_id(group, server);
                for r1 in 1..=size.rails {
                    for r2 in r1 + 1..=size.rails {
                        let nic = |rail| Node::Nic {
                            group,
                            server,
                            rail,
                        };
                        let subnet = format!("{}:{sid}:{r1}{r2}::", prefix.block(0x3));
                        out.push(PlannedLink {
                            a: end(nic(r1), port(r1, r2), format!("{subnet}{r1}")),
                            b: end(nic(r2), port(r2, r1), format!("{subnet}{r2}")),
                            class: SERVER,
                        });
                    }
                }
            }
        }
    }
    out
}

/// The bring-up order: fabric routers (in chunks), then for each group
/// its rails (NICs, and rail switches' rail links), then its uplinks.
pub fn plan(size: &Size) -> PlanFile {
    let all = nodes(size);
    let names = |f: &dyn Fn(&Node) -> bool| -> Vec<String> {
        all.iter().filter(|n| f(n)).map(Node::name).collect()
    };
    let routers = |names: &[String], links: &Links| -> Vec<RouterLinks> {
        names
            .iter()
            .map(|n| RouterLinks {
                name: n.clone(),
                links: links.clone(),
            })
            .collect()
    };
    let mut steps = Vec::new();
    let fabric = names(&|n| matches!(n, Node::Fabric { .. }));
    let chunks: Vec<&[String]> = fabric.chunks(CHUNK).collect();
    for (k, chunk) in chunks.iter().enumerate() {
        steps.push(StepFile {
            name: if chunks.len() == 1 {
                "fabric".to_string()
            } else {
                format!("fabric {} of {}", k + 1, chunks.len())
            },
            part: Part::new("fabric", None),
            phase: String::new(),
            routers: routers(chunk, &Links::All),
        });
    }
    for g in 1..=size.groups {
        let part = Part::new("group", Some(g.into()));
        let nics = names(&|n| matches!(*n, Node::Nic { group, .. } if group == g));
        let spines = names(&|n| matches!(*n, Node::Spine { group, .. } if group == g));
        let mut rails = routers(&nics, &Links::All);
        rails.extend(routers(
            &spines,
            &if size.fabric == 0 {
                Links::All
            } else {
                Links::Classes(vec![RAIL.to_string()])
            },
        ));
        steps.push(StepFile {
            name: format!("group {g} rails"),
            part: part.clone(),
            phase: "rails".to_string(),
            routers: rails,
        });
        if size.fabric > 0 {
            steps.push(StepFile {
                name: format!("group {g} uplinks"),
                part,
                phase: plan::UPLINKS.to_string(),
                routers: routers(&spines, &Links::All),
            });
        }
    }
    // The first and last NIC and fabric router (rail switches without a
    // fabric tier) see the whole lab change.
    let mut watch = Vec::new();
    let nics = names(&|n| matches!(n, Node::Nic { .. }));
    let top = if fabric.is_empty() {
        names(&|n| matches!(n, Node::Spine { .. }))
    } else {
        fabric.clone()
    };
    for list in [&nics, &top] {
        watch.extend(list.first().cloned());
        watch.extend(list.last().cloned());
    }
    watch.dedup();
    PlanFile {
        format: plan::FORMAT,
        watch,
        steps,
    }
}

/// The whole lab, as the core sees it.
pub fn topology(size: &Size, prefix: Ipv6Prefix) -> Topology {
    let links = links(size, &prefix);
    let mut interfaces: BTreeMap<Node, Vec<Interface>> = BTreeMap::new();
    for l in &links {
        for (me, peer) in [(&l.a, &l.b), (&l.b, &l.a)] {
            interfaces.entry(me.node).or_default().push(Interface {
                port: me.port,
                ipv6: me.ipv6.clone(),
                prefix_len: 64,
                peer: peer.node.name(),
                peer_port: peer.port,
                peer_ipv6: peer.ipv6.clone(),
                class: l.class.to_string(),
            });
        }
    }
    let mut lab_vars = Vars::new();
    for (k, v) in [
        ("groups", size.groups),
        ("servers_per_group", size.servers),
        ("nics_per_server", size.rails),
        ("planes", size.planes),
        ("fabric_per_plane", size.fabric),
    ] {
        lab_vars.insert(k.to_string(), v.into());
    }
    lab_vars.insert("server_links".to_string(), size.server_links.into());
    lab_vars.insert("variant".to_string(), size.variant().name().into());
    Topology {
        kind: "rail".to_string(),
        summary: format!(
            "{}, {} groups of {} servers with {} NICs, {} planes, {} fabric routers per plane{}",
            size.variant().name(),
            size.groups,
            size.servers,
            size.rails,
            size.planes,
            size.fabric,
            if size.server_links {
                ", server links"
            } else {
                ""
            }
        ),
        prefix,
        lab_vars,
        routers: nodes(size)
            .into_iter()
            .map(|n| {
                let mut list = interfaces.remove(&n).unwrap_or_default();
                list.sort_by_key(|i| i.port);
                Router {
                    name: n.name(),
                    role: n.role().to_string(),
                    labels: n.labels(),
                    checked: matches!(n, Node::Nic { .. }),
                    vars: n.vars(&prefix),
                    interfaces: list,
                }
            })
            .collect(),
        links: links
            .iter()
            .map(|l| Link {
                a: End {
                    node: l.a.node.name(),
                    port: l.a.port,
                },
                b: End {
                    node: l.b.node.name(),
                    port: l.b.port,
                },
            })
            .collect(),
        workloads: Vec::new(),
        plan: plan(size),
        warnings: size.warning().into_iter().collect(),
    }
}
