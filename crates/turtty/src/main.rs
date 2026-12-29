use std::{
    ffi::OsString,
    fs::File,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::{Duration, SystemTime},
};

use clap::{Args, Parser, Subcommand};
use hub_core::{Db, Hub, Method, Request};
use hub_native::{HeaderName, Rooms, Server, Sqlite, Tls};
use serde::Deserialize;
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::mpsc,
    task::JoinSet,
};
use turtty::{
    config::Config,
    engine::{Engine, Limits},
    identity::{Identities, Identity, IdentityError, NewKey},
    service::{self, Service},
    transport,
};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// How soon to look again whether another process still serves a hub.
const LOCK_AGAIN: Duration = Duration::from_secs(5);
const START_YOURSELF: &str = "Now start `turtty agent`, or start it again if it is running.";
const NOT_PAIRED: &str = "not paired with a hub yet; run `turtty pair <hub> <code>`";

/// Your terminal sessions, from any browser.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Where configuration and keys live [default: ~/.config/turtty]
    #[arg(long, global = true, env = "TURTTY_CONFIG_DIR")]
    config_dir: Option<PathBuf>,
    /// Run even as root, giving operators root access
    #[arg(long, global = true)]
    allow_root: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve this machine's sessions to every hub it is paired with
    Agent,
    /// Run a hub on this machine, for a private network such as Tailscale or ZeroTier
    Serve(Serve),
    /// Pair this machine with a hub, using a code from its web app
    Pair { hub: String, code: String },
    /// Forget a hub and delete this machine's key for it
    Unpair { hub: String },
    /// Print a one-time code that restores access to the hub on this machine
    SetupCode {
        /// [default: ~/.local/share/turtty]
        #[arg(long, env = "TURTTY_DATA_DIR")]
        data_dir: Option<PathBuf>,
    },
    /// Notify everyone who wants to know about this tmux session and is not looking at it
    Notify {
        /// The session to notify about [default: the one this runs in]
        #[arg(long)]
        session: Option<String>,
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// Show paired hubs and check the configuration
    Status,
    /// Run turtty in the background, starting at login
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Subcommand)]
enum ServiceAction {
    /// Install and start the service, replacing an earlier one
    Install {
        /// Install `agent` even in place of a service that runs a hub
        #[arg(long, global = true)]
        replace: bool,
        #[command(subcommand)]
        run: Background,
    },
    /// Start the service again, for example after pairing or an upgrade
    Restart,
    /// Stop and remove the service; keeps keys, data and running sessions
    Uninstall,
}

/// What the service can do.
#[derive(Subcommand)]
enum Background {
    /// Serve this machine's sessions to every hub it is paired with
    Agent,
    /// Run a hub on this machine
    Serve(Serve),
}

