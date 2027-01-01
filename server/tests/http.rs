//! The server over real HTTP, checked against its database file.

use engine::fair::{outcome, sha256, Stream};
use reqwest::{Client, Response};
use server::crash::Timing;
use server::store::{from_hex, hex, Store, START_CHIPS};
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
        // A climb to 100x takes about a second.
        crash: Timing {
            betting_ms: 400,
            pause_ms: 400,
            growth: 0.0046,
        },
    };
    let service = app(store, config)
        .unwrap()
        .into_make_service_with_connect_info::<SocketAddr>();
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

    async fn post(&self, path: &str, token: &str, body: String) -> (u16, String) {
        let r = self
            .http
            .post(format!("{}{path}", self.url))
            .bearer_auth(token)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }

    async fn get(&self, path: &str, token: &str) -> Response {
        self.http
            .get(format!("{}{path}", self.url))
            .bearer_auth(token)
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

    rusqlite::Connection::open(&c.db)
        .unwrap()
        .execute("UPDATE accounts SET balance = 499", [])
        .unwrap();
    let r = c.play(&token, "coinflip", form(2, "500", "heads")).await;
    assert_eq!(r.status(), 409);
    assert_eq!(r.text().await.unwrap(), "Not enough chips. You have 499.\n");
    assert_eq!(c.balance(&token).await, 499);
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
        ("/buffalo", "buffalo"),
        ("/fortune", "fortune"),
        ("/coinflip", "coinflip"),
        ("/dice", "dice"),
        ("/baccarat", "baccarat"),
        ("/crash", "crash"),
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

fn crash_form(id: u32, bet: &str, auto: &str) -> String {
    format!(
        "id={id:032x}&bet={bet}&client_seed={}&auto={auto}",
        format!("{id:02x}").repeat(32)
    )
}

#[tokio::test]
async fn crash_round_from_bet_to_proof() {
    let c = casino().await;
    let (a, b) = (c.guest().await, c.guest().await);
    let mut watch = c.get("/v1/crash/watch?style=mono", &a).await;
    assert_eq!(watch.status(), 200);

    let (status, text) = c
        .post("/v1/crash/bet", &a, crash_form(1, "100", "150"))
        .await;
    assert_eq!(
        (status, text.as_str()),
        (200, "In for 100. You have 900 chips.\n")
    );
    let (status, _) = c.post("/v1/crash/bet", &b, crash_form(2, "50", "")).await;
    assert_eq!(status, 200);
    let secret = c.get("/crash/round/1", "").await.text().await.unwrap();
    assert!(
        secret.contains("commitment") && !secret.contains("server seed"),
        "{secret}"
    );

    let mut seen = String::new();
    while !seen.contains("CRASHED") && !seen.contains("100x!") {
        let chunk = watch
            .chunk()
            .await
            .unwrap()
            .expect("the stream ended early");
        seen.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(seen.contains("Bet to start a round") && seen.contains("Climbing in 1"));
    assert!(seen.contains("> guest-"));
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;

    // Anyone can now recompute the round from its public page.
    let page = c.get("/crash/round/1", "").await.text().await.unwrap();
    let value = |name: &str| {
        let line = page.lines().find_map(|l| l.strip_prefix(name));
        line.unwrap_or_else(|| panic!("no {name} in {page}"))
            .trim()
            .to_string()
    };
    let server_seed = from_hex(&value("server seed")).unwrap();
    assert_eq!(hex(&sha256(&[&server_seed])), value("commitment"));
    let client_seed = sha256(&[&[1; 32], &[2; 32]]);
    assert_eq!(hex(&client_seed), value("client seed"));
    assert!(page.contains(&hex(&[1; 32])) && page.contains(&hex(&[2; 32])));
    let point = engine::crash::point(&mut Stream::new(outcome(&server_seed, &client_seed, 1)));
    assert_eq!(value("crashed at"), format!("{:.2}x", point as f64 / 100.0));
    assert_eq!(c.balance(&a).await, if point >= 150 { 1_050 } else { 900 });
    assert!(Store::open(&c.db).unwrap().ledger_matches().unwrap());

    // The next round opens by itself.
    while !seen.contains("round 2 ") {
        let chunk = watch
            .chunk()
            .await
            .unwrap()
            .expect("the stream ended early");
        seen.push_str(&String::from_utf8_lossy(&chunk));
    }
}

#[tokio::test]
async fn crash_cash_out_over_http() {
    let c = casino().await;
    let token = c.guest().await;
    for n in 1.. {
        let before = c.balance(&token).await;
        let (status, _) = c
            .post("/v1/crash/bet", &token, crash_form(n, "10", ""))
            .await;
        assert_eq!(status, 200);
        let (status, text) = c.post("/v1/crash/cashout", &token, String::new()).await;
        assert_eq!(
            (status, text.as_str()),
            (409, "It hasn't started climbing yet.\n")
        );
        tokio::time::sleep(std::time::Duration::from_millis(480)).await;
        let (status, text) = c.post("/v1/crash/cashout", &token, String::new()).await;
        if status == 200 {
            let after = c.balance(&token).await;
            assert!(after >= before && text.starts_with("Out at "), "{text}");
            assert_eq!(
                c.post("/v1/crash/cashout", &token, String::new()).await.1,
                text
            );
            return;
        }
        assert_eq!((status, text.as_str()), (409, "Too late, it crashed.\n"));
        while c.get(&format!("/crash/round/{}", n + 1), "").await.status() != 200 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test]
async fn crash_errors() {
    let c = casino().await;
    let token = c.guest().await;
    for (token, path, body, status) in [
        ("x", "/v1/crash/bet", crash_form(1, "10", ""), 401),
        ("x", "/v1/crash/cashout", String::new(), 401),
        (&token, "/v1/crash/cashout", String::new(), 409),
        (&token, "/v1/crash/bet", crash_form(1, "9", ""), 400),
        (&token, "/v1/crash/bet", crash_form(1, "10", "100"), 400),
        (&token, "/v1/crash/bet", crash_form(1, "10", "abc"), 400),
        (&token, "/v1/crash/bet", "bet=10".into(), 400),
        (&token, "/v1/crash/bet", crash_form(1, "10", ""), 200),
        (&token, "/v1/crash/bet", crash_form(1, "10", ""), 200), // a retry
        (&token, "/v1/crash/bet", crash_form(2, "10", ""), 409),
    ] {
        let (got, text) = c.post(path, token, body.clone()).await;
        assert_eq!(got, status, "{path} {body} {text}");
        assert_eq!(text.lines().count(), 1, "{text:?}");
    }
    assert_eq!(c.balance(&token).await, 990);
    assert_eq!(c.get("/v1/crash/watch?style=mono", "x").await.status(), 401);
    for path in ["/v1/crash/watch", "/v1/crash/watch?style=neon"] {
        assert_eq!(c.get(path, &token).await.status(), 400, "{path}");
    }
    for path in ["/crash/round/99", "/crash/round/x"] {
        assert_eq!(c.get(path, "").await.status(), 404, "{path}");
    }
}

#[tokio::test]
async fn watching_is_capped_per_player() {
    let c = casino().await;
    let (token, other) = (c.guest().await, c.guest().await);
    let path = "/v1/crash/watch?style=mono";
    let mut open = Vec::new();
    for _ in 0..5 {
        let watch = c.get(path, &token).await;
        assert_eq!(watch.status(), 200);
        open.push(watch);
    }
    assert_eq!(c.get(path, &token).await.status(), 429);
    assert_eq!(c.get(path, &other).await.status(), 200);
    // Closing one makes room, once the server notices.
    open.pop();
    for _ in 0..20 {
        if c.get(path, &token).await.status() == 200 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("a closed stream still counts");
}

#[tokio::test]
async fn help_pages_are_text_for_curl_and_html_for_browsers() {
    let c = casino().await;
    let http = reqwest::Client::new();
    for (path, words) in [("/how-to-play", "HOW TO PLAY"), ("/fair-play", "FAIR PLAY")] {
        for (accept, kind) in [("*/*", "text/plain"), ("text/html,*/*", "text/html")] {
            let page = http
                .get(format!("{}{path}", c.url))
                .header("accept", accept)
                .send()
                .await
                .unwrap();
            assert_eq!(page.status(), 200, "{path}");
            let found = page.headers()["content-type"].to_str().unwrap().to_owned();
            assert!(found.starts_with(kind), "{path} {found}");
            let body = page.text().await.unwrap();
            assert!(body.contains(words) && body.contains(&c.url), "{path}");
            assert!(!body.contains("@URL@"), "{path}");
            assert_eq!(body.contains("href=\"/how-to-play\""), kind == "text/html");
        }
    }
}
