//! Data model: routers (nodes) and the links between them, computed from the
//! rules in definitions.txt.
//!
//! Links are the single source of truth. Each node's interfaces are derived
//! from the links, so the two ends of a link always agree.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use crate::sizing::{LEAVES_PER_POD, ROUTERS_PER_PLANE, SPINES_PER_POD, Sizing};
use topocore::settings::Ipv6Prefix;

/// First spine router number in a pod (spines are 33-48).
pub const FIRST_SPINE: u32 = 33;
/// First spine port facing the planes (spine ports 17-32).
pub const FIRST_SPINE_UPLINK: u32 = 17;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    Leaf,
    Spine,
    Plane,
    /// A host attached to leaves (see crate::placement); not a router.
    Workload,
}

impl Role {
    /// Name prefix: le, sp, fa.
    pub fn prefix(self) -> &'static str {
        match self {
            Role::Leaf => "le",
            Role::Spine => "sp",
            Role::Plane => "fa",
            Role::Workload => "wk",
        }
    }
}

/// Identifies a router by its raw numbers.
/// `group` is the pod number (leaf, spine) or plane number (plane).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId {
    pub role: Role,
    pub group: u32,
    pub number: u32,
}

impl NodeId {
    pub fn leaf(pod: u32, number: u32) -> Self {
        NodeId {
            role: Role::Leaf,
            group: pod,
            number,
        }
    }
    pub fn spine(pod: u32, number: u32) -> Self {
        NodeId {
            role: Role::Spine,
            group: pod,
            number,
        }
    }
    pub fn plane(plane: u32, number: u32) -> Self {
        NodeId {
            role: Role::Plane,
            group: plane,
            number,
        }
    }

    pub fn workload(pod: u32, number: u32) -> Self {
        NodeId {
            role: Role::Workload,
            group: pod,
            number,
        }
    }

    /// Device id: group and number, each padded to two digits (four
    /// characters; five for workloads, whose numbers are 100-999).
    pub fn device_id(&self) -> String {
        format!("{:02}{:02}", self.group, self.number)
    }

    /// Router name, e.g. le0101, sp0133, fa0216.
    pub fn name(&self) -> String {
        format!("{}{}", self.role.prefix(), self.device_id())
    }

    /// IPv4 loopback: 10.10.pod.number (leaf, spine), 10.11.plane.number
    /// (plane), 10.12.pod.(number - 100) (workload). Never padded.
    pub fn loopback_v4(&self) -> Ipv4Addr {
        match self.role {
            Role::Workload => Ipv4Addr::new(
                10,
                12,
                self.group as u8,
                (self.number - crate::placement::FIRST_NUMBER) as u8,
            ),
            Role::Plane => Ipv4Addr::new(10, 11, self.group as u8, self.number as u8),
            _ => Ipv4Addr::new(10, 10, self.group as u8, self.number as u8),
        }
    }

    /// IPv6 loopback, without prefix length (/128). With the default
    /// prefix: 3fff:10:10:[dev]::[dev] (leaf, spine), 3fff:11:11:[dev]::[dev]
    /// (plane), 3fff:12:12:[pod]:[number]::[number] (workload).
    pub fn loopback_v6(&self, prefix: &Ipv6Prefix) -> String {
        if self.role == Role::Workload {
            let n = self.number;
            return format!("{}:12:{:02}:{n}::{n}", prefix.block(0x12), self.group);
        }
        let kind = if self.role == Role::Plane { 0x11 } else { 0x10 };
        let d = self.device_id();
        format!("{}:{kind:x}:{d}::{d}", prefix.block(kind))
    }
}

impl NodeId {
    /// A leaf's workload block, with prefix length: every workload subnet
    /// behind it ([block of 3]:[leaf dev]:[interface]::/64) falls inside.
    /// Default prefix: 3fff:3:[dev]::/48. None for spines and planes.
    pub fn workload_prefix(&self, prefix: &Ipv6Prefix) -> Option<String> {
        (self.role == Role::Leaf)
            .then(|| format!("{}:{}::/48", prefix.block(0x3), self.device_id()))
    }
}

