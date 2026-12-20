//! The command line every topology tool shares: new, build, deploy,
//! check, destroy, starters, routing. A tool implements `Tool` and calls
//! `main::<ItsTool>()`.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};

use crate::fabric::Topology;
use crate::lab::Lab;
use crate::reach::Family;
use crate::settings::{SETTINGS_FILE, Settings};
use crate::starters::Starter;
use crate::{
    applied, apply, applylog, check, clab, docker, host, interrupt, logs, plan, routing, settle,
    starters, workloads,
};

/// A topology tool: what the shared commands need from it.
pub trait Tool {
    /// The program's name, e.g. `butterflybuild`.
    const NAME: &'static str;
    /// The kind of topology it builds (`topology:` in lab.yaml), e.g.
    /// `butterfly`.
    const TOPOLOGY: &'static str;
    /// `--help`: one line, then more.
    const ABOUT: &'static str;
    const LONG_ABOUT: &'static str;
    /// `build`'s own options, overriding the tool's settings for one
    /// build (butterfly: `--pods`).
    type BuildArgs: Args;

    /// How its labs come up and go down, for the routing commands' help.
    const HELP: Help;

    /// Starters for `new --from`, and the default.
    fn starters() -> &'static [Starter];
    const DEFAULT_STARTER: &'static str;

    /// lab.yaml for a new lab, with its comments.
    fn new_settings() -> String;

    /// The lab's topology, from `settings` (lab.yaml, with `--image`
    /// applied) and the tool's own build options.
    fn topology(lab: &Lab, settings: &Settings, args: &Self::BuildArgs) -> Result<Topology>;
}

/// A tool's wording for the routing commands' help: its bring-up order
/// and parts, as its plan.json has them.
pub struct Help {
    /// Apply's steps, after "By default in steps: ", e.g. "the plane
    /// routers, then for each pod its inside (...), then its uplinks".
    pub steps: &'static str,
    /// Clear's order, e.g. "one pod at a time, plane routers last".
    pub clear: &'static str,
    /// What `--only` takes, e.g. "`planes`, `pod` (every pod), `podN`,
    /// `podN-M`".
    pub parts: &'static str,
    /// What `--no-uplinks` does, e.g. "Leave out the pods' uplinks: ...".
    pub no_uplinks: &'static str,
}

#[derive(Parser)]
#[command(version)]
struct Cli<B: Args> {
    #[command(subcommand)]
    command: Command<B>,
}

#[derive(Subcommand)]
enum Command<B: Args> {
    /// Create a new lab folder from a starter
    New {
        /// Folder to create; its name is the lab name (letters, digits, - and
        /// _ only; short names are easier to read in containerlab)
        lab: PathBuf,

        /// Starter to copy templates from [default: the tool's, see
        /// `starters`]
        #[arg(long)]
        from: Option<String>,
    },

    /// Generate router configs and the containerlab topology into build/
    ///
    /// Settings come from the lab's lab.yaml; options override them for
    /// this build only.
    Build {
        /// Lab folder (contains lab.yaml and templates/)
        lab: PathBuf,

        #[command(flatten)]
        args: B,

        /// FRR container image (overrides lab.yaml)
        #[arg(long)]
        image: Option<String>,
    },

    /// Check host limits, deploy the built lab with containerlab, then check it
    ///
    /// Needs root (sudo) or membership of containerlab's admin group. As root
    /// it raises the kernel's IPv6 neighbor table limits if they are too small
    /// (until reboot); otherwise it stops and says how.
    Deploy {
        /// Lab folder (built with `build`)
        lab: PathBuf,

        /// Skip checking addresses and links after deploying
        #[arg(long)]
        no_check: bool,

        /// Extra arguments for `containerlab deploy`, after `--`
        #[arg(last = true)]
        clab_args: Vec<String>,
    },

    /// Check a deployed lab: interface addresses, and a ping across every link
    Check {
        /// Lab folder
        lab: PathBuf,
    },

    /// Destroy the deployed lab with containerlab
    Destroy {
        /// Lab folder
        lab: PathBuf,

        /// Extra arguments for `containerlab destroy`, after `--`
        #[arg(last = true)]
        clab_args: Vec<String>,
    },

    /// List the starters available to `new --from`
    Starters,

    /// Routing sets: routing configuration for a lab that is already built
    #[command(subcommand)]
    Routing(RoutingCommand),
}

#[derive(Subcommand)]
enum RoutingCommand {
    /// List the lab's routing sets (folders in routing/)
    List {
        /// Lab folder
        lab: PathBuf,
    },

    /// Write each router's full config (base config, then each set's part,
    /// in order) to build/routing/<router>.conf; routers are not touched
    ///
    /// Use it to read or diff what `routing apply` would put on the routers.
    Render {
        /// Lab folder (built with `build`)
        lab: PathBuf,

        /// Routing sets, in order (e.g. `isis ebgp-overlay`)
        #[arg(required = true)]
        sets: Vec<String>,

        /// Override a knob from the sets' set.yaml for this run (repeatable)
        #[arg(long = "var", value_name = "KNOB=VALUE")]
        vars: Vec<String>,

        /// Add the sets on top of the stack the lab's routers run
        /// (build/applied.json), instead of rendering only these sets
        #[arg(long)]
        stack: bool,
    },

    /// Apply routing sets to the running lab's routers
    ///
    /// Renders as `routing render` does, then puts each router's full config
    /// on it with FRR's frr-reload.py, which changes only what differs.
    /// By default in steps, in the lab's bring-up order (`routing plan`
    /// shows it). Changes last until a router restarts.
    Apply {
        /// Lab folder (built and deployed)
        lab: PathBuf,

        /// Routing sets, in order (e.g. `isis ebgp-overlay`)
        #[arg(required = true)]
        sets: Vec<String>,

        /// Override a knob from the sets' set.yaml for this run (repeatable)
        #[arg(long = "var", value_name = "KNOB=VALUE")]
        vars: Vec<String>,

        #[command(flatten)]
        steps: StepArgs,

        #[command(flatten)]
        control: ApplyArgs,

        /// Routers running other routing sets switch in place, without
        /// clearing their routing first (fine for small changes, such as
        /// adding a filter; at scale, removing routing from the top tier
        /// first can set off a fabric-wide storm)
        #[arg(long)]
        in_place: bool,

        /// Apply the sets in stages: on top of the stack the routers run
        /// (build/applied.json), instead of switching to them. Their
        /// current sets stay, the new ones are added after them, and
        /// nothing is cleared; the picked routers' sets must all agree
        #[arg(long)]
        stack: bool,

        /// Skip the check at the end that every leaf has a route to every
        /// other router's loopback
        #[arg(long)]
        no_check: bool,
    },

