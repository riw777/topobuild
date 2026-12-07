//! dragonflybuild: containerlab dragonfly labs of FRR routers.
//!
//! The dragonfly's shape (definitions.txt): its settings and size
//! (sizing), names, wiring, addresses and bring-up order (topology), and
//! the starters. Everything else comes from topocore.

pub mod sizing;
pub mod starters;
pub mod topology;

use anyhow::{Context, Result};
use topocore::cli::Tool;
use topocore::fabric::Topology;
use topocore::lab::Lab;
use topocore::settings::{SETTINGS_FILE, Settings};

use sizing::{DragonflySettings, Size};

/// dragonflybuild as a topology tool.
pub struct Dragonflybuild;

/// `dragonflybuild build` has no options of its own: the size is in lab.yaml.
#[derive(clap::Args)]
pub struct BuildArgs {}

/// First lines of a new lab's lab.yaml.
pub const SETTINGS_HEADER: &str = "\
# Settings for this lab, read by `dragonflybuild build`.
# `dragonflybuild build --image ...` overrides the image for one build.
";

/// lab.yaml's block for dragonflybuild's own settings.
pub fn settings_block(s: &DragonflySettings) -> String {
    format!(
        "
# The lab's size (see dragonflybuild's definitions.txt): groups of
# routers, each group a full mesh, each router with global links to
# other groups.
routers_per_group: {}   # 2-16
global_per_router: {}   # 1-8 global ports per router
# Groups: 2 up to routers_per_group x global_per_router + 1 (the default,
# which uses every global port; at most 99). Each pair of groups has one
# global link.
{}",
        s.routers_per_group,
        s.global_per_router,
        match s.groups {
            Some(g) => format!("groups: {g}\n"),
            None => format!(
                "# groups: {}\n",
                s.routers_per_group * s.global_per_router + 1
            ),
        }
    )
}

/// A dragonfly lab's settings: the defaults, with `own`.
pub fn settings(own: &DragonflySettings) -> Settings {
    let mut tool = serde_norway::Mapping::new();
    tool.insert("routers_per_group".into(), own.routers_per_group.into());
    tool.insert("global_per_router".into(), own.global_per_router.into());
    if let Some(g) = own.groups {
        tool.insert("groups".into(), g.into());
    }
    Settings {
        topology: "dragonfly".to_string(),
        tool,
        ..Default::default()
    }
}

/// The size in `settings` (lab.yaml), checked.
pub fn size(settings: &Settings) -> Result<Size> {
    let own: DragonflySettings = settings.tool_settings()?;
    Size::new(&own).with_context(|| format!("in {SETTINGS_FILE}"))
}

impl Tool for Dragonflybuild {
    const NAME: &'static str = "dragonflybuild";
    const TOPOLOGY: &'static str = "dragonfly";
    const ABOUT: &'static str = "Build containerlab dragonfly labs of FRR routers";
    const LONG_ABOUT: &'static str = "\
Build containerlab dragonfly labs of FRR routers: groups of routers, each \
group a full mesh, joined by global links, one between each pair of groups.

A lab is a folder: templates/ holds its router config templates (yours to \
edit), build/ holds what `dragonflybuild build` generates.

Typical use: new -> edit lab.yaml and templates -> build -> deploy -> ... -> destroy.";
    type BuildArgs = BuildArgs;
    const HELP: topocore::cli::Help = topocore::cli::Help {
        steps: "for each group its local mesh, then its global links (joining it to \
                the groups before it)",
        clear: "one group at a time, the last group first",
        parts: "`group` (every group), `groupN`, `groupN-M`",
        no_uplinks: "Leave out the global links: each group's mesh comes up on its own, \
                     and groups don't reach each other",
    };
    const DEFAULT_STARTER: &'static str = starters::DEFAULT_STARTER;

    fn starters() -> &'static [topocore::starters::Starter] {
        starters::STARTERS
    }

    fn new_settings() -> String {
        let own = DragonflySettings::default();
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

/// Create a lab folder from starter `starter`, as `dragonflybuild new` does.
pub fn create(path: &std::path::Path, starter: &str) -> Result<Lab> {
    let Some(s) = topocore::starters::find(starters::STARTERS, starter) else {
        anyhow::bail!(
            "no starter called {starter:?}; available: {}",
            topocore::starters::names(starters::STARTERS).join(", ")
        );
    };
    Lab::create(path, s, &<Dragonflybuild as Tool>::new_settings())
}