#[derive(Args)]
struct Serve {
    /// The address people open, such as https://studio.tailnet.ts.net. Passkeys are bound to it
    #[arg(long, env = "TURTTY_PUBLIC_URL")]
    public_url: String,
    #[arg(long, env = "TURTTY_LISTEN", default_value = "127.0.0.1:7681")]
    listen: SocketAddr,
    /// [default: ~/.local/share/turtty]
    #[arg(long, env = "TURTTY_DATA_DIR")]
    data_dir: Option<PathBuf>,
    #[arg(long, env = "TURTTY_TLS_CERT", requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    #[arg(long, env = "TURTTY_TLS_KEY", requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    /// Allow plain HTTP beyond loopback, because something in front provides HTTPS
    #[arg(long, env = "TURTTY_BEHIND_PROXY")]
    behind_proxy: bool,
    /// Where that proxy writes the browser's address, such as X-Forwarded-For, so that everyone has
    /// limits of their own. The last address counts. Only if the proxy always writes it and nobody
    /// can reach the hub without the proxy
    #[arg(long, env = "TURTTY_CLIENT_ADDRESS_HEADER", requires = "behind_proxy", value_name = "HEADER")]
    client_address_header: Option<HeaderName>,
    /// Only run the hub; do not offer this machine's own sessions
    #[arg(long, env = "TURTTY_HUB_ONLY")]
    hub_only: bool,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("TURTTY_LOG").unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build();
    match runtime.map_err(Error::from).and_then(|runtime| runtime.block_on(run(Cli::parse()))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), Error> {
    if nix::unistd::geteuid().is_root() && !cli.allow_root {
        return Err("refusing to run as root, which would give operators root access; run as an ordinary \
                    user, or pass --allow-root"
            .into());
    }
    let config_dir = match &cli.config_dir {
        Some(dir) => dir.clone(),
        None => home()?.join(".config/turtty"),
    };
    let identities = Identities::new(&config_dir);
    let config_path = config_dir.join("config.toml");
    match cli.command {
        Command::Agent => agent(&identities, Config::load(&config_path)?).await,
        Command::Serve(options) => serve(options, &identities, Config::load(&config_path)?).await,
        Command::Pair { hub, code } => {
            Config::load(&config_path)?;
            pair(&identities, &hub, &code).await
        }
        Command::Unpair { hub } => {
            identities.remove(&normalize_hub(&hub)?)?;
            println!(
                "Forgot {hub}. Run `turtty service restart`, and remove the machine in the web app too."
            );
            Ok(())
        }
        Command::SetupCode { data_dir } => setup_code(data_dir).await,
        Command::Notify { session, text } => {
            let tmux = Config::load(&config_path)?.backends.tmux;
            Ok(tmux.notify(session.as_deref(), &text.join(" ")).await?)
        }
        Command::Status => status(&identities, &config_path).await,
        Command::Service { action } => {
            if nix::unistd::geteuid().is_root() {
                return Err("install the service as the user whose sessions you want to reach".into());
            }
            match action {
                ServiceAction::Install { replace, run } => {
                    Config::load(&config_path)?;
                    if matches!(run, Background::Agent) && identities.all()?.is_empty() {
                        return Err(NOT_PAIRED.into());
                    }
                    let service = Service::new()?;
                    if matches!(run, Background::Agent) && !replace {
                        service.require_no_hub()?;
                    }
                    install(&service, cli.config_dir, run)
                }
                ServiceAction::Restart => {
                    Service::new()?.restart()?;
                    println!("Restarted.");
                    Ok(())
                }
                ServiceAction::Uninstall => {
                    Service::new()?.uninstall()?;
                    println!("Removed the service. The program, keys, data and running sessions remain.");
                    Ok(())
                }
            }
        }
    }
}

fn install(service: &Service, config_dir: Option<PathBuf>, run: Background) -> Result<(), Error> {
    let mut setup_link = None;
    let mut arguments = Vec::new();
    if let Some(dir) = config_dir {
        arguments.extend(["--config-dir".into(), absolute(&dir)?]);
    }
    match run {
        Background::Agent => arguments.push("agent".into()),
        Background::Serve(options) => {
            let link = std::path::absolute(database(options.data_dir.clone())?.with_file_name("setup-link"))?;
            setup_link = Some((modified(&link), link));
            arguments.extend(options.arguments()?);
        }
    }
    let program = service.install(arguments)?;
    println!("Running {}, now and at every login. Log: {}", program.display(), service.log_hint());
    if let Some((before, link)) = setup_link
        && let Some(after) = modified(&link)
        && Some(after) != before
    {
        println!("To create the owner account, open the link in {}", link.display());
    }
    if service.stops_at_logout() {
        println!("It stops when you log out. To keep it running: loginctl enable-linger");
    }
    Ok(())
}

fn modified(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|file| file.modified()).ok()
}

/// A service does not start in the folder it was installed from.
fn absolute(path: &Path) -> Result<OsString, Error> {
    Ok(std::path::absolute(path)?.into())
}

impl Serve {
    /// The same options as arguments, including those that came from the environment.
    fn arguments(self) -> Result<Vec<OsString>, Error> {
        let Self {
            public_url,
            listen,
            data_dir,
            tls_cert,
            tls_key,
            behind_proxy,
            client_address_header,
            hub_only,
        } = self;
        let mut arguments: Vec<OsString> =
            ["serve", "--public-url", &public_url, "--listen", &listen.to_string()].map(Into::into).into();
        for (name, path) in [("--data-dir", data_dir), ("--tls-cert", tls_cert), ("--tls-key", tls_key)] {
            if let Some(path) = path {
                arguments.extend([name.into(), absolute(&path)?]);
            }
        }
        if let Some(header) = client_address_header {
            arguments.extend(["--client-address-header".into(), header.as_str().into()]);
        }
        for (name, set) in [("--behind-proxy", behind_proxy), ("--hub-only", hub_only)] {
            if set {
                arguments.push(name.into());
            }
        }
        Ok(arguments)
    }
}

