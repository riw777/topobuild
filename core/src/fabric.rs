//! The topology as the core sees it: routers, links and workloads by
//! name, whatever the shape. A topology tool (the butterfly, in
//! butterflybuild/src/butterfly.rs) decides names, roles, addresses, which links there are
//! and the bring-up steps; everything after that (rendering, the
//! containerlab topology, routers.json, plan.json, deploying, applying
//! routing, checks) works from this.
//!
//! See docs/design/core-interface.md.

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
}
