//! railbuild: see lib.rs; the commands are topocore's (`railbuild --help`).

fn main() -> anyhow::Result<()> {
    topocore::cli::main::<railbuild::Railbuild>()
}