fn home() -> Result<PathBuf, Error> {
    std::env::home_dir().ok_or_else(|| "cannot find your home directory".into())
}

fn database(data_dir: Option<PathBuf>) -> Result<PathBuf, Error> {
    let dir = match data_dir {
        Some(dir) => dir,
        None => home()?.join(".local/share/turtty"),
    };
    Ok(dir.join("hub.sqlite"))
}

async fn agent(identities: &Identities, config: Config) -> Result<(), Error> {
    let paired = usable(identities)?;
    if paired.is_empty() {
        identities.all()?;
        return Err(NOT_PAIRED.into());
    }
    allow_many_connections();
    tokio::spawn(service::limit_log());
    let config = Arc::new(config);
    let mut tasks = JoinSet::new();
    if !connect_all(identities, paired, &config, &mut tasks) {
        return Err("another turtty process already serves every hub this machine is paired with, or their \
                    locks cannot be used; see the messages above"
            .into());
    }
    shutdown().await;
    tracing::info!("stopping; terminal sessions keep running");
    Ok(())
}

/// The keys that can be used. One that cannot must not keep the other hubs offline.
fn usable(identities: &Identities) -> Result<Vec<Identity>, IdentityError> {
    let log = |error| tracing::error!(%error, "cannot serve a hub this machine is paired with");
    Ok(identities.each()?.into_iter().filter_map(|identity| identity.map_err(log).ok()).collect())
}

/// Serves these hubs. Returns whether there is one that no other process serves yet.
fn connect_all(
    identities: &Identities,
    paired: Vec<Identity>,
    config: &Arc<Config>,
    tasks: &mut JoinSet<()>,
) -> bool {
    let mut any = false;
    for identity in paired {
        let lock = identities.lock(&identity.hub);
        any |= !matches!(lock, Err(IdentityError::InUse(_)));
        let address = identity.hub.clone();
        tasks.spawn(connect_when_free(lock, identities.clone(), identity, address, config.clone()));
    }
    any
}

/// Serves one hub, once no other process does.
async fn connect_when_free(
    mut lock: Result<File, IdentityError>,
    identities: Identities,
    mut identity: Identity,
    address: String,
    config: Arc<Config>,
) {
    if let Err(error) = &lock {
        tracing::warn!("waiting to serve a hub: {error}");
        while lock.is_err() {
            tokio::time::sleep(LOCK_AGAIN).await;
            lock = identities.lock(&identity.hub);
        }
        // Meanwhile it may have been unpaired, or paired again with another key.
        match identities.get(&identity.hub) {
            Ok(Some(current)) => identity = current,
            Ok(None) => return,
            Err(error) => return tracing::error!(%error, "cannot serve a hub"),
        }
    }
    connect(identity, address, &config).await;
}

/// Serves one hub with its own engine.
fn connect(identity: Identity, address: String, config: &Config) -> impl Future<Output = ()> + Send + use<> {
    let engine = Engine::new(config.backends.clone(), Limits::default(), config.max_role)
        .with_uploads(config.uploads.clone());
    async move {
        let (connections, receiver) = mpsc::channel(1);
        tokio::join!(engine.run(receiver), transport::run(identity, address, connections));
    }
}

/// Every connection and every open terminal needs file descriptors, and launchd allows a service
/// only 256.
fn allow_many_connections() {
    use nix::sys::resource::{Resource, getrlimit, setrlimit};
    const WANTED: u64 = 8192;
    let raised = getrlimit(Resource::RLIMIT_NOFILE).and_then(|(soft, hard)| {
        if soft >= WANTED { Ok(()) } else { setrlimit(Resource::RLIMIT_NOFILE, WANTED.min(hard), hard) }
    });
    if let Err(error) = raised {
        tracing::warn!(%error, "could not raise the limit on open files");
    }
}

