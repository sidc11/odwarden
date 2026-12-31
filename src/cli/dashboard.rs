use std::io::IsTerminal;
use std::process::ExitCode;

use anyhow::Result;

use crate::config::Storage;
use crate::git::Repo;
use crate::store::Store;
use crate::web;

#[derive(clap::Args)]
pub struct Args {
    /// The port on this computer. When it is in use, a free one is taken
    #[arg(long, default_value_t = 8420)]
    port: u16,
    /// Only print the link and do not open the browser
    #[arg(long)]
    no_open: bool,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let mut store = Store::open()?;
    store.delete_old_texts(Storage::load()?.keep_prompts_days.get())?;
    // A project can be scanned from the dashboard before its first commit.
    if let Ok(repo) = Repo::discover() {
        store.add_project(&repo.root)?;
    }
    drop(store);
    let has_screen = ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    let open = !args.no_open && has_screen && std::io::stdout().is_terminal();
    web::serve(args.port, open)?;
    Ok(ExitCode::SUCCESS)
}
