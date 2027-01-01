//! Routes, login and streaming.

use crate::crash::{Table, Timing};
use crate::games::Play;
use crate::limit::{address_key, Limiter};
use crate::render::{self, Style};
use crate::store::{
    from_hex, hex, Account, BetRequest, CrashBet, Error, Hash, Store, MAX_BET, MIN_BET,
};
use axum::body::{Body, Bytes};
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Form, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCRIPT: &str = include_str!("play.sh");
/// Path, title and text. `@URL@` becomes the casino's address.
const PAGES: [(&str, &str, &str); 2] = [
    (
        "/how-to-play",
        "How to play - Curl Casino",
        include_str!("pages/how-to-play.txt"),
    ),
    (
        "/fair-play",
        "Fair play - Curl Casino",
        include_str!("pages/fair-play.txt"),
    ),
];
const GUESTS_PER_HOUR: u32 = 10;
const PLAYS_PER_MINUTE: u32 = 120;
const WATCHES_PER_MINUTE: u32 = 30;
/// Streams open at once, for one player and for everyone.
const PLAYER_WATCHES: usize = 5;
const ALL_WATCHES: usize = 500;
const CRASH_TICK: Duration = Duration::from_millis(50);
const WATCH_FRAME: Duration = Duration::from_millis(100);
/// An unchanged frame is sent again this often, which also finds dead connections.
const WATCH_REPEAT: Duration = Duration::from_secs(5);
/// The script reconnects when its stream ends.
const WATCH_LONGEST: Duration = Duration::from_secs(600);

pub struct Config {
    /// The address players use. It goes into the script, so check it with
    /// [`valid_url`] first.
    pub url: String,
    /// Take the player's address from `X-Forwarded-For`.
    pub trust_proxy: bool,
    pub frame_ms: u64,
    pub crash: Timing,
}

struct Casino {
    /// Lock this before `crash` when taking both.
    store: Mutex<Store>,
    crash: Mutex<Table>,
    opened: Instant,
    guests: Mutex<Limiter>,
    plays: Mutex<Limiter>,
    cash_outs: Mutex<Limiter>,
    watches: Mutex<Limiter>,
    /// The player behind each open stream.
    watching: Mutex<Vec<i64>>,
    config: Config,
}

impl Casino {
    /// Milliseconds since the server opened.
    fn clock(&self) -> u64 {
        self.opened.elapsed().as_millis() as u64
    }
}

type Shared = State<Arc<Casino>>;

/// A status and one plain sentence for the player.
struct Refusal(StatusCode, String);

/// Serve this with `into_make_service_with_connect_info::<SocketAddr>()`.
/// Call it inside a Tokio runtime: it starts the task that runs crash.
pub fn app(mut store: Store, config: Config) -> Result<Router, Error> {
    let table = Table::new(&mut store, config.crash, now())?;
    let mut router = Router::new()
        .route("/", get(lobby))
        .route("/round/{id}", get(round))
        .route("/v1/guest", post(guest))
        .route("/v1/me", get(me))
        .route("/v1/refill", post(refill))
        .route("/v1/play/{game}", post(play))
        .route("/v1/crash/bet", post(crash_bet))
        .route("/v1/crash/cashout", post(crash_cash_out))
        .route("/v1/crash/watch", get(crash_watch))
        .route("/crash/round/{id}", get(crash_round));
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
        let script = SCRIPT.replace("@URL@", &config.url).replace("@GAME@", game);
        router = router.route(path, get(move || async move { text(script) }));
    }
    for (path, title, page) in PAGES {
        let words = page.replace("@URL@", &config.url);
        let html = render::page(title, &words);
        let answer = move |headers: HeaderMap| async move {
            if wants_html(&headers) {
                (no_store(), Html(html)).into_response()
            } else {
                text(words)
            }
        };
        router = router.route(path, get(answer));
    }
    let casino = Arc::new(Casino {
        store: Mutex::new(store),
        crash: Mutex::new(table),
        opened: Instant::now(),
        guests: Mutex::new(Limiter::new(GUESTS_PER_HOUR, 3_600)),
        plays: Mutex::new(Limiter::new(PLAYS_PER_MINUTE, 60)),
        cash_outs: Mutex::new(Limiter::new(PLAYS_PER_MINUTE, 60)),
        watches: Mutex::new(Limiter::new(WATCHES_PER_MINUTE, 60)),
        watching: Mutex::new(Vec::new()),
        config,
    });
    tokio::spawn(run_crash(Arc::downgrade(&casino)));
    Ok(router
        .fallback(|| async { not_found() })
        .layer(DefaultBodyLimit::max(1_024))
        .with_state(casino))
}

