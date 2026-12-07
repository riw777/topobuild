//! Rendering: builds the variables each router's template sees, and the
//! minijinja environment the templates run in.
//!
//! The variables are documented in docs/lab-format.md; keep the two in step.

use minijinja::syntax::SyntaxConfig;
use minijinja::{Environment, UndefinedBehavior};
use serde::Serialize;

use crate::fabric::{Interface, Peers, Router, Topology, Vars, Workload, port_name};

/// Template file name for routers of `role`.
pub fn template_name(role: &str) -> String {
    format!("{role}.conf.j2")
}

/// An interface as templates see it: the peer is the whole of the other
/// node's vars.
#[derive(Debug, Serialize)]
pub struct InterfaceVars {
    pub name: String,
    pub port: u32,
    pub ipv6: String,
    pub prefix_len: u8,
    pub peer: Vars,
    pub peer_port: u32,
    pub peer_interface: String,
    pub peer_ipv6: String,
    /// The link's class (butterfly: `inside` leaf-spine, `uplink`
    /// spine-plane, `host` leaf-workload).
    pub class: String,
}

impl InterfaceVars {
    pub fn new(i: &Interface, peers: &Peers) -> Self {
        InterfaceVars {
            name: i.name(),
            port: i.port,
            ipv6: i.ipv6.clone(),
            prefix_len: i.prefix_len,
            peer: (*peers
                .get(i.peer.as_str())
                .unwrap_or_else(|| panic!("interface toward {}, not in the topology", i.peer)))
            .clone(),
            peer_port: i.peer_port,
            peer_interface: port_name(i.peer_port),
            peer_ipv6: i.peer_ipv6.clone(),
            class: i.class.clone(),
        }
    }
}

/// A router port facing a workload: an interface whose peer is the
/// workload, plus the workload's kind.
#[derive(Debug, Serialize)]
pub struct WorkloadPortVars {
    #[serde(flatten)]
    pub interface: InterfaceVars,
    pub kind: String,
    /// The workload runs BGP with its router (its kind.yaml says `bgp: true`).
    pub bgp: bool,
}

/// Everything a router's template can use.
#[derive(Debug, Serialize)]
pub struct TemplateVars {
    #[serde(flatten)]
    pub router: Vars,
    /// Links to other routers.
    pub interfaces: Vec<InterfaceVars>,
    /// Ports with a workload attached (empty on routers without). Apart
    /// from `interfaces`, so routing sets don't run on them unless they
    /// choose to.
    pub workload_ports: Vec<WorkloadPortVars>,
    /// The topology's own (butterfly: pods, planes, spines_per_plane).
    #[serde(flatten)]
    pub lab: Vars,
    /// The lab's IPv6 block, e.g. 3fff::/24.
    pub ipv6_prefix: String,
}

impl TemplateVars {
    /// `kinds`: the workloads' kinds, for each workload port's `bgp`.
    pub fn new(topo: &Topology, peers: &Peers, router: &Router, kinds: &crate::lab::Kinds) -> Self {
        TemplateVars {
            router: router.vars.clone(),
            interfaces: router
                .interfaces
                .iter()
                .map(|i| InterfaceVars::new(i, peers))
                .collect(),
            workload_ports: topo
                .workload_ports(&router.name)
                .into_iter()
                .map(|(i, kind)| WorkloadPortVars {
                    interface: InterfaceVars::new(&i, peers),
                    kind: kind.to_string(),
                    bgp: kinds.get(kind).is_some_and(|k| k.bgp),
                })
                .collect(),
            lab: topo.lab_vars.clone(),
            ipv6_prefix: topo.prefix.to_string(),
        }
    }
}

/// Everything a workload kind's templates can use: the workload's identity
/// (name, loopbacks, and the topology's own: pod, number), its kind, and
/// its links (`interfaces`, peer = the router).
#[derive(Debug, Serialize)]
pub struct WorkloadVars {
    #[serde(flatten)]
    pub router: Vars,
    pub kind: String,
    /// Name of its static route set, if any (the routes themselves are in
    /// `static_routes`, which only the kind's templates see).
    pub routes: Option<String>,
    pub interfaces: Vec<InterfaceVars>,
    #[serde(flatten)]
    pub lab: Vars,
    pub ipv6_prefix: String,
}

impl WorkloadVars {
    pub fn new(topo: &Topology, peers: &Peers, w: &Workload) -> Self {
        WorkloadVars {
            router: w.vars.clone(),
            kind: w.kind.clone(),
            routes: w.routes.clone(),
            interfaces: w
                .interfaces
                .iter()
                .map(|i| InterfaceVars::new(i, peers))
                .collect(),
            lab: topo.lab_vars.clone(),
            ipv6_prefix: topo.prefix.to_string(),
        }
    }
}

/// The environment templates are rendered in:
/// - undefined variables are an error (catches typos in lab templates);
/// - a block tag on its own line leaves no blank line behind
///   (trim_blocks, lstrip_blocks);
/// - the file's final newline is kept;
/// - filter `pad(width=2)`: zero-pads a number, e.g. `{{ pod | pad }}` -> 01.
pub fn environment() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_syntax(
        SyntaxConfig::builder()
            .trim_blocks(true)
            .lstrip_blocks(true)
            .keep_trailing_newline(true)
            .build()
            .expect("default delimiters are valid"),
    );
    env.add_filter("pad", |n: u32, width: Option<usize>| {
        format!("{n:0width$}", width = width.unwrap_or(2))
    });
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_undefined() {
        let mut env = environment();
        env.add_template_owned("t", "{{ nmae }}").unwrap();
        let err = env.get_template("t").unwrap().render(()).unwrap_err();
        assert_eq!(err.kind(), minijinja::ErrorKind::UndefinedError);
    }

    #[test]
    fn pad_filter() {
        let env = environment();
        let r = |s: &str| env.render_str(s, ()).unwrap();
        assert_eq!(r("{{ 3 | pad }}"), "03");
        assert_eq!(r("{{ 3 | pad(4) }}"), "0003");
        assert_eq!(r("{{ 33 | pad }}"), "33");
    }
}