async fn serve(options: Serve, identities: &Identities, config: Config) -> Result<(), Error> {
    allow_many_connections();
    tokio::spawn(service::limit_log());
    let config = Arc::new(config);
    let tls = options.tls_cert.zip(options.tls_key).map(|(certificate, key)| Tls { certificate, key });
    let secure = tls.is_some();
    let database = database(options.data_dir)?;
    let setup_link = database.with_file_name("setup-link");
    let server = Server::bind(hub_native::Config {
        public_url: options.public_url,
        listen: options.listen,
        database,
        tls,
        behind_proxy: options.behind_proxy,
        client_address_header: options.client_address_header,
    })
    .await?;
    let hub = server.hub();
    let origin = hub.origin().to_owned();
    tracing::info!(address = %server.address()?, public_url = %origin, "hub is ready");
    if let Some(code) = server.first_setup_code().await? {
        announce_setup(&origin, &code, &setup_link);
    }
    let mut tasks = JoinSet::new();
    tasks.spawn(forget_setup_link(hub.clone(), setup_link));
    if !options.hub_only {
        // Certificates name the public host, so only plain HTTP can take the shortcut.
        let listen = server.address()?;
        let address = if secure { origin.clone() } else { local_url(listen) };
        // A problem with other hubs must not take this one offline.
        match usable(identities) {
            Ok(mut others) => {
                others.retain(|other| is_other(&other.hub, &origin, listen.port()));
                connect_all(identities, others, &config, &mut tasks);
            }
            Err(error) => tracing::error!(%error, "cannot serve the other hubs this machine is paired with"),
        }
        let identities = identities.clone();
        tasks.spawn(async move {
            let identity = match local_identity(&hub, &identities).await {
                Ok(identity) => identity,
                Err(error) => return tracing::error!(%error, "cannot offer this machine's own sessions"),
            };
            connect_when_free(identities.lock(&origin), identities, identity, address, config).await;
        });
    }
    server.run(shutdown()).await?;
    Ok(())
}

/// Whether `hub` is not the one this process runs as `origin`. After a trial on localhost, the
/// machine still has a key for the address it had then.
fn is_other(hub: &str, origin: &str, port: u16) -> bool {
    let former = [format!("http://localhost:{port}"), format!("http://127.0.0.1:{port}")];
    if former.iter().any(|former| former == hub) && hub != origin {
        tracing::warn!("{hub} is a former address of this hub; run `turtty unpair {hub}`");
        return false;
    }
    hub != origin
}

/// Deletes the link for creating the owner account once that exists.
async fn forget_setup_link(hub: Arc<Hub<Sqlite, Rooms>>, file: PathBuf) {
    while !matches!(hub.has_owner().await, Ok(true)) {
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    if std::fs::remove_file(&file).is_ok() {
        tracing::info!(file = %file.display(), "deleted the used link for creating the owner account");
    }
}

/// Where this process reaches a server it has bound to `address`.
fn local_url(mut address: SocketAddr) -> String {
    match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => address.set_ip(Ipv4Addr::LOCALHOST.into()),
        IpAddr::V6(ip) if ip.is_unspecified() => address.set_ip(Ipv6Addr::LOCALHOST.into()),
        _ => {}
    }
    format!("http://{address}")
}

/// Pairs the hub's own machine, once somebody owns the hub.
async fn local_identity(hub: &Hub<Sqlite, Rooms>, identities: &Identities) -> Result<Identity, Error> {
    if let Some(identity) = identities.get(hub.origin())? {
        return Ok(identity);
    }
    let code = loop {
        match hub.local_pair_code(now()).await? {
            Some(code) => break code,
            None => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    };
    let key = NewKey::generate();
    let response = hub
        .handle(&Request {
            method: Method::Post,
            path: "/api/pair".into(),
            origin: None,
            cookie: None,
            body: serde_json::to_vec(&pair_request(&key, &code, hub.origin()))?,
            client: "local".into(),
            now: now(),
        })
        .await;
    let paired: Paired = parse_paired(&response.body)?;
    let identity = key.into_identity(paired.hub, paired.machine_id);
    identities.add(&identity)?;
    Ok(identity)
}

/// Shown on the terminal, or left in a private file when nobody is watching, so that it never
/// reaches a service log.
fn announce_setup(origin: &str, code: &str, file: &std::path::Path) {
    use std::io::{IsTerminal, Write};
    use std::os::unix::fs::OpenOptionsExt;
    let link = format!("{origin}/#/join/{code}");
    if std::io::stdout().is_terminal() {
        println!("\nOpen {link}\nto create the owner account. The link works once, for an hour.\n");
        return;
    }
    // `mode` applies only to a new file, so an old one goes first.
    let _ = std::fs::remove_file(file);
    let written = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file);
    match written.and_then(|mut file| writeln!(file, "{link}")) {
        Ok(()) => tracing::info!(file = %file.display(), "wrote a link for creating the owner account"),
        Err(error) => tracing::warn!(%error, "run `turtty setup-code` to create the owner account"),
    }
}