/// Keeps the crash round moving until the server is gone.
async fn run_crash(casino: Weak<Casino>) {
    loop {
        tokio::time::sleep(CRASH_TICK).await;
        let Some(casino) = casino.upgrade() else {
            return;
        };
        if lock(&casino.crash).is_idle() {
            continue;
        }
        let tick = with_table(&casino, |casino, store, table| {
            table.tick(store, casino.clock(), now())
        });
        if tick.await.is_err() {
            // Already logged. Nothing is paid twice, so try again shortly.
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

/// Whether `url` is safe to put in a shell script: a scheme, host and port.
pub fn valid_url(url: &str) -> bool {
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    host.is_some_and(|host| {
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".:-".contains(&b))
    })
}

/// Browsers ask for HTML. curl does not.
fn wants_html(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/html"))
}

async fn lobby(State(casino): Shared, headers: HeaderMap) -> Result<Response, Refusal> {
    let url = casino.config.url.clone();
    let lobby = with_store(&casino, |store| store.lobby(now())).await?;
    Ok(if wants_html(&headers) {
        (no_store(), Html(render::lobby_html(&lobby, &url))).into_response()
    } else {
        text(render::lobby_text(&lobby, &url))
    })
}

async fn round(State(casino): Shared, Path(id): Path<String>) -> Result<Response, Refusal> {
    let Ok(id) = id.parse() else {
        return Err(not_found());
    };
    let round = with_store(&casino, move |store| store.round(id)).await?;
    round
        .map(|round| text(render::round_text(&round)))
        .ok_or_else(not_found)
}

async fn guest(
    State(casino): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Response, Refusal> {
    let address = player_address(peer.ip(), &headers, casino.config.trust_proxy);
    if !lock(&casino.guests).allow(&address_key(address), now()) {
        return Err(Refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many new guests from here. Try again in an hour.".into(),
        ));
    }
    let guest = with_store(&casino, |store| store.create_guest(now())).await?;
    let account = account_text(&guest.account);
    Ok(text(format!("token={}\n{account}", guest.token)))
}

async fn me(State(casino): Shared, headers: HeaderMap) -> Result<Response, Refusal> {
    let token = token(&headers);
    let account = with_store(&casino, move |store| store.account(&token)).await?;
    Ok(text(account_text(&account)))
}

async fn refill(State(casino): Shared, headers: HeaderMap) -> Result<Response, Refusal> {
    let token = token(&headers);
    let account = with_store(&casino, move |store| store.refill(&token, now())).await?;
    Ok(text(account_text(&account)))
}

#[derive(Deserialize)]
struct BetForm {
    id: String,
    bet: String,
    client_seed: String,
    style: String,
    #[serde(default)]
    pick: String,
}

async fn play(
    State(casino): Shared,
    Path(game): Path<String>,
    headers: HeaderMap,
    form: Result<Form<BetForm>, FormRejection>,
) -> Result<Response, Refusal> {
    if !Play::ALL.iter().any(|p| p.names().0 == game) {
        return Err(not_found());
    }
    let Form(form) = form.map_err(|e| bad_form(e, "Send id, bet, client_seed, style and pick."))?;
    let play = Play::parse(&game, &form.pick).ok_or_else(|| bad("Unknown pick."))?;
    let bet = form.bet.parse().map_err(|_| Error::BadBet)?;
    let (request_id, client_seed) = bet_keys(&form.id, &form.client_seed)?;
    let style = style(&form.style)?;

    let token = token(&headers);
    limited(&casino, &casino.plays, &token).await?;
    let request = BetRequest {
        request_id,
        bet,
        client_seed,
        play,
    };
    // Settled and saved before anything is sent.
    let round = with_store(&casino, move |store| store.play(&token, &request, now())).await?;

    let frames = render::frames(&round, style).into_iter().enumerate();
    let pause = Duration::from_millis(casino.config.frame_ms);
    let stream = futures_util::stream::unfold(frames, move |mut frames| async move {
        let (i, frame) = frames.next()?;
        if i > 0 {
            tokio::time::sleep(pause).await;
        }
        Some((Ok::<_, Infallible>(Bytes::from(frame)), frames))
    });
    Ok(text(Body::from_stream(stream)))
}

#[derive(Deserialize)]
struct CrashForm {
    id: String,
    bet: String,
    client_seed: String,
    /// Hundredths, or empty for none.
    #[serde(default)]
    auto: String,
}

async fn crash_bet(
    State(casino): Shared,
    headers: HeaderMap,
    form: Result<Form<CrashForm>, FormRejection>,
) -> Result<Response, Refusal> {
    let Form(form) = form.map_err(|e| bad_form(e, "Send id, bet, client_seed and auto."))?;
    let (request_id, client_seed) = bet_keys(&form.id, &form.client_seed)?;
    let auto = match form.auto.as_str() {
        "" => None,
        auto => Some(auto.parse().map_err(|_| Error::BadAuto)?),
    };
    let request = CrashBet {
        request_id,
        bet: form.bet.parse().map_err(|_| Error::BadBet)?,
        auto,
        client_seed,
    };
    let token = token(&headers);
    limited(&casino, &casino.plays, &token).await?;
    let placed = with_table(&casino, move |casino, store, table| {
        table.bet(store, &token, &request, casino.clock(), now())
    })
    .await?;
    let bet = match placed.live {
        true => format!("In for {}.", placed.bet),
        false => "That bet is over.".into(),
    };
    let balance = render::commas(placed.balance);
    Ok(text(format!("{bet} You have {balance} chips.\n")))
}

async fn crash_cash_out(State(casino): Shared, headers: HeaderMap) -> Result<Response, Refusal> {
    // Taken first, so a busy server never costs a player their multiplier.
    let arrived = casino.clock();
    let token = token(&headers);
    limited(&casino, &casino.cash_outs, &token).await?;
    let out = with_table(&casino, move |_, store, table| {
        table.cash_out(store, &token, arrived, now())
    })
    .await?;
    Ok(text(format!(
        "Out at {} for {}. You have {} chips.\n",
        render::times(out.hundredths),
        render::commas(out.payout),
        render::commas(out.balance)
    )))
}

#[derive(Deserialize)]
struct WatchQuery {
    style: String,
}

/// An open stream. It stops counting when the connection closes.
struct Watching {
    casino: Arc<Casino>,
    account: i64,
}

impl Watching {
    fn open(casino: &Arc<Casino>, account: i64) -> Option<Watching> {
        let mut open = lock(&casino.watching);
        let mine = open.iter().filter(|id| **id == account).count();
        if mine >= PLAYER_WATCHES || open.len() >= ALL_WATCHES {
            return None;
        }
        open.push(account);
        Some(Watching {
            casino: casino.clone(),
            account,
        })
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut open = lock(&self.casino.watching);
        if let Some(at) = open.iter().position(|id| *id == self.account) {
            open.swap_remove(at);
        }
    }
}

/// The round as one player sees it, redrawn whenever it changes.
async fn crash_watch(
    State(casino): Shared,
    headers: HeaderMap,
    query: Result<Query<WatchQuery>, QueryRejection>,
) -> Result<Response, Refusal> {
    let Query(query) = query.map_err(|_| bad(BAD_STYLE))?;
    let style = style(&query.style)?;
    let account = limited(&casino, &casino.watches, &token(&headers)).await?;
    let watching = Watching::open(&casino, account.id).ok_or_else(|| {
        let message = "Crash is open in too many places.".into();
        Refusal(StatusCode::TOO_MANY_REQUESTS, message)
    })?;
    let opened = Instant::now();
    let first = (String::new(), opened, watching);
    let stream = futures_util::stream::unfold(first, move |(shown, sent, watching)| async move {
        while opened.elapsed() < WATCH_LONGEST {
            let casino = &watching.casino;
            let view = lock(&casino.crash).view(casino.clock(), Some(account.id));
            let frame = render::crash_frame(&view, style);
            if frame != shown || sent.elapsed() >= WATCH_REPEAT {
                let bytes = Bytes::from(frame.clone());
                return Some((
                    Ok::<_, Infallible>(bytes),
                    (frame, Instant::now(), watching),
                ));
            }
            tokio::time::sleep(WATCH_FRAME).await;
        }
        None
    });
    Ok(text(Body::from_stream(stream)))
}

async fn crash_round(State(casino): Shared, Path(id): Path<String>) -> Result<Response, Refusal> {
    let Ok(id) = id.parse() else {
        return Err(not_found());
    };
    let round = with_store(&casino, move |store| store.crash_round(id)).await?;
    round
        .map(|round| text(render::crash_round_text(&round)))
        .ok_or_else(not_found)
}

/// Finds the player and counts this use against their limit.
async fn limited(
    casino: &Arc<Casino>,
    limiter: &Mutex<Limiter>,
    token: &str,
) -> Result<Account, Refusal> {
    let token = token.to_string();
    let account = with_store(casino, move |store| store.account(&token)).await?;
    if lock(limiter).allow(&account.id.to_string(), now()) {
        Ok(account)
    } else {
        Err(Refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "Slow down. Try again in a minute.".into(),
        ))
    }
}

/// Checks a bet's request ID and the player's random value.
fn bet_keys(id: &str, client_seed: &str) -> Result<(String, Hash), Refusal> {
    let client_seed =
        from_hex(client_seed).ok_or_else(|| bad("client_seed must be 64 hex characters."))?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("id must be 32 hex characters."));
    }
    Ok((id.to_ascii_lowercase(), client_seed))
}

