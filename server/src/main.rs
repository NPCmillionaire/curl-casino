use server::crash::{Timing, GROWTH};
use server::render;
use server::store::Store;
use server::web::{app, valid_url, Config};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

fn setting(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.into())
}

/// A whole number of seconds from 1 to 3600, in milliseconds.
fn seconds(name: &str, default: &str) -> Result<u64, String> {
    let text = setting(name, default);
    match text.parse::<u64>() {
        Ok(secs @ 1..=3_600) => Ok(secs * 1_000),
        _ => Err(format!("{name} must be 1 to 3600 seconds, not {text:?}")),
    }
}

fn main() -> Result<(), String> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        // Database calls wait for one lock, so more threads would only queue.
        .max_blocking_threads(16)
        .build()
        .map_err(|e| e.to_string())?
        .block_on(run())
}

async fn run() -> Result<(), String> {
    let addr = setting("CASINO_ADDR", "127.0.0.1:7777");
    let db = setting("CASINO_DB", "casino.db");
    let url = setting("CASINO_URL", "http://127.0.0.1:7777");
    let trust_proxy = match setting("CASINO_TRUST_PROXY", "0").as_str() {
        "0" => false,
        "1" => true,
        other => return Err(format!("CASINO_TRUST_PROXY must be 0 or 1, not {other:?}")),
    };
    if !valid_url(&url) {
        return Err(format!(
            "CASINO_URL must be like https://casino.example.com, not {url:?}"
        ));
    }
    let crash = Timing {
        betting_ms: seconds("CASINO_CRASH_BETTING_SECS", "10")?,
        pause_ms: seconds("CASINO_CRASH_PAUSE_SECS", "5")?,
        growth: GROWTH,
    };
    let store = Store::open(Path::new(&db)).map_err(|e| format!("cannot open {db}: {e:?}"))?;
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    println!("Curl Casino is open. Play with: curl -fsSL {url}/play | sh");
    let config = Config {
        url,
        trust_proxy,
        frame_ms: render::FRAME_MS,
        crash,
    };
    let service = app(store, config)
        .map_err(|e| format!("cannot open the crash table: {e:?}"))?
        .into_make_service_with_connect_info::<SocketAddr>();
    let serve = axum::serve(listener, service).with_graceful_shutdown(stop_signal());
    // Short animations finish, but crash streams would hold the server open.
    tokio::select! {
        result = serve => result.map_err(|e| e.to_string()),
        _ = async {
            stop_signal().await;
            tokio::time::sleep(Duration::from_secs(2)).await;
        } => Ok(()),
    }
}

/// Waits for Ctrl-C or SIGTERM.
async fn stop_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).expect("cannot listen for SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
