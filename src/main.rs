use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use topobuild::sizing::{MAX_PODS, MIN_PODS, Sizing};

/// Build a containerlab butterfly topology of FRR routers from a lab folder.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Lab folder (contains templates/; output goes to build/)
    lab: PathBuf,

    /// Number of pods
    #[arg(long, value_parser = clap::value_parser!(u32).range(MIN_PODS as i64..=MAX_PODS as i64))]
    pods: u32,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let sizing = match Sizing::from_pods(cli.pods) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!("lab:            {}", cli.lab.display());
    println!("pods:           {}", sizing.pods);
    println!("planes:         {}", sizing.planes);
    println!("spines/plane:   {} per pod", sizing.spines_per_plane());
    println!("plane ports:    {} of 32 used", sizing.plane_ports_used());
    println!(
        "routers:        {} ({} leaf, {} spine, {} plane)",
        sizing.total_routers(),
        sizing.leaves(),
        sizing.spines(),
        sizing.plane_routers()
    );
    ExitCode::SUCCESS
}