    /// Take routing off the routers (back to their base configs), in the
    /// bring-up order reversed
    Clear {
        /// Lab folder (built and deployed)
        lab: PathBuf,

        #[command(flatten)]
        steps: StepArgs,

        #[command(flatten)]
        control: ApplyArgs,
    },

    /// Show the steps `routing apply` would take; routers are not touched
    Plan {
        /// Lab folder (built with `build`)
        lab: PathBuf,

        #[command(flatten)]
        steps: StepArgs,
    },
}

/// Which steps `routing apply` takes.
#[derive(clap::Args)]
struct StepArgs {
    /// `plan` (default): in steps, in the lab's bring-up order (`routing
    /// plan` shows it); `all`: every router at once. By default `routing apply`
    /// changes routers already running the sets (a knob or template
    /// changed) in one step first; `--batches plan` steps them too
    #[arg(long, value_enum)]
    batches: Option<plan::Batches>,

    /// Only these parts of the lab (comma-separated or repeated; `routing
    /// plan` lists them); other routers keep what they have
    #[arg(long, value_name = "PARTS", value_delimiter = ',')]
    only: Vec<plan::Pick>,

    /// Leave out the steps of phase `uplinks` (see `routing plan`)
    #[arg(long)]
    no_uplinks: bool,
}

impl StepArgs {
    fn batches(&self) -> plan::Batches {
        self.batches.unwrap_or(plan::Batches::Plan)
    }

    fn selection(&self) -> plan::Selection {
        plan::Selection {
            only: self.only.clone(),
            no_uplinks: self.no_uplinks,
        }
    }
}

/// How `routing apply` goes from step to step.
#[derive(clap::Args)]
struct ApplyArgs {
    /// After each step, wait until lab CPU is near idle and route
    /// counts haven't changed for this many seconds [default: the
    /// longest `quiet` in the sets' set.yaml, else 15]
    #[arg(long, value_name = "SECONDS")]
    quiet: Option<u64>,

    /// Stop if a step hasn't settled after this many seconds
    #[arg(long, value_name = "SECONDS", default_value_t = 600)]
    settle_timeout: u64,

    /// Don't wait between steps
    #[arg(long)]
    no_wait: bool,

    /// Ask before each step (Enter: go on, a: go on without asking again,
    /// q: stop)
    #[arg(long)]
    step: bool,
}

enum Answer {
    Go,
    GoWithoutAsking,
    Stop,
}

/// Ask whether to run the next step.
fn ask(next: &str) -> Result<Answer> {
    use std::io::Write;
    interrupt::asking(true);
    let answer = loop {
        print!("next: {next}\n  [Enter] go on, [a] go on without asking again, [q] stop: ");
        std::io::stdout().flush()?;
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line)? == 0 {
            break Answer::Stop;
        }
        match line.trim() {
            "" => break Answer::Go,
            "a" => break Answer::GoWithoutAsking,
            "q" => break Answer::Stop,
            other => println!("  {other:?}? Enter, a or q"),
        }
    };
    interrupt::asking(false);
    Ok(answer)
}

/// Open a lab and render `sets` with `vars` overrides; write the configs to
/// build/routing/. With `stack`, the sets are added on top of the stack the
/// lab's routers run (build/applied.json). Returns the lab, the rendered
/// configs and the set names.
fn render_sets<T: Tool>(
    lab: &Path,
    sets: &[String],
    vars: &[String],
    stack: bool,
) -> Result<(Lab, Vec<routing::Rendered>, String)> {
    let lab = Lab::open(lab)?;
    check_topology::<T>(&lab)?;
    let inventory = routing::load_inventory(&lab)?;
    let routers = inventory["routers"].as_array().cloned().unwrap_or_default();
    let names: Vec<&str> = routers.iter().filter_map(|r| r["name"].as_str()).collect();
    let record = applied::Applied::load(&lab)?;
    let (sets, overrides, _var_strings) =
        resolve_stack(&lab, &record, sets, vars, stack, &names)?;
    let rendered = routing::render(&lab, &sets, &overrides)?;
    routing::write(&lab, &rendered)?;
    let names: Vec<&str> = sets.iter().map(|s| s.name.as_str()).collect();
    Ok((lab, rendered, names.join(" + ")))
}

type Overrides = Vec<(String, serde_norway::Value)>;

/// The sets and knob overrides to render: `sets` and `vars` as given, or,
/// with `stack`, the stack the routers in `names` run (build/applied.json)
/// plus the new ones: their sets in their order, then the new sets not
/// already there, and their recorded knobs with the new ones on top (the
/// same knob: the new value wins). Also returns the knob strings as they
/// were rendered, for build/applied.json.
fn resolve_stack(
    lab: &Lab,
    record: &applied::Applied,
    sets: &[String],
    vars: &[String],
    stack: bool,
    names: &[&str],
) -> Result<(Vec<routing::RoutingSet>, Overrides, Vec<String>)> {
    for (i, s) in sets.iter().enumerate() {
        if sets[..i].iter().any(|t| t == s) {
            bail!("routing set {s} is given twice");
        }
    }
    let (set_names, recorded) = if stack {
        let recorded = record.uniform_stack(names)?;
        (applied::stacked_sets(recorded.as_ref(), sets), recorded)
    } else {
        (sets.to_vec(), None)
    };
    let sets = set_names
        .iter()
        .map(|n| {
            routing::RoutingSet::open(lab, n).with_context(|| {
                if recorded.as_ref().is_some_and(|e| e.sets.contains(n)) {
                    format!(
                        "the routers run set {n:?} (build/applied.json), which is no longer \
                         in routing/; restore it, or apply without --stack (clears it first)"
                    )
                } else {
                    format!("routing set {n:?}")
                }
            })
        })
        .collect::<Result<Vec<_>>>()?;
    for w in routing::stacking_warnings(&sets) {
        eprintln!("warning: {w}");
    }
    // A recorded knob no set has anymore (a set.yaml changed since): leave
    // it out; a knob no set has among the new ones still fails.
    let known: std::collections::BTreeSet<&str> = sets
        .iter()
        .flat_map(|s| s.file.vars.keys())
        .map(String::as_str)
        .collect();
    let recorded_vars: Vec<String> = recorded
        .map(|e| e.vars)
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v.split_once('=').is_some_and(|(k, _)| known.contains(k.trim())))
        .collect();
    let var_strings = applied::merged_vars(&recorded_vars, vars);
    let overrides = var_strings
        .iter()
        .map(|v| routing::parse_override(v))
        .collect::<Result<Vec<_>>>()?;
    Ok((sets, overrides, var_strings))
}

fn check_topology<T: Tool>(lab: &Lab) -> Result<()> {
    if lab.settings.topology != T::TOPOLOGY {
        bail!(
            "{} says topology: {}; {} is for {} labs",
            lab.root.join(SETTINGS_FILE).display(),
            lab.settings.topology,
            T::NAME,
            T::TOPOLOGY
        );
    }
    Ok(())
}

