//! The topology as the core sees it: routers, links and workloads by
//! name, whatever the shape. A topology tool (the butterfly, in
//! butterflybuild/src/butterfly.rs) decides names, roles, addresses, which links there are
//! and the bring-up steps; everything after that (rendering, the
//! containerlab topology, routers.json, plan.json, deploying, applying
//! routing, checks) works from this.
//!
//! See docs/design/core-interface.md.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};

use crate::plan::PlanFile;
use crate::settings::Ipv6Prefix;

/// Template variables, in the order they are written.
pub type Vars = Map<String, Value>;

/// Nodes' vars by name.
pub type Peers<'a> = std::collections::HashMap<&'a str, &'a Vars>;

/// Interface name of a port: eth01, eth17.
pub fn port_name(port: u32) -> String {
    format!("eth{port:02}")
}

/// An interface, as seen from its own node.
#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub port: u32,
    /// This end's address, no prefix length.
    pub ipv6: String,
    pub prefix_len: u8,
    /// The node at the other end (a router or a workload).
    pub peer: String,
    pub peer_port: u32,
    pub peer_ipv6: String,
    /// The link's class: which step of `routing apply` brings it up
    /// (butterfly: `inside`, `uplink`; `host` toward a workload).
    pub class: String,
}

impl Interface {
    pub fn name(&self) -> String {
        port_name(self.port)
    }
}

/// A router (an FRR node).
#[derive(Debug, Clone, PartialEq)]
pub struct Router {
    pub name: String,
    /// Picks its template (`<role>.conf.j2`) and its containerlab group.
    pub role: String,
    /// containerlab labels (and in routers.json): role, and the tool's
    /// own (butterfly: pod or plane).
    pub labels: Vec<(String, String)>,
    /// `routing apply`'s check asks it for a route to every loopback.
    pub checked: bool,
    /// What its templates (and its peers' interfaces) see of it, beyond
    /// interfaces: name, role, device_id, loopback_v4, loopback_v6 and the
    /// tool's own (butterfly: group, pod or plane, number, ...).
    pub vars: Vars,
    /// Links to other routers, in port order.
    pub interfaces: Vec<Interface>,
}

/// A host attached to routers (see workloads.rs).
#[derive(Debug, Clone, PartialEq)]
pub struct Workload {
    pub name: String,
    /// A folder in the lab's workloads/.
    pub kind: String,
    /// Static route set (routes/<name>.conf), if any.
    pub routes: Option<String>,
    pub labels: Vec<(String, String)>,
    pub vars: Vars,
    /// Its links, peer = the router.
    pub interfaces: Vec<Interface>,
}

/// One end of a link between routers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    pub node: String,
    pub port: u32,
}

/// A link between two routers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub a: End,
    pub b: End,
}

/// A whole lab's topology.
#[derive(Debug, Clone)]
pub struct Topology {
    /// The kind (`topology:` in lab.yaml), e.g. `butterfly`.
    pub kind: String,
    /// One line on its size, for the top of topology.clab.yaml:
    /// "2 pods, 1 planes".
    pub summary: String,
    /// IPv6 block all addresses come from.
    pub prefix: Ipv6Prefix,
    /// Variables every template sees, and at the top of routers.json
    /// (butterfly: pods, planes, spines_per_plane).
    pub lab_vars: Vars,
    /// In the order they are written (also the containerlab groups'
    /// order, by first appearance of each role).
    pub routers: Vec<Router>,
    /// Links between routers, in the order they are written.
    pub links: Vec<Link>,
    pub workloads: Vec<Workload>,
    /// The bring-up steps, written to build/plan.json.
    pub plan: PlanFile,
    /// Non-fatal warnings from building the topology (e.g. size warnings).
    pub warnings: Vec<String>,
}