const BAD_STYLE: &str = "style must be color, mono or ascii.";

fn style(name: &str) -> Result<Style, Refusal> {
    match name {
        "color" => Ok(Style::Color),
        "mono" => Ok(Style::Mono),
        "ascii" => Ok(Style::Ascii),
        _ => Err(bad(BAD_STYLE)),
    }
}

fn bad_form(rejection: FormRejection, wanted: &str) -> Refusal {
    match rejection.status() {
        StatusCode::PAYLOAD_TOO_LARGE => {
            Refusal(StatusCode::PAYLOAD_TOO_LARGE, "Request too large.".into())
        }
        _ => bad(wanted),
    }
}

/// Like [`with_store`], with the crash round too.
async fn with_table<T: Send + 'static>(
    casino: &Arc<Casino>,
    call: impl FnOnce(&Casino, &mut Store, &mut Table) -> Result<T, Error> + Send + 'static,
) -> Result<T, Refusal> {
    let shared = casino.clone();
    with_store(casino, move |store| {
        call(&shared, store, &mut lock(&shared.crash))
    })
    .await
}

/// Runs a database call off the async threads.
async fn with_store<T: Send + 'static>(
    casino: &Arc<Casino>,
    call: impl FnOnce(&mut Store) -> Result<T, Error> + Send + 'static,
) -> Result<T, Refusal> {
    let casino = casino.clone();
    match tokio::task::spawn_blocking(move || call(&mut lock(&casino.store))).await {
        Ok(result) => Ok(result?),
        Err(e) => Err(broken(&e)),
    }
}