async fn setup_code(data_dir: Option<PathBuf>) -> Result<(), Error> {
    let path = database(data_dir)?;
    if !path.exists() {
        return Err(format!("no hub database at {}; start `turtty serve` first", path.display()).into());
    }
    let (code, statement) = hub_core::new_setup_code(now());
    Sqlite::open(&path)?.execute(vec![statement]).await?;
    println!("Open <your hub>/#/join/{code}");
    println!(
        "It works once, for an hour. If the hub already has an owner, it adds a passkey to that account"
    );
    println!("and signs out every browser. Then review the listed passkeys and machines.");
    Ok(())
}

#[derive(Deserialize)]
struct Paired {
    machine_id: String,
    hub: String,
}

fn parse_paired(body: &str) -> Result<Paired, Error> {
    #[derive(Deserialize)]
    struct Failure {
        message: String,
    }
    serde_json::from_str(body).map_err(|_| match serde_json::from_str::<Failure>(body) {
        Ok(failure) => failure.message.into(),
        Err(_) => "the address does not belong to a turtty hub".into(),
    })
}

/// A name that hubs accept. macOS allows an empty host name, and one of up to 255 characters.
fn acceptable(name: Option<String>, otherwise: &str) -> String {
    let visible = |c: &char| hub_core::display_name(&format!("a{c}a")).is_some();
    let name: String = name.unwrap_or_default().trim().chars().filter(visible).take(64).collect();
    hub_core::display_name(&name).unwrap_or_else(|| otherwise.into())
}

fn pair_request(key: &NewKey, code: &str, hub: &str) -> serde_json::Value {
    let hostname = nix::unistd::gethostname().ok().and_then(|name| name.into_string().ok());
    let user = nix::unistd::User::from_uid(nix::unistd::geteuid()).ok().flatten().map(|user| user.name);
    serde_json::json!({
        "code": code,
        "public_key": key.public_key(),
        "hostname": acceptable(hostname, "machine"),
        "os_user": acceptable(user, "unknown"),
        "hub": hub,
    })
}

/// Reduces a hub address to its origin and refuses to send secrets unencrypted.
fn normalize_hub(hub: &str) -> Result<String, Error> {
    let hub = hub.trim_end_matches('/');
    let host = hub.strip_prefix("https://").map(|host| (host, true));
    let (host, secure) = host
        .or_else(|| hub.strip_prefix("http://").map(|host| (host, false)))
        .ok_or("give the hub's full address, such as https://hub.example.com")?;
    if host.is_empty() || host.contains(['/', '?', '#', '@']) {
        return Err("give the hub's address without a path".into());
    }
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    if !secure && name != "localhost" && name != "127.0.0.1" {
        return Err("the hub must use https://".into());
    }
    let host = host.strip_suffix(if secure { ":443" } else { ":80" }).unwrap_or(host);
    let scheme = if secure { "https" } else { "http" };
    Ok(format!("{scheme}://{}", host.to_ascii_lowercase()))
}

async fn pair(identities: &Identities, hub: &str, code: &str) -> Result<(), Error> {
    let hub = normalize_hub(hub)?;
    if identities.get(&hub)?.is_some() {
        return Err(format!("already paired with {hub}; run `turtty unpair {hub}` first").into());
    }
    let key = NewKey::generate();
    let (url, request) = (format!("{hub}/api/pair"), pair_request(&key, code, &hub));
    let body = tokio::task::spawn_blocking(move || {
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .into();
        agent.post(&url).send_json(&request)?.body_mut().read_to_string()
    })
    .await??;
    let paired = parse_paired(&body)?;
    // Older hubs do not check the address before they use up the code.
    if paired.hub != hub {
        return Err(format!("that hub calls itself {}; pair using that address", paired.hub).into());
    }
    identities.add(&key.into_identity(paired.hub, paired.machine_id))?;
    println!("Paired with {hub}.");
    println!("{}", Service::new().map_or(START_YOURSELF, |service| service.after_pairing()));
    Ok(())
}

