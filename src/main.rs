use clap::Parser;
use docrake::cli::{Cli, Command};
use docrake::config::default_db_path;
use std::path::PathBuf;

fn main() {
    let cli = Cli::parse();
    let db: PathBuf = cli.db.clone().unwrap_or_else(default_db_path);

    let code = match &cli.command {
        Command::Index(a) => docrake::commands::index::run(a, &db, cli.json, cli.quiet, cli.no_helper),
        Command::Search(a) => docrake::commands::search::run(a, &db, cli.json, cli.no_helper),
        Command::Stats => docrake::commands::stats::run(&db, cli.json),
        Command::Rebuild(a) => docrake::commands::rebuild::run(a, &db, cli.json),
        Command::Clear(a) => docrake::commands::clear::run(a, &db, cli.json),
        Command::IndexTick => docrake::helper::run_tick(&db, cli.origin_pid),
    };

    std::process::exit(code);
}
