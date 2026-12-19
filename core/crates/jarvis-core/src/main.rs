//! `jarvis-core` daemon entry point.
//!
//! Usage: `jarvis-core --socket <path> --pg-socket-dir <dir> [--pg-user jarvis] [--pg-db postgres]
//! [--lease-ttl-secs 30]
//! [--web-search-key-file <0600 file> [--web-search-accept-notice]] [--github-token-file <0600 file> --github-user <login> [--github-accept-notice]] [--worker-socket <path>] [--remote-listen ip:port|tailscale[:port] --identity-dir <dir>]   (opt-in; never a wildcard or public address; `tailscale` uses this machine's tailnet address; `init-identity <dir>` first)
//! --key-file <path>   (keyring, mode 0600; create one with `jarvis-core init-keys <path>`)`
//! No credentials are accepted on the command line; the database is reached over a Unix socket.

use std::path::PathBuf;
use std::sync::Arc;

use jarvis_core::Daemon;
use jarvis_domain::SystemClock;
use jarvis_store::Store;
#[cfg(unix)]
use tokio::signal::unix::{SignalKind, signal};
use tracing::error;

/// Where the Core reaches PostgreSQL: a socket directory, or (Windows, ADR-049) a loopback address, port and password file.
struct PgEndpoint {
    dir: Option<PathBuf>,
    host: Option<String>,
    #[cfg_attr(unix, allow(dead_code))]
    port: Option<u16>,
    #[cfg_attr(unix, allow(dead_code))]
    password_file: Option<PathBuf>,
}

impl PgEndpoint {
    fn config(&self, user: &str, db: &str) -> Result<tokio_postgres::Config, String> {
        let mut cfg = tokio_postgres::Config::new();
        match (&self.dir, &self.host) {
            #[cfg(unix)]
            (Some(dir), None) => {
                cfg.host_path(dir);
            }
            #[cfg(windows)]
            (None, Some(host)) => {
                if !matches!(host.as_str(), "127.0.0.1" | "::1") {
                    return Err("--pg-host must be 127.0.0.1 or ::1".into());
                }
                let port = self.port.ok_or("--pg-host needs --pg-port")?;
                let file = self
                    .password_file
                    .as_ref()
                    .ok_or("--pg-host needs --pg-password-file")?;
                if jarvis_crypto::fsperm::is_exposed(file).map_err(|e| e.to_string())? {
                    return Err("the database password file must be owner-only".into());
                }
                let pw = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
                cfg.host(host).port(port).password(pw.trim());
            }
            _ => {
                return Err(
                    "use --pg-socket-dir (Unix) or --pg-host/--pg-port/--pg-password-file (Windows)"
                        .into(),
                );
            }
        }
        cfg.user(user).dbname(db);
        Ok(cfg)
    }
}

/// Two-Core sync (ADR-049): serving the peer, calling the peer, or both.
#[derive(Default)]
struct SyncArgs {
    /// The dedicated principal a peer Core pairs as (holds only `sync.exchange`); enables serving.
    serve_principal: Option<String>,
    /// The other Core: its remote listener and pinned certificate fingerprint.
    peer: Option<(std::net::SocketAddr, [u8; 32])>,
    /// Where this Core's own device identity (`sync`) lives.
    identity_dir: Option<PathBuf>,
    /// The principal the peer bound to this Core.
    peer_principal: String,
    interval_secs: u64,
}

/// Parses `ip:port@<64 hex>` (the peer's address and certificate fingerprint).
fn parse_peer(v: &str) -> Result<(std::net::SocketAddr, [u8; 32]), String> {
    let (addr, fp) = v.split_once('@').ok_or("expected ip:port@<fingerprint>")?;
    let addr = addr
        .parse::<std::net::SocketAddr>()
        .map_err(|_| "bad peer address")?;
    if fp.len() != 64 || !fp.is_ascii() {
        return Err("the fingerprint must be 64 hex characters".into());
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&fp[2 * i..2 * i + 2], 16).map_err(|_| "bad fingerprint")?;
    }
    Ok((addr, out))
}

struct Args {
    #[cfg_attr(not(unix), allow(dead_code))]
    socket: Option<PathBuf>,
    /// Windows: file where the Core publishes `{"port","token"}` of its owner-only loopback listener (ADR-049).
    #[cfg_attr(unix, allow(dead_code))]
    endpoint_file: Option<PathBuf>,
    pg: PgEndpoint,
    pg_user: String,
    pg_db: String,
    lease_ttl_secs: i64,
    key_file: PathBuf,
    owner_principal: Option<String>,
    workspace: Option<PathBuf>,
    settings_inbox: Option<PathBuf>,
    eval_dir: Option<PathBuf>,
    embed_model_dir: Option<PathBuf>,
    oauth_token_endpoint: Option<String>,
    google_api_port: Option<u16>,
    nim: Option<Nim>,
    /// `Some(accepted)`: the weather connectors are registered, and enabled when the owner acknowledged the notice.
    weather: Option<bool>,
    /// GitHub connector (ADR-045): token file, the login it acts for, and whether the owner acknowledged the notice.
    github: Option<(PathBuf, String, bool, Option<u16>)>,
    web_search: Option<(PathBuf, bool, Option<u16>)>,
    remote: Option<(std::net::SocketAddr, PathBuf)>,
    #[cfg_attr(not(unix), allow(dead_code))]
    worker_socket: Option<PathBuf>,
    sync: SyncArgs,
    telegram: Option<Telegram>,
    proactive: Option<jarvis_core::proactive::Config>,
}

/// Optional Telegram bot (ADR-041). The token is read from a file (never from argv).
struct Telegram {
    token_file: PathBuf,
    allowed: Vec<i64>,
    test_port: Option<u16>,
}

/// Optional NVIDIA NIM binding. The key is read from a file (never from argv).
struct Nim {
    key_file: PathBuf,
    model: String,
    accept_notice: bool,
    /// Measured benchmark of further models the orchestrator may pick per task.
    models_file: Option<PathBuf>,
}

