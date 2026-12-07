//! dragonflybuild: see lib.rs; the commands are topocore's (`dragonflybuild --help`).

fn main() -> anyhow::Result<()> {
    topocore::cli::main::<dragonflybuild::Dragonflybuild>()
}
