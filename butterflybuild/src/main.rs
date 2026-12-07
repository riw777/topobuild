//! butterflybuild: see lib.rs; the commands are topocore's (`butterflybuild --help`).

fn main() -> anyhow::Result<()> {
    topocore::cli::main::<butterflybuild::Butterflybuild>()
}
