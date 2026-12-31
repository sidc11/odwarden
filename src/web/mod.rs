//! The dashboard: a small web server that only this computer can reach. Every
//! page is made here from the saved scans; nothing is loaded from elsewhere.

mod access;
mod assets;
mod highlight;
mod pages;
mod runs;
mod text;

use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::{Context, Result};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use access::Access;
use runs::Runs;

/// Runs until Ctrl+C.
pub fn serve(port: u16, open: bool) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_io()
        .enable_time()
        .build()?;
    // Before anything is printed, so that no signal is missed.
    let mut signals = Signals::new([SIGINT, SIGTERM, SIGHUP])?;
    let (stop, stopped) = oneshot::channel::<()>();
    std::thread::spawn(move || {
        signals.forever().next();
        let _ = stop.send(());
    });
    let runs = Arc::new(Runs::default());
    let result = runtime.block_on(async {
        let listener = listen(port).await?;
        let access = Arc::new(Access::new(listener.local_addr()?.port())?);
        println!(
            "The dashboard runs only on this computer. Open this link:\n\n  {}\n\n\
             It gives access to your scans, so do not share it. Ctrl+C ends the dashboard.",
            access.link()
        );
        if open {
            open_browser(&access.one_time_link()?);
        }
        let router = pages::router(Arc::clone(&runs))
            .layer(axum::middleware::from_fn_with_state(access, access::check));
        tokio::select! {
            result = axum::serve(listener, router).into_future() => result?,
            // Open pages do not have to finish.
            _ = stopped => {}
        }
        anyhow::Ok(())
    });
    runs.stop_all();
    runtime.shutdown_background();
    result
}

async fn listen(port: u16) -> Result<TcpListener> {
    match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
        Err(error) if error.kind() == ErrorKind::AddrInUse => {
            Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?)
        }
        other => other.with_context(|| format!("port {port} cannot be used")),
    }
}

/// Without a browser the printed link is enough.
fn open_browser(link: &str) {
    let started = Command::new("xdg-open")
        .arg(link)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut child) = started {
        std::thread::spawn(move || child.wait());
    }
}
