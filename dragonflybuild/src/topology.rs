//! The dragonfly as the core sees it (topocore::fabric): names, device
//! ids, wiring and addresses from definitions.txt, and the bring-up order.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use serde_json::Value;
use topocore::fabric::{End, Interface, Link, Router, Topology, Vars};
use topocore::plan::{self, Links, Part, PlanFile, RouterLinks, StepFile};
use topocore::settings::Ipv6Prefix;

use crate::sizing::Size;

/// Link classes.
pub const LOCAL: &str = "local";
pub const GLOBAL: &str = "global";

/// The only role.
pub const ROLE: &str = "router";

/// Router `number` of group `group`, both from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Node {
    pub group: u32,
    pub number: u32,
}

impl Node {
    /// dr0103 -> 0103.
    pub fn device_id(&self) -> String {
        format!("{:02}{:02}", self.group, self.number)
    }

    pub fn name(&self) -> String {
        format!("dr{}", self.device_id())
    }

    pub fn loopback_v4(&self) -> Ipv4Addr {
        Ipv4Addr::new(10, 10, self.group as u8, self.number as u8)
    }

    pub fn loopback_v6(&self, prefix: &Ipv6Prefix) -> String {
        let d = self.device_id();
        format!("{}:10:{d}::{d}", prefix.block(0x10))
    }

    /// Labels (containerlab, routers.json).
    pub fn labels(&self) -> Vec<(String, String)> {
        vec![
            ("role".to_string(), ROLE.to_string()),
            ("group".to_string(), self.group.to_string()),
        ]
    }

    /// What templates see of the node (and of it as a `peer`).
    pub fn vars(&self, prefix: &Ipv6Prefix) -> Vars {
        let mut v = Vars::new();
        let mut put = |k: &str, x: Value| {
            v.insert(k.to_string(), x);
        };
        put("name", self.name().into());
        put("role", ROLE.into());
        put("device_id", self.device_id().into());
        put("group", self.group.into());
        put("number", self.number.into());
        put("loopback_v4", self.loopback_v4().to_string().into());
        put("loopback_v6", self.loopback_v6(prefix).into());
        v
    }
}

/// Every router, group by group.
pub fn nodes(size: &Size) -> Vec<Node> {
    (1..=size.groups)
        .flat_map(|group| (1..=size.routers).map(move |number| Node { group, number }))
        .collect()
}

/// One end of a planned link: node, port, address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedEnd {
    pub node: Node,
    pub port: u32,
    pub ipv6: String,
}

/// A link: its two ends (lower router first) and class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedLink {
    pub a: PlannedEnd,
    pub b: PlannedEnd,
    pub class: &'static str,
}

/// Where global port `k` (0 .. a x h - 1) of group `i` goes: the group,
/// and the global port there. Ports from G - 1 on are unused.
pub fn global_peer(size: &Size, i: u32, k: u32) -> Option<(u32, u32)> {
    let g = size.groups;
    (k <= g - 2).then(|| ((i - 1 + k + 1) % g + 1, g - 2 - k))
}

/// The router and port that are global port `k` of `group`.
pub fn global_port(size: &Size, group: u32, k: u32) -> (Node, u32) {
    let node = Node {
        group,
        number: k / size.global + 1,
    };
    (node, size.routers + k % size.global)
}

/// Every link: each group's local mesh, then the global links.
pub fn links(size: &Size, prefix: &Ipv6Prefix) -> Vec<PlannedLink> {
    let mut out = Vec::new();
    let end = |node: Node, port: u32, ipv6: String| PlannedEnd { node, port, ipv6 };
    // On router x, the link to y uses port y when y < x, else y - 1.
    for group in 1..=size.groups {
        for x in 1..=size.routers {
            for y in x + 1..=size.routers {
                let subnet = format!("{}:{group:02}:{x:02}{y:02}::", prefix.block(0x1));
                out.push(PlannedLink {
                    a: end(Node { group, number: x }, y - 1, format!("{subnet}{x}")),
                    b: end(Node { group, number: y }, x, format!("{subnet}{y}")),
                    class: LOCAL,
                });
            }
        }
    }
    // Global port k of group i goes to group i + k + 1 (wrapping round).
    for i in 1..=size.groups {
        for k in 0..size.routers * size.global {
            let Some((j, kj)) = global_peer(size, i, k) else {
                continue;
            };
            if j < i {
                continue;
            }
            let (a, pa) = global_port(size, i, k);
            let (b, pb) = global_port(size, j, kj);
            let subnet = format!("{}:{i:02}{j:02}::", prefix.block(0x2));
            out.push(PlannedLink {
                a: end(a, pa, format!("{subnet}{}", a.device_id())),
                b: end(b, pb, format!("{subnet}{}", b.device_id())),
                class: GLOBAL,
            });
        }
    }
    out
}

/// The bring-up order: for each group its local mesh, then its global
/// links (joining it to the groups before it).
pub fn plan(size: &Size) -> PlanFile {
    let all = nodes(size);
    let mut steps = Vec::new();
    for g in 1..=size.groups {
        let part = Part::new("group", Some(g.into()));
        let routers = |links: Links| -> Vec<RouterLinks> {
            all.iter()
                .filter(|n| n.group == g)
                .map(|n| RouterLinks {
                    name: n.name(),
                    links: links.clone(),
                })
                .collect()
        };
        steps.push(StepFile {
            name: format!("group {g} local"),
            part: part.clone(),
            phase: "local".to_string(),
            routers: routers(Links::Classes(vec![LOCAL.to_string()])),
        });
        steps.push(StepFile {
            name: format!("group {g} uplinks"),
            part,
            phase: plan::UPLINKS.to_string(),
            routers: routers(Links::All),
        });
    }
    // The first and last router see the whole lab change.
    let mut watch: Vec<String> = [all.first(), all.last()]
        .into_iter()
        .flatten()
        .map(Node::name)
        .collect();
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
        ("routers_per_group", size.routers),
        ("global_per_router", size.global),
    ] {
        lab_vars.insert(k.to_string(), v.into());
    }
    Topology {
        kind: "dragonfly".to_string(),
        summary: format!(
            "{} groups of {} routers, {} global ports per router",
            size.groups, size.routers, size.global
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
                    role: ROLE.to_string(),
                    labels: n.labels(),
                    checked: true,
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
