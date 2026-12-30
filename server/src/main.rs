use server::store::Store;
use server::web::{app, valid_url, Config};
use std::net::SocketAddr;
use std::path::Path;

fn setting(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.into())
}

#[tokio::main]
async fn main() -> Result<(), String> {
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
    let store = Store::open(Path::new(&db)).map_err(|e| format!("cannot open {db}: {e:?}"))?;
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    println!("Curl Casino is open. Play with: curl -fsSL {url}/play | sh");
    let config = Config {
        url,
        trust_proxy,
        frame_ms: 80,
    };
    let service = app(store, config).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(stop_signal())
        .await
        .map_err(|e| e.to_string())
}

/// Waits for Ctrl-C or SIGTERM. Animations under way are allowed to finish.
async fn stop_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).expect("cannot listen for SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