/// A panic rolls its transaction back, so the data is still good after one.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is set before 1970")
        .as_secs() as i64
}

/// The bearer token, or an empty string, which no account has.
fn token(headers: &HeaderMap) -> String {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_string()
}

/// Our proxy appends the address it saw, so only the last entry counts.
fn player_address(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
    if !trust_proxy {
        return peer;
    }
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(peer)
}

fn account_text(account: &Account) -> String {
    format!(
        "name={}\nbalance={}\ncommitment={}\n",
        account.name,
        account.balance,
        hex(&account.commitment)
    )
}

fn no_store() -> [(header::HeaderName, &'static str); 1] {
    [(header::CACHE_CONTROL, "no-store")]
}

fn text(body: impl Into<Body>) -> Response {
    let kind = [(header::CONTENT_TYPE, "text/plain; charset=utf-8")];
    (no_store(), kind, body.into()).into_response()
}

fn bad(message: &str) -> Refusal {
    Refusal(StatusCode::BAD_REQUEST, message.into())
}

fn conflict(message: &str) -> Refusal {
    Refusal(StatusCode::CONFLICT, message.into())
}

fn not_found() -> Refusal {
    Refusal(StatusCode::NOT_FOUND, "Nothing here.".into())
}

fn broken(error: &dyn std::fmt::Debug) -> Refusal {
    eprintln!("error: {error:?}");
    Refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        "The casino had a problem. Try again.".into(),
    )
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        match error {
            Error::UnknownToken => Refusal(StatusCode::UNAUTHORIZED, "Unknown login.".into()),
            Error::BadBet => bad(&format!("Bets are {MIN_BET} to {MAX_BET} chips.")),
            Error::NotEnoughChips { balance } => Refusal(
                StatusCode::CONFLICT,
                format!("Not enough chips. You have {balance}."),
            ),
            Error::RefillNotNeeded => Refusal(
                StatusCode::CONFLICT,
                format!("Refills are for under {MIN_BET} chips."),
            ),
            Error::RefillTooSoon { wait_secs } => Refusal(
                StatusCode::CONFLICT,
                format!("Next refill in {} min.", (wait_secs + 59) / 60),
            ),
            Error::BadAuto => bad("Automatic cash-out is 1.01x to 100x."),
            Error::BetsClosed => conflict("Bets are closed. Wait for the next one."),
            Error::AlreadyIn => conflict("You're already in this round."),
            Error::NotIn => conflict("You have no bet in this round."),
            Error::NotStarted => conflict("It hasn't started climbing yet."),
            Error::TooLate => conflict("Too late, it crashed."),
            Error::Db(e) => broken(&e),
        }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let mut response = text(format!("{}\n", self.1));
        *response.status_mut() = self.0;
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_urls() {
        for good in ["http://127.0.0.1:7777", "https://casino.example.com"] {
            assert!(valid_url(good), "{good}");
        }
        for bad in [
            "",
            "http://[::1]:80",
            "casino.example.com",
            "https://",
            "http://a/b",
            "http://a'b",
            "http://a b",
            "http://a\n",
        ] {
            assert!(!valid_url(bad), "{bad:?}");
        }
    }
}
