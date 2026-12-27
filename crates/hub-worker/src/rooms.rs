use std::{pin::pin, time::Duration};

use futures_util::future::{Either, join_all, select};
use hub_core::{Grant, Live, PushRequest, Revocation, relay};
use worker::{
    AbortController, Delay, Fetch, Headers, Method, ObjectNamespace, Request, RequestInit, RequestRedirect,
    Response, Result, js_sys, send::SendFuture,
};

/// Reaches the Durable Object of each machine. Only the Worker can, so an object trusts what these
/// requests say.
pub struct Rooms(ObjectNamespace);

pub const ORIGIN: &str = "x-origin";
pub const GRANT: &str = "x-grant";
pub const CLIENT: &str = "x-client";

/// How long a push service may take to answer.
const PATIENCE: Duration = Duration::from_secs(10);

impl Rooms {
    pub fn new(namespace: ObjectNamespace) -> Self {
        Self(namespace)
    }

    async fn send(&self, machine_id: &str, request: Request) -> Result<Response> {
        self.0.get_by_name(machine_id)?.fetch_with_request(request).await
    }

    /// Built from scratch, so that no header of the visitor reaches the object.
    fn upgrade(path: &str, headers: &[(&str, &str)]) -> Result<Request> {
        let all = Headers::new();
        all.set("upgrade", "websocket")?;
        for (name, value) in headers {
            all.set(name, value)?;
        }
        Request::new_with_init(&format!("https://room/{path}"), RequestInit::new().with_headers(all))
    }

    pub async fn connect_browser(&self, grant: &Grant, origin: &str) -> Result<Response> {
        let request = Self::upgrade("browser", &[(ORIGIN, origin), (GRANT, &relay::encode(grant))])?;
        self.send(&grant.machine_id, request).await
    }

    pub async fn connect_machine(&self, machine_id: &str, origin: &str, client: &str) -> Result<Response> {
        self.send(machine_id, Self::upgrade("machine", &[(ORIGIN, origin), (CLIENT, client)])?).await
    }

    async fn is_online(&self, machine_id: &str) -> Result<bool> {
        let request = Request::new("https://room/online", Method::Get)?;
        Ok(self.send(machine_id, request).await?.text().await? == "true")
    }

    async fn revoke_on(&self, machine_id: &str, revocation: &str) -> Result<()> {
        let mut init = RequestInit::new();
        init.with_method(Method::Post).with_body(Some(revocation.into()));
        let request = Request::new_with_init("https://room/revoke", &init)?;
        self.send(machine_id, request).await.map(drop)
    }
}

async fn post(request: PushRequest) -> Result<u16> {
    let headers = Headers::new();
    for (name, value) in &request.headers {
        headers.set(name, value)?;
    }
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_redirect(RequestRedirect::Manual)
        .with_body(Some(js_sys::Uint8Array::from(&request.body[..]).into()));
    let request = Fetch::Request(Request::new_with_init(&request.url, &init)?);
    let controller = AbortController::default();
    let signal = controller.signal();
    match select(pin!(request.send_with_signal(&signal)), pin!(Delay::from(PATIENCE))).await {
        Either::Left((answer, _)) => Ok(answer?.status_code()),
        Either::Right(_) => {
            controller.abort();
            Err("timed out".into())
        }
    }
}

impl Live for Rooms {
    fn online(&self, machine_ids: &[String]) -> impl Future<Output = Vec<bool>> + Send {
        SendFuture::new(async move {
            join_all(machine_ids.iter().map(async |id| self.is_online(id).await.unwrap_or(false))).await
        })
    }

    fn revoke(&self, revocation: &Revocation) -> impl Future<Output = ()> + Send {
        SendFuture::new(async move {
            let body = relay::encode(revocation);
            let results = join_all(revocation.machine_ids.iter().map(|id| self.revoke_on(id, &body))).await;
            for error in results.into_iter().filter_map(Result::err) {
                worker::console_error!("could not revoke at once: {error}");
            }
        })
    }

    fn push(&self, requests: Vec<PushRequest>) -> impl Future<Output = Vec<Option<u16>>> + Send {
        SendFuture::new(async move {
            join_all(requests.into_iter().map(async |request| {
                let answer = post(request).await;
                if let Err(error) = &answer {
                    worker::console_error!("a push service did not answer: {error}");
                }
                answer.ok()
            }))
            .await
        })
    }
}