/// Interface name for a port: eth01 .. eth32.
pub fn port_name(port: u32) -> String {
    format!("eth{port:02}")
}

/// One end of a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub node: NodeId,
    pub port: u32,
    /// IPv6 address, without prefix length.
    pub ipv6: String,
}

/// A point-to-point link. `a` is the lower tier (leaf, or spine on spine to
/// plane links); `b` is the upper tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub a: Endpoint,
    pub b: Endpoint,
    /// Link subnet, without prefix length, e.g. 3fff:1:0133:0101::
    pub subnet: String,
    pub prefix_len: u8,
}

impl Link {
    /// Link subnet [block of kind]:[spine dev]:[other dev]:: (default
    /// prefix: 3fff:[kind]:...), each end using its own device id as the
    /// host part.
    fn new(
        prefix: &Ipv6Prefix,
        kind: u16,
        spine: NodeId,
        a: (NodeId, u32),
        b: (NodeId, u32),
    ) -> Self {
        let other = if a.0 == spine { b.0 } else { a.0 };
        let subnet = format!(
            "{}:{}:{}::",
            prefix.block(kind),
            spine.device_id(),
            other.device_id()
        );
        let end = |(node, port): (NodeId, u32)| Endpoint {
            node,
            port,
            ipv6: format!("{subnet}{}", node.device_id()),
        };
        Link {
            a: end(a),
            b: end(b),
            subnet: subnet.clone(),
            prefix_len: 64,
        }
    }
}

/// An interface on a node, as seen from that node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub port: u32,
    pub ipv6: String,
    pub prefix_len: u8,
    pub peer: NodeId,
    pub peer_port: u32,
    pub peer_ipv6: String,
    /// The link's class (see link_class): which step of `routing apply`
    /// brings it up.
    pub class: &'static str,
}

/// Class of a link between routers: `uplink` between a spine and a plane
/// router, `inside` between a leaf and a spine.
pub fn link_class(a: Role, b: Role) -> &'static str {
    if a == Role::Plane || b == Role::Plane {
        "uplink"
    } else {
        "inside"
    }
}

/// Class of a link between a leaf and a workload.
pub const HOST_CLASS: &str = "host";

impl Interface {
    pub fn name(&self) -> String {
        port_name(self.port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: NodeId,
    /// Interfaces in port order. Unused ports are not listed.
    pub interfaces: Vec<Interface>,
}

/// A workload placed in the topology: its kind and its links, seen from
/// the workload (eth01, and eth02 when dual-homed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkloadNode {
    pub id: NodeId,
    /// Kind: a folder in the lab's workloads/.
    pub kind: String,
    /// Static route set (routes/<name>.conf), if its rule names one.
    pub routes: Option<String>,
    pub interfaces: Vec<Interface>,
}

#[derive(Debug, Clone)]
pub struct Topology {
    pub sizing: Sizing,
    /// IPv6 block all addresses come from.
    pub prefix: Ipv6Prefix,
    /// Leaves, then spines (pod by pod), then plane routers (plane by plane).
    pub nodes: Vec<Node>,
    /// Links between routers.
    pub links: Vec<Link>,
    /// Workloads, in pod and number order (none unless added with
    /// `with_workloads`). Kept apart from `nodes` and `links`: they are not
    /// routers, and router templates see them only as `workload_ports`.
    pub workloads: Vec<WorkloadNode>,
}

impl Topology {
    /// Topology using the default IPv6 block (3fff::/24).
    pub fn build(sizing: Sizing) -> Self {
        Topology::with_prefix(sizing, Ipv6Prefix::DEFAULT)
    }

