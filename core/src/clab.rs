//! containerlab topology file: build/topology.clab.yaml.
//!
//! The template is built into the program (src/templates/), not taken from
//! the lab. Paths in the file are relative to build/, where it is written.

use anyhow::{Context, Result};
use minijinja::value::Serde;
use serde::Serialize;

use crate::fabric::{End, Topology, port_name};
use crate::lab::Kinds;
use crate::render;
use crate::settings::Settings;
use crate::workloads::{Kind, WORKLOADS_DIR};

/// File name of the topology, inside build/.
pub const TOPOLOGY_FILE: &str = "topology.clab.yaml";

/// Default FRR container image (tested with topobuild; see quay.io/frrouting/frr tags).
pub const DEFAULT_IMAGE: &str = "quay.io/frrouting/frr:10.7.1";

/// Most containers (routers and workloads) a lab can connect to its management network: a Linux
/// bridge holds at most 1024 ports (BR_MAX_PORTS). Past that, Docker fails
/// with "exchange full" and containerlab reports "container network
/// namespace is not available".
pub const MAX_MANAGED_ROUTERS: usize = 1023;

/// A warning if the lab has more containers (routers and workloads) than
/// its management network can hold, or None if it fits (or management is
/// off).
pub fn management_warning(settings: &Settings, containers: usize) -> Option<String> {
    (settings.management && containers > MAX_MANAGED_ROUTERS).then(|| {
        format!(
            "warning: this lab has {containers} containers (routers and workloads), but a \
             management network holds at most \
             {MAX_MANAGED_ROUTERS} (a Linux bridge has at most 1024 ports); `containerlab \
             deploy` will fail part way. Set `management: false` in lab.yaml and build \
             again. Routers are still reached with `docker exec`."
        )
    })
}

const TEMPLATE: &str = include_str!("templates/topology.clab.yaml.j2");

#[derive(Serialize)]
struct NodeVars {
    name: String,
    role: String,
    /// containerlab labels: what a node is, for tools that read
    /// containerlab's topology-data.json (or `docker ps --filter label=`).
    labels: Vec<(String, String)>,
}

/// A containerlab group per workload kind. Strings that go into the YAML
/// as they are written are JSON-quoted (JSON strings are YAML strings).
#[derive(Serialize)]
struct KindVars {
    name: String,
    image: String,
    cmd: Option<String>,
    exec: Vec<String>,
}

#[derive(Serialize)]
struct WorkloadVars {
    name: String,
    kind: String,
    binds: Vec<String>,
    labels: Vec<(String, String)>,
}

#[derive(Serialize)]
struct LinkVars {
    a: String,
    b: String,
}

#[derive(Serialize)]
struct TopologyVars<'a> {
    name: &'a str,
    image: String,
    mgmt_ipv4_subnet: String,
    mgmt_ipv6_subnet: String,
    management: bool,
    /// The topology's size, e.g. "2 pods, 1 planes".
    summary: &'a str,
    /// Router roles: a containerlab group each.
    roles: Vec<&'a str>,
    nodes: Vec<NodeVars>,
    kinds: Vec<KindVars>,
    workloads: Vec<WorkloadVars>,
    links: Vec<LinkVars>,
}

fn quoted(s: &str) -> String {
    serde_json::to_string(s).expect("strings serialize")
}

fn quoted_labels(labels: &[(String, String)]) -> Vec<(String, String)> {
    labels.iter().map(|(k, v)| (quoted(k), quoted(v))).collect()
}

fn endpoint(e: &End) -> String {
    format!("{}:{}", e.node, port_name(e.port))
}

/// Render the containerlab topology for lab `name`. `kinds` holds every
/// kind the topology's workloads use.
pub fn render_topology(
    name: &str,
    settings: &Settings,
    topo: &Topology,
    kinds: &Kinds,
) -> Result<String> {
    let mut links: Vec<LinkVars> = topo
        .links
        .iter()
        .map(|l| LinkVars {
            a: endpoint(&l.a),
            b: endpoint(&l.b),
        })
        .collect();
    for w in &topo.workloads {
        for i in &w.interfaces {
            links.push(LinkVars {
                a: format!("{}:{}", i.peer, port_name(i.peer_port)),
                b: format!("{}:{}", w.name, i.name()),
            });
        }
    }
    let vars = TopologyVars {
        name,
        image: quoted(&settings.image),
        mgmt_ipv4_subnet: settings.mgmt_ipv4.to_string(),
        mgmt_ipv6_subnet: settings.mgmt_ipv6(),
        management: settings.management,
        summary: &topo.summary,
        roles: topo.roles(),
        nodes: topo
            .routers
            .iter()
            .map(|n| NodeVars {
                name: n.name.clone(),
                role: n.role.clone(),
                labels: quoted_labels(&n.labels),
            })
            .collect(),
        kinds: kinds
            .iter()
            .map(|(name, k)| KindVars {
                name: name.clone(),
                image: quoted(k.image.as_deref().unwrap_or(&settings.image)),
                cmd: k.cmd.as_deref().map(quoted),
                exec: k.exec.iter().map(|e| quoted(e)).collect(),
            })
            .collect(),
        workloads: topo
            .workloads
            .iter()
            .map(|w| {
                let name = w.name.clone();
                let kind = &kinds[&w.kind];
                WorkloadVars {
                    binds: kind
                        .binds
                        .iter()
                        .map(|(file, target)| {
                            quoted(&format!(
                                "{WORKLOADS_DIR}/{name}/{}:{target}:ro",
                                Kind::output_name(file)
                            ))
                        })
                        .chain(kind.logs.iter().map(|target| {
                            quoted(&format!(
                                "../{}/{name}:{target}",
                                crate::logs::WORKLOAD_LOGS_DIR
                            ))
                        }))
                        .collect(),
                    name,
                    kind: w.kind.clone(),
                    labels: quoted_labels(
                        &w.labels
                            .iter()
                            .cloned()
                            .chain([("workload-kind".to_string(), w.kind.clone())])
                            .collect::<Vec<_>>(),
                    ),
                }
            })
            .collect(),
        links,
    };
    let env = render::environment();
    env.render_str(TEMPLATE, Serde(vars))
        .context("rendering the built-in containerlab topology template")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warning_only_when_too_many_routers_are_managed() {
        let on = Settings::default();
        let off = Settings {
            management: false,
            ..Default::default()
        };
        assert!(management_warning(&on, MAX_MANAGED_ROUTERS).is_none());
        let w = management_warning(&on, 1280).unwrap();
        assert!(w.contains("1280") && w.contains("management: false"), "{w}");
        assert!(management_warning(&off, 1280).is_none());
    }
}
