//! build/routers.json: every router in the lab, for programs that work on
//! a running lab (routing configuration, checks, outside scripts).
//!
//! Each router has the same fields its template sees (see
//! docs/lab-format.md), plus where to reach it and its base config.

use anyhow::{Context, Result};
use serde::Serialize;

use crate::fabric::{Topology, Vars};
use crate::lab::Kinds;
use crate::render::{InterfaceVars, TemplateVars, WorkloadPortVars, WorkloadVars};
use crate::settings::Settings;
use crate::workloads::{Kind, WORKLOADS_DIR};

/// File name of the inventory, inside build/.
pub const INVENTORY_FILE: &str = "routers.json";

/// Version of the file's layout. Raise it when a field is removed or
/// changes meaning (adding fields doesn't need a new version).
pub const FORMAT: u32 = 1;

#[derive(Serialize)]
pub struct Inventory<'a> {
    pub format: u32,
    /// Lab name, which is also the containerlab lab name.
    pub lab: &'a str,
    pub topology: String,
    /// The topology's own (butterfly: pods, planes, spines_per_plane).
    #[serde(flatten)]
    pub lab_vars: Vars,
    pub ipv6_prefix: String,
    pub image: &'a str,
    pub management: bool,
    pub routers: Vec<Router>,
    /// Hosts attached to the leaves (empty without workloads.yaml).
    pub workloads: Vec<WorkloadEntry>,
}

#[derive(Serialize)]
pub struct Router {
    #[serde(flatten)]
    pub router: Vars,
    /// Labels, as on the router's container: role, and pod or plane.
    pub labels: std::collections::BTreeMap<String, String>,
    /// `routing apply`'s check asks it for a route to every loopback
    /// (butterfly: the leaves).
    pub checked: bool,
    /// Docker container name: clab-<lab>-<router>.
    pub container: String,
    /// Base config the router boots with, relative to build/.
    pub config: String,
    pub interfaces: Vec<InterfaceVars>,
    /// Ports facing workloads (see docs/butterflybuild.md, "Workloads").
    pub workload_ports: Vec<WorkloadPortVars>,
}

#[derive(Serialize)]
pub struct WorkloadEntry {
    #[serde(flatten)]
    pub vars: WorkloadVars,
    /// Docker container name: clab-<lab>-<workload>.
    pub container: String,
    pub image: String,
    /// Files bound into the container, relative to build/ -> path inside.
    pub files: Vec<(String, String)>,
    /// The kind's output folder, relative to the lab folder
    /// (logs/workloads/<workload>), if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<String>,
}

impl<'a> Inventory<'a> {
    pub fn new(lab: &'a str, settings: &'a Settings, topo: &Topology, kinds: &Kinds) -> Self {
        let peers = topo.peers();
        Inventory {
            format: FORMAT,
            lab,
            topology: topo.kind.clone(),
            lab_vars: topo.lab_vars.clone(),
            ipv6_prefix: topo.prefix.to_string(),
            image: &settings.image,
            management: settings.management,
            routers: topo
                .routers
                .iter()
                .map(|n| {
                    let vars = TemplateVars::new(topo, &peers, n, kinds);
                    let name = n.name.clone();
                    Router {
                        labels: n.labels.iter().cloned().collect(),
                        checked: n.checked,
                        container: container_name(lab, &name),
                        config: format!("configs/{name}/frr.conf"),
                        router: vars.router,
                        interfaces: vars.interfaces,
                        workload_ports: vars.workload_ports,
                    }
                })
                .collect(),
            workloads: topo
                .workloads
                .iter()
                .map(|w| {
                    let name = w.name.clone();
                    let kind = &kinds[&w.kind];
                    WorkloadEntry {
                        container: container_name(lab, &name),
                        image: kind.image.clone().unwrap_or_else(|| settings.image.clone()),
                        files: kind
                            .binds
                            .iter()
                            .map(|(f, target)| {
                                (
                                    format!("{WORKLOADS_DIR}/{name}/{}", Kind::output_name(f)),
                                    target.clone(),
                                )
                            })
                            .collect(),
                        logs: kind
                            .logs
                            .as_ref()
                            .map(|_| format!("{}/{name}", crate::logs::WORKLOAD_LOGS_DIR)),
                        vars: WorkloadVars::new(topo, &peers, w),
                    }
                })
                .collect(),
        }
    }

    pub fn to_json(&self) -> Result<String> {
        let mut text = serde_json::to_string_pretty(self).context("writing routers.json")?;
        text.push('\n');
        Ok(text)
    }
}

/// Docker container name containerlab gives a router.
pub fn container_name(lab: &str, router: &str) -> String {
    format!("clab-{lab}-{router}")
}
