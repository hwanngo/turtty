use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use axum_server::{Handle, tls_rustls::RustlsConfig};
use hub_core::{ConfigError, Db, DbError, Hub};
use protocol::close;
use thiserror::Error;

use crate::{
    OpenError, Rooms, Sqlite,
    http::{App, now, router},
};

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
    tls: Option<RustlsConfig>,
}

impl Server {
    pub async fn bind(config: Config) -> Result<Self, ServeError> {
        if config.tls.is_none() && !config.behind_proxy && !config.listen.ip().is_loopback() {
            return Err(ServeError::Plaintext(config.listen));
        }
        let db = Sqlite::open(&config.database)?;
        let hub = Arc::new(Hub::new(db, Rooms::default(), &config.public_url)?);
        let tls = match &config.tls {
            Some(tls) => {
                let loaded = RustlsConfig::from_pem_file(&tls.certificate, &tls.key).await;
                let loaded = loaded.map_err(ServeError::Tls)?;
                tokio::spawn(reload_certificate(loaded.clone(), tls.clone()));
                Some(loaded)
            }
            None => None,
        };
        let listen = |error| ServeError::Listen(config.listen, error);
        let listener = std::net::TcpListener::bind(config.listen).map_err(listen)?;
        listener.set_nonblocking(true).map_err(listen)?;
        Ok(Self { hub, listener, tls })
    }

    pub fn address(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub fn hub(&self) -> App {
        self.hub.clone()
    }

    /// A one-time code for the first owner, or `None` if there already is one.
    pub async fn first_setup_code(&self) -> Result<Option<String>, ServeError> {
        let users = self.hub.db.query(hub_core::sql!("SELECT id FROM users LIMIT 1")).await?;
        if !users.is_empty() {
            return Ok(None);
        }
        let (code, statement) = hub_core::new_setup_code(now());
        self.hub.db.execute(vec![statement]).await?;
        Ok(Some(code))
    }

    /// Serves until `shutdown` completes, then tells every peer to reconnect later.
    pub async fn run(self, shutdown: impl Future<Output = ()> + Send + 'static) -> Result<(), ServeError> {
        let service = router(self.hub.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let handle = Handle::new();
        let (rooms, stopping) = (self.hub.live.clone(), handle.clone());
        tokio::spawn(async move {
            shutdown.await;
            rooms.close_all(close::RESTART);
            stopping.graceful_shutdown(Some(Duration::from_secs(3)));
        });
        let result = match self.tls {
            Some(tls) => {
                axum_server::from_tcp_rustls(self.listener, tls)
                    .map_err(ServeError::Serve)?
                    .handle(handle)
                    .serve(service)
                    .await
            }
            None => {
                axum_server::from_tcp(self.listener)
                    .map_err(ServeError::Serve)?
                    .handle(handle)
                    .serve(service)
                    .await
            }
        };
        result.map_err(ServeError::Serve)
    }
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
                last = current;
                tracing::info!("reloaded the TLS certificate");
            }
            // Often the key has not been replaced yet; try again next time.
            Err(error) => tracing::warn!(%error, "could not reload the TLS certificate"),
        }
    }
}
