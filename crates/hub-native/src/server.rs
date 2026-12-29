use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use axum::http::HeaderName;
use axum_server::{Handle, tls_rustls::RustlsConfig};
use hub_core::{ConfigError, Db, DbError, Hub};
use protocol::close;
use thiserror::Error;

use crate::{
    OpenError, Rooms, Sqlite,
    connections::Limited,
    http::{App, now, router},
};

const FIRST_REQUEST: Duration = Duration::from_secs(10);
/// Between requests on one connection. WebSockets are not requests, and have their own rule.
const IDLE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct Tls {
    pub certificate: PathBuf,
    pub key: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// The address people open. Passkeys are bound to its host name.
    pub public_url: String,
    pub listen: SocketAddr,
    pub database: PathBuf,
    pub tls: Option<Tls>,
    /// Allows plain HTTP beyond loopback, for a container or a TLS proxy on another host.
    pub behind_proxy: bool,
    /// Where the proxy writes the address of the browser it speaks for. Whoever reaches the hub
    /// without that proxy can write anything there.
    pub client_address_header: Option<HeaderName>,
}

#[derive(Debug, Error)]
pub enum ServeError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Open(#[from] OpenError),
    #[error(transparent)]
    Database(#[from] DbError),
    #[error(
        "refusing to serve plain HTTP on {0}: listen on 127.0.0.1, pass --tls-cert and --tls-key, or pass \
         --behind-proxy if something else provides HTTPS"
    )]
    Plaintext(SocketAddr),
    #[error("only a hub behind a proxy can take the client's address from a header")]
    NoProxy,
    #[error("could not load the TLS certificate or key: {0}")]
    Tls(std::io::Error),
    #[error("could not listen on {0}: {1}")]
    Listen(SocketAddr, std::io::Error),
    #[error("server failed: {0}")]
    Serve(std::io::Error),
}

pub struct Server {
    hub: App,
    listener: std::net::TcpListener,
    behind_proxy: bool,
    client_address_header: Option<HeaderName>,
    tls: Option<RustlsConfig>,
}

impl Server {
    pub async fn bind(config: Config) -> Result<Self, ServeError> {
        if config.tls.is_none() && !config.behind_proxy && !config.listen.ip().is_loopback() {
            return Err(ServeError::Plaintext(config.listen));
        }
        if config.client_address_header.is_some() && !config.behind_proxy {
            return Err(ServeError::NoProxy);
        }
        let db = Sqlite::open(&config.database)?;
        let hub = Arc::new(Hub::new(db, Rooms::default(), &config.public_url)?);
        let tls = match &config.tls {
            Some(tls) => {
                let loaded = RustlsConfig::from_pem_file(&tls.certificate, &tls.key).await;
                let loaded = loaded.map_err(ServeError::Tls)?;
                offer_http1(&loaded);
                tokio::spawn(reload_certificate(loaded.clone(), tls.clone()));
                Some(loaded)
            }
            None => None,
        };
        let listen = |error| ServeError::Listen(config.listen, error);
        let listener = std::net::TcpListener::bind(config.listen).map_err(listen)?;
        listener.set_nonblocking(true).map_err(listen)?;
        let Config { behind_proxy, client_address_header, .. } = config;
        Ok(Self { hub, listener, behind_proxy, client_address_header, tls })
    }

    pub fn address(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub fn hub(&self) -> App {
        self.hub.clone()
    }

    /// A one-time code for the first owner, or `None` if there already is one.
    pub async fn first_setup_code(&self) -> Result<Option<String>, ServeError> {
        if self.hub.has_owner().await? {
            return Ok(None);
        }
        let (code, statement) = hub_core::new_setup_code(now());
        self.hub.db.execute(vec![statement]).await?;
        Ok(Some(code))
    }

    /// Serves until `shutdown` completes, then tells every peer to reconnect later.
    pub async fn run(self, shutdown: impl Future<Output = ()> + Send + 'static) -> Result<(), ServeError> {
        let service = router(self.hub.clone(), self.client_address_header)
            .into_make_service_with_connect_info::<SocketAddr>();
        let handle = Handle::new();
        let (rooms, stopping) = (self.hub.live.clone(), handle.clone());
        tokio::spawn(async move {
            shutdown.await;
            rooms.close_all(close::RESTART);
            stopping.graceful_shutdown(Some(Duration::from_secs(3)));
        });
        let result = match self.tls {
            Some(tls) => {
                let server = axum_server::from_tcp_rustls(self.listener, tls).map_err(ServeError::Serve)?;
                guard(server, self.behind_proxy).handle(handle).serve(service).await
            }
            None => {
                let server = axum_server::from_tcp(self.listener).map_err(ServeError::Serve)?;
                guard(server, self.behind_proxy).handle(handle).serve(service).await
            }
        };
        result.map_err(ServeError::Serve)
    }
}

/// Ends connections that ask for nothing, and limits how many one address may have.
fn guard<A>(
    mut server: axum_server::Server<SocketAddr, A>,
    behind_proxy: bool,
) -> axum_server::Server<SocketAddr, Limited<A>> {
    server.http_builder().http1().header_read_timeout(IDLE);
    server.first_request_timeout(FIRST_REQUEST).map(|acceptor| Limited::new(acceptor, behind_proxy))
}

/// Stops offering HTTP/2 to browsers, as [`Limited`] refuses it.
fn offer_http1(config: &RustlsConfig) {
    let mut only = (*config.get_inner()).clone();
    only.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.reload_from_config(Arc::new(only));
}

/// Picks up a renewed certificate without a restart.
async fn reload_certificate(config: RustlsConfig, tls: Tls) {
    let modified = || std::fs::metadata(&tls.certificate).and_then(|m| m.modified()).ok();
    let mut last = modified();
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let current = modified();
        if current == last {
            continue;
        }
        match config.reload_from_pem_file(&tls.certificate, &tls.key).await {
            Ok(()) => {
                offer_http1(&config);
                last = current;
                tracing::info!("reloaded the TLS certificate");
            }
            // Often the key has not been replaced yet; try again next time.
            Err(error) => tracing::warn!(%error, "could not reload the TLS certificate"),
        }
    }
}