impl Topology {
    /// Every router's and workload's vars, by name (for each interface's
    /// `peer`).
    pub fn peers(&self) -> Peers<'_> {
        self.routers
            .iter()
            .map(|r| (r.name.as_str(), &r.vars))
            .chain(self.workloads.iter().map(|w| (w.name.as_str(), &w.vars)))
            .collect()
    }

    /// Router roles, in order of first appearance.
    pub fn roles(&self) -> Vec<&str> {
        let mut roles: Vec<&str> = Vec::new();
        for r in &self.routers {
            if !roles.contains(&r.role.as_str()) {
                roles.push(&r.role);
            }
        }
        roles
    }

    /// A router's workload ports, in port order, seen from the router
    /// (peer = the workload), with the workload's kind.
    pub fn workload_ports(&self, router: &str) -> Vec<(Interface, &str)> {
        let mut ports: Vec<(Interface, &str)> = self
            .workloads
            .iter()
            .flat_map(|w| {
                w.interfaces.iter().filter(|i| i.peer == router).map(|i| {
                    (
                        Interface {
                            port: i.peer_port,
                            ipv6: i.peer_ipv6.clone(),
                            prefix_len: i.prefix_len,
                            peer: w.name.clone(),
                            peer_port: i.port,
                            peer_ipv6: i.ipv6.clone(),
                            class: i.class.clone(),
                        },
                        w.kind.as_str(),
                    )
                })
            })
            .collect();
        ports.sort_by_key(|(i, _)| i.port);
        ports
    }

    /// Check that the topology's addressing and wiring are self-consistent:
    /// - every node's loopback_v4 / loopback_v6 (when present) parses and is unique;
    /// - every interface's ipv6 and peer_ipv6 parse, are distinct, and share one subnet;
    /// - no IPv6 address (loopback or interface) is used twice anywhere;
    /// - no node uses the same port twice;
    /// - every router-to-router interface has a matching peer interface pointing back.
    pub fn validate(&self) -> Result<()> {
        let mut seen_v6: HashMap<Ipv6Addr, String> = HashMap::new();
        let mut seen_v4: HashMap<Ipv4Addr, String> = HashMap::new();
        let mut check_v6 = |addr: Ipv6Addr, owner: String| -> Result<()> {
            if let Some(prev) = seen_v6.insert(addr, owner.clone()) {
                bail!("duplicate IPv6 address {addr}: used by both {prev} and {owner}");
            }
            Ok(())
        };
        let mut check_v4 = |addr: Ipv4Addr, owner: String| -> Result<()> {
            if let Some(prev) = seen_v4.insert(addr, owner.clone()) {
                bail!("duplicate IPv4 address {addr}: used by both {prev} and {owner}");
            }
            Ok(())
        };

        let mut router_ifaces: HashMap<(&str, u32), &Interface> = HashMap::new();
        let mut router_names: HashSet<&str> = HashSet::new();
        for r in &self.routers {
            if !router_names.insert(r.name.as_str()) {
                bail!("duplicate router name {}", r.name);
            }
            check_loopbacks(&r.name, &r.vars, &mut check_v6, &mut check_v4)?;
            for i in &r.interfaces {
                if router_ifaces.insert((r.name.as_str(), i.port), i).is_some() {
                    bail!("{} uses {} twice", r.name, i.name());
                }
                let (a, _) = check_link_addrs(&r.name, i)?;
                check_v6(a, format!("{} {}", r.name, i.name()))?;
            }
        }

        for r in &self.routers {
            for i in &r.interfaces {
                let Some(back) = router_ifaces.get(&(i.peer.as_str(), i.peer_port)) else {
                    bail!(
                        "{} {} points to {} {}, which does not exist",
                        r.name,
                        i.name(),
                        i.peer,
                        port_name(i.peer_port)
                    );
                };
                if back.peer != r.name || back.peer_port != i.port {
                    bail!(
                        "{} {} points to {} {}, which points to {} {} instead",
                        r.name,
                        i.name(),
                        i.peer,
                        port_name(i.peer_port),
                        back.peer,
                        port_name(back.peer_port)
                    );
                }
                let my_peer: Ipv6Addr = i.peer_ipv6.parse().expect("checked above");
                let their_me: Ipv6Addr = back.ipv6.parse().expect("checked above");
                if my_peer != their_me {
                    bail!(
                        "{} {} expects peer {} to have {}, but it has {}",
                        r.name,
                        i.name(),
                        i.peer,
                        my_peer,
                        their_me
                    );
                }
            }
        }

        let mut workload_names: HashSet<&str> = HashSet::new();
        let mut used_router_ports: HashSet<(&str, u32)> = router_ifaces.keys().copied().collect();
        for w in &self.workloads {
            if !workload_names.insert(w.name.as_str()) || router_names.contains(w.name.as_str()) {
                bail!("duplicate node name {}", w.name);
            }
            check_loopbacks(&w.name, &w.vars, &mut check_v6, &mut check_v4)?;
            let mut w_ports = HashSet::new();
            for i in &w.interfaces {
                if !w_ports.insert(i.port) {
                    bail!("{} uses {} twice", w.name, i.name());
                }
                if !router_names.contains(i.peer.as_str()) {
                    bail!(
                        "{} {} attaches to unknown router {}",
                        w.name,
                        i.name(),
                        i.peer
                    );
                }
                if !used_router_ports.insert((i.peer.as_str(), i.peer_port)) {
                    bail!(
                        "{} {} is used by more than one link",
                        i.peer,
                        port_name(i.peer_port)
                    );
                }
                let (a, b) = check_link_addrs(&w.name, i)?;
                check_v6(a, format!("{} {}", w.name, i.name()))?;
                check_v6(b, format!("{} {}", i.peer, port_name(i.peer_port)))?;
            }
        }
        Ok(())
    }
}

