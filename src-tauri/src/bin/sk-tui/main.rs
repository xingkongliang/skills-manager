//! sk-tui: set up skills for the current workspace (or, from the home
//! directory, for every agent) in a terminal UI. Ships next to
//! `skills-manager-cli` and calls the same `app_lib` code.

use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "sk-tui", version, about = "Set up skills for this workspace")]
struct Args {}

fn main() -> anyhow::Result<()> {
    let _args = Args::parse();
    eprintln!("sk-tui {}: not implemented yet", env!("CARGO_PKG_VERSION"));
    Ok(())
}