    pub fn with_prefix(sizing: Sizing, prefix: Ipv6Prefix) -> Self {
        let links = build_links(&sizing, &prefix);

        let mut nodes: BTreeMap<NodeId, Vec<Interface>> = BTreeMap::new();
        for pod in 1..=sizing.pods {
            for n in 1..=LEAVES_PER_POD {
                nodes.insert(NodeId::leaf(pod, n), Vec::new());
            }
            for n in FIRST_SPINE..FIRST_SPINE + SPINES_PER_POD {
                nodes.insert(NodeId::spine(pod, n), Vec::new());
            }
        }
        for plane in 1..=sizing.planes {
            for n in 1..=ROUTERS_PER_PLANE {
                nodes.insert(NodeId::plane(plane, n), Vec::new());
            }
        }

        for link in &links {
            for (me, peer) in [(&link.a, &link.b), (&link.b, &link.a)] {
                nodes
                    .get_mut(&me.node)
                    .expect("link to unknown node")
                    .push(Interface {
                        port: me.port,
                        ipv6: me.ipv6.clone(),
                        prefix_len: link.prefix_len,
                        peer: peer.node,
                        peer_port: peer.port,
                        peer_ipv6: peer.ipv6.clone(),
                        class: link_class(me.node.role, peer.node.role),
                    });
            }
        }

        // BTreeMap orders by (role, group, number): leaves, spines, planes.
        let nodes = nodes
            .into_iter()
            .map(|(id, mut interfaces)| {
                interfaces.sort_by_key(|i| i.port);
                Node { id, interfaces }
            })
            .collect();

        Topology {
            sizing,
            prefix,
            nodes,
            links,
            workloads: Vec::new(),
        }
    }

