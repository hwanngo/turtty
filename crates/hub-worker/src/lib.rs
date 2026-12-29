//! The hub on Cloudflare. The Worker answers the API and checks every WebSocket; one Durable
//! Object per machine then relays between that machine and its browsers.

mod database;
mod room;
mod rooms;

use std::cell::Cell;

use futures_util::StreamExt;
use hub_core::{Hub, Response as HubResponse};
use worker::{Context, Env, Headers, Method, Request, Response, Result, Url, event};

use crate::{database::D1, rooms::Rooms};

type App = Hub<D1, Rooms>;

const MAX_BODY: usize = 64 * 1024;

struct Console;

impl log::Log for Console {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if record.level() <= log::Level::Error {
            worker::console_error!("{}", record.args());
        } else {
            worker::console_log!("{}", record.args());
        }
    }

    fn flush(&self) {}
}

#[event(start)]
fn start() {
    if log::set_logger(&Console).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

pub fn now() -> i64 {
    (worker::Date::now().as_millis() / 1000) as i64
}

fn hub(env: &Env, origin: &str) -> Result<App> {
    let db = D1::new(env.d1("DB")?);
    let rooms = Rooms::new(env.durable_object("ROOMS")?);
    Hub::new(db, rooms, origin).map_err(|error| error.to_string().into())
}

/// The configured address, or else the one this request came to. Cloudflare routes only your own
/// host names to the Worker, so a visitor cannot choose it.
fn origin(env: &Env, url: &Url) -> String {
    let configured = env.var("PUBLIC_URL").ok().map(|value| value.to_string());
    configured.unwrap_or_else(|| url.origin().ascii_serialization())
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let url = req.url()?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    if url.scheme() == "http" && !local {
        let mut secure = url.clone();
        let _ = secure.set_scheme("https");
        return Response::redirect_with_status(secure, 308);
    }
    let origin = origin(&env, &url);
    let hub = hub(&env, &origin)?;
    let path = url.path().to_owned();
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let response = match segments[..] {
        ["healthz"] => Response::ok("ok")?,
        ["api", ..] => api(req, &env, &hub, &path).await?,
        // The runtime owns the headers of an accepted WebSocket.
        ["ws", "machines", id] => return browser_socket(req, &hub, &path, id).await,
        ["ws", "agent", id] => return machine_socket(&req, &hub, id).await,
        _ => asset(req, &env, &path).await?,
    };
    let headers = response.headers().clone();
    headers.set("content-security-policy", &hub_core::content_security_policy(&origin))?;
    for (name, value) in hub_core::SECURITY_HEADERS {
        headers.set(name, value)?;
    }
    if !local {
        headers.set("strict-transport-security", hub_core::STRICT_TRANSPORT_SECURITY)?;
    }
    Ok(response.with_headers(headers))
}

async fn asset(req: Request, env: &Env, path: &str) -> Result<Response> {
    let response = env.assets("ASSETS")?.fetch_request(req).await?;
    let headers = response.headers().clone();
    let immutable = path.starts_with("/assets/") && response.status_code() == 200;
    let cache = if immutable { "public, max-age=31536000, immutable" } else { "no-cache" };
    headers.set("cache-control", cache)?;
    Ok(response.with_headers(headers))
}

fn client(req: &Request) -> Result<String> {
    Ok(req.headers().get("cf-connecting-ip")?.unwrap_or_default())
}

fn hub_request(req: &Request, path: &str, body: Vec<u8>) -> Result<Option<hub_core::Request>> {
    let method = match req.method() {
        Method::Get => hub_core::Method::Get,
        Method::Post => hub_core::Method::Post,
        Method::Patch => hub_core::Method::Patch,
        Method::Delete => hub_core::Method::Delete,
        _ => return Ok(None),
    };
    let headers = req.headers();
    Ok(Some(hub_core::Request {
        method,
        path: path.to_owned(),
        origin: headers.get("origin")?,
        cookie: headers.get("cookie")?,
        body,
        client: client(req)?,
        now: now(),
    }))
}

fn respond(response: HubResponse) -> Result<Response> {
    let headers = Headers::new();
    headers.set("content-type", "application/json")?;
    headers.set("cache-control", "no-store")?;
    for cookie in response.set_cookies {
        headers.append("set-cookie", &cookie)?;
    }
    Ok(Response::ok(response.body)?.with_status(response.status).with_headers(headers))
}

async fn api(mut req: Request, env: &Env, hub: &App, path: &str) -> Result<Response> {
    let too_large = |length: usize| length > MAX_BODY;
    let declared = req.headers().get("content-length")?.and_then(|value| value.parse().ok());
    if declared.is_some_and(too_large) {
        return Response::error("request too large", 413);
    }
    // The declared length may be missing, so the body is taken only as far as it is acceptable.
    let mut body = Vec::new();
    if let Ok(mut parts) = req.stream() {
        while let Some(part) = parts.next().await {
            body.extend(part?);
            if too_large(body.len()) {
                return Response::error("request too large", 413);
            }
        }
    }
    let Some(request) = hub_request(&req, path, body)? else {
        return Response::error("method not allowed", 405);
    };
    if matches!(path, "/api/invites/inspect" | "/api/register/start") {
        accept_setup_code(env, hub).await;
    }
    respond(hub.handle(&request).await)
}

thread_local! {
    static SETUP_CODE_STORED: Cell<bool> = const { Cell::new(false) };
}

/// Makes the `SETUP_CODE` secret usable. Changing the secret gives a fresh recovery code.
async fn accept_setup_code(env: &Env, hub: &App) {
    if SETUP_CODE_STORED.get() {
        return;
    }
    let Ok(code) = env.secret("SETUP_CODE") else { return };
    match hub.allow_setup_code(&code.to_string(), now()).await {
        Ok(()) => SETUP_CODE_STORED.set(true),
        Err(error) => worker::console_error!("SETUP_CODE: {error}"),
    }
}

fn is_upgrade(req: &Request) -> Result<bool> {
    Ok(req.headers().get("upgrade")?.is_some_and(|value| value.eq_ignore_ascii_case("websocket")))
}

async fn browser_socket(req: Request, hub: &App, path: &str, machine_id: &str) -> Result<Response> {
    if !is_upgrade(&req)? {
        return Response::error("expected a WebSocket", 426);
    }
    let Some(request) = hub_request(&req, path, Vec::new())? else {
        return Response::error("method not allowed", 405);
    };
    match hub.authorize_socket(&request, machine_id).await {
        Ok(grant) => hub.live.connect_browser(&grant, hub.origin()).await,
        Err(error) => respond(error.into()),
    }
}

async fn machine_socket(req: &Request, hub: &App, machine_id: &str) -> Result<Response> {
    if !is_upgrade(req)? {
        return Response::error("expected a WebSocket", 426);
    }
    // Strangers must not be able to create Durable Objects.
    match hub.has_machine(machine_id).await {
        Ok(true) => {}
        Ok(false) => return Response::error("unknown machine", 404),
        Err(_) => return Response::error("unavailable", 503),
    }
    hub.live.connect_machine(machine_id, hub.origin(), &hub_core::client_key(&client(req)?)).await
}
