//! railbuild: containerlab rail-only, rail-optimized and multi-plane labs of FRR routers.
//!
//! The rail lab's shape (definitions.txt): its settings and size (sizing),
//! names, wiring, addresses and bring-up order (topology), and the
//! starters. Everything else comes from topocore.

pub mod sizing;
pub mod starters;
pub mod topology;

use anyhow::{Context, Result};
use topocore::cli::Tool;
use topocore::fabric::Topology;
use topocore::lab::Lab;
use topocore::settings::{SETTINGS_FILE, Settings};

use sizing::{RailSettings, Size};

/// railbuild as a topology tool.
pub struct Railbuild;

/// `railbuild build` has no options of its own: the size is in lab.yaml.
#[derive(clap::Args)]
pub struct BuildArgs {}

/// First lines of a new lab's lab.yaml.
pub const SETTINGS_HEADER: &str = "\
# Settings for this lab, read by `railbuild build`.
# `railbuild build --image ...` overrides the image for one build.
";

/// lab.yaml's block for railbuild's own settings.
pub fn settings_block(s: &RailSettings) -> String {
    format!(
        "
# The lab's size (see railbuild's definitions.txt). The variant follows
# from it: fabric_per_plane 0 is rail-only (one group); planes 1 is
# rail-optimized; planes 2-8 is multi-plane.
groups: {}              # 1-16 groups (scalable units) of servers
servers_per_group: {}   # 1-32
nics_per_server: {}     # 1-8, one rail each
planes: {}              # 1-8, one port per NIC in each
fabric_per_plane: {}    # 0-16 fabric routers per plane; 0 = rail-only
# Link the NICs in each server to each other (default: true for
# rail-only, where rails meet only inside the servers; else false).
# server_links: true
",
        s.groups, s.servers_per_group, s.nics_per_server, s.planes, s.fabric_per_plane
    )
}

/// A rail lab's settings: the defaults, with `own`.
pub fn settings(own: &RailSettings) -> Settings {
    let mut tool = serde_norway::Mapping::new();
    let mut put = |k: &str, v: serde_norway::Value| {
        tool.insert(k.into(), v);
    };
    put("groups", own.groups.into());
    put("servers_per_group", own.servers_per_group.into());
    put("nics_per_server", own.nics_per_server.into());
    put("planes", own.planes.into());
    put("fabric_per_plane", own.fabric_per_plane.into());
    if let Some(b) = own.server_links {
        put("server_links", b.into());
    }
    Settings {
        topology: "rail".to_string(),
        tool,
        ..Default::default()
    }
}

/// The size in `settings` (lab.yaml), checked.
pub fn size(settings: &Settings) -> Result<Size> {
    let own: RailSettings = settings.tool_settings()?;
    Size::new(&own).with_context(|| format!("in {SETTINGS_FILE}"))
}

impl Tool for Railbuild {
    const NAME: &'static str = "railbuild";
    const TOPOLOGY: &'static str = "rail";
    const ABOUT: &'static str =
        "Build containerlab rail-only, rail-optimized and multi-plane labs of FRR routers";
    const LONG_ABOUT: &'static str = "\
Build containerlab rail-only, rail-optimized and multi-plane labs of FRR routers: the \
servers' NICs are the leaves, rail switches the spines, and an optional \
fabric tier joins them, per plane.

A lab is a folder: templates/ holds its router config templates (yours to \
edit), build/ holds what `railbuild build` generates.

Typical use: new -> edit lab.yaml and templates -> build -> deploy -> ... -> destroy.";
    type BuildArgs = BuildArgs;
    const HELP: topocore::cli::Help = topocore::cli::Help {
        steps: "the fabric routers, then for each group its rails (NICs, and rail \
                switches toward the NICs), then its uplinks",
        clear: "one group at a time, fabric routers last",
        parts: "`fabric`, `group` (every group), `groupN`, `groupN-M`",
        no_uplinks: "Leave out the groups' uplinks: rail switches get routing toward their \
                     NICs only, so groups don't join the fabric",
    };
    const DEFAULT_STARTER: &'static str = starters::DEFAULT_STARTER;

    fn starters() -> &'static [topocore::starters::Starter] {
        starters::STARTERS
    }

    fn new_settings() -> String {
        let own = RailSettings::default();
        settings(&own).to_yaml(SETTINGS_HEADER, &settings_block(&own))
    }

    fn topology(_lab: &Lab, settings: &Settings, _args: &BuildArgs) -> Result<Topology> {
        let size = size(settings)?;
        if let Some(w) = size.warning() {
            eprintln!("{w}");
        }
        Ok(topology::topology(&size, settings.ipv6_prefix))
    }
}

/// Create a lab folder from starter `starter`, as `railbuild new` does.
pub fn create(path: &std::path::Path, starter: &str) -> Result<Lab> {
    let Some(s) = topocore::starters::find(starters::STARTERS, starter) else {
        anyhow::bail!(
            "no starter called {starter:?}; available: {}",
            topocore::starters::names(starters::STARTERS).join(", ")
        );
    };
    Lab::create(path, s, &<Railbuild as Tool>::new_settings())
}