    /// Add placed workloads (see crate::placement::place). Each link is
    /// [block of 3]:[leaf dev]:[leaf port]::/64, the leaf using its device
    /// id (`::[leaf dev]`) and the workload `::1:[number]` so the two ends
    /// can never collide (e.g. `0101` vs `101`).
    pub fn with_workloads(mut self, placed: Vec<crate::placement::Workload>) -> Self {
        let block = self.prefix.block(0x3);
        self.workloads = placed
            .into_iter()
            .map(|w| WorkloadNode {
                id: w.id,
                kind: w.kind,
                routes: w.routes,
                interfaces: w
                    .links
                    .iter()
                    .enumerate()
                    .map(|(k, a)| {
                        let subnet = format!("{block}:{}:{}::", a.leaf.device_id(), a.leaf_port);
                        Interface {
                            port: k as u32 + 1,
                            ipv6: format!("{subnet}1:{}", w.id.number),
                            prefix_len: 64,
                            peer: a.leaf,
                            peer_port: a.leaf_port,
                            peer_ipv6: format!("{subnet}{}", a.leaf.device_id()),
                            class: HOST_CLASS,
                        }
                    })
                    .collect(),
            })
            .collect();
        self
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// A leaf's workload ports, in port order, seen from the leaf (peer =
    /// the workload), with the workload's kind. Empty for other routers.
    pub fn workload_ports(&self, leaf: NodeId) -> Vec<(Interface, &str)> {
        let mut ports: Vec<(Interface, &str)> = self
            .workloads
            .iter()
            .flat_map(|w| {
                w.interfaces.iter().filter(|i| i.peer == leaf).map(|i| {
                    (
                        Interface {
                            port: i.peer_port,
                            ipv6: i.peer_ipv6.clone(),
                            prefix_len: i.prefix_len,
                            peer: w.id,
                            peer_port: i.port,
                            peer_ipv6: i.ipv6.clone(),
                            class: HOST_CLASS,
                        },
                        w.kind.as_str(),
                    )
                })
            })
            .collect();
        ports.sort_by_key(|(i, _)| i.port);
        ports
    }
}

/// All links, per the wiring rules in definitions.txt.
fn build_links(sizing: &Sizing, prefix: &Ipv6Prefix) -> Vec<Link> {
    let s = sizing.spines_per_plane();
    let mut links = Vec::new();

    for pod in 1..=sizing.pods {
        // Leaf to spine: leaf port = spine number - 32; spine port = leaf number.
        for leaf in 1..=LEAVES_PER_POD {
            for k in 1..=SPINES_PER_POD {
                let spine = NodeId::spine(pod, FIRST_SPINE - 1 + k);
                links.push(Link::new(
                    prefix,
                    0x1,
                    spine,
                    (NodeId::leaf(pod, leaf), k),
                    (spine, leaf),
                ));
            }
        }

        // Spine to plane: spine N goes to plane ((N - 33) / s) + 1; uplink
        // port u goes to plane router u - 16; on the plane router, pod P's
        // spine at position j uses port (P - 1) * s + j.
        for n in FIRST_SPINE..FIRST_SPINE + SPINES_PER_POD {
            let spine = NodeId::spine(pod, n);
            let plane = (n - FIRST_SPINE) / s + 1;
            let j = (n - FIRST_SPINE) % s + 1;
            let plane_port = (pod - 1) * s + j;
            for r in 1..=ROUTERS_PER_PLANE {
                let uplink = FIRST_SPINE_UPLINK - 1 + r;
                links.push(Link::new(
                    prefix,
                    0x2,
                    spine,
                    (spine, uplink),
                    (NodeId::plane(plane, r), plane_port),
                ));
            }
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sizing::{MAX_PODS, MIN_PODS, PORTS};
    use std::collections::HashSet;
    use std::net::Ipv6Addr;

    fn topo(pods: u32) -> Topology {
        Topology::build(Sizing::from_pods(pods).unwrap())
    }

    fn iface(t: &Topology, id: NodeId, port: u32) -> Interface {
        t.node(id)
            .unwrap()
            .interfaces
            .iter()
            .find(|i| i.port == port)
            .cloned()
            .unwrap_or_else(|| panic!("{} has no port {port}", id.name()))
    }

    #[test]
    fn names_and_device_ids() {
        assert_eq!(NodeId::leaf(1, 1).name(), "le0101");
        assert_eq!(NodeId::spine(1, 33).name(), "sp0133");
        assert_eq!(NodeId::plane(2, 16).name(), "fa0216");
        assert_eq!(NodeId::leaf(32, 16).device_id(), "3216");
        assert_eq!(port_name(1), "eth01");
        assert_eq!(port_name(32), "eth32");
    }

    /// Worked examples from definitions.txt.
    #[test]
    fn definitions_examples() {
        let t = topo(8);

        // le0101 eth01 <-> sp0133 eth01
        let i = iface(&t, NodeId::leaf(1, 1), 1);
        assert_eq!((i.peer, i.peer_port), (NodeId::spine(1, 33), 1));
        assert_eq!(i.ipv6, "3fff:1:0133:0101::0101");
        assert_eq!(i.peer_ipv6, "3fff:1:0133:0101::0133");
        assert_eq!(i.prefix_len, 64);

        // sp0133 eth17 <-> fa0101 eth01
        let i = iface(&t, NodeId::spine(1, 33), 17);
        assert_eq!((i.peer, i.peer_port), (NodeId::plane(1, 1), 1));
        assert_eq!(i.ipv6, "3fff:2:0133:0101::0133");
        assert_eq!(i.peer_ipv6, "3fff:2:0133:0101::0101");

        // loopbacks
        let sp = NodeId::spine(1, 33);
        assert_eq!(sp.loopback_v4(), Ipv4Addr::new(10, 10, 1, 33));
        assert_eq!(
            sp.loopback_v6(&Ipv6Prefix::DEFAULT),
            "3fff:10:10:0133::0133"
        );
        let fa = NodeId::plane(2, 16);
        assert_eq!(fa.loopback_v4(), Ipv4Addr::new(10, 11, 2, 16));
        assert_eq!(
            fa.loopback_v6(&Ipv6Prefix::DEFAULT),
            "3fff:11:11:0216::0216"
        );
    }

    /// Device ids are written as-is into hextets.
    #[test]
    fn ipv6_strings_parse_as_expected() {
        let i = iface(&topo(2), NodeId::leaf(1, 1), 1);
        let a: Ipv6Addr = i.ipv6.parse().unwrap();
        assert_eq!(a, Ipv6Addr::new(0x3fff, 1, 0x0133, 0x0101, 0, 0, 0, 0x0101));
    }

    /// Another block changes only the first two groups.
    #[test]
    fn other_prefix() {
        let p: Ipv6Prefix = "3fff:100::/24".parse().unwrap();
        let t = Topology::with_prefix(Sizing::from_pods(2).unwrap(), p);
        let i = iface(&t, NodeId::leaf(1, 1), 1);
        assert_eq!(i.ipv6, "3fff:101:0133:0101::0101");
        let i = iface(&t, NodeId::spine(1, 33), 17);
        assert_eq!(i.ipv6, "3fff:102:0133:0101::0133");
        assert_eq!(
            NodeId::spine(1, 33).loopback_v6(&p),
            "3fff:110:10:0133::0133"
        );
        assert_eq!(
            NodeId::plane(1, 2).loopback_v6(&p),
            "3fff:111:11:0102::0102"
        );
        assert_eq!(
            NodeId::leaf(2, 16).workload_prefix(&p).as_deref(),
            Some("3fff:103:0216::/48")
        );
        assert_eq!(
            NodeId::leaf(1, 1)
                .workload_prefix(&Ipv6Prefix::DEFAULT)
                .as_deref(),
            Some("3fff:3:0101::/48")
        );
        assert_eq!(NodeId::spine(1, 33).workload_prefix(&p), None);
        for l in &t.links {
            for e in [&l.a, &l.b] {
                let a: Ipv6Addr = e.ipv6.parse().unwrap();
                assert_eq!(
                    a.segments()[0..2],
                    [0x3fff, 0x0100 | (a.segments()[1] & 0xff)]
                );
            }
        }
    }

    /// definitions.txt: le0101 eth17 <-> wk01100 eth01.
    #[test]
    fn workload_links() {
        let sizing = Sizing::from_pods(2).unwrap();
        let rules = crate::placement::parse(
            "- kind: linux\n  leaves: le0101\n- kind: dual\n  attach: pair\n  leaves: le0101\n",
        )
        .unwrap();
        let placed = crate::placement::place(&rules, &sizing).unwrap();
        let t = Topology::build(sizing).with_workloads(placed);
        assert_eq!(t.workloads.len(), 2);
        let w = &t.workloads[0];
        assert_eq!(
            (w.id.name().as_str(), w.kind.as_str()),
            ("wk01100", "linux")
        );
        let i = &w.interfaces[0];
        assert_eq!(
            (i.name(), i.peer, i.peer_port),
            ("eth01".into(), NodeId::leaf(1, 1), 17)
        );
        assert_eq!(i.ipv6, "3fff:3:0101:17::1:100");
        assert_eq!(i.peer_ipv6, "3fff:3:0101:17::0101");
        // The pair: one link to each leaf, on port 18 of both.
        let d = &t.workloads[1];
        let ends: Vec<(String, String)> = d
            .interfaces
            .iter()
            .map(|i| (format!("{}:{}", i.peer.name(), i.peer_port), i.ipv6.clone()))
            .collect();
        assert_eq!(
            ends,
            [
                ("le0101:18".into(), "3fff:3:0101:18::1:101".into()),
                ("le0102:18".into(), "3fff:3:0102:18::1:101".into()),
            ]
        );
        // Core validation catches any IPv6 collision (e.g. wk01101 vs le0101).
        crate::butterfly::fabric(&t).validate().unwrap();
        assert_eq!(d.interfaces[1].port, 2);
        // The leaf's view.
        let ports = t.workload_ports(NodeId::leaf(1, 1));
        let seen: Vec<(u32, String, &str)> = ports
            .iter()
            .map(|(i, k)| (i.port, i.peer.name(), *k))
            .collect();
        assert_eq!(
            seen,
            [
                (17, "wk01100".into(), "linux"),
                (18, "wk01101".into(), "dual")
            ]
        );
        assert_eq!(ports[0].0.ipv6, "3fff:3:0101:17::0101");
        assert_eq!(ports[0].0.peer_ipv6, "3fff:3:0101:17::1:100");
        assert_eq!(ports[1].0.peer_port, 1);
        assert!(t.workload_ports(NodeId::spine(1, 33)).is_empty());
        for w in &t.workloads {
            for i in &w.interfaces {
                let a: Ipv6Addr = i.ipv6.parse().unwrap();
                assert_eq!(a.segments()[..2], [0x3fff, 3]);
            }
        }
        // Another block moves the workload links with it.
        let p: Ipv6Prefix = "3fff:100::/24".parse().unwrap();
        let t = Topology::with_prefix(sizing, p)
            .with_workloads(crate::placement::place(&rules, &sizing).unwrap());
        assert_eq!(t.workloads[0].interfaces[0].ipv6, "3fff:103:0101:17::1:100");
    }

    #[test]
    fn spine_plane_wiring_formulas() {
        // 4 planes (s = 4): spine 37 is the first spine of plane 2;
        // pod 3's first spine in a plane uses plane port (3-1)*4+1 = 9.
        let t = topo(8);
        let i = iface(&t, NodeId::spine(3, 37), 20);
        assert_eq!((i.peer, i.peer_port), (NodeId::plane(2, 4), 9));
        // 1 plane (s = 16): every spine goes to plane 1; pod 2 spine 48
        // uses plane port 16 + 16 = 32.
        let t = topo(2);
        let i = iface(&t, NodeId::spine(2, 48), 32);
        assert_eq!((i.peer, i.peer_port), (NodeId::plane(1, 16), 32));
        // 16 planes (s = 1): spine 48 goes to plane 16; pod 32 uses port 32.
        let t = topo(32);
        let i = iface(&t, NodeId::spine(32, 48), 17);
        assert_eq!((i.peer, i.peer_port), (NodeId::plane(16, 1), 32));
    }

    /// Structural checks at every size.
    #[test]
    fn invariants_all_sizes() {
        for p in MIN_PODS..=MAX_PODS {
            let t = topo(p);
            let sz = t.sizing;
            assert_eq!(t.nodes.len() as u32, sz.total_routers(), "pods={p}");
            assert_eq!(t.links.len() as u32, 2 * p * 16 * 16, "pods={p}");

            let mut addrs: HashSet<Ipv6Addr> = HashSet::new();
            let mut subnets = HashSet::new();
            for link in &t.links {
                assert!(
                    subnets.insert(link.subnet.clone()),
                    "dup subnet {}",
                    link.subnet
                );
                for e in [&link.a, &link.b] {
                    assert!(e.ipv6.starts_with(&link.subnet));
                    let parsed: Ipv6Addr = e.ipv6.parse().unwrap();
                    assert!(addrs.insert(parsed), "dup address {}", e.ipv6);
                }
            }

            for n in &t.nodes {
                let lo: Ipv6Addr = n.id.loopback_v6(&t.prefix).parse().unwrap();
                assert!(addrs.insert(lo), "dup loopback");
                let ports: Vec<u32> = n.interfaces.iter().map(|i| i.port).collect();
                let expect: Vec<u32> = match n.id.role {
                    Role::Leaf => (1..=16).collect(),
                    Role::Spine => (1..=32).collect(),
                    Role::Plane => (1..=sz.plane_ports_used()).collect(),
                    Role::Workload => unreachable!("not a router"),
                };
                assert_eq!(ports, expect, "{} pods={p}", n.id.name());
                assert!(ports.iter().all(|&x| x <= PORTS));

                // each interface's peer points back at it
                for i in &n.interfaces {
                    let back = iface(&t, i.peer, i.peer_port);
                    assert_eq!((back.peer, back.peer_port), (n.id, i.port));
                }
            }
        }
    }
}