fn check_loopbacks(
    name: &str,
    vars: &Vars,
    check_v6: &mut impl FnMut(Ipv6Addr, String) -> Result<()>,
    check_v4: &mut impl FnMut(Ipv4Addr, String) -> Result<()>,
) -> Result<()> {
    if let Some(s) = vars.get("loopback_v6").and_then(Value::as_str) {
        let a: Ipv6Addr = s
            .parse()
            .with_context(|| format!("{name} loopback_v6 {s:?} is not IPv6"))?;
        check_v6(a, format!("{name} lo"))?;
    }
    if let Some(s) = vars.get("loopback_v4").and_then(Value::as_str) {
        let a: Ipv4Addr = s
            .parse()
            .with_context(|| format!("{name} loopback_v4 {s:?} is not IPv4"))?;
        check_v4(a, format!("{name} lo"))?;
    }
    Ok(())
}

fn check_link_addrs(node: &str, i: &Interface) -> Result<(Ipv6Addr, Ipv6Addr)> {
    if i.prefix_len > 128 {
        bail!(
            "{node} {} has invalid prefix_len {}",
            i.name(),
            i.prefix_len
        );
    }
    let a: Ipv6Addr = i
        .ipv6
        .parse()
        .with_context(|| format!("{node} {} ipv6 {:?} is not IPv6", i.name(), i.ipv6))?;
    let b: Ipv6Addr = i.peer_ipv6.parse().with_context(|| {
        format!(
            "{node} {} peer_ipv6 {:?} is not IPv6",
            i.name(),
            i.peer_ipv6
        )
    })?;
    if a == b {
        bail!(
            "{node} {} and peer {} {} have the same IPv6 address {a}",
            i.name(),
            i.peer,
            port_name(i.peer_port)
        );
    }
    let mask = if i.prefix_len == 0 {
        0u128
    } else {
        u128::MAX << (128 - i.prefix_len)
    };
    if (u128::from(a) & mask) != (u128::from(b) & mask) {
        bail!(
            "{node} {} ({a}/{}) and peer {} {} ({b}/{}) are not in the same subnet",
            i.name(),
            i.prefix_len,
            i.peer,
            port_name(i.peer_port),
            i.prefix_len
        );
    }
    Ok((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_topo(a_ip: &str, b_ip: &str) -> Topology {
        Topology {
            kind: "test".into(),
            summary: "test".into(),
            prefix: Ipv6Prefix::DEFAULT,
            lab_vars: Vars::new(),
            routers: vec![
                Router {
                    name: "r1".into(),
                    role: "router".into(),
                    labels: vec![],
                    checked: true,
                    vars: Vars::new(),
                    interfaces: vec![Interface {
                        port: 1,
                        ipv6: a_ip.into(),
                        prefix_len: 64,
                        peer: "r2".into(),
                        peer_port: 1,
                        peer_ipv6: b_ip.into(),
                        class: "link".into(),
                    }],
                },
                Router {
                    name: "r2".into(),
                    role: "router".into(),
                    labels: vec![],
                    checked: true,
                    vars: Vars::new(),
                    interfaces: vec![Interface {
                        port: 1,
                        ipv6: b_ip.into(),
                        prefix_len: 64,
                        peer: "r1".into(),
                        peer_port: 1,
                        peer_ipv6: a_ip.into(),
                        class: "link".into(),
                    }],
                },
            ],
            links: vec![],
            workloads: vec![],
            plan: PlanFile {
                format: crate::plan::FORMAT,
                watch: vec![],
                steps: vec![],
            },
            warnings: vec![],
        }
    }

    #[test]
    fn validate_catches_ipv6_collisions_and_subnet_mismatch() {
        assert!(
            sample_topo("3fff:1:1:1::1", "3fff:1:1:1::2")
                .validate()
                .is_ok()
        );
        // Leading-zero padded vs unpadded: identical IPv6 address.
        let e = sample_topo("3fff:1:1:1::0101", "3fff:1:1:1::101")
            .validate()
            .unwrap_err()
            .to_string();
        assert!(e.contains("same IPv6 address"), "{e}");
        let e = sample_topo("3fff:1:1:1::1", "3fff:1:1:2::2")
            .validate()
            .unwrap_err()
            .to_string();
        assert!(e.contains("same subnet"), "{e}");
    }
}
