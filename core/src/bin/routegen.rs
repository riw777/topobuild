//! routegen: write a set of static routes in FRR's form.
//!
//!     routegen 10.100.0.0/24 --count 1000 > routes/customers.conf
//!
//! See docs/routegen.md.

use std::process::ExitCode;

use clap::Parser;
use topocore::routegen::{NextHop, Prefix, RouteSet};

/// Write static routes in FRR's form (`ip route ...`, `ipv6 route ...`),
/// one per line, to standard output.
///
/// The routes are COUNT prefixes in a row starting at START, all as long as
/// START: `routegen 10.100.0.0/24 --count 3` gives 10.100.0.0/24,
/// 10.100.1.0/24 and 10.100.2.0/24. Run it again (appending with >>) for
/// more ranges, other lengths or the other family.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// First prefix, e.g. 10.100.0.0/24 or 3fff:f00::/48 (no host bits set).
    start: Prefix,
    /// How many prefixes.
    #[arg(short, long, default_value_t = 1)]
    count: u64,
    /// Where they point: blackhole (or Null0), reject, an IP address or an
    /// interface name. An IPv4 route can have an IPv6 next hop.
    #[arg(short, long, default_value = "blackhole")]
    next_hop: NextHop,
    /// Route tag, to match the routes in route-maps.
    #[arg(short, long)]
    tag: Option<u32>,
    /// Leave out the first line (a comment saying how the routes were made).
    #[arg(long)]
    no_header: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let set = RouteSet {
        start: cli.start,
        count: cli.count,
        next_hop: cli.next_hop,
        tag: cli.tag,
    };
    match set.render() {
        Ok(text) => {
            if !cli.no_header {
                let args: Vec<String> = std::env::args().skip(1).collect();
                println!("! routegen {}", args.join(" "));
            }
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::FAILURE
        }
    }
}
