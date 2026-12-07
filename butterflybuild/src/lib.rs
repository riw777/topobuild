//! butterflybuild: containerlab butterfly (five-stage) labs of FRR routers.
//!
//! The butterfly's shape (definitions.txt): sizing, names, addresses and
//! links (topology, sizing), where workloads go (placement), the bring-up
//! order and what the core sees (butterfly), and the starters. Everything
//! else comes from topocore.

pub mod butterfly;
pub mod placement;
pub mod sizing;
pub mod starters;
pub mod topology;

use anyhow::Result;
use topocore::cli::Tool;
use topocore::fabric::Topology;
use topocore::lab::Lab;
use topocore::settings::Settings;

/// butterflybuild as a topology tool.
pub struct Butterflybuild;

/// `butterflybuild build`'s own options.
#[derive(clap::Args)]
pub struct BuildArgs {
    /// Number of pods (overrides lab.yaml)
    #[arg(long, value_parser = clap::value_parser!(u32).range(sizing::MIN_PODS as i64..=sizing::MAX_PODS as i64))]
    pub pods: Option<u32>,
}

impl Tool for Butterflybuild {
    const NAME: &'static str = "butterflybuild";
    const TOPOLOGY: &'static str = "butterfly";
    const ABOUT: &'static str = "Build containerlab butterfly topologies of FRR routers";
    const LONG_ABOUT: &'static str = "\
Build containerlab butterfly topologies of FRR routers.

A lab is a folder: templates/ holds its router config templates (yours to \
edit), build/ holds what `butterflybuild build` generates.

Typical use: new -> edit templates -> build -> deploy -> ... -> destroy.";
    type BuildArgs = BuildArgs;
    const HELP: topocore::cli::Help = topocore::cli::Help {
        steps: "the plane routers, then for each pod its inside (leaves, and spines \
                toward the leaves), then its uplinks",
        clear: "one pod at a time, plane routers last",
        parts: "`planes`, `pod` (every pod), `podN`, `podN-M`",
        no_uplinks: "Leave out the pods' uplinks: spines get routing toward their leaves \
                     only, so pods don't join the fabric",
    };
    const DEFAULT_STARTER: &'static str = starters::DEFAULT_STARTER;

    fn starters() -> &'static [topocore::starters::Starter] {
        starters::STARTERS
    }

    fn new_settings() -> String {
        butterfly::new_settings()
    }

    fn topology(lab: &Lab, settings: &Settings, args: &BuildArgs) -> Result<Topology> {
        butterfly::build(lab, settings, args.pods)
    }
}

/// Create a lab folder from starter `starter`, as `butterflybuild new` does.
pub fn create(path: &std::path::Path, starter: &str) -> Result<Lab> {
    let Some(s) = starters::find(starter) else {
        anyhow::bail!(
            "no starter called {starter:?}; available: {}",
            starters::names().join(", ")
        );
    };
    Lab::create(path, s, &butterfly::new_settings())
}
