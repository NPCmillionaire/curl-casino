//! The server over real HTTP, checked against its database file.

use reqwest::{Client, Response};
use server::store::{Store, START_CHIPS};
use server::web::{app, Config};
use std::net::SocketAddr;
use std::path::PathBuf;

struct Casino {
    url: String,
    db: PathBuf,
    http: Client,
    _dir: tempfile::TempDir,
}

async fn casino_with(trust_proxy: bool, frame_ms: u64) -> Casino {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("casino.db");
    let store = Store::open(&db).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let config = Config {
        url: url.clone(),
        trust_proxy,
        frame_ms,
    };
    let service = app(store, config).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    Casino {
        url,
        db,
        http: Client::new(),
        _dir: dir,
    }
}

async fn casino() -> Casino {
    casino_with(false, 0).await
}

fn field(body: &str, key: &str) -> String {
    let start = format!("{key}=");
    body.lines()
        .find_map(|l| l.strip_prefix(&start))
        .unwrap_or_else(|| panic!("no {key} in {body:?}"))
        .to_string()
}

fn form(id: u32, bet: &str, pick: &str) -> String {
    format!(
        "id={id:032x}&bet={bet}&client_seed={}&style=mono&pick={pick}",
        "ab".repeat(32)
    )
}

impl Casino {
    async fn guest(&self) -> String {
        let r = self
            .http
            .post(format!("{}/v1/guest", self.url))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        field(&r.text().await.unwrap(), "token")
    }

    async fn play(&self, token: &str, game: &str, body: String) -> Response {
        self.http
            .post(format!("{}/v1/play/{game}", self.url))
            .bearer_auth(token)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .unwrap()
    }

    async fn balance(&self, token: &str) -> u64 {
        let r = self
            .http
            .get(format!("{}/v1/me", self.url))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        field(&r.text().await.unwrap(), "balance").parse().unwrap()
    }
}

#[tokio::test]
async fn guest_then_every_game() {
    let c = casino().await;
    let token = c.guest().await;
    let games = [
        ("slots", ""),
        ("coinflip", "heads"),
        ("dice", "seven"),
        ("baccarat", "tie"),
    ];
    for (n, (game, pick)) in games.into_iter().enumerate() {
        let r = c.play(&token, game, form(n as u32, "10", pick)).await;
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["cache-control"], "no-store");
        let body = r.text().await.unwrap();
        let last = body.rsplit("\x1b[8A\r").next().unwrap();
        let chips = server::render::commas(c.balance(&token).await);
        assert!(last.contains(&format!("chips {chips} ")), "{last}");
        assert!(last.contains(&format!("round {} ", n + 1)), "{last}");
    }
}

#[tokio::test]
async fn bet_settles_before_streaming() {
    let c = casino_with(false, 200).await;
    let token = c.guest().await;
    let mut r = c.play(&token, "coinflip", form(1, "500", "heads")).await;
    r.chunk().await.unwrap().unwrap();
    drop(r);
    let balance = c.balance(&token).await;
    assert!([500, 1_480].contains(&balance), "{balance}");
    let store = Store::open(&c.db).unwrap();
    assert_eq!(store.round(1).unwrap().unwrap().balance_after, balance);

    let mut retry = c.play(&token, "coinflip", form(1, "500", "heads")).await;
    assert_eq!(retry.status(), 200);
    retry.chunk().await.unwrap();
    assert_eq!(c.balance(&token).await, balance);
    assert!(store.round(2).unwrap().is_none());
}

