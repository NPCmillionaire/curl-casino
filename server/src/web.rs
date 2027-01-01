//! Routes, login and streaming.

use crate::games::Play;
use crate::limit::{address_key, Limiter};
use crate::render::{self, Style};
use crate::store::{from_hex, hex, Account, BetRequest, Error, Store, MAX_BET, MIN_BET};
use axum::body::{Body, Bytes};
use axum::extract::rejection::FormRejection;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Form, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCRIPT: &str = include_str!("play.sh");
const GUESTS_PER_HOUR: u32 = 10;
const PLAYS_PER_MINUTE: u32 = 120;

pub struct Config {
    /// The address players use. It goes into the script, so check it with
    /// [`valid_url`] first.
    pub url: String,
    /// Take the player's address from `X-Forwarded-For`.
    pub trust_proxy: bool,
    pub frame_ms: u64,
}

struct Casino {
    store: Mutex<Store>,
    guests: Mutex<Limiter>,
    plays: Mutex<Limiter>,
    config: Config,
}

type Shared = State<Arc<Casino>>;

/// A status and one plain sentence for the player.
struct Refusal(StatusCode, String);

/// Serve this with `into_make_service_with_connect_info::<SocketAddr>()`.
pub fn app(store: Store, config: Config) -> Router {
    let mut router = Router::new()
        .route("/", get(lobby))
        .route("/round/{id}", get(round))
        .route("/v1/guest", post(guest))
        .route("/v1/me", get(me))
        .route("/v1/refill", post(refill))
        .route("/v1/play/{game}", post(play));
    for (path, game) in [
        ("/play", "menu"),
        ("/slots", "slots"),
        ("/coinflip", "coinflip"),
        ("/dice", "dice"),
        ("/baccarat", "baccarat"),
    ] {
        let script = SCRIPT.replace("@URL@", &config.url).replace("@GAME@", game);
        router = router.route(path, get(move || async move { text(script) }));
    }
    router
        .fallback(|| async { not_found() })
        .layer(DefaultBodyLimit::max(1_024))
        .with_state(Arc::new(Casino {
            store: Mutex::new(store),
            guests: Mutex::new(Limiter::new(GUESTS_PER_HOUR, 3_600)),
            plays: Mutex::new(Limiter::new(PLAYS_PER_MINUTE, 60)),
            config,
        }))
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

async fn lobby(State(casino): Shared, headers: HeaderMap) -> Result<Response, Refusal> {
    let url = casino.config.url.clone();
    let lobby = with_store(&casino, |store| store.lobby(now())).await?;
    let browser = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/html"));
    Ok(if browser {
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
    let Form(form) = form.map_err(|e| match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => {
            Refusal(StatusCode::PAYLOAD_TOO_LARGE, "Request too large.".into())
        }
        _ => bad("Send id, bet, client_seed, style and pick."),
    })?;
    let play = Play::parse(&game, &form.pick).ok_or_else(|| bad("Unknown pick."))?;
    let bet = form.bet.parse().map_err(|_| Error::BadBet)?;
    let client_seed =
        from_hex(&form.client_seed).ok_or_else(|| bad("client_seed must be 64 hex characters."))?;
    if form.id.len() != 32 || !form.id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("id must be 32 hex characters."));
    }
    let style = match form.style.as_str() {
        "color" => Style::Color,
        "mono" => Style::Mono,
        "ascii" => Style::Ascii,
        _ => return Err(bad("style must be color, mono or ascii.")),
    };

    let token = token(&headers);
    let owner = token.clone();
    let account = with_store(&casino, move |store| store.account(&owner)).await?;
    if !lock(&casino.plays).allow(&account.id.to_string(), now()) {
        return Err(Refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "Slow down. Try again in a minute.".into(),
        ));
    }
    let request = BetRequest {
        request_id: form.id.to_ascii_lowercase(),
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