async fn status(identities: &Identities, config_path: &std::path::Path) -> Result<(), Error> {
    let config = Config::load(config_path)?;
    println!("Configuration: {} (valid)", config_path.display());
    println!("Highest role allowed here: {:?}", config.max_role);
    for preset in config.backends.presets() {
        println!("Preset: {} ({})", preset.name, preset.backend);
    }
    match config.backends.tmux.version().await {
        Ok(version) => println!("tmux: {version}"),
        Err(error) => println!("tmux: {error}"),
    }
    let paired = identities.all()?;
    if paired.is_empty() {
        println!("Not paired with any hub");
    }
    for identity in paired {
        let state = match identities.lock(&identity.hub) {
            Ok(_) => "not running".to_owned(),
            Err(IdentityError::InUse(_)) => "running".to_owned(),
            Err(error) => error.to_string(),
        };
        println!("Hub: {} (service {state})", identity.hub);
    }
    Ok(())
}

fn now() -> i64 {
    let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    elapsed.map_or(0, |elapsed| elapsed.as_secs() as i64)
}

async fn shutdown() {
    let mut terminate = signal(SignalKind::terminate()).expect("signals are available");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hub_addresses_must_be_secure_origins() {
        assert_eq!(normalize_hub("https://Hub.example/").unwrap(), "https://hub.example");
        assert_eq!(normalize_hub("http://localhost:7681").unwrap(), "http://localhost:7681");
        assert_eq!(normalize_hub("https://hub.example:443").unwrap(), "https://hub.example");
        assert_eq!(normalize_hub("https://hub.example:80").unwrap(), "https://hub.example:80");
        assert_eq!(normalize_hub("http://localhost:80/").unwrap(), "http://localhost");
        for bad in
            ["hub.example", "http://hub.example", "https://a/b", "https://a@b", "http://localhost.evil"]
        {
            assert!(normalize_hub(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn names_are_made_acceptable_to_hubs() {
        let name = |name: &str| acceptable(Some(name.into()), "machine");
        assert_eq!(name("studio.local"), "studio.local");
        assert_eq!(name("a\u{202e}b\n"), "ab");
        assert_eq!(name(&"x".repeat(255)), "x".repeat(64));
        for empty in ["", "  ", "\u{200b}"] {
            assert_eq!(name(empty), "machine");
        }
        assert_eq!(acceptable(None, "machine"), "machine");
    }

    #[test]
    fn the_hubs_own_machine_dials_where_the_hub_listens() {
        for (listen, url) in [
            ("127.0.0.1:7681", "http://127.0.0.1:7681"),
            ("192.168.1.5:7681", "http://192.168.1.5:7681"),
            ("[fd00::5]:7681", "http://[fd00::5]:7681"),
            ("0.0.0.0:7681", "http://127.0.0.1:7681"),
            ("[::]:7681", "http://[::1]:7681"),
        ] {
            assert_eq!(local_url(listen.parse().unwrap()), url);
        }
    }

    #[test]
    fn a_hub_does_not_dial_itself_under_a_former_address() {
        let origin = "https://studio.example";
        assert!(is_other("https://hub.example", origin, 7681));
        assert!(is_other("http://localhost:7682", origin, 7681));
        assert!(!is_other("http://localhost:7681", origin, 7681));
        assert!(!is_other(origin, origin, 7681));
    }

    #[test]
    fn a_service_gets_the_same_options() {
        let given = [
            "turtty",
            "serve",
            "--public-url",
            "https://a",
            "--listen",
            "[::1]:1",
            "--data-dir",
            "/d",
            "--tls-cert",
            "/c",
            "--tls-key",
            "/k",
            "--client-address-header",
            "x-forwarded-for",
            "--behind-proxy",
            "--hub-only",
        ];
        let Command::Serve(options) = Cli::parse_from(given).command else { panic!() };
        assert_eq!(options.arguments().unwrap(), given[1..]);

        let without_proxy: Vec<_> = given.into_iter().filter(|part| *part != "--behind-proxy").collect();
        assert!(Cli::try_parse_from(without_proxy).is_err());
    }

    #[test]
    fn arguments_are_well_formed() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