const NIM_NOTICE: &str =
    "NVIDIA NIM may retain prompts per its terms; copies already sent cannot be recalled.";

fn parse() -> Result<Args, String> {
    let (mut socket, mut pg_dir, mut pg_user, mut pg_db) =
        (None, None, "jarvis".to_owned(), "postgres".to_owned());
    let (mut pg_host, mut pg_port, mut pg_password_file, mut endpoint_file) =
        (None, None, None, None);
    let mut sync = SyncArgs {
        peer_principal: "sync-peer".to_owned(),
        interval_secs: 300,
        ..SyncArgs::default()
    };
    let mut lease_ttl_secs = 30i64;
    let mut key_file = None;
    let mut worker_socket = None;
    let (mut remote_addr, mut identity_dir) = (None, None);
    let mut workspace = None;
    let mut settings_inbox = None;
    let mut eval_dir = None;
    let mut embed_model_dir = None;
    let mut oauth_token_endpoint = None;
    let mut google_api_port = None;
    let (mut owner_principal, mut nim_key, mut nim_model, mut nim_accept) =
        (None, None, None, false);
    let mut nim_models_file = None;
    let (mut tg_token_file, mut tg_allowed, mut tg_test_port) = (None, Vec::new(), None);
    let (mut brief_at, mut remind_min, mut proactive_tick) = (None, None, 60u64);
    let (mut proactive_security, mut proactive_learn) = (false, false);
    let mut weather = None;
    let (mut ws_key_file, mut ws_accept, mut ws_test_port) = (None, false, None);
    let (mut gh_token_file, mut gh_user, mut gh_accept, mut gh_test_port) =
        (None, None, false, None);
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--socket" => socket = Some(PathBuf::from(val()?)),
            "--pg-socket-dir" => pg_dir = Some(PathBuf::from(val()?)),
            "--pg-host" => pg_host = Some(val()?),
            "--pg-port" => pg_port = Some(val()?.parse::<u16>().map_err(|e| e.to_string())?),
            "--pg-password-file" => pg_password_file = Some(PathBuf::from(val()?)),
            "--owner-endpoint-file" => endpoint_file = Some(PathBuf::from(val()?)),
            "--sync-serve-principal" => sync.serve_principal = Some(val()?),
            "--sync-peer" => sync.peer = Some(parse_peer(&val()?)?),
            "--sync-identity-dir" => sync.identity_dir = Some(PathBuf::from(val()?)),
            "--sync-peer-principal" => sync.peer_principal = val()?,
            "--sync-interval-secs" => {
                sync.interval_secs = val()?.parse::<u64>().map_err(|e| e.to_string())?.max(30);
            }
            "--pg-user" => pg_user = val()?,
            "--pg-db" => pg_db = val()?,
            "--key-file" => key_file = Some(PathBuf::from(val()?)),
            "--worker-socket" => worker_socket = Some(PathBuf::from(val()?)),
            "--remote-listen" => {
                let v = val()?;
                // `tailscale` or `tailscale:<port>`: the tailnet address of this machine, asked of the local Tailscale client.
                remote_addr = Some(if let Some(rest) = v.strip_prefix("tailscale") {
                    let port = match rest.strip_prefix(':') {
                        Some(p) => p
                            .parse::<u16>()
                            .map_err(|_| "--remote-listen tailscale:<port> needs a port")?,
                        None if rest.is_empty() => 7443,
                        None => {
                            return Err(
                                "--remote-listen must be ip:port, tailscale or tailscale:port"
                                    .into(),
                            );
                        }
                    };
                    std::net::SocketAddr::new(jarvis_core::remote::detect_tailscale_ip()?, port)
                } else {
                    v.parse::<std::net::SocketAddr>().map_err(
                        |_| "--remote-listen must be ip:port, tailscale or tailscale:port",
                    )?
                });
            }
            "--workspace-root" => workspace = Some(PathBuf::from(val()?)),
            "--settings-inbox" => settings_inbox = Some(PathBuf::from(val()?)),
            "--eval-dir" => eval_dir = Some(PathBuf::from(val()?)),
            "--embed-model-dir" => embed_model_dir = Some(PathBuf::from(val()?)),
            // Test seam: a loopback http endpoint standing in for Google's token endpoint.
            "--oauth-token-endpoint" => oauth_token_endpoint = Some(val()?),
            "--google-api-test-port" => {
                google_api_port = Some(val()?.parse().map_err(|_| "bad port")?)
            }
            "--owner-principal" => owner_principal = Some(val()?),
            "--nim-key-file" => nim_key = Some(PathBuf::from(val()?)),
            "--nim-model" => nim_model = Some(val()?),
            "--nim-models-file" => nim_models_file = Some(PathBuf::from(val()?)),
            "--nim-accept-notice" => nim_accept = true,
            "--telegram-token-file" => tg_token_file = Some(PathBuf::from(val()?)),
            "--telegram-allow-ids" => {
                tg_allowed = val()?
                    .split(',')
                    .map(|i| {
                        i.trim()
                            .parse::<i64>()
                            .map_err(|_| "--telegram-allow-ids needs numeric Telegram user ids")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
            }
            // Test seam: a loopback http server standing in for the Telegram Bot API.
            "--telegram-test-port" => tg_test_port = Some(val()?.parse().map_err(|_| "bad port")?),
            // Proactive notices (ADR-042): the morning brief at HH:MM local time, a reminder N minutes before each event.
            "--proactive-brief-at" => {
                let v = val()?;
                let (h, m) = v
                    .split_once(':')
                    .ok_or("--proactive-brief-at needs HH:MM")?;
                let (h, m) = (
                    h.parse::<i64>().map_err(|_| "bad hour")?,
                    m.parse::<i64>().map_err(|_| "bad minute")?,
                );
                if !(0..24).contains(&h) || !(0..60).contains(&m) {
                    return Err("--proactive-brief-at needs a valid HH:MM".into());
                }
                brief_at = Some(h * 60 + m);
            }
            "--proactive-remind-min" => {
                let m: i64 = val()?.parse().map_err(|_| "bad minutes")?;
                if !(1..=240).contains(&m) {
                    return Err("--proactive-remind-min must be within 1..=240".into());
                }
                remind_min = Some(m);
            }
            "--proactive-security" => proactive_security = true,
            "--proactive-learn" => proactive_learn = true,
            "--weather" => weather = weather.or(Some(false)),
            "--weather-accept-notice" => weather = Some(true),
            "--web-search-key-file" => ws_key_file = Some(PathBuf::from(val()?)),
            "--web-search-accept-notice" => ws_accept = true,
            // Test seam: a loopback port that stands in for the search provider (plain HTTP).
            "--web-search-test-port" => {
                ws_test_port = Some(val()?.parse().map_err(|_| "bad port")?)
            }
            "--github-token-file" => gh_token_file = Some(PathBuf::from(val()?)),
            "--github-user" => gh_user = Some(val()?),
            "--github-accept-notice" => gh_accept = true,
            // Test seam: a loopback port that stands in for api.github.com (plain HTTP).
            "--github-test-port" => gh_test_port = Some(val()?.parse().map_err(|_| "bad port")?),
            // Test seam: seconds between decisions.
            "--proactive-tick-secs" => {
                proactive_tick = val()?.parse().map_err(|_| "bad seconds")?
            }
            "--identity-dir" => identity_dir = Some(PathBuf::from(val()?)),
            "--lease-ttl-secs" => {
                lease_ttl_secs = val()?
                    .parse()
                    .map_err(|_| "--lease-ttl-secs must be an integer")?;
                if !(2..=3600).contains(&lease_ttl_secs) {
                    return Err("--lease-ttl-secs must be within 2..=3600".into());
                }
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        socket,
        endpoint_file,
        pg: PgEndpoint {
            dir: pg_dir,
            host: pg_host,
            port: pg_port,
            password_file: pg_password_file,
        },
        pg_user,
        pg_db,
        lease_ttl_secs,
        worker_socket,
        sync,
        remote: match (remote_addr, identity_dir) {
            (Some(a), Some(d)) => Some((a, d)),
            (None, _) => None,
            (Some(_), None) => return Err("--remote-listen requires --identity-dir".into()),
        },
        key_file: key_file.ok_or("--key-file is required (encryption at rest is mandatory)")?,
        telegram: match tg_token_file {
            None if tg_allowed.is_empty() => None,
            None => return Err("--telegram-allow-ids requires --telegram-token-file".into()),
            Some(_) if tg_allowed.is_empty() => {
                return Err("--telegram-token-file requires --telegram-allow-ids (nobody is allowed by default)".into());
            }
            Some(token_file) => Some(Telegram {
                token_file,
                allowed: tg_allowed,
                test_port: tg_test_port,
            }),
        },
        proactive: if brief_at.is_some()
            || remind_min.is_some()
            || proactive_security
            || proactive_learn
        {
            Some(jarvis_core::proactive::Config {
                brief_at_min: brief_at,
                remind_lead_secs: remind_min.map(|m| m * 60),
                security: proactive_security,
                learn: proactive_learn,
                tick_secs: proactive_tick.max(1),
            })
        } else {
            None
        },
        owner_principal,
        weather,
        github: match (gh_token_file, gh_user) {
            (Some(f), Some(u)) => Some((f, u, gh_accept, gh_test_port)),
            (None, None) if !gh_accept => None,
            _ => return Err("--github-token-file and --github-user go together".into()),
        },
        web_search: match ws_key_file {
            Some(f) => Some((f, ws_accept, ws_test_port)),
            None if !ws_accept => None,
            None => return Err("--web-search-accept-notice needs --web-search-key-file".into()),
        },
        workspace,
        settings_inbox,
        eval_dir,
        embed_model_dir,
        oauth_token_endpoint,
        google_api_port,
        nim: match (nim_key, nim_model) {
            (Some(key_file), Some(model)) => Some(Nim {
                key_file,
                model,
                accept_notice: nim_accept,
                models_file: nim_models_file,
            }),
            (None, None) => None,
            _ => return Err("--nim-key-file and --nim-model go together".into()),
        },
    })
}

/// Registers the two Open-Meteo destinations (ADR-044). They stay disabled until the owner
/// acknowledges the notice with `--weather-accept-notice`; a disabled connector sends nothing.
async fn configure_weather(
    daemon: &Arc<Daemon>,
    accept: bool,
    owner: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    use jarvis_core::weather::{API_HOST, GEO_HOST, NOTICE, PURPOSE};
    use jarvis_domain::DataClass;
    let store = daemon.store();
    let now = time::OffsetDateTime::now_utc();
    for host in [GEO_HOST, API_HOST] {
        let id = match store.find_connector(host, 443).await? {
            Some(c) => c.connector_id,
            None => {
                store
                    .register_connector(host, 443, &[PURPOSE], DataClass::Internal, NOTICE, now)
                    .await?
            }
        };
        if accept {
            let owner = owner.ok_or("--weather-accept-notice needs --owner-principal")?;
            store
                .enable_connector(id, jarvis_store::notice_digest(NOTICE), owner, now)
                .await?;
        }
    }
    {
        use jarvis_core::wiki::{HOST, NOTICE, PURPOSE};
        let id = match store.find_connector(HOST, 443).await? {
            Some(c) => c.connector_id,
            None => {
                store
                    .register_connector(HOST, 443, &[PURPOSE], DataClass::Internal, NOTICE, now)
                    .await?
            }
        };
        if accept {
            let owner = owner.ok_or("--weather-accept-notice needs --owner-principal")?;
            store
                .enable_connector(id, jarvis_store::notice_digest(NOTICE), owner, now)
                .await?;
        }
    }
    {
        use jarvis_core::news::{HOST, NOTICE, PURPOSE};
        let id = match store.find_connector(HOST, 443).await? {
            Some(c) => c.connector_id,
            None => {
                store
                    .register_connector(HOST, 443, &[PURPOSE], DataClass::Internal, NOTICE, now)
                    .await?
            }
        };
        if accept {
            let owner = owner.ok_or("--weather-accept-notice needs --owner-principal")?;
            store
                .enable_connector(id, jarvis_store::notice_digest(NOTICE), owner, now)
                .await?;
        }
    }
    if accept {
        tracing::info!("weather connectors enabled: owner acknowledged the notice");
    } else {
        tracing::warn!(
            "weather connectors registered but NOT enabled: pass --weather-accept-notice"
        );
    }
    Ok(())
}

/// Installs the GitHub connector (ADR-045): reads the 0600 token file, registers `api.github.com` (disabled until the
/// owner acknowledges the notice with `--github-accept-notice`). A disabled connector sends nothing.
async fn configure_github(
    daemon: &Arc<Daemon>,
    (file, user, accept, test_port): &(PathBuf, String, bool, Option<u16>),
    owner: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    use jarvis_core::github::{Github, HOST, NOTICE, PURPOSE};
    use jarvis_domain::DataClass;
    let (host, port) = match test_port {
        Some(p) => ("127.0.0.1", *p),
        None => (HOST, 443),
    };
    let github = Github::from_file(file, user)?;
    daemon.set_github(match test_port {
        Some(p) => github.at("127.0.0.1", *p, false),
        None => github,
    });
    let store = daemon.store();
    let now = time::OffsetDateTime::now_utc();
    let id = match store.find_connector(host, port).await? {
        Some(c) => c.connector_id,
        None => {
            store
                .register_connector(host, port, &[PURPOSE], DataClass::Internal, NOTICE, now)
                .await?
        }
    };
    if *accept {
        let owner = owner.ok_or("--github-accept-notice needs --owner-principal")?;
        store
            .enable_connector(id, jarvis_store::notice_digest(NOTICE), owner, now)
            .await?;
        tracing::info!("github connector enabled: owner acknowledged the notice");
    } else {
        tracing::warn!("github connector registered but NOT enabled: pass --github-accept-notice");
    }
    Ok(())
}

/// Installs the keyed web search (ADR-050): reads the owner-only key file, registers the provider host (disabled until the
/// owner acknowledges the notice with `--web-search-accept-notice`). A disabled connector sends nothing.
async fn configure_web_search(
    daemon: &Arc<Daemon>,
    (file, accept, test_port): &(PathBuf, bool, Option<u16>),
    owner: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    use jarvis_core::websearch::{NOTICE, PURPOSE, WebSearch};
    use jarvis_domain::DataClass;
    let search = WebSearch::from_file(file)?;
    let search = match test_port {
        Some(p) => search.at("127.0.0.1", *p, false),
        None => search,
    };
    let (host, port) = (search.host().to_owned(), search.port());
    daemon.set_web_search(search);
    let store = daemon.store();
    let now = time::OffsetDateTime::now_utc();
    let id = match store.find_connector(&host, port).await? {
        Some(c) => c.connector_id,
        None => {
            store
                .register_connector(&host, port, &[PURPOSE], DataClass::Internal, NOTICE, now)
                .await?
        }
    };
    if *accept {
        let owner = owner.ok_or("--web-search-accept-notice needs --owner-principal")?;
        store
            .enable_connector(id, jarvis_store::notice_digest(NOTICE), owner, now)
            .await?;
        tracing::info!("web search enabled: owner acknowledged the notice");
    } else {
        tracing::warn!("web search registered but NOT enabled: pass --web-search-accept-notice");
    }
    Ok(())
}

async fn configure_nim(
    daemon: &Arc<Daemon>,
    nim: &Nim,
    owner: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    use jarvis_core::egress::{Gateway, LoopbackTcp};
    use jarvis_core::http::Endpoint;
    use jarvis_core::inference::{Binding, InferenceGateway};
    use jarvis_domain::DataClass;
    use jarvis_domain::inference::{ModelProfile, Provider, Registry};

    {
        if jarvis_crypto::fsperm::is_exposed(&nim.key_file)? {
            return Err(
                "the NIM key file must not be readable by group or others (chmod 600)".into(),
            );
        }
    }
    let key = std::fs::read_to_string(&nim.key_file)?.trim().to_owned();
    let (host, port) = ("integrate.api.nvidia.com", 443u16);
    let store = daemon.store();
    let now = time::OffsetDateTime::now_utc();
    let connector = match store.find_connector(host, port).await? {
        Some(c) => c.connector_id,
        None => {
            store
                .register_connector(
                    host,
                    port,
                    &["inference"],
                    DataClass::Internal,
                    NIM_NOTICE,
                    now,
                )
                .await?
        }
    };
    if nim.accept_notice {
        let owner = owner.ok_or("--nim-accept-notice needs --owner-principal")?;
        store
            .enable_connector(
                connector,
                jarvis_store::notice_digest(NIM_NOTICE),
                owner,
                now,
            )
            .await?;
        tracing::info!("NIM connector enabled: owner acknowledged the retention notice");
    } else {
        tracing::warn!(
            "NIM connector registered but NOT enabled: pass --nim-accept-notice to acknowledge the retention notice"
        );
    }
    let measured = match &nim.models_file {
        Some(f) => {
            jarvis_core::inference::nim_profiles_from_benchmark(&std::fs::read_to_string(f)?)?
        }
        None => Vec::new(),
    };
    let default_measured = measured.iter().any(|p| p.model_id == nim.model);
    let registry = Registry {
        version: 1,
        models: std::iter::once(ModelProfile {
            provider: Provider::Nim,
            model_id: nim.model.clone(),
            context_tokens: 128_000,
            supports_schema: false,
            max_class: DataClass::Internal,
            quality: 70,
            latency_ms: 0,
            verified_free: true, // owner-asserted through the explicit flag
            available: true,
        })
        .filter(|_| !default_measured)
        .chain(measured)
        .collect(),
    };
    let bindings = registry
        .models
        .iter()
        .map(|p| Binding {
            model_id: p.model_id.clone(),
            endpoint: Endpoint {
                host: host.into(),
                port,
                path: "/v1/chat/completions".into(),
                tls: true,
                api_key: Some(key.clone()),
            },
        })
        .collect();
    let identity = store.identity().await?.map(|(doc, _)| doc);
    let egress = Arc::new(Gateway::new(daemon.clone(), Arc::new(LoopbackTcp)));
    let gw = InferenceGateway::new(daemon.clone(), egress, registry, bindings, identity);
    daemon.set_inference(Arc::new(gw));
    daemon.set_inference_info(jarvis_core::InferenceInfo {
        provider: "nim".into(),
        model_id: nim.model.clone(),
        host: host.into(),
        port,
    });
    Ok(())
}

/// Loads the keyring: a wrapped file is opened with the KEK from the OS secret store (fails closed where there is none);
/// a plaintext file still loads, with a warning, until `jarvis-core wrap-keys` migrates it.
fn load_ring(path: &std::path::Path) -> Result<jarvis_crypto::Keyring, Box<dyn std::error::Error>> {
    if jarvis_crypto::Keyring::is_wrapped(path)? {
        let kek = jarvis_core::kek::kek(false)?;
        return Ok(jarvis_crypto::Keyring::load_wrapped(path, &kek)?);
    }
    tracing::warn!(
        "keyring file is not wrapped under an OS-held key; run `jarvis-core wrap-keys <path>` (macOS Keychain)"
    );
    Ok(jarvis_crypto::Keyring::load(path)?)
}

/// Migrates a plaintext keyring to a wrapped one, in place, under a KEK created in the OS secret store if absent.
fn wrap_keys(path: &std::path::Path) -> std::process::ExitCode {
    let result = (|| -> Result<bool, Box<dyn std::error::Error>> {
        if jarvis_crypto::Keyring::is_wrapped(path)? {
            return Ok(false);
        }
        let ring = jarvis_crypto::Keyring::load(path)?;
        let kek = jarvis_core::kek::kek(true)?;
        ring.save_wrapped(path, &kek)?;
        // Read it back with the stored key before reporting success: a lost KEK would make every sealed row unreadable.
        jarvis_crypto::Keyring::load_wrapped(path, &*jarvis_core::kek::kek(false)?)?;
        Ok(true)
    })();
    match result {
        Ok(true) => {
            println!(
                "keyring {} is now wrapped under the OS secret store key; back up that key separately",
                path.display()
            );
            std::process::ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("keyring {} was already wrapped", path.display());
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn init_keys(path: &std::path::Path) -> std::process::ExitCode {
    let result = jarvis_crypto::Keyring::generate(1).and_then(|r| r.save(path));
    match result {
        Ok(()) => {
            println!(
                "keyring written to {} (mode 0600); back it up separately",
                path.display()
            );
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// `sync-pair --peer <ip:port>@<fingerprint> --identity-dir <dir> --code <code> [--principal sync-peer]`: redeems the pairing
/// code the peer Core created for its sync principal, for this Core's own device identity (made on first use). ADR-049.
async fn sync_pair_cli(argv: &[String]) -> std::process::ExitCode {
    let (mut peer, mut dir, mut code, mut principal) = (None, None, None, "sync-peer".to_owned());
    let mut it = argv.iter().skip(1);
    while let Some(k) = it.next() {
        let Some(v) = it.next() else {
            eprintln!("error: {k} needs a value");
            return std::process::ExitCode::from(2);
        };
        match k.as_str() {
            "--peer" => match parse_peer(v) {
                Ok(p) => peer = Some(p),
                Err(e) => {
                    eprintln!("error: {e}");
                    return std::process::ExitCode::from(2);
                }
            },
            "--identity-dir" => dir = Some(PathBuf::from(v)),
            "--code" => code = Some(v.clone()),
            "--principal" => principal.clone_from(v),
            other => {
                eprintln!("error: unknown argument {other}");
                return std::process::ExitCode::from(2);
            }
        }
    }
    let (Some((addr, fingerprint)), Some(dir), Some(code)) = (peer, dir, code) else {
        eprintln!(
            "usage: jarvis-core sync-pair --peer <ip:port>@<fingerprint> --identity-dir <dir> --code <code> [--principal <id>]"
        );
        return std::process::ExitCode::from(2);
    };
    let run = async {
        std::fs::create_dir_all(&dir)?;
        jarvis_crypto::fsperm::restrict_dir(&dir)?;
        let identity = if dir.join("sync.key.der").exists() {
            jarvis_core::tls::Identity::load(&dir, "sync")?
        } else {
            let id = jarvis_core::tls::Identity::generate("jarvis-core-sync")?;
            id.save(&dir, "sync")?;
            id
        };
        let peer = jarvis_core::sync_svc::Peer {
            addr,
            fingerprint,
            identity: Arc::new(identity),
            principal,
        };
        let bound = jarvis_core::sync_svc::pair(&peer, &code).await?;
        println!("paired as {bound}");
        Ok::<(), Box<dyn std::error::Error>>(())
    };
    match run.await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// `pg-start --pg-bin <dir> --data-dir <dir> --state-dir <dir>` prepares and starts the Core's private loopback database
/// and prints `{"port":N,"password_file":"..."}`; `pg-stop --pg-bin <dir> --data-dir <dir>` stops it (ADR-049).
fn pg_local_cli(argv: &[String]) -> std::process::ExitCode {
    let (mut bin, mut data, mut state) = (None, None, None);
    let mut it = argv.iter().skip(1);
    while let Some(k) = it.next() {
        let Some(v) = it.next() else {
            eprintln!("error: {k} needs a value");
            return std::process::ExitCode::from(2);
        };
        match k.as_str() {
            "--pg-bin" => bin = Some(PathBuf::from(v)),
            "--data-dir" => data = Some(PathBuf::from(v)),
            "--state-dir" => state = Some(PathBuf::from(v)),
            other => {
                eprintln!("error: unknown argument {other}");
                return std::process::ExitCode::from(2);
            }
        }
    }
    let starting = argv[0] == "pg-start";
    let (Some(bin), Some(data)) = (bin, data) else {
        eprintln!(
            "usage: jarvis-core pg-start|pg-stop --pg-bin <dir> --data-dir <dir> [--state-dir <dir>]"
        );
        return std::process::ExitCode::from(2);
    };
    let result = if starting {
        let Some(state) = state else {
            eprintln!("error: pg-start needs --state-dir");
            return std::process::ExitCode::from(2);
        };
        jarvis_core::pg_local::ensure_running(&bin, &data, &state).map(|pg| {
            println!(
                "{{\"port\":{},\"password_file\":{:?}}}",
                pg.port,
                pg.password_file.display().to_string()
            );
        })
    } else {
        jarvis_core::pg_local::stop(&bin, &data)
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Publishes the loopback port and bearer token to the owner's clients (owner-only file, replaced atomically).
#[cfg(not(unix))]
fn write_endpoint_file(path: &std::path::Path, port: u16, token: &str) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    let mut f = jarvis_crypto::fsperm::owner_only(&mut opts).open(&tmp)?;
    f.write_all(format!("{{\"port\":{port},\"token\":\"{token}\"}}").as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// `backup <out>` / `restore <in> --target-db <name> [--tombstones <newer backup>]`; flags:
/// `--backup-keys <keyring> --pg-bin <dir> --pg-socket-dir <dir> [--pg-user u] [--pg-db db]`.
async fn backup_cli(argv: &[String]) -> std::process::ExitCode {
    use jarvis_core::backup::{PgTools, create_backup, read_tombstones, restore_backup};
    let usage = || {
        eprintln!(
            "usage: jarvis-core backup <out> | restore <in> --target-db <name> [--tombstones <newer backup>]  --backup-keys <keyring> --pg-bin <dir> --pg-socket-dir <dir> [--pg-user u] [--pg-db db]"
        );
        std::process::ExitCode::from(2)
    };
    let Some(file) = argv.get(1).map(PathBuf::from) else {
        return usage();
    };
    let (mut keys, mut bin, mut dir, mut user, mut db, mut target, mut newer) = (
        None,
        None,
        None,
        "jarvis".to_owned(),
        "postgres".to_owned(),
        None,
        None,
    );
    let mut it = argv.iter().skip(2);
    while let Some(k) = it.next() {
        let Some(v) = it.next() else { return usage() };
        match k.as_str() {
            "--backup-keys" => keys = Some(PathBuf::from(v)),
            "--pg-bin" => bin = Some(PathBuf::from(v)),
            "--pg-socket-dir" => dir = Some(PathBuf::from(v)),
            "--pg-user" => user.clone_from(v),
            "--pg-db" => db.clone_from(v),
            "--target-db" => target = Some(v.clone()),
            "--tombstones" => newer = Some(PathBuf::from(v)),
            _ => return usage(),
        }
    }
    let (Some(keys), Some(bin), Some(dir)) = (keys, bin, dir) else {
        return usage();
    };
    let pg = PgEndpoint {
        dir: Some(dir),
        host: None,
        port: None,
        password_file: None,
    };
    let cfg = match pg.config(&user, &db) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return std::process::ExitCode::from(2);
        }
    };
    let tools = PgTools {
        bin,
        config: cfg.clone(),
    };
    let run = async {
        let cipher = Arc::new(jarvis_crypto::Cipher::new(load_ring(&keys)?));
        if argv[0] == "backup" {
            let store = Store::connect(&cfg, 2)?;
            let info = create_backup(&tools, &db, &cipher, &store, &file).await?;
            // Best effort: the proactive watch tells the owner when the last backup is old.
            let _ = store
                .audit(
                    &jarvis_store::AuditEvent {
                        actor: "core",
                        action: "backup.created",
                        subject: "backup",
                        outcome: "ok",
                    },
                    time::OffsetDateTime::now_utc(),
                )
                .await;
            println!(
                "backup written: {} plaintext bytes, {} tombstones",
                info.plaintext_bytes, info.tombstones
            );
        } else {
            let Some(target) = target else {
                return Err("--target-db is required".into());
            };
            let extra = match newer {
                Some(p) => read_tombstones(&cipher, &p)?,
                None => Vec::new(),
            };
            let r = restore_backup(
                &tools,
                &cipher,
                &file,
                &target,
                &extra,
                time::OffsetDateTime::now_utc(),
            )
            .await?;
            println!(
                "restored into {target}: {} audit records verified, {} records purged by tombstones",
                r.audit_records, r.purged
            );
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    };
    match run.await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("init-identity") {
        let Some(dir) = argv.get(1) else {
            eprintln!("usage: jarvis-core init-identity <dir>");
            return std::process::ExitCode::from(2);
        };
        let res = jarvis_core::tls::Identity::generate("jarvis-core").and_then(|id| {
            id.save(std::path::Path::new(dir), "core")?;
            Ok(id.fingerprint())
        });
        return match res {
            Ok(fp) => {
                println!(
                    "core fingerprint (give to the device out of band): {}",
                    jarvis_core::tls::fingerprint_hex(&fp)
                );
                std::process::ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    if argv.first().map(String::as_str) == Some("ensure-identity") {
        // Idempotent: keeps an existing identity (so paired devices keep trusting it), creates one otherwise.
        let Some(dir) = argv.get(1) else {
            eprintln!("usage: jarvis-core ensure-identity <dir>");
            return std::process::ExitCode::from(2);
        };
        let dir = std::path::Path::new(dir);
        let res = (|| -> Result<[u8; 32], jarvis_core::tls::TlsError> {
            std::fs::create_dir_all(dir)?;
            jarvis_crypto::fsperm::restrict_dir(dir)?;
            if dir.join("core.key.der").exists() {
                return Ok(jarvis_core::tls::Identity::load(dir, "core")?.fingerprint());
            }
            let id = jarvis_core::tls::Identity::generate("jarvis-core")?;
            id.save(dir, "core")?;
            Ok(id.fingerprint())
        })();
        return match res {
            Ok(fp) => {
                println!("{}", jarvis_core::tls::fingerprint_hex(&fp));
                std::process::ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    if matches!(argv.first().map(String::as_str), Some("backup" | "restore")) {
        return backup_cli(&argv).await;
    }
    if argv.first().map(String::as_str) == Some("sync-pair") {
        return sync_pair_cli(&argv).await;
    }
    if matches!(
        argv.first().map(String::as_str),
        Some("pg-start" | "pg-stop")
    ) {
        return pg_local_cli(&argv);
    }
    if argv.first().map(String::as_str) == Some("wrap-keys") {
        return match argv.get(1) {
            Some(p) => wrap_keys(std::path::Path::new(p)),
            None => {
                eprintln!("usage: jarvis-core wrap-keys <path>");
                std::process::ExitCode::from(2)
            }
        };
    }
    if argv.first().map(String::as_str) == Some("init-keys") {
        return match argv.get(1) {
            Some(p) => init_keys(std::path::Path::new(p)),
            None => {
                eprintln!("usage: jarvis-core init-keys <path>");
                std::process::ExitCode::from(2)
            }
        };
    }
    tracing_subscriber::fmt().with_target(false).init();
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return std::process::ExitCode::from(2);
        }
    };
    let cfg = match args.pg.config(&args.pg_user, &args.pg_db) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return std::process::ExitCode::from(2);
        }
    };
    let run = async {
        let ring = load_ring(&args.key_file)?;
        let store = Store::connect_runtime(&cfg, 16)?
            .with_cipher(Arc::new(jarvis_crypto::Cipher::new(ring)));
        let ttl = time::Duration::seconds(args.lease_ttl_secs);
        let daemon = Daemon::with_lease_ttl(store, Arc::new(SystemClock), None, ttl);
        // After a crash the previous instance's lease must expire first: wait for it, bounded.
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_secs(u64::try_from(args.lease_ttl_secs).unwrap_or(30) + 10);
        loop {
            match daemon.start().await {
                Ok(()) => break,
                Err(jarvis_core::ServeError::Store(jarvis_store::StoreError::Rejected(d)))
                    if d.code == "runtime.lease_held" && std::time::Instant::now() < deadline =>
                {
                    tracing::warn!("another Core holds the lease; waiting for it to expire");
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
        if let Some(owner) = &args.owner_principal {
            daemon
                .store()
                .ensure_owner(
                    owner,
                    &[
                        "conversation.create",
                        "conversation.ask",
                        "conversation.read",
                        "conversation.deliver",
                        "conversation.rename",
                        "conversation.archive",
                        "memory.write",
                        "memory.read",
                        "memory.correct",
                        "memory.delete",
                        "memory.export",
                        "memory.sensitive",
                        "tool.time.now",
                        "tool.calc.eval",
                        "tool.fs.list",
                        "tool.fs.read",
                        "tool.fs.stat",
                        "tool.fs.tree",
                        "tool.fs.search",
                        "tool.weather.now",
                        "tool.wiki.search",
                        "tool.web.search",
                        "tool.news.headlines",
                        "tool.fs.write",
                        "tool.fs.mkdir",
                        "tool.fs.move",
                        "tool.fs.delete",
                        "tool.calendar.event.create",
                        "tool.calendar.event.update",
                        "tool.calendar.event.delete",
                        "tool.gmail.draft.create",
                        "tool.gmail.draft.reply",
                        "tool.github.repos.list",
                        "tool.github.issues.list",
                        "tool.github.pulls.list",
                        "tool.github.repo.create",
                        "tool.github.issue.create",
                        "tool.github.issue.comment",
                        "tool.github.issue.close",
                        "tool.github.pull.close",
                        "tool.github.pull.merge",
                        "tool.approve",
                        "tool.cancel",
                        "tool.runs.read",
                        "tool.device.volume.get",
                        "tool.device.volume.set",
                        "tool.device.volume.mute",
                        "tool.device.window.layout",
                        "device.claim",
                        "device.report",
                        "connector.import",
                        "connector.auth",
                        "connector.read",
                        "connector.disconnect",
                        "agent.read",
                        "agent.decide",
                        "goal.read",
                        "goal.write",
                        "goal.decide",
                        "goal.activate",
                        "autonomy.read",
                        "autonomy.control",
                        "security.read",
                        "security.devices",
                        "system.read",
                        "settings.read",
                        "settings.request",
                    ],
                    time::OffsetDateTime::now_utc(),
                )
                .await?;
            tracing::info!(principal = %owner, "owner principal ready (conversation, memory and file-tool actions)");
            if args.sync.serve_principal.is_some() || args.sync.peer.is_some() {
                daemon.set_sync_owner(owner)?;
            }
            if let Some(p) = &args.sync.serve_principal {
                // The peer Core is a principal of its own: it may exchange memory and do nothing else.
                daemon
                    .store()
                    .ensure_owner(p, &["sync.exchange"], time::OffsetDateTime::now_utc())
                    .await?;
                tracing::info!(principal = %p, "sync enabled: a peer Core paired as this principal may exchange memory");
            }
            let proposed = daemon.register_builtin_agents(owner).await?;
            tracing::info!(
                proposed,
                "built-in sub-agents on record (awaiting the owner's approval)"
            );
        }
        if let Some(port) = args.google_api_port {
            daemon.set_google_api_test_port(port);
            tracing::warn!(port, "Google API calls redirected to a loopback test port");
        }
        if let Some(url) = &args.oauth_token_endpoint {
            daemon.set_oauth_test_endpoint(url)?;
            tracing::warn!("OAuth token endpoint overridden with a loopback test endpoint");
        }
        if let Some(dir) = &args.settings_inbox {
            daemon.set_settings_inbox(dir)?;
            tracing::info!(
                "settings inbox ready (requests from paired devices wait for the owner's approval)"
            );
        }
        if let Some(ws) = &args.workspace {
            daemon.set_workspace(ws)?;
            let n = daemon.reconcile_tool_runs().await?;
            tracing::info!(workspace = %ws.display(), reconciled = n, "tool workspace ready");
        }
        if let Some(dir) = &args.eval_dir {
            daemon.set_eval_dir(dir);
            tracing::info!(dir = %dir.display(), "benchmark summary directory set");
        }
        if let Some(dir) = &args.embed_model_dir {
            daemon.set_memory_embedder(dir)?;
            tracing::info!(dir = %dir.display(), "local embedding model loaded for memory search");
        }
        if let Some(nim) = &args.nim {
            configure_nim(&daemon, nim, args.owner_principal.as_deref()).await?;
        }
        if let Some(g) = &args.github {
            configure_github(&daemon, g, args.owner_principal.as_deref()).await?;
        }
        if let Some(w) = &args.web_search {
            configure_web_search(&daemon, w, args.owner_principal.as_deref()).await?;
        }
        if let Some(accept) = args.weather {
            configure_weather(&daemon, accept, args.owner_principal.as_deref()).await?;
        }
        #[cfg(unix)]
        let mut term = signal(SignalKind::terminate())?;
        let stop = async move {
            #[cfg(unix)]
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
        };
        let remote = match &args.remote {
            None => None,
            Some((addr, dir)) => {
                let id = jarvis_core::tls::Identity::load(dir, "core")?;
                let cfg = jarvis_core::tls::server_config(&id)?;
                let listener = jarvis_core::remote::bind(*addr).await?;
                tracing::info!(%addr, "remote listener enabled (mutual TLS, pinned identities)");
                let d = daemon.clone();
                Some(tokio::spawn(async move {
                    d.serve_remote(listener, cfg, std::future::pending::<()>())
                        .await
                }))
            }
        };
        let sync_task = match (&args.sync.peer, &args.sync.identity_dir) {
            (Some((addr, fp)), Some(dir)) => {
                let identity = jarvis_core::tls::Identity::load(dir, "sync")?;
                let peer = jarvis_core::sync_svc::Peer {
                    addr: *addr,
                    fingerprint: *fp,
                    identity: Arc::new(identity),
                    principal: args.sync.peer_principal.clone(),
                };
                let every = std::time::Duration::from_secs(args.sync.interval_secs);
                tracing::info!(%addr, "sync with the peer Core enabled");
                let d = daemon.clone();
                Some(tokio::spawn(async move {
                    jarvis_core::sync_svc::run(d, peer, every, std::future::pending::<()>()).await;
                }))
            }
            (Some(_), None) => return Err("--sync-peer needs --sync-identity-dir".into()),
            _ => None,
        };
        let mut proactive_task = None;
        if args.proactive.is_some() && args.telegram.is_none() {
            return Err("--proactive-* need a channel: pass --telegram-token-file (the app has no notice channel yet)".into());
        }
        let telegram = match &args.telegram {
            None => None,
            Some(t) => {
                let owner = args
                    .owner_principal
                    .clone()
                    .ok_or("--telegram-token-file needs --owner-principal")?;
                {
                    if jarvis_crypto::fsperm::is_exposed(&t.token_file)? {
                        return Err("the Telegram token file must not be readable by group or others (chmod 600)".into());
                    }
                }
                let token = std::fs::read_to_string(&t.token_file)?.trim().to_owned();
                if token.is_empty() {
                    return Err("the Telegram token file is empty".into());
                }
                tracing::info!(
                    allowed = t.allowed.len(),
                    "telegram bot enabled (long polling, allow-listed ids, private chats only)"
                );
                let cfg = jarvis_core::telegram::Config {
                    token,
                    allowed: t.allowed.clone(),
                    principal: owner,
                    test_port: t.test_port,
                    poll_secs: if t.test_port.is_some() { 1 } else { 25 },
                };
                if let Some(p) = args.proactive {
                    tracing::info!(
                        brief = p.brief_at_min.is_some(),
                        reminders = p.remind_lead_secs.is_some(),
                        security = p.security,
                        learn = p.learn,
                        "proactive notices enabled (calendar read-only, quiet hours and the autonomy switch apply)"
                    );
                    let (d, who, tg) = (daemon.clone(), cfg.principal.clone(), cfg.clone());
                    proactive_task = Some(tokio::spawn(async move {
                        jarvis_core::proactive::run(d, who, p, tg, std::future::pending::<()>())
                            .await
                    }));
                }
                let d = daemon.clone();
                Some(tokio::spawn(async move {
                    jarvis_core::telegram::run(d, cfg, std::future::pending::<()>()).await
                }))
            }
        };
        #[cfg(unix)]
        let workers = args.worker_socket.as_ref().map(|p| {
            let (d, p) = (daemon.clone(), p.clone());
            tokio::spawn(async move { d.serve_workers(&p, std::future::pending::<()>()).await })
        });
        #[cfg(not(unix))]
        let workers: Option<tokio::task::JoinHandle<Result<(), jarvis_core::ServeError>>> = None;
        #[cfg(unix)]
        let served = daemon
            .serve(args.socket.as_ref().ok_or("--socket is required")?, stop)
            .await;
        #[cfg(not(unix))]
        let served = {
            let file = args
                .endpoint_file
                .as_ref()
                .ok_or("--owner-endpoint-file is required")?;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let port = listener.local_addr()?.port();
            let mut raw = [0u8; 32];
            getrandom::fill(&mut raw).map_err(|_| "random generator unavailable")?;
            let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            write_endpoint_file(file, port, &token)?;
            let r = daemon.serve_loopback(listener, &token, stop).await;
            let _ = std::fs::remove_file(file);
            r
        };
        daemon.request_stop();
        if let Some(r) = remote {
            let _ = r.await;
        }
        if let Some(w) = workers {
            let _ = w.await;
        }
        if let Some(t) = telegram {
            t.abort();
        }
        if let Some(t) = sync_task {
            t.abort();
        }
        if let Some(p) = proactive_task {
            p.abort();
        }
        served?;
        Ok::<(), Box<dyn std::error::Error>>(())
    };
    match run.await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            error!(error = %e, "core terminated with an error");
            std::process::ExitCode::FAILURE
        }
    }
}