/// Apply `sets` to the running lab in the steps `batches` gives. The full
/// configs are also written to build/routing/, as `routing render` does.
/// Runs steps on a running lab: for each, puts the configs on its
/// routers, waits for the lab to settle, logs it, and keeps
/// build/applied.json; asks first with `--step`, stops on Ctrl-C.
struct Runner<'a> {
    lab: &'a Lab,
    wait: Option<settle::Options>,
    lab_cpu: Option<settle::LabCpu>,
    /// Lab CPU under which it counts as quiet.
    threshold: f64,
    asking: bool,
    log_run: applylog::Run,
    applied: applied::Applied,
    /// Routers asked for route counts after every step (plan.json `watch`).
    watch: Vec<usize>,
    /// Steps in the whole run, and how many have been taken.
    total: usize,
    taken: usize,
    /// Each router's latest result; lines changed over all steps.
    last: std::collections::BTreeMap<String, apply::RouterResult>,
    added: usize,
    deleted: usize,
}

impl<'a> Runner<'a> {
    /// Measures the idle lab first, when waiting.
    fn new(
        lab: &'a Lab,
        wait: Option<settle::Options>,
        asking: bool,
        log_run: applylog::Run,
        applied: applied::Applied,
        watch: Vec<usize>,
        total: usize,
    ) -> Result<Runner<'a>> {
        let mut lab_cpu = None;
        let mut threshold = 0.0;
        if let Some(w) = &wait {
            lab_cpu = settle::LabCpu::open(&lab.name)?;
            match &lab_cpu {
                Some(cpu) => {
                    let idle = cpu.measure(settle::BASELINE);
                    threshold = settle::threshold(idle);
                    println!(
                        "lab idle: {idle:.2} CPUs over {} routers; a step has settled after {} s \
                         under {threshold:.2} CPUs (then worked out again from each step's quiet \
                         time) with route counts unchanged",
                        cpu.routers(),
                        w.quiet.as_secs()
                    );
                }
                None => eprintln!(
                    "warning: can't read the routers' CPU use (cgroup v2 files not found); \
                     waiting on route counts only"
                ),
            }
        }
        interrupt::install()?;
        Ok(Runner {
            lab,
            wait,
            lab_cpu,
            threshold,
            asking,
            log_run,
            applied,
            watch,
            total,
            taken: 0,
            last: Default::default(),
            added: 0,
            deleted: 0,
        })
    }

    /// Take `steps`: each router gets `render(router, links)`, and is
    /// recorded as having `entry` (None: no routing). Ok(Some(why)) when it
    /// stopped early (Ctrl-C, answer, failed routers, not settled).
    fn run(
        &mut self,
        steps: &[plan::Step],
        routers: &[serde_json::Value],
        render: &dyn Fn(usize, &plan::Links) -> Result<routing::Rendered>,
        entry: Option<&applied::Entry>,
    ) -> Result<Option<anyhow::Error>> {
        for step in steps {
            let n = self.taken + 1;
            let total = self.total;
            if interrupt::requested() {
                return Ok(Some(anyhow::anyhow!(
                    "stopped (Ctrl-C) before step {n} of {total}; the routing applied so far \
                     stays on the routers, and running the command again continues from there"
                )));
            }
            if self.asking {
                let next = format!(
                    "[{n}/{total}] {}: {}",
                    step.name,
                    plan::describe(routers, step)
                );
                match ask(&next)? {
                    Answer::Go => {}
                    Answer::GoWithoutAsking => self.asking = false,
                    Answer::Stop => {
                        return Ok(Some(anyhow::anyhow!(
                            "stopped before step {n} of {total}; running the command again \
                             continues from there"
                        )));
                    }
                }
            }
            let rendered = step
                .routers
                .iter()
                .map(|(i, links)| render(*i, links))
                .collect::<Result<Vec<_>>>()?;
            let step_start = std::time::Instant::now();
            let usage_before = self.lab_cpu.as_ref().map(settle::LabCpu::usage_usec);
            let results = apply::apply(&self.lab.name, &rendered)?;
            self.taken += 1;
            let a: usize = results.iter().map(|r| r.added).sum();
            let d: usize = results.iter().map(|r| r.deleted).sum();
            let failed = results.iter().filter(|r| r.failure.is_some()).count();
            let mut record = applylog::Step {
                number: n,
                name: step.name.clone(),
                routers: results.len(),
                lines_added: a,
                lines_removed: d,
                failed,
                apply_s: step_start.elapsed().as_secs_f64(),
                settled: "-",
                ..Default::default()
            };
            println!(
                "  [{n}/{total}] {}: {} routers, {a} lines added, {d} removed, {:.1} s{}",
                step.name,
                results.len(),
                record.apply_s,
                if failed > 0 {
                    format!(", {failed} FAILED")
                } else {
                    String::new()
                }
            );
            self.added += a;
            self.deleted += d;
            for (r, (_, links)) in results.into_iter().zip(&step.routers) {
                if r.failure.is_none() {
                    let recorded = entry.map(|e| applied::Entry {
                        partial: !matches!(links, plan::Links::All),
                        ..e.clone()
                    });
                    self.applied.set(&r.router, recorded.as_ref());
                }
                self.last.insert(r.router.clone(), r);
            }
            self.applied.save()?;
            let mut error = None;
            if let (Some(options), 0) = (&self.wait, failed) {
                let sample = plan::sample(&self.watch, routers, step, settle::MAX_SAMPLE);
                let (o, e) = settle::wait(self.lab_cpu.as_ref(), &sample, self.threshold, options);
                record.quiet_under_cpus = self.lab_cpu.as_ref().map(|_| self.threshold);
                // The lab's idle level now, with this step's routing.
                if let Some(idle) = o.idle_cpus {
                    self.threshold = settle::threshold(idle);
                }
                record.settled = if e.is_none() { "yes" } else { "no" };
                record.settled_on = if o.plateau { "plateau" } else { "quiet" };
                record.settle_s = Some(o.took.as_secs_f64());
                record.peak_cpus = self.lab_cpu.as_ref().map(|_| o.peak_cpus);
                record.sample_execs = o.execs;
                error = e;
            }
            // The routers' CPU over the step, apply (and wait) included.
            if let (Some(cpu), Some(u)) = (&self.lab_cpu, usage_before) {
                record.lab_cpu_s = Some(cpu.usage_usec().saturating_sub(u) as f64 / 1e6);
            }
            if let Some(settle_s) = record.settle_s {
                let used = match (record.lab_cpu_s, record.peak_cpus) {
                    (Some(c), Some(p)) => format!(
                        "lab {c:.0} CPU-s (peak while waiting {p:.1}, quiet under {:.2} CPUs), ",
                        record.quiet_under_cpus.unwrap_or_default()
                    ),
                    _ => String::new(),
                };
                println!(
                    "        {} after {settle_s:.0} s: {used}sampling {} execs (~{:.1} CPU-s)",
                    match (&error, record.settled_on) {
                        (Some(_), _) => "not settled",
                        (None, "plateau") => "settled (CPU steady above the threshold)",
                        _ => "settled",
                    },
                    record.sample_execs,
                    (settle::EXEC_COST * record.sample_execs as u32).as_secs_f64()
                );
            }
            if let Err(e) = applylog::append(self.lab, &self.log_run, &record) {
                eprintln!("warning: couldn't write the apply log: {e:#}");
            }
            if failed > 0 {
                return Ok(Some(anyhow::anyhow!(
                    "{failed} routers failed; later steps were not taken"
                )));
            }
            if error.is_some() {
                return Ok(error);
            }
        }
        Ok(None)
    }

    /// Print what was done; Err if it stopped early.
    fn finish(self, start: std::time::Instant, stopped: Option<anyhow::Error>) -> Result<()> {
        let results: Vec<apply::RouterResult> = self.last.into_values().collect();
        print_apply_report(&results, self.added, self.deleted, start.elapsed());
        match stopped {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

fn log_run(sets: &str, vars: &[String], step_args: &StepArgs, quiet: Option<u64>) -> applylog::Run {
    let mut only: Vec<String> = step_args.only.iter().map(plan::Pick::to_string).collect();
    if step_args.no_uplinks {
        only.push("no-uplinks".to_string());
    }
    applylog::Run {
        started: applylog::utc_now(),
        sets: sets.to_string(),
        vars: vars.join(" "),
        batches: format!("{:?}", step_args.batches()).to_lowercase(),
        only: only.join(","),
        quiet_s: quiet,
    }
}

/// The settle options: `--quiet`, else the longest `quiet` among `sets`'
/// set.yaml, else the default.
fn wait_options(control: &ApplyArgs, sets: &[&routing::RoutingSet]) -> Option<settle::Options> {
    (!control.no_wait).then(|| settle::Options {
        quiet: Duration::from_secs(control.quiet.unwrap_or_else(|| {
            sets.iter()
                .filter_map(|s| s.file.quiet)
                .max()
                .unwrap_or(settle::DEFAULT_QUIET)
        })),
        timeout: Duration::from_secs(control.settle_timeout),
    })
}

fn router_name(routers: &[serde_json::Value], i: usize) -> &str {
    routers[i]["name"].as_str().unwrap_or_default()
}

/// The lab's routing sets named in `entries` that can still be opened
/// (for their `quiet`).
fn recorded_sets<'e>(
    lab: &Lab,
    entries: impl Iterator<Item = &'e applied::Entry>,
) -> Vec<routing::RoutingSet> {
    let names: std::collections::BTreeSet<&String> = entries.flat_map(|e| &e.sets).collect();
    names
        .into_iter()
        .filter_map(|n| routing::RoutingSet::open(lab, n).ok())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn apply_sets<T: Tool>(
    lab: &Path,
    sets: &[String],
    vars: &[String],
    step_args: &StepArgs,
    control: &ApplyArgs,
    in_place: bool,
    no_check: bool,
    order: &str,
    stack: bool,
) -> Result<()> {
    if control.step && !std::io::stdin().is_terminal() {
        bail!("--step asks before each step, so it needs a terminal");
    }
    let lab = Lab::open(lab)?;
    check_topology::<T>(&lab)?;
    let selection = step_args.selection();
    let inventory = routing::load_inventory(&lab)?;
    let routers = inventory["routers"].as_array().cloned().unwrap_or_default();
    let base_plan = plan::Plan::load(&lab.build_dir(), &routers)?;
    let mut steps = plan::plan(&base_plan, step_args.batches(), &selection)?;
    // The routers the steps touch.
    let picked: Vec<usize> = steps
        .iter()
        .flat_map(|s| s.routers.iter().map(|(i, _)| *i))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut record = applied::Applied::load(&lab)?;
    // The sets to render: the ones given, or, with --stack, the stack the
    // routers run (build/applied.json) plus the new ones: nothing is
    // cleared, and frr-reload.py adds only what differs.
    let in_place = in_place || stack;
    let picked_names: Vec<&str> = picked.iter().map(|&i| router_name(&routers, i)).collect();
    let (sets, overrides, var_strings) =
        resolve_stack(&lab, &record, sets, vars, stack, &picked_names)?;
    let renderer = routing::Renderer::new(&lab, &sets, &overrides)?;
    let full = renderer.render_all()?;
    routing::write(&lab, &full)?;
    apply::check_running(&lab.name, &full)?;
    let names: Vec<String> = sets.iter().map(|s| s.name.clone()).collect();
    let entry = applied::Entry {
        sets: names.clone(),
        vars: var_strings,
        partial: false,
    };
    // Steps, or a part of the lab: some routers get less than their full
    // config for a while, or for good.
    let partial = steps.len() > 1 || !selection.is_everything();
    if partial {
        for set in sets.iter().filter(|s| !s.uses_active) {
            eprintln!(
                "warning: routing set {} never uses `active`, so each router gets its routing \
                 on every link in its first step; to come up in steps its templates should \
                 loop with `{{% for i in interfaces if i.active %}}` (see docs/lab-format.md)",
                set.name
            );
        }
    }

    let start = std::time::Instant::now();
    if !selection.is_everything() {
        println!(
            "only part of the lab: {} of {} routers; the others keep the routing they have",
            picked.len(),
            full.len()
        );
    }
    // Routers running other sets: their routing is cleared first. (With
    // --stack the new sets keep the old ones, so there is nothing to
    // clear.)
    let to_clear: std::collections::BTreeSet<usize> = if in_place {
        Default::default()
    } else {
        picked
            .iter()
            .copied()
            .filter(|&i| {
                record
                    .get(router_name(&routers, i))
                    .is_some_and(|e| e.sets != entry.sets)
            })
            .collect()
    };
    let old_sets = recorded_sets(
        &lab,
        to_clear
            .iter()
            .filter_map(|&i| record.get(router_name(&routers, i))),
    );

    let mut todo = picked.len();
    // Leave out routers that already have their full config: their steps
    // would take routing off links and put it back, and a plan of one step
    // would wait for the lab to settle after changing nothing. An explicit
    // `--batches` applies to every router regardless.
    if partial || !to_clear.is_empty() || step_args.batches.is_none() {
        let ask: Vec<usize> = picked
            .iter()
            .copied()
            .filter(|i| !to_clear.contains(i))
            .collect();
        let check: Vec<routing::Rendered> = ask.iter().map(|&i| full[i].clone()).collect();
        let done: std::collections::BTreeSet<usize> = ask
            .iter()
            .zip(apply::differs(&check))
            .filter(|(_, differs)| !differs)
            .map(|(i, _)| *i)
            .collect();
        for &i in &done {
            record.set(router_name(&routers, i), Some(&entry));
        }
        record.save()?;
        if done.len() == picked.len() {
            println!("every router already has this config; nothing to do");
            return Ok(());
        }
        if !done.is_empty() {
            println!(
                "{} routers already have this config; leaving them alone ({:.1} s to check)",
                done.len(),
                start.elapsed().as_secs_f64()
            );
            for step in &mut steps {
                step.routers.retain(|(i, _)| !done.contains(i));
            }
            steps.retain(|s| !s.routers.is_empty());
            todo -= done.len();
        }
        // Routers whose current sets the new ones keep -- the same sets
        // with new knobs, or a part of them with --stack: one step for
        // them, first, rather than taking routing off their links and
        // putting it back. Unless steps were asked for.
        if step_args.batches.is_none() && steps.len() > 1 {
            let changing: std::collections::BTreeSet<usize> = picked
                .iter()
                .copied()
                .filter(|i| !done.contains(i) && !to_clear.contains(i))
                .filter(|&i| {
                    record
                        .get(router_name(&routers, i))
                        .is_some_and(|e| !e.partial && e.stays_in(&entry.sets))
                })
                .collect();
            if !changing.is_empty() {
                let part = changing
                    .iter()
                    .any(|&i| {
                        record
                            .get(router_name(&routers, i))
                            .is_some_and(|e| e.sets != entry.sets)
                    });
                println!(
                    "{} routers {} {}: changing them in one step ({})",
                    changing.len(),
                    if part { "run a part of" } else { "already run" },
                    names.join(" + "),
                    if changing.len() == todo {
                        "--batches plan steps them".to_string()
                    } else {
                        format!(
                            "the other {} come up in steps; --batches plan steps all",
                            todo - changing.len()
                        )
                    }
                );
                steps = plan::changes_first(steps, &changing);
            }
        }
    }

    let base_sets: Vec<routing::RoutingSet> = Vec::new();
    let base = routing::Renderer::new(&lab, &base_sets, &[])?;
    let clear_steps = if to_clear.is_empty() {
        Vec::new()
    } else {
        plan::teardown(
            &base_plan,
            step_args.batches(),
            &plan::Selection::default(),
            &|i| to_clear.contains(&i),
        )?
    };
    if !clear_steps.is_empty() {
        let was: Vec<&str> = old_sets.iter().map(|s| s.name.as_str()).collect();
        println!(
            "{} routers run other routing ({}): clearing it first in {} step{} ({order}; \
             --in-place switches without clearing)",
            to_clear.len(),
            if was.is_empty() {
                "sets no longer in routing/".to_string()
            } else {
                was.join(", ")
            },
            clear_steps.len(),
            if clear_steps.len() == 1 { "" } else { "s" },
        );
    }
    println!(
        "applying {} to {} routers in {} step{} ({} at a time)",
        names.join(" + "),
        todo,
        steps.len(),
        if steps.len() == 1 { "" } else { "s" },
        docker::PARALLEL
    );
    let quiet_from: Vec<&routing::RoutingSet> = sets.iter().chain(&old_sets).collect();
    let wait = wait_options(control, &quiet_from);
    let quiet = wait.as_ref().map(|w| w.quiet.as_secs());
    let mut runner = Runner::new(
        &lab,
        wait,
        control.step,
        log_run(&names.join(" + "), &entry.vars, step_args, quiet),
        record,
        base_plan.watch.clone(),
        clear_steps.len() + steps.len(),
    )?;
    let mut stopped = runner.run(
        &clear_steps,
        &routers,
        &|i, links| base.render(i, &|_, iface| links.active(iface)),
        None,
    )?;
    if stopped.is_none() {
        stopped = runner.run(
            &steps,
            &routers,
            &|i, links| renderer.render(i, &|_, iface| links.active(iface)),
            Some(&entry),
        )?;
    }
    let settled = runner.wait.is_some();
    runner.finish(start, stopped)?;
    // Only when the whole lab has its routing and has settled.
    if !no_check && selection.is_everything() && settled {
        print_reachability(&routers, Family::V6);
        if advertises_ipv4_loopbacks(&routers, &full) {
            print_reachability(&routers, Family::V4);
        }
    }
    Ok(())
}

/// `routing clear`: back to the base configs, in the teardown order.
fn clear_routing<T: Tool>(
    lab: &Path,
    step_args: &StepArgs,
    control: &ApplyArgs,
    order: &str,
) -> Result<()> {
    let lab = Lab::open(lab)?;
    check_topology::<T>(&lab)?;
    if control.step && !std::io::stdin().is_terminal() {
        bail!("--step asks before each step, so it needs a terminal");
    }
    if step_args.no_uplinks {
        bail!("--no-uplinks doesn't apply to clearing: each part is cleared in one step");
    }
    let selection = step_args.selection();
    let no_sets: Vec<routing::RoutingSet> = Vec::new();
    let base = routing::Renderer::new(&lab, &no_sets, &[])?;
    let full = base.render_all()?;
    apply::check_running(&lab.name, &full)?;
    let routers = base.routers();
    let base_plan = plan::Plan::load(&lab.build_dir(), routers)?;
    let mut steps = plan::teardown(&base_plan, step_args.batches(), &selection, &|_| true)?;
    let picked: Vec<usize> = steps
        .iter()
        .flat_map(|s| s.routers.iter().map(|(i, _)| *i))
        .collect();
    let start = std::time::Instant::now();
    let mut record = applied::Applied::load(&lab)?;
    let old_sets = recorded_sets(
        &lab,
        picked
            .iter()
            .filter_map(|&i| record.get(router_name(routers, i))),
    );
    // Routers already at their base config are left alone.
    let check: Vec<routing::Rendered> = picked.iter().map(|&i| full[i].clone()).collect();
    let done: std::collections::BTreeSet<usize> = picked
        .iter()
        .zip(apply::differs(&check))
        .filter(|(_, differs)| !differs)
        .map(|(i, _)| *i)
        .collect();
    for &i in &done {
        record.set(router_name(routers, i), None);
    }
    record.save()?;
    if done.len() == picked.len() {
        println!("every router already has its base config; nothing to clear");
        return Ok(());
    }
    for step in &mut steps {
        step.routers.retain(|(i, _)| !done.contains(i));
    }
    steps.retain(|s| !s.routers.is_empty());
    println!(
        "clearing routing from {} routers in {} step{} ({order})",
        picked.len() - done.len(),
        steps.len(),
        if steps.len() == 1 { "" } else { "s" },
    );
    let quiet_from: Vec<&routing::RoutingSet> = old_sets.iter().collect();
    let wait = wait_options(control, &quiet_from);
    let quiet = wait.as_ref().map(|w| w.quiet.as_secs());
    let mut runner = Runner::new(
        &lab,
        wait,
        control.step,
        log_run("clear", &[], step_args, quiet),
        record,
        base_plan.watch.clone(),
        steps.len(),
    )?;
    let stopped = runner.run(
        &steps,
        routers,
        &|i, links| base.render(i, &|_, iface| links.active(iface)),
        None,
    )?;
    runner.finish(start, stopped)
}

/// The rendered configs advertise IPv4 loopbacks: BGP `network <lo>/32` or
/// `redistribute connected` under `address-family ipv4`, or an IPv4 IGP
/// (`router ospf` / `ip router isis`).
fn advertises_ipv4_loopbacks(routers: &[serde_json::Value], full: &[routing::Rendered]) -> bool {
    routers.iter().zip(full).any(|(meta, r)| {
        let lo = meta["loopback_v4"].as_str();
        let mut in_v4_af = false;
        for line in r.text.lines() {
            let t = line.trim();
            if t.starts_with("address-family ipv4") {
                in_v4_af = true;
            } else if t.starts_with("exit-address-family") || t.starts_with("address-family ") {
                in_v4_af = false;
            } else if t.starts_with("router ospf")
                || t.starts_with("ip router isis")
                || (in_v4_af && t.starts_with("redistribute connected"))
                || lo.is_some_and(|ip| t == format!("network {ip}/32"))
            {
                return true;
            }
        }
        false
    })
}

fn print_reachability(routers: &[serde_json::Value], family: Family) {
    let start = std::time::Instant::now();
    let (checked, short) = crate::reach::check(routers, family);
    let fam = family.name();
    let took = start.elapsed().as_secs_f64();
    if checked == 0 {
        return;
    }
    if short.is_empty() {
        println!(
            "every checked router ({checked}) has a route to every other router's {fam} loopback ({}) \
             ({took:.1} s to check)",
            routers.len().saturating_sub(1)
        );
        return;
    }
    eprintln!(
        "warning: {} of {checked} checked routers are missing routes to other routers' {fam} \
         loopbacks ({took:.1} s to check):",
        short.len()
    );
    for s in short.iter().take(10) {
        match &s.error {
            Some(e) => eprintln!("  {}: couldn't ask: {e}", s.leaf),
            None => {
                let some: Vec<&str> = s.missing.iter().take(5).map(String::as_str).collect();
                eprintln!(
                    "  {}: {} missing (e.g. {})",
                    s.leaf,
                    s.missing.len(),
                    some.join(", ")
                );
            }
        }
    }
    if short.len() > 10 {
        eprintln!("  ... and {} more routers", short.len() - 10);
    }
}

/// `results`: each router's latest result; `added`, `deleted`: lines
/// changed over all steps.
fn print_apply_report(
    results: &[apply::RouterResult],
    added: usize,
    deleted: usize,
    took: Duration,
) {
    let ok = results.iter().filter(|r| r.failure.is_none()).count();
    println!(
        "applied to {ok} of {} routers in {:.1} s: {added} lines added, {deleted} removed",
        results.len(),
        took.as_secs_f64()
    );
    let failures: Vec<String> = results
        .iter()
        .filter_map(|r| r.failure.as_ref().map(|f| format!("{}: {f}", r.router)))
        .collect();
    for f in failures.iter().take(20) {
        eprintln!("  {f}");
    }
    if failures.len() > 20 {
        eprintln!("  ... and {} more", failures.len() - 20);
    }
    let complained = results.iter().filter(|r| r.reload_complained).count();
    if complained > 0 {
        println!(
            "note: on {complained} routers frr-reload.py reported commands it couldn't run, but \
             their config now matches (usually lines already removed along with their section)"
        );
    }
    // Lines still different after the reload, with how many routers have each.
    let mut leftovers: std::collections::BTreeMap<&str, (usize, &str)> = Default::default();
    for r in results {
        for l in &r.leftovers {
            leftovers.entry(l.as_str()).or_insert((0, &r.router)).0 += 1;
        }
    }
    if !leftovers.is_empty() {
        eprintln!(
            "warning: these lines still differ after the reload. Either the reload didn't \
             take (on a busy router: apply again once the lab is quiet), or they are written \
             differently from how FRR shows them, so every apply changes them again (compare \
             with `show running-config`):"
        );
        for (line, (n, example)) in leftovers.iter().take(10) {
            eprintln!("  {line:?}: {n} routers (e.g. {example})");
        }
        if leftovers.len() > 10 {
            eprintln!("  ... and {} more lines", leftovers.len() - 10);
        }
    }
}

/// Open a lab that has been built; return it with its topology file path.
fn open_built<T: Tool>(path: &Path) -> Result<(Lab, PathBuf)> {
    let lab = Lab::open(path)?;
    check_topology::<T>(&lab)?;
    let file = lab.build_dir().join(clab::TOPOLOGY_FILE);
    if !file.is_file() {
        bail!(
            "{} has not been built yet; build it first ({})",
            lab.name,
            path.display()
        );
    }
    Ok((lab, file))
}

fn containerlab(action: &str, topology: &Path, extra: &[String]) -> Result<()> {
    let status = Process::new("containerlab")
        .arg(action)
        .arg("-t")
        .arg(topology)
        .args(extra)
        .status()
        .context("running containerlab (is it installed and on PATH?)")?;
    if !status.success() {
        bail!("containerlab {action} failed ({status})");
    }
    Ok(())
}

fn print_report(report: &check::Report) {
    println!("{}", report.summary());
    const SHOW: usize = 20;
    for p in report.problems.iter().take(SHOW) {
        println!("  {p}");
    }
    if report.problems.len() > SHOW {
        println!("  ... and {} more", report.problems.len() - SHOW);
    }
}

/// Run the command line for tool `T`.
/// The command line, with the tool's name, about text and wording for
/// the routing commands (`Tool::HELP`).
pub fn command<T: Tool>() -> clap::Command {
    let h = &T::HELP;
    let steps = |c: clap::Command| {
        c.mut_arg("only", |a| {
            a.help(format!(
                "Only these parts of the lab: {} (comma-separated or repeated); other \
                 routers keep what they have",
                h.parts
            ))
        })
        .mut_arg("no_uplinks", |a| a.help(h.no_uplinks))
    };
    Cli::<T::BuildArgs>::command()
        .name(T::NAME)
        .bin_name(T::NAME)
        .about(T::ABOUT)
        .long_about(T::LONG_ABOUT)
        .mut_subcommand("routing", |r| {
            r.mut_subcommand("apply", |c| {
                steps(c.long_about(format!(
                    "Apply routing sets to the running lab's routers\n\n\
                     Renders as `routing render` does, then puts each router's full config \
                     on it with FRR's frr-reload.py, which changes only what differs. By \
                     default in steps: {}. Changes last until a router restarts.",
                    h.steps
                )))
            })
            .mut_subcommand("clear", |c| {
                steps(c.long_about(format!(
                    "Take routing off the routers (back to their base configs), in the \
                     bring-up order reversed: {}",
                    h.clear
                )))
            })
            .mut_subcommand("plan", steps)
        })
}

pub fn main<T: Tool>() -> Result<()> {
    let matches = command::<T>().get_matches();
    let cli = Cli::<T::BuildArgs>::from_arg_matches(&matches)?;
    match cli.command {
        Command::New { lab, from } => {
            let from = from.unwrap_or_else(|| T::DEFAULT_STARTER.to_string());
            let Some(starter) = starters::find(T::starters(), &from) else {
                bail!(
                    "no starter called {from:?}; available: {}",
                    starters::names(T::starters()).join(", ")
                );
            };
            let lab = Lab::create(&lab, starter, &T::new_settings())?;
            println!("created lab {} from starter {from}", lab.name);
            println!("settings: {}", lab.root.join(SETTINGS_FILE).display());
            println!("templates: {}", lab.templates_dir().display());
        }

        Command::Build { lab, args, image } => {
            let lab = Lab::open(&lab)?;
            // Rebuilding replaces files that a deployed lab's containers
            // have bind-mounted, so refuse while any of them exist.
            if let Some(n) = host::lab_containers(&lab.name).filter(|&n| n > 0) {
                bail!(
                    "lab {} is deployed ({n} containers); destroy it before rebuilding \
                     (`{} destroy`)",
                    lab.name,
                    T::NAME
                );
            }
            let mut settings = lab.settings.clone();

            settings.image = image.unwrap_or(settings.image);
            check_topology::<T>(&lab)?;
            let topo = T::topology(&lab, &settings, &args)?;
            let summary = lab.build(&topo, &settings)?;
            let by_role: Vec<String> = topo
                .roles()
                .iter()
                .map(|role| {
                    let n = topo.routers.iter().filter(|r| r.role == *role).count();
                    format!("{n} {role}")
                })
                .collect();
            println!(
                "lab {}: {}, {} routers ({})",
                lab.name,
                topo.summary,
                topo.routers.len(),
                by_role.join(", ")
            );
            let management = if settings.management {
                format!(
                    "management {} and {}",
                    settings.mgmt_ipv4,
                    settings.mgmt_ipv6()
                )
            } else {
                "no management network".to_string()
            };
            println!(
                "addresses from {}; {management}; image {}",
                settings.ipv6_prefix, settings.image
            );
            println!(
                "wrote {} router configs to {}",
                summary.configs,
                summary.build_dir.join("configs").display()
            );
            if summary.workloads > 0 {
                let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
                for w in &topo.workloads {
                    *kinds.entry(w.kind.as_str()).or_default() += 1;
                }
                let kinds: Vec<String> = kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
                println!(
                    "wrote {} workloads ({}) to {}",
                    summary.workloads,
                    kinds.join(", "),
                    summary.build_dir.join(workloads::WORKLOADS_DIR).display()
                );
            }
            println!("wrote topology to {}", summary.topology_file.display());
            println!(
                "wrote router inventory to {}",
                summary.inventory_file.display()
            );
            for warning in &summary.warnings {
                eprintln!("\n{warning}");
            }
            let containers = topo.routers.len() + topo.workloads.len();
            let links = topo.links.len()
                + topo
                    .workloads
                    .iter()
                    .map(|w| w.interfaces.len())
                    .sum::<usize>();
            let needed = host::neighbor_entries_needed(links, containers);
            if let Some(warning) = host::neighbor_table_warning(needed) {
                eprintln!("\n{warning}");
            }
            if let Some(warning) = clab::management_warning(&settings, containers) {
                eprintln!("\n{warning}");
            }
        }

        Command::Deploy {
            lab,
            no_check,
            clab_args,
        } => {
            let (lab, file) = open_built::<T>(&lab)?;
            let yaml = std::fs::read_to_string(&file)?;
            let links = check::topology_links(&yaml).len();
            let inventory: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
                lab.build_dir().join(crate::inventory::INVENTORY_FILE),
            )?)?;
            let router_names: Vec<&str> = inventory["routers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["name"].as_str())
                .collect();
            let workloads_arr = inventory["workloads"].as_array();
            let containers = router_names.len() + workloads_arr.map_or(0, std::vec::Vec::len);
            // Judge by what was built (flags may have overridden lab.yaml).
            let built = Settings {
                management: !yaml.contains("network-mode: none"),
                ..lab.settings.clone()
            };
            if let Some(warning) = clab::management_warning(&built, containers) {
                eprintln!("{warning}\n");
            }
            for change in
                host::ensure_neighbor_limits(host::neighbor_entries_needed(links, containers))?
            {
                println!("raised {change} (until reboot)");
            }

            // A new run starts with empty logs; the last run's are kept in
            // logs/*.previous. Not while the lab runs: it writes there.
            if docker::running_containers(&lab.name)?.is_empty() {
                for previous in logs::set_aside(&lab.root)? {
                    println!("previous logs moved to {}", previous.display());
                }
            }
            logs::prepare(&lab.root, router_names)?;
            let with_logs: Vec<&str> = workloads_arr
                .into_iter()
                .flatten()
                .filter(|w| w.get("logs").is_some())
                .filter_map(|w| w["name"].as_str())
                .collect();
            logs::prepare_workloads(&lab.root, with_logs)?;

            containerlab("deploy", &file, &clab_args)?;
            // The routers start from their base configs.
            applied::reset(&lab)?;
            if no_check {
                return Ok(());
            }

            // FRR applies addresses, and IPv6 finishes duplicate address
            // detection, a little after the containers start: retry briefly.
            println!("\nchecking addresses and links...");
            let mut report = check::check(&lab.build_dir())?;
            for _ in 0..6 {
                if report.ok() {
                    break;
                }
                sleep(Duration::from_secs(5));
                report = check::check(&lab.build_dir())?;
            }
            print_report(&report);
            if !report.ok() {
                bail!(
                    "lab {} deployed, but the check found {} problems",
                    lab.name,
                    report.problems.len()
                );
            }
        }

        Command::Check { lab } => {
            let (lab, _) = open_built::<T>(&lab)?;
            let report = check::check(&lab.build_dir())?;
            print_report(&report);
            if !report.ok() {
                bail!("{} problems found", report.problems.len());
            }
        }

        Command::Destroy { lab, clab_args } => {
            let (lab, file) = open_built::<T>(&lab)?;
            containerlab("destroy", &file, &clab_args)?;
            applied::reset(&lab)?;
        }

        Command::Starters => {
            for name in starters::names(T::starters()) {
                println!("{name}");
            }
        }

        Command::Routing(RoutingCommand::List { lab }) => {
            let lab = Lab::open(&lab)?;
            check_topology::<T>(&lab)?;
            let names = routing::list(&lab)?;
            if names.is_empty() {
                println!(
                    "{} has no routing sets (add folders under routing/)",
                    lab.name
                );
            }
            for name in names {
                match routing::RoutingSet::open(&lab, &name) {
                    Ok(set) => println!("{name}: {}", set.file.description),
                    Err(e) => println!("{name}: unusable: {e:#}"),
                }
            }
        }

        Command::Routing(RoutingCommand::Render {
            lab,
            sets,
            vars,
            stack,
        }) => {
            let (lab, rendered, names) = render_sets::<T>(&lab, &sets, &vars, stack)?;
            println!(
                "wrote {} router configs ({names}) to {}",
                rendered.len(),
                lab.build_dir().join(routing::ROUTING_DIR).display()
            );
        }

        Command::Routing(RoutingCommand::Apply {
            lab,
            sets,
            vars,
            steps,
            control,
            in_place,
            no_check,
            stack,
        }) => apply_sets::<T>(
            &lab,
            &sets,
            &vars,
            &steps,
            &control,
            in_place,
            no_check,
            T::HELP.clear,
            stack,
        )?,

        Command::Routing(RoutingCommand::Clear {
            lab,
            steps,
            control,
        }) => clear_routing::<T>(&lab, &steps, &control, T::HELP.clear)?,

        Command::Routing(RoutingCommand::Plan { lab, steps }) => {
            let lab = Lab::open(&lab)?;
            check_topology::<T>(&lab)?;
            let inventory = routing::load_inventory(&lab)?;
            let routers = inventory["routers"].as_array().cloned().unwrap_or_default();
            let base_plan = plan::Plan::load(&lab.build_dir(), &routers)?;
            let plan = plan::plan(&base_plan, steps.batches(), &steps.selection())?;
            println!(
                "{} step{} for {} ({} routers):",
                plan.len(),
                if plan.len() == 1 { "" } else { "s" },
                lab.name,
                routers.len()
            );
            for (n, step) in plan.iter().enumerate() {
                println!(
                    "  {:>3}. {}: {}",
                    n + 1,
                    step.name,
                    plan::describe(&routers, step)
                );
            }
            if !steps.selection().is_everything() {
                println!("routers not listed keep the routing they have");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lab with only the routing sets `a` and `b`: enough for
    /// `resolve_stack`, which opens sets and reads build/applied.json.
    fn lab_with_sets() -> (tempfile::TempDir, Lab) {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("fake");
        for name in ["a", "b"] {
            let dir = root.join(routing::ROUTING_DIR).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(routing::SET_FILE), "vars:\n  metric: 10\n").unwrap();
        }
        std::fs::create_dir_all(root.join("build")).unwrap();
        (
            tmp,
            Lab {
                root,
                name: "fake".into(),
                settings: Default::default(),
            },
        )
    }

    fn entry(sets: &[&str], vars: &[&str]) -> applied::Entry {
        applied::Entry {
            sets: sets.iter().map(|s| s.to_string()).collect(),
            vars: vars.iter().map(|v| v.to_string()).collect(),
            partial: false,
        }
    }

    fn names(sets: &[routing::RoutingSet]) -> Vec<&str> {
        sets.iter().map(|s| s.name.as_str()).collect()
    }

    #[test]
    fn resolve_stack_without_stack_is_a_pass_through() {
        let (_tmp, lab) = lab_with_sets();
        let mut record = applied::Applied::load(&lab).unwrap();
        // Even with a record, without --stack the given sets and vars win.
        record.set("r1", Some(&entry(&["a"], &["metric=5"])));
        record.save().unwrap();
        let (sets, _ov, vars) =
            resolve_stack(&lab, &record, &["b".into()], &["metric=7".into()], false, &["r1"])
                .unwrap();
        assert_eq!(names(&sets), ["b"]);
        assert_eq!(vars, ["metric=7"]);
    }

    #[test]
    fn resolve_stack_adds_to_the_recorded_stack() {
        let (_tmp, lab) = lab_with_sets();
        let mut record = applied::Applied::load(&lab).unwrap();
        record.set("r1", Some(&entry(&["a"], &["metric=5"])));
        record.save().unwrap();
        // The recorded sets first, the new ones after, knobs merged.
        let (sets, _ov, vars) =
            resolve_stack(&lab, &record, &["b".into()], &[], true, &["r1"]).unwrap();
        assert_eq!(names(&sets), ["a", "b"]);
        assert_eq!(vars, ["metric=5"]);
        // A new value for the same knob wins.
        let (sets, _ov, vars) =
            resolve_stack(&lab, &record, &["b".into()], &["metric=7".into()], true, &["r1"])
                .unwrap();
        assert_eq!(names(&sets), ["a", "b"]);
        assert_eq!(vars, ["metric=7"]);
        // No new sets: the recorded stack as it is.
        let (sets, _ov, vars) =
            resolve_stack(&lab, &record, &[], &[], true, &["r1"]).unwrap();
        assert_eq!(names(&sets), ["a"]);
        assert_eq!(vars, ["metric=5"]);
    }

    #[test]
    fn resolve_stack_refuses_to_misread_the_stack() {
        let (_tmp, lab) = lab_with_sets();
        let mut record = applied::Applied::load(&lab).unwrap();
        record.set("r1", Some(&entry(&["a"], &[])));
        record.set("r2", Some(&entry(&["b"], &[])));
        record.save().unwrap();
        // Routers running different stacks can't be stacked together.
        let e = format!(
            "{:#}",
            resolve_stack(&lab, &record, &["a".into()], &[], true, &["r1", "r2"])
                .err()
                .unwrap()
        );
        assert!(e.contains("run different sets"), "{e}");
        // A set already in the stack is kept where it is, not re-applied:
        // the routers run a, asking for a + b gives a + b once.
        let (sets, _ov, vars) =
            resolve_stack(&lab, &record, &["a".into(), "b".into()], &[], true, &["r1"]).unwrap();
        assert_eq!(names(&sets), ["a", "b"]);
        assert_eq!(vars, Vec::<String>::new());
        // A recorded knob no set of the merged stack has anymore is left
        // out of the render (and of the record written back).
        record.set("r1", Some(&entry(&["a"], &["old_knob=1"])));
        record.save().unwrap();
        let (_sets, _ov, vars) =
            resolve_stack(&lab, &record, &["b".into()], &[], true, &["r1"]).unwrap();
        assert_eq!(vars, Vec::<String>::new());
    }
}
