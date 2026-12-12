//! labexec: run a command in many containers of a containerlab lab, in
//! parallel, and keep each one's output.
//!
//!     labexec mylab label:role=leaf -c 'show bgp summary json'
//!
//! See docs/labexec.md.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Parser;
use topocore::labexec::{self, Selection};

/// Run a command in many containers of a containerlab lab at once, and
/// keep each one's output in a folder: <node>.txt (or .json when the
/// output is JSON), <node>.err for anything on stderr, and summary.tsv.
///
/// The lab is found through the topology-data.json containerlab writes
/// when it deploys: give that file, the lab's clab-<lab>/ folder, the
/// folder holding it, or a topobuild lab folder.
///
/// Nodes: `all`; node names, with * and ? as wildcards (le01*); group:G;
/// kind:K; label:KEY=VALUE (topobuild labs label every node with role,
/// pod or plane, e.g. label:pod=2, label:role=spine). A node matching any
/// term is picked; a term starting with ! leaves its nodes out
/// (all !le0101). Terms can also be comma-separated.
///
/// The command: -c for vtysh commands (FRR), or anything after --, run
/// with docker exec (no shell; use `-- sh -c '...'` for one).
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The lab: its topology-data.json, its clab-<lab>/ folder, or a
    /// folder holding that (a topobuild lab folder works).
    lab: PathBuf,
    /// Which nodes (see above).
    #[arg(required = true)]
    nodes: Vec<String>,
    /// A vtysh command (repeatable: run in order, in one vtysh).
    #[arg(short = 'c', long = "vtysh", value_name = "COMMAND")]
    vtysh: Vec<String>,
    /// The command to run, after --.
    #[arg(last = true, value_name = "COMMAND")]
    command: Vec<String>,
    /// List the nodes picked (name, container, group, kind, labels); run
    /// nothing.
    #[arg(short, long)]
    list: bool,
    /// Also print each node's output, under a line naming it.
    #[arg(short, long)]
    print: bool,
    /// Don't write the output folder (with --print: a quick look).
    #[arg(long, conflicts_with_all = ["out", "name"])]
    no_save: bool,
    /// Output folder. Default: labexec/<lab>/<UTC time>[-NAME].
    #[arg(short, long, value_name = "DIR", conflicts_with = "name")]
    out: Option<PathBuf>,
    /// Added to the default output folder's name, e.g. before or after.
    #[arg(short, long)]
    name: Option<String>,
    /// Containers worked on at the same time.
    #[arg(short = 'j', long, default_value = "32")]
    parallel: std::num::NonZeroUsize,
    /// Seconds to wait for each container before giving up on it.
    #[arg(short, long, default_value_t = 60)]
    timeout: u64,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("labexec: {e:#}");
            ExitCode::from(2)
        }
    }
}

/// Ok(false): ran, but some node failed.
fn run(cli: Cli) -> Result<bool> {
    if let Some(name) = &cli.name {
        topocore::lab::check_name(name).map_err(|_| {
            anyhow::anyhow!("--name {name:?}: use letters, digits, '-' and '_' only")
        })?;
    }
    let lab = labexec::load(&labexec::find(&cli.lab)?)?;
    let picked = Selection::parse(&cli.nodes)?.select(&lab)?;

    if cli.list {
        for n in &picked {
            let labels: Vec<String> = n
                .labels
                .iter()
                .filter(|(k, _)| !k.starts_with("clab-") && k.as_str() != "containerlab")
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            println!(
                "{}\t{}\t{}\t{}\t{}",
                n.name,
                n.container,
                n.group,
                n.kind,
                labels.join(",")
            );
        }
        return Ok(true);
    }

    let args: Vec<String> = match (cli.vtysh.is_empty(), cli.command.is_empty()) {
        (false, true) => std::iter::once("vtysh".to_string())
            .chain(cli.vtysh.iter().flat_map(|c| ["-c".to_string(), c.clone()]))
            .collect(),
        (true, false) => cli.command.clone(),
        (true, true) => bail!("no command: give -c 'vtysh command' or -- COMMAND"),
        (false, false) => bail!("give either -c or a command after --, not both"),
    };
    let shown = args
        .iter()
        .map(|a| {
            if a.is_empty() || a.contains(|c: char| c.is_whitespace() || "'\"$\\".contains(c)) {
                format!("'{}'", a.replace('\'', r"'\''"))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let started = topocore::applylog::utc_now();
    let start = Instant::now();
    let outcomes = labexec::run(
        &picked,
        &args,
        cli.parallel.get(),
        Duration::from_secs(cli.timeout),
    );
    let elapsed = start.elapsed().as_secs_f64();

    if cli.print {
        let mut out = std::io::stdout().lock();
        for o in &outcomes {
            writeln!(out, "== {} ({})", o.node, o.status())?;
            out.write_all(&o.stdout)?;
            if !o.stdout.is_empty() && !o.stdout.ends_with(b"\n") {
                writeln!(out)?;
            }
            if !o.stderr.is_empty() {
                out.write_all(&o.stderr)?;
                if !o.stderr.ends_with(b"\n") {
                    writeln!(out)?;
                }
            }
        }
    }

    let dir = (!cli.no_save).then(|| {
        cli.out
            .clone()
            .unwrap_or_else(|| labexec::default_dir(&lab.name, cli.name.as_deref()))
    });
    if let Some(dir) = &dir {
        let header = format!(
            "# lab {} ({})\n# command: {shown}\n# nodes: {}\n# started {started}, {elapsed:.1} s\n",
            lab.name,
            lab.file.display(),
            cli.nodes.join(" "),
        );
        labexec::save(dir, &outcomes, &header)?;
    }

    let failed: Vec<&labexec::Outcome> = outcomes.iter().filter(|o| !o.ok()).collect();
    eprintln!(
        "ran {shown} on {} node{} in {elapsed:.1} s: {} ok, {} failed{}",
        outcomes.len(),
        if outcomes.len() == 1 { "" } else { "s" },
        outcomes.len() - failed.len(),
        failed.len(),
        dir.map(|d| format!("; output in {}", d.display()))
            .unwrap_or_default()
    );
    for o in failed.iter().take(10) {
        eprintln!("  {}: {}", o.node, o.status());
    }
    if failed.len() > 10 {
        eprintln!("  ... and {} more (see summary.tsv)", failed.len() - 10);
    }
    Ok(failed.is_empty())
}