#[tokio::test]
async fn errors() {
    let c = casino().await;
    let token = c.guest().await;
    let good = form(1, "10", "heads");
    for (token, game, body, status) in [
        ("", "coinflip", good.clone(), 401),
        ("nope", "coinflip", good.clone(), 401),
        (&token, "coinflip", form(1, "501", "heads"), 400),
        (&token, "coinflip", form(1, "abc", "heads"), 400),
        (&token, "coinflip", form(1, "10", "edge"), 400),
        (
            &token,
            "coinflip",
            good.replace("&client_seed=ab", "&client_seed="),
            400,
        ),
        (&token, "coinflip", good.replacen("id=0", "id=", 1), 400),
        (&token, "coinflip", good.replace("mono", "neon"), 400),
        (&token, "coinflip", "bet=10".into(), 400),
        (&token, "poker", good.clone(), 404),
    ] {
        let r = c.play(token, game, body.clone()).await;
        assert_eq!(r.status(), status, "{game} {body}");
        let text = r.text().await.unwrap();
        assert_eq!(text.lines().count(), 1, "{text:?}");
    }
    let huge = c.play(&token, "slots", "x".repeat(2_000)).await;
    assert_eq!(huge.status(), 413);
    let refill = c
        .http
        .post(format!("{}/v1/refill", c.url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(refill.status(), 409);
    assert_eq!(c.balance(&token).await, START_CHIPS);

    // Bet 500 until the balance cannot cover it.
    for n in 2..100 {
        let short = c.balance(&token).await < 500;
        let r = c.play(&token, "coinflip", form(n, "500", "heads")).await;
        if short {
            assert_eq!(r.status(), 409);
            assert!(r.text().await.unwrap().starts_with("Not enough chips"));
            return;
        }
        assert_eq!(r.status(), 200);
    }
    panic!("never ran out of chips");
}

#[tokio::test]
async fn guest_limit() {
    for trust_proxy in [false, true] {
        let c = casino_with(trust_proxy, 0).await;
        for n in 0..12 {
            let r = c
                .http
                .post(format!("{}/v1/guest", c.url))
                .header("x-forwarded-for", format!("6.6.6.6, 10.0.0.{n}"))
                .send()
                .await
                .unwrap();
            let allowed = trust_proxy || n < 10;
            assert_eq!(r.status(), if allowed { 200 } else { 429 }, "{n}");
        }
    }
}

#[tokio::test]
async fn play_limit() {
    let c = casino().await;
    let token = c.guest().await;
    let other = c.guest().await;
    for n in 0..121 {
        // The same request ID, so chips cannot run out.
        let r = c.play(&token, "slots", form(1, "10", "")).await;
        assert_eq!(r.status(), if n < 120 { 200 } else { 429 }, "{n}");
    }
    assert_eq!(
        c.play(&other, "slots", form(1, "10", "")).await.status(),
        200
    );
}

#[tokio::test]
async fn parallel_bets() {
    let c = casino().await;
    let token = c.guest().await;
    let bets = (0..50).map(|n| c.play(&token, "dice", form(n, "100", "seven")));
    for r in futures_util::future::join_all(bets).await {
        assert!([200, 409].contains(&r.status().as_u16()));
    }
    let store = Store::open(&c.db).unwrap();
    assert!(store.ledger_matches().unwrap());
    assert_eq!(
        store.account(&token).unwrap().balance,
        c.balance(&token).await
    );
}

#[tokio::test]
async fn pages() {
    let c = casino().await;
    let get = |path: &str, accept: &str| {
        c.http
            .get(format!("{}{path}", c.url))
            .header("accept", accept)
            .send()
    };
    let text = get("/", "*/*").await.unwrap().text().await.unwrap();
    assert!(text.contains(&format!("curl -fsSL {}/play | sh", c.url)));
    assert!(!text.contains("<html"));
    let page = get("/", "text/html,*/*").await.unwrap();
    assert!(page.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/html"));

    for (path, game) in [
        ("/play", "menu"),
        ("/slots", "slots"),
        ("/coinflip", "coinflip"),
        ("/dice", "dice"),
        ("/baccarat", "baccarat"),
    ] {
        let script = get(path, "*/*").await.unwrap().text().await.unwrap();
        assert!(script.starts_with("# "), "{path}");
        assert!(script.contains(&format!("url='{}'", c.url)), "{path}");
        assert!(script.contains(&format!("game='{game}'")), "{path}");
        assert!(!script.contains("@URL@") && !script.contains("@GAME@"));
    }

    let token = c.guest().await;
    c.play(&token, "slots", form(1, "10", "")).await;
    let round = get("/round/1", "*/*").await.unwrap();
    assert_eq!(round.status(), 200);
    assert!(round.text().await.unwrap().contains("server seed"));
    for path in ["/round/2", "/round/x", "/nothing"] {
        assert_eq!(get(path, "*/*").await.unwrap().status(), 404, "{path}");
    }
}
