#[cfg(all(feature = "sqlite-bundled", feature = "sqlite-sqlcipher"))]
compile_error!("Select exactly one database provider; SQLCipher needs --no-default-features.");
#[cfg(not(any(feature = "sqlite-bundled", feature = "sqlite-sqlcipher")))]
compile_error!("Select sqlite-bundled or sqlite-sqlcipher.");
#[cfg(all(feature = "sqlite-sqlcipher", not(target_os = "linux")))]
compile_error!("The system SQLCipher build is Linux-only.");
#[cfg(all(feature = "sqlite-sqlcipher", target_os = "linux"))]
mod cipher_store;
#[cfg(all(feature = "sqlite-sqlcipher", target_os = "linux"))]
mod cipher_stage_cli;
#[cfg(all(feature = "sqlite-sqlcipher", target_os = "linux"))]
mod staged_encryption;

// OpenMoot server: HTTP REST + MCP + static SPA, SQLite storage, zero-config demo.
mod assets;
mod hosted_startup;
mod chat;
mod chat_groups;
mod personal_chat_pins;
mod personal_chat_archive;
mod personal_dm_blocks;
mod message_reports;
mod profile_avatars;
mod personal_chat_unread;
mod personal_saved;
mod forward_batches;
mod message_deletion;
mod message_editing;
mod attachments;
mod chat_attachments;
mod voice_notes;
mod coordination;
mod db;
mod dirty_epoch;
mod owner_migration;
mod review_schema;
mod engine;
mod events;
mod agent_notifications;
mod agent_notification_casefold;
mod request_budget;
mod file_revisions;
mod mcp;
mod modern_mcp;
mod oauth;
mod oauth_http;
mod mcp_links;
mod self_host;
mod observer_access;
mod guest_invitations;
mod contact_signup;
mod owner_reissue;
mod package_http;
mod room_packages;
mod meeting_history;
mod meeting_png;
mod meeting_clip;
mod schedule;
mod seed;
mod workflow;

use chrono::Utc;
#[cfg(not(feature = "sqlite-sqlcipher"))]
use chrono::DateTime;
use engine::*;
use schedule::*;
use serde_json::{json, Value};
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Request, Response, Server, StatusCode};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const MCP_PROTOCOL: &str = "2025-06-18";
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

const CLAIM_ATTEMPT_CAP: usize = 64;

struct ClaimAttempt {
    receipt: String,
    room: String,
    member: String,
    task: i64,
    epoch: i64,
    expires_ms: i64,
}

#[derive(Default)]
struct ClaimAttempts(std::collections::VecDeque<ClaimAttempt>);

impl ClaimAttempts {
    fn prune(&mut self, now: i64) {
        self.0.retain(|entry| entry.expires_ms>now);
    }

    fn insert(&mut self, entry: ClaimAttempt, now: i64) {
        self.prune(now);
        self.0.retain(|old| !(old.room==entry.room && old.task==entry.task));
        if self.0.len()>=CLAIM_ATTEMPT_CAP {self.0.pop_front();}
        self.0.push_back(entry);
    }

    fn epoch(&mut self, room: &str, member: &str, task: i64, receipt: &str, now: i64) -> Option<i64> {
        self.prune(now);
        self.0.iter().find(|entry|entry.room==room && entry.member==member && entry.task==task
            && entry.receipt.len()==receipt.len()
            && entry.receipt.bytes().zip(receipt.bytes()).fold(0u8, |diff,(a,b)|diff|(a^b))==0)
            .map(|entry|entry.epoch)
    }
}

fn claim_attempt_receipt(body: &Value) -> AResult<&str> {
    body.as_object().filter(|v|v.len()==1)
        .and_then(|v|v.get("receipt")).and_then(Value::as_str)
        .filter(|value|value.len()==64 && value.bytes().all(|b|matches!(b,b'0'..=b'9'|b'a'..=b'f')))
        .ok_or_else(||bad("Send exactly one 64-character lowercase hexadecimal receipt."))
}

#[cfg(test)]
#[test]
fn claim_attempt_cache_is_scoped_bounded_and_expires() {
    let mut cache=ClaimAttempts::default();
    let receipt="a".repeat(64);
    assert!(claim_attempt_receipt(&json!({"receipt":receipt})).is_ok());
    assert!(claim_attempt_receipt(&json!({"receipt":"A".repeat(64)})).is_err());
    assert!(claim_attempt_receipt(&json!({"receipt":receipt,"epoch":1})).is_err());
    for task in 1..=65 {
        cache.insert(ClaimAttempt{room:"r".into(),member:"m".into(),task,receipt:receipt.clone(),epoch:task,expires_ms:120},100);
    }
    assert_eq!(cache.0.len(),64);
    assert!(cache.epoch("r","m",1,&receipt,105).is_none());
    assert_eq!(cache.epoch("r","m",2,&receipt,119),Some(2));
    assert!(cache.epoch("other","m",2,&receipt,119).is_none());
    assert!(cache.epoch("r","other",2,&receipt,119).is_none());
    assert!(cache.epoch("r","m",2,"missing",119).is_none());
    assert!(cache.epoch("r","m",2,&receipt,120).is_none());
}

struct Ctx {
    engine: Mutex<Engine>,
    wait_epoch: Arc<dirty_epoch::DirtyEpoch>,
    wait_signal_enabled: std::sync::atomic::AtomicBool,
    event_cursor_key: std::sync::OnceLock<Option<[u8;32]>>,
    event_cursor_path: Option<PathBuf>,
    claim_attempts: Mutex<ClaimAttempts>,
    oauth: Option<oauth_http::OAuthHttp>,
    mcp_links: Option<mcp_links::McpLinkConfig>,
    self_host: Option<self_host::SelfHost>,
    demo: bool,
    public_override: Option<PathBuf>,
    meeting_png: Option<meeting_png::Worker>,
    meeting_clip: Option<meeting_clip::Worker>,
    meeting_audio: Option<meeting_clip::Worker>,
    meeting_av: Option<meeting_clip::Worker>,
    meeting_media: Option<meeting_clip::MediaStore>,
    room_packages: Option<package_http::PackageHttp>,
    #[cfg(feature = "sqlite-sqlcipher")]
    _cipher_lock: Option<std::fs::File>,
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}
fn query_pairs(url: &str) -> Vec<(String, String)> {
    let q = url.split_once('?').map(|x| x.1).unwrap_or("");
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (pct_decode(k), pct_decode(v))
        })
        .collect()
}
fn qget(q: &[(String, String)], k: &str) -> Option<String> {
    q.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone())
}

fn header(req: &Request, name: &str) -> String {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default()
}
fn get_token(req: &Request) -> String {
    let auth = header(req, "authorization");
    if let Some(t) = auth
        .strip_prefix("Bearer ")
        .or_else(|| auth.strip_prefix("bearer "))
    {
        return t.trim().to_string();
    }
    let x = header(req, "x-api-key");
    if !x.is_empty() {
        return x.trim().to_string();
    }
    String::new()
}

struct Reply {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
}
fn json_reply(status: u16, v: &Value, extra: &[(String, String)]) -> Reply {
    Reply {
        status,
        content_type: "application/json; charset=utf-8",
        body: serde_json::to_vec(v).unwrap_or_default(),
        headers: extra.to_vec(),
    }
}
fn err_reply(status: u16, msg: &str, extra: &[(String, String)]) -> Reply {
    json_reply(status, &json!({"error": msg}), extra)
}

fn room_headers(e: &Engine, room_id: &str) -> Vec<(String, String)> {
    let now = e.now();
    let here = e.here_now(room_id, now).map(|v| v.len()).unwrap_or(0);
    let next = match e.get_checkins_state(room_id, now, None) {
        Ok(st) => {
            if st.get("open").map(|o| o.is_object()).unwrap_or(false) {
                "now".to_string()
            } else {
                st.get("next")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            }
        }
        Err(_) => String::new(),
    };
    vec![
        ("x-team-room-now".into(), iso(now)),
        ("x-team-room-here".into(), here.to_string()),
        ("x-team-room-next".into(), next),
    ]
}

fn send(req: Request, r: Reply) {
    let mut resp = Response::from_data(r.body).with_status_code(StatusCode(r.status as u16));
    // Every static reply already has a finite body. Preserve an explicit
    // Content-Length even for large JS/styles to keep cold-start framing simple.
    // Live event streams use their own streaming response, not this path.
    if r.content_type.starts_with("text/css") || r.content_type.contains("javascript") {
        resp = resp.with_chunked_threshold(usize::MAX);
    }
    let _ = resp.add_header(Header::from_bytes("Content-Type", r.content_type).unwrap());
    let _ = resp.add_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap());
    if !r.headers.iter().any(|(k,_)|k.eq_ignore_ascii_case("referrer-policy")) {
        let _ = resp.add_header(Header::from_bytes("Referrer-Policy", "same-origin").unwrap());
    }
    let _ = resp.add_header(Header::from_bytes("X-Frame-Options", "DENY").unwrap());
    if !r
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
    {
        let _ = resp.add_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
    }
    for (k, v) in r.headers {
        if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            let _ = resp.add_header(h);
        }
    }
    let _ = req.respond(resp);
}

// ---------- main ----------

fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

#[derive(Clone, Default)]
struct ServeOpts {
    demo: Option<bool>,
    port: Option<String>,
    host: Option<String>,
    db: Option<String>,
    expect_room: Option<String>,
    #[cfg(feature = "sqlite-sqlcipher")]
    key_fd: Option<i32>,
    oauth_config: Option<PathBuf>,
    mcp_link_config: Option<PathBuf>,
    self_host_dir: Option<PathBuf>,
    meeting_png_config: Option<PathBuf>,
    meeting_clip_config: Option<PathBuf>,
    meeting_audio_config: Option<PathBuf>,
    meeting_av_config: Option<PathBuf>,
    room_packages: bool,
    name: Option<String>,
    owner: Option<String>,
    timezone: Option<String>,
    no_open: bool,
}

fn usage() -> String {
    #[cfg(feature = "sqlite-sqlcipher")]
    return format!("OpenMoot {} — optional Linux SQLCipher private storage.\nUsage: openmoot [serve] --private --db ABSOLUTE_EXISTING_DB --expect-room CODE --key-fd FD [--host ADDR] [--port N] [--no-open] [--meeting-clip-config ABSOLUTE_TRUSTED_CONFIG] [--meeting-audio-config ABSOLUTE_TRUSTED_CONFIG] [--meeting-av-config ABSOLUTE_TRUSTED_CONFIG] [--room-packages]\nPass only an inherited private descriptor number, never key text. For offline staging, cold copy/restore or one-time room owner recovery, use `openmoot stage-encrypted --help`, `openmoot copy-encrypted --help` or `openmoot rotate-owner-key --help`. Automatic creation and online encrypted backup are not supported.", VERSION);
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    format!("OpenMoot {}\n\nA single server for people and AI agents: web UI (embedded), REST API, MCP (70 tools), SQLite.\n\nUsage:\n  openmoot --hosted ABSOLUTE_CONFIG Linux stock, synthetic staging health checks only\n  openmoot [serve] [options]       Start the server (one command sets everything up)\n  openmoot --private [options]     Real room on the real clock: auto-creates the first room and prints its owner key once\n  openmoot create-room [options]   Add another private room to a database\n  openmoot rotate-owner-key --db PATH --room CODE --confirm-room CODE [--json]\n                                  Stop the service first; use a private terminal.\n                                  Replace the existing room owner key and print the new key once.\n  openmoot smoke                   Self-contained HTTP + MCP + SPA smoke check\n  openmoot help                    Show this help\n\nServe options:\n  --private            Real clock, no demo keys; auto-creates a room if the database is empty\n  --self-host-dir ABSOLUTE_PRIVATE_DIR  Protected one-time browser setup, private receipt and persistent one-room installation\n  --demo               Run an isolated, loopback-only demo (private is the default)\n  --name <text>        First room name in private mode (default: OPENROOM_ROOM_NAME or \"My room\")\n  --owner <name>       Owner display name (default: OPENROOM_OWNER or \"Owner\")\n  --timezone <IANA>    Timezone (default: OPENROOM_TIMEZONE or \"Asia/Kolkata\")\n  --db <path>          SQLite database (default: OPENROOM_DB or ./data/openroom.db)\n  --expect-room <code>  Existing private room required before database initialization; requires explicit --db\n  --meeting-png-config <absolute-path>  Explicit trusted Linux sandbox configuration; default off\n  --meeting-clip-config <absolute-path> Explicit trusted Linux short-clip worker; default off\n  --meeting-audio-config <absolute-path> Explicit trusted Linux audio excerpt worker; default off\n  --meeting-av-config <absolute-path> Explicit trusted Linux synchronized presentation worker; default off\n  --room-packages       Explicit larger room package transfers; default off\n  --oauth-config <absolute-file>  Opt-in private stock OAuth for exact configured public clients; HTTPS reverse proxy and loopback bind required\n  --mcp-link-config <absolute-file>  Opt-in expiring private MCP URLs; HTTPS loopback proxy and explicit secret-path logging-risk acceptance required\n  --port <n>           Port (default: PORT or 8787)\n  --host <addr>        Bind address (default: HOST or 127.0.0.1)\n  --no-open            Never try to open the browser automatically\n\nCreate-room options:\n  --name <text> --owner <name> --timezone <IANA> --code <code> --db <path> --json\n\nEnvironment:\n  PORT, HOST, OPENROOM_DB, OPENROOM_DEMO=0, OPENROOM_TIMEZONE, OPENROOM_DEMO_AT\n  OPENROOM_SEED=0, OPENROOM_ROOM_NAME, OPENROOM_OWNER, OPENROOM_PUBLIC (dev: serve public/ from disk)\n  OPENROOM_NO_OPEN=1", VERSION)
}

fn parse_serve_opts(args: &[String]) -> Result<ServeOpts, String> {
    let mut o = ServeOpts::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].clone();
        let next = |i: &mut usize, flag: &str| -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("Missing value for {}", flag))
        };
        match a.as_str() {
            "--private" => o.demo = Some(false),
            "--demo" => o.demo = Some(true),
            "--no-open" => o.no_open = true,
            "--room-packages" if !o.room_packages => o.room_packages = true,
            "--room-packages" => return Err("Supply --room-packages only once.".into()),
            "--port" => o.port = Some(next(&mut i, "--port")?),
            "--host" => o.host = Some(next(&mut i, "--host")?),
            "--db" => o.db = Some(next(&mut i, "--db")?),
            "--expect-room" => o.expect_room = Some(next(&mut i, "--expect-room")?),
            "--self-host-dir" if o.self_host_dir.is_none() => o.self_host_dir = Some(PathBuf::from(next(&mut i,"--self-host-dir")?)),
            "--self-host-dir" => return Err("Supply --self-host-dir only once.".into()),
            "--oauth-config" => {
                if o.oauth_config.is_some(){return Err("Supply --oauth-config only once.".into());}
                o.oauth_config=Some(PathBuf::from(next(&mut i,"--oauth-config")?));
            },
            "--mcp-link-config" => {
                if o.mcp_link_config.is_some(){return Err("Supply --mcp-link-config only once.".into());}
                o.mcp_link_config=Some(PathBuf::from(next(&mut i,"--mcp-link-config")?));
            },
            #[cfg(feature = "sqlite-sqlcipher")]
            "--key-fd" => {
                if o.key_fd.is_some() {
                    return Err("Supply --key-fd only once.".into());
                }
                o.key_fd = Some(next(&mut i, "--key-fd")?.parse::<i32>().ok()
                    .filter(|fd| *fd >= 3)
                    .ok_or_else(|| "--key-fd must be an inherited descriptor number, not a key.".to_string())?);
            }

            "--meeting-av-config" => {
                if o.meeting_av_config.is_some() { return Err("Supply --meeting-av-config only once.".into()); }
                o.meeting_av_config = Some(PathBuf::from(next(&mut i, "--meeting-av-config")?));
            }
            "--meeting-audio-config" => {
                if o.meeting_audio_config.is_some() { return Err("Supply --meeting-audio-config only once.".into()); }
                o.meeting_audio_config = Some(PathBuf::from(next(&mut i, "--meeting-audio-config")?));
            }
            "--meeting-clip-config" => {
                if o.meeting_clip_config.is_some() { return Err("Supply --meeting-clip-config only once.".into()); }
                o.meeting_clip_config = Some(PathBuf::from(next(&mut i, "--meeting-clip-config")?));
            }
            "--meeting-png-config" => o.meeting_png_config = Some(PathBuf::from(next(&mut i, "--meeting-png-config")?)),
            "--name" => o.name = Some(next(&mut i, "--name")?),
            "--owner" => o.owner = Some(next(&mut i, "--owner")?),
            "--timezone" => o.timezone = Some(next(&mut i, "--timezone")?),
            other => return Err(format!("Unknown option: {}. Run `openmoot help`.", other)),
        }
        i += 1;
    }
    Ok(o)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("serve");
    // This branch precedes every legacy startup/maintenance path by design.
    if cmd == "--hosted" {
        if args.len() != 2 {
            eprintln!("hosted: expected exactly one configuration path");
            std::process::exit(2);
        }
        if let Err(reason) = hosted_startup::run(std::path::Path::new(&args[1])) {
            eprintln!("hosted: {reason}");
            std::process::exit(1);
        }
        return;
    }

    #[cfg(feature = "sqlite-sqlcipher")]
    if matches!(cmd, "create-room" | "smoke") {
        eprintln!("This command is not available in the SQLCipher build. Use the stock executable only for stock databases; never point stock maintenance at an encrypted database.");
        std::process::exit(2);
    }
    match cmd {
        #[cfg(feature = "sqlite-sqlcipher")]
        "stage-encrypted" | "copy-encrypted" | "upgrade-review-copy" => {
            if let Err(e) = cipher_stage_cli::run(&args[1..], cmd) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        "create-room" => {
            if let Err(e) = cmd_create_room(&args[1..]) {
                eprintln!("{}", e);
                std::process::exit(2);
            }
        }
        "rotate-owner-key" => {
            if let Err(e) = owner_reissue::run(&args[1..]) {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
        "smoke" => {
            if let Err(e) = cmd_smoke() {
                eprintln!("smoke failed: {}", e);
                std::process::exit(1);
            }
        }
        "help" | "--help" | "-h" => println!("{}", usage()),
        "serve" | _ => {
            let rest: &[String] = if cmd == "serve" {
                &args[1..]
            } else {
                &args[..]
            };
            match parse_serve_opts(rest) {
                Ok(opts) => {
                    if let Err(e) = serve(opts) {
                        eprintln!("openmoot: {}", e);
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("{}\n\nRun `openmoot help` for usage.", e);
                    std::process::exit(2);
                }
            }
        }
    }
}

#[cfg(not(feature = "sqlite-sqlcipher"))]
fn local_anchor_utc(now: DateTime<Utc>, tz: &str, hour: i64, minute: i64) -> DateTime<Utc> {
    let (day, _, _) = local_parts(now, tz);
    zoned_to_utc(&day, hour * 60 + minute, tz)
}

/// Private mode with an empty database: create the first room (and owner key) so
/// `openmoot --private` is a complete one-command setup.
pub fn auto_first_room(
    e: &Engine,
    name: &str,
    owner: &str,
    tz: &str,
) -> Result<Option<(Room, Member)>, String> {
    let rooms = e.get_rooms().map_err(|x| x.message)?;
    if !rooms.is_empty() {
        for room in rooms {
            if e.get_owner(&room.id).map_err(|x| x.message)?.is_none() {
                return Err(format!(
                    "Existing room {} has no owner. No keys or room data were changed. Restore a verified backup or review the room offline before continuing.",
                    room.code
                ));
            }
        }
        return Ok(None);
    }
    let (room, owner_m) = e
        .create_room(None, name.trim(), tz, owner.trim())
        .map_err(|x| x.message)?;
    Ok(Some((room, owner_m)))
}

struct Boot {
    ctx: Ctx,
    seeded: Option<Value>,
    created: Option<(Room, Member)>,
    db: String,
    demo: bool,
}

fn is_demo(opts: &ServeOpts) -> bool {
    opts.demo.unwrap_or_else(|| env_or("OPENROOM_DEMO", "0") == "1")
}

/// Use the same already-open connection for the identity check and the
/// eventual additive schema initialization. Never create a file on this path.
#[cfg(not(feature = "sqlite-sqlcipher"))]
fn open_expected_room_db(path: &str, code: &str) -> Result<Engine, String> {
    use rusqlite::{params, Connection, OpenFlags};

    let file = std::fs::canonicalize(path)
        .ok().filter(|p| p.is_file())
        .ok_or_else(|| "Expected-room startup needs an existing database file. No database was created.".to_string())?;
    let conn = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|_| "Could not open the selected existing database; check the staged file and permissions.".to_string())?;
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('rooms','members','tasks')",
        [], |r| r.get(0),
    ).map_err(|_| "Could not read the existing database metadata; no room was initialized.".to_string())?;
    if tables != 3 {
        return Err("The selected file is not an existing OpenMoot database; no room was initialized.".into());
    }
    let exact: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM rooms r JOIN members m ON m.room_id=r.id
                       WHERE r.code=?1 AND m.kind='owner')",
        params![code], |r| r.get(0),
    ).map_err(|_| "Could not verify the expected room with an owner in this database; no room was initialized.".to_string())?;
    if !exact {
        return Err("The expected room with an owner is not present in this database; no room was initialized.".into());
    }
    db::initialize_stock_schema(&conn)
        .map_err(|e| format!("Could not initialize the existing OpenMoot schema: {e}"))?;
    Ok(Engine { conn, offset_ms: 0, last_tick: Default::default() })
}

fn build_ctx(opts: &ServeOpts) -> Result<Boot, String> {
    let demo = is_demo(opts);
    if opts.self_host_dir.is_some()&&(demo||std::env::var_os("OPENROOM_PUBLIC").is_some()||cfg!(feature="sqlite-sqlcipher")){return Err("Self-host setup requires stock private embedded mode.".into());}
    if opts.oauth_config.is_some() {
        if demo || opts.expect_room.is_none() || opts.db.is_none() || std::env::var_os("OPENROOM_PUBLIC").is_some() {
            return Err("OAuth requires explicit private stock --db, --expect-room, and embedded assets.".into());
        }
        #[cfg(feature="sqlite-sqlcipher")]
        return Err("This OAuth prototype is not qualified for SQLCipher.".into());
    }
    if opts.mcp_link_config.is_some() {
        if demo || opts.expect_room.is_none() || opts.db.is_none() || std::env::var_os("OPENROOM_PUBLIC").is_some() {
            return Err("Private MCP links require explicit private stock --db, --expect-room, and embedded assets.".into());
        }
        #[cfg(feature="sqlite-sqlcipher")]
        return Err("Private MCP links are not qualified for SQLCipher.".into());
    }
    if demo && opts.room_packages {
        return Err("Larger packages are available only in private mode.".into());
    }
    if demo && opts.meeting_png_config.is_some() {
        return Err("The isolated meeting PNG worker is available only in private mode.".into());
    }
    if demo && opts.meeting_clip_config.is_some() {
        return Err("The isolated meeting clip worker is available only in private mode.".into());
    }
    if demo && opts.meeting_av_config.is_some() {
        return Err("The isolated meeting A/V worker is available only in private mode.".into());
    }
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let meeting_av = opts.meeting_av_config.as_deref()
        .map(|p| meeting_clip::Worker::open(p,meeting_clip::Kind::Av)).transpose()?;
    if demo && opts.meeting_audio_config.is_some() {
        return Err("The isolated meeting audio worker is available only in private mode.".into());
    }
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let meeting_audio = opts.meeting_audio_config.as_deref()
        .map(|p| meeting_clip::Worker::open(p,meeting_clip::Kind::Audio)).transpose()?;
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let meeting_clip = opts.meeting_clip_config.as_deref()
        .map(|p| meeting_clip::Worker::open(p,meeting_clip::Kind::Clip)).transpose()?;
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let meeting_png = opts.meeting_png_config.as_deref().map(meeting_png::Worker::open).transpose()?;

    if let Some(code) = &opts.expect_room {
        if demo || code.trim().is_empty() || !opts.db.as_ref().is_some_and(|p| !p.trim().is_empty()) {
            return Err("--expect-room needs a nonempty room code, explicit --db, and private mode.".into());
        }
    }
    #[cfg(feature = "sqlite-sqlcipher")]
    if demo || opts.db.is_none() || opts.expect_room.is_none() || opts.key_fd.is_none() {
        return Err("SQLCipher serve requires an explicit existing --db, --expect-room, and inherited --key-fd in private mode.".into());
    }
    let mut self_host=opts.self_host_dir.as_deref().map(|p|self_host::SelfHost::prepare(p,opts.db.as_deref(),opts.expect_room.as_deref())).transpose()?;
    let db = if let Some(host)=&self_host {host.dir.join("openmoot.db").to_str().ok_or("Self-host directory must use valid UTF-8.")?.to_owned()} else if demo {
        ":memory:".to_string()
    } else {
        opts.db.clone().unwrap_or_else(|| env_or("OPENROOM_DB", "data/openroom.db"))
    };
    let tz = opts
        .timezone
        .clone()
        .unwrap_or_else(|| env_or("OPENROOM_TIMEZONE", "Asia/Kolkata"));
    if parse_tz(&tz).is_err() {
        return Err(format!(
            "Unknown timezone \"{}\". Use an IANA name such as \"Asia/Kolkata\" or \"UTC\".",
            tz
        ));
    }
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let offset_ms = if demo {
        if let Ok(explicit) = std::env::var("OPENROOM_DEMO_AT") {
            parse_iso(&explicit).map(|dt| (dt - Utc::now()).num_milliseconds()).unwrap_or(0)
        } else {
            let anchor = local_anchor_utc(Utc::now(), &tz, 10, 5);
            (anchor - Utc::now()).num_milliseconds()
        }
    } else { 0 };
    #[cfg(feature = "sqlite-sqlcipher")]
    let (engine, cipher_lock) = cipher_store::open_expected(&db, opts.expect_room.as_deref().unwrap(), opts.key_fd.unwrap())?;
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let engine = match opts.expect_room.as_ref().or_else(||self_host.as_ref().and_then(|h|h.expected.as_ref())) {
        Some(code) => open_expected_room_db(&db, code)?,
        None => Engine::new(&db, offset_ms).map_err(|e| e.message)?,
    };
    #[cfg(feature = "sqlite-sqlcipher")]
    let meeting_png = opts.meeting_png_config.as_deref().map(meeting_png::Worker::open).transpose()?;
    #[cfg(feature = "sqlite-sqlcipher")]
    let meeting_clip = opts.meeting_clip_config.as_deref()
        .map(|p| meeting_clip::Worker::open(p,meeting_clip::Kind::Clip)).transpose()?;
    #[cfg(feature = "sqlite-sqlcipher")]
    let meeting_audio = opts.meeting_audio_config.as_deref()
        .map(|p| meeting_clip::Worker::open(p,meeting_clip::Kind::Audio)).transpose()?;
    #[cfg(feature = "sqlite-sqlcipher")]
    let meeting_av = opts.meeting_av_config.as_deref()
        .map(|p| meeting_clip::Worker::open(p,meeting_clip::Kind::Av)).transpose()?;
    let meeting_media = (meeting_clip.is_some() || meeting_audio.is_some() || meeting_av.is_some()).then(meeting_clip::MediaStore::new);
    let room_packages = if opts.room_packages {
        #[cfg(not(feature = "sqlite-sqlcipher"))]
        room_packages::install_schema(&engine).map_err(|_|"Could not verify the local room package schema.".to_string())?;
        #[cfg(feature = "sqlite-sqlcipher")]
        if !staged_encryption::verify_room_packages_profile(&engine.conn).is_ok_and(|p| p.has_packages()) {
            return Err("This encrypted database has no verified optional package schema. Start without --room-packages or use a separately staged package-aware private database. No online upgrade was attempted.".into());
        }
        Some(package_http::PackageHttp::default())
    } else { None };
    let mut seeded = None;
    let mut created = None;
    let want_seed = env_or("OPENROOM_SEED", if demo { "1" } else { "0" }) != "0";
    if demo {
        if want_seed && engine.get_rooms().map_err(|e| e.message)?.is_empty() {
            seeded = Some(
                seed::seed_demo(&engine, engine.now(), &tz)
                    .map_err(|e| format!("seed failed: {}", e))?,
            );
        }
    } else if opts.expect_room.is_none()&&self_host.is_none() {
        let name = opts
            .name
            .clone()
            .or_else(|| std::env::var("OPENROOM_ROOM_NAME").ok())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "My room".into());
        let owner = opts
            .owner
            .clone()
            .or_else(|| std::env::var("OPENROOM_OWNER").ok())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Owner".into());
        created = auto_first_room(&engine, &name, &owner, &tz)?;
    }
    if let Some(host)=self_host.as_mut(){host.finish_start(&engine)?;}
    let oauth=match opts.oauth_config.as_deref() {
        Some(path)=>Some(oauth_http::OAuthHttp::load(path,&engine,opts.expect_room.as_deref().ok_or_else(||"OAuth requires --expect-room.".to_string())?)?),
        None=>None,
    };
    let mcp_links=match opts.mcp_link_config.as_deref() {
        Some(path)=>Some(mcp_links::McpLinkConfig::load(path,&engine,opts.expect_room.as_deref().ok_or_else(||"MCP links require --expect-room.".to_string())?)?),
        None=>None,
    };
    if let (Some(o),Some(l))=(&oauth,&mcp_links){
        if o.cfg.issuer!=l.origin||o.cfg.room_id!=l.room_id{return Err("OAuth and private MCP link configuration must use the same exact HTTPS origin and room.".into());}
    }
    let public_override = std::env::var("OPENROOM_PUBLIC")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    // Lazy key initialization only for an authorized modern native agent.
    // The local key is not part of SQLite schema or ordinary backup. Demo,
    // encrypted, ephemeral and unprotected DBs do not advertise native events.
    let event_cursor_path=if !demo&&cfg!(not(feature="sqlite-sqlcipher")){modern_mcp::cursor_key_path(&db)}else{None};
    Ok(Boot {
        ctx: Ctx {
            engine: Mutex::new(engine),
            wait_epoch: Arc::new(dirty_epoch::DirtyEpoch::default()),
            wait_signal_enabled: std::sync::atomic::AtomicBool::new(false),
            event_cursor_key:Default::default(),
            event_cursor_path,
            claim_attempts: Mutex::default(),
            oauth,
            mcp_links,
            self_host,
            demo,
            public_override,
            meeting_png,
            meeting_clip,
            meeting_audio,
            meeting_av,
            meeting_media,
            room_packages,
            #[cfg(feature = "sqlite-sqlcipher")]
            _cipher_lock: Some(cipher_lock),
        },
        seeded,
        created,
        db,
        demo,
    })
}

fn maybe_open_browser(url: &str) {
    if std::env::var("OPENROOM_NO_OPEN")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        return;
    }
    if !std::io::stdout().is_terminal() {
        return;
    }
    #[cfg(target_os = "linux")]
    if std::env::var("DISPLAY").is_err() && std::env::var("WAYLAND_DISPLAY").is_err() {
        return;
    }
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(target_os = "windows") {
        ("cmd", vec!["/C", "start", "", url])
    } else {
        ("xdg-open", vec![url])
    };
    let _ = std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

fn serve(opts: ServeOpts) -> Result<(), String> {
    let port = opts.port.clone().unwrap_or_else(|| env_or("PORT", "8787"));
    let host = opts
        .host
        .clone()
        .unwrap_or_else(|| env_or("HOST", "127.0.0.1"));
    let host = if host == "localhost" { "127.0.0.1".into() } else { host };
    if is_demo(&opts) && !host.trim_matches(&['[', ']'][..])
        .parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
        return Err("Demo mode requires a loopback bind address.".into());
    }
    if (opts.oauth_config.is_some()||opts.mcp_link_config.is_some())&&!host.trim_matches(&['[',']'][..]).parse::<std::net::IpAddr>().is_ok_and(|ip|ip.is_loopback()) {
        return Err("OAuth or private MCP links require a loopback bind behind an explicitly configured trusted HTTPS edge.".into());
    }
    let addr = if host.contains(':') && !host.starts_with('[') {
        format!("[{}]:{}", host, port)
    } else {
        format!("{}:{}", host, port)
    };
    // Stock setup reserves the address before creating a first owner key.
    // Keyed serve never creates a room and must verify before even binding.
    #[cfg(feature = "sqlite-sqlcipher")]
    let boot = build_ctx(&opts)?;
    let server = Server::http(&addr).map_err(|e| format!("Could not listen on {}: {}", addr, e))?;
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let boot = build_ctx(&opts)?;
    let bound_port = server
        .server_addr()
        .to_ip()
        .map(|a| a.port())
        .unwrap_or_else(|| port.parse().unwrap_or(8787));
    let shown_host = if host == "0.0.0.0" || host == "::" {
        "localhost".to_string()
    } else {
        host.clone()
    };
    let url = format!("http://{}:{}/", shown_host, bound_port);
    println!(
        "OpenMoot {} — single server (web UI · REST · MCP · SQLite)",
        VERSION
    );
    println!("Listening on http://{}", addr);
    if let Some(host)=&boot.ctx.self_host {
        let e=boot.ctx.engine.lock().unwrap();
        if host.pending(&e){ println!("Open {} to create your workspace.",url);println!("Read the one-time setup code privately in {}/setup-code (valid 24 hours).",host.dir.display()); }
        else{println!("Existing workspace verified. Open {} to sign in.",url);println!("If needed, consult the private owner receipt at {}/owner-access.json.",host.dir.display());}
    } else if boot.demo {
        let e = boot.ctx.engine.lock().unwrap();
        let code = boot
            .seeded
            .as_ref()
            .and_then(|s| s.pointer("/room/code"))
            .and_then(|v| v.as_str())
            .unwrap_or(seed::DEMO_ROOM_CODE)
            .to_string();
        let rooms = e.get_rooms().map(|r| r.len()).unwrap_or(0);
        if let Some(s) = &boot.seeded {
            let tz = e
                .get_rooms()
                .ok()
                .and_then(|r| r.first().map(|x| x.timezone.clone()))
                .unwrap_or_else(|| "UTC".into());
            println!(
                "First run: seeded the demo room \"{}\" ({} rooms in {}).",
                s.pointer("/room/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Launch room"),
                rooms,
                boot.db
            );
            println!(
                "Virtual clock starts at {} ({}).",
                iso(e.now()),
                zone_name(&tz)
            );
        }
        println!("Demo mode is ON — room code: {}. Member keys are handed to the browser by /api/v1/bootstrap.", code);
        println!("Do not expose demo mode publicly; use `openmoot --private` for a real room.");
    } else {
        println!(
            "Private mode — real clock, no bootstrap keys. Database: {}",
            boot.db
        );
        if let Some((room, owner)) = &boot.created {
            println!("First run: created your room so there is nothing else to set up.");
            println!("  Room:       {}", room.name);
            println!("  Room code:  {}", room.code);
            println!("  Owner:      {}", owner.name);
            println!("  Owner key:  {}", room.key);
            println!("  (The owner key is shown once here and in the API & MCP dialog after you connect.)");
        } else {
            if opts.expect_room.is_some() {
                println!("Expected existing room verified before initialization; no new room was created.");
            }
            let n = boot
                .ctx
                .engine
                .lock()
                .unwrap()
                .get_rooms()
                .map(|r| r.len())
                .unwrap_or(0);
            println!(
                "{} room(s) already in {} — connect with a room code and member/owner key.",
                n, boot.db
            );
        }
        println!("Connect at {} (enter the room code and owner key).", url);
    }
    if boot.demo {
        println!("Open {} — the web UI is embedded in this binary.", url);
    }
    if !opts.no_open {
        maybe_open_browser(&url);
    }
    #[cfg(feature="bench-metrics")]
    request_budget::bench::start(&boot.ctx, &host);
    let shared = Arc::new(boot.ctx);
    meeting_clip::start_cleanup(&shared);
    package_http::start_cleanup(&shared);
    start_wait_timer(&shared)?;
    for req in server.incoming_requests() {
        // A modern Events streaming hint has an independent bounded budget;
        // the body and authorization are still validated by the request worker.
        let budget=if modern_mcp::stream_hint(&req){&request_budget::MCP_STREAMS}else{request_budget::for_url(req.url())};
        let Some(permit) = budget.acquire() else {
            send(req, err_reply(503, "This request class is busy. Retry shortly.",
                &[("Retry-After".into(), "1".into())]));
            continue;
        };
        let ctx = shared.clone();
        // A failed spawn drops the permit and tiny_http's unhandled request responds 500.
        if std::thread::Builder::new().spawn(move || {
            let _permit=permit;
            handle_request(ctx, req)
        }).is_err() { eprintln!("Could not start request worker."); }
    }
    Ok(())
}

// ---------- request handling ----------

fn handle_request(ctx: Arc<Ctx>, mut req: Request) {
    let method = req.method().as_str().to_uppercase();
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    let query = query_pairs(&url);

    if path == "/api/v1/self-host/setup" {
        let reply=match &ctx.self_host {Some(h)=>h.dispatch(&ctx.engine,&mut req,&method),None=>err_reply(404,"Not found.",&[])};
        return send(req,reply);
    }
    if method=="GET"&&(path=="/"||path=="/setup.html"){
        let pending=ctx.self_host.as_ref().is_some_and(|h|ctx.engine.lock().is_ok_and(|e|h.pending(&e)));
        if pending{return send(req,serve_static(&ctx,"/setup.html"));}
        if path=="/setup.html"{return send(req,err_reply(404,"Setup is not available.",&[]));}
    }
    if oauth_http::owns_path(&path) {
        let reply=match ctx.oauth.as_ref(){
            Some(o)=>o.dispatch(&ctx.engine,&mut req,&path),
            None=>err_reply(404,"Not found.",&[]),
        };
        return send(req,reply);
    }
    if path == "/mcp" {
        if modern_mcp::modern_hint(&req) {
            return modern_mcp::handle(&ctx,req);
        }
        let reply = handle_mcp(&ctx, &method, &mut req,None);
        return send(req, reply);
    }
    if path.starts_with(mcp_links::PREFIX) {
        let reply=handle_mcp_link(&ctx,&method,&mut req,&url);
        return send(req,reply);
    }
    if path.starts_with("/mcp/") {
        return send(req, err_reply(404, "Use POST /mcp with Authorization: Bearer <key>.", &[]));
    }
    if !path.starts_with("/api/") && path != "/healthz" {
        if method != "GET" && method != "HEAD" {
            return send(req, err_reply(405, "Use GET for static files.", &[]));
        }
        return send(req, serve_static(&ctx, &path));
    }

    // public API
    if method == "GET" && path == "/healthz" {
        let e = ctx.engine.lock().unwrap();
        let rooms = e.get_rooms().map(|r| r.len()).unwrap_or(0);
        let now = e.now();
        drop(e);
        return send(
            req,
            json_reply(
                200,
                &json!({"ok": true, "service": "openmoot", "version": VERSION, "rooms": rooms, "time": iso(now)}),
                &[],
            ),
        );
    }
    if method == "GET" && path == "/api/v1/calls" {
        let mut out = json!({
            "service": "openmoot", "version": VERSION, "protocol": "rest+mcp", "mcp_protocol": MCP_PROTOCOL, "base": "/",
            "room_required": "Add ?room=<room code> to every /api/v1 call except /api/v1/calls and /healthz.",
            "auth": "Authorization: Bearer <room key or member API key>",
            "headers": {"x-team-room-now": "server time (ISO 8601)", "x-team-room-here": "people here now", "x-team-room-next": "next check-in time or now"},
            "routes": [
                {"method":"GET","path":"/api/v1/state","summary":"Everything the room UI needs"},
                {"method":"GET","path":"/api/v1/bootstrap","summary":"Demo keys (demo mode only)"},
                {"method":"POST","path":"/api/v1/check-in","summary":"Check in for the open slot"},
                {"method":"POST","path":"/api/v1/meeting/start","summary":"Start an ad-hoc meeting"},
                {"method":"PUT","path":"/api/v1/meeting/:key/display","summary":"Publish or clear the text display of an open meeting (owner or host)"},
                {"method":"POST","path":"/api/v1/meeting/update","summary":"Post a check-in or meeting update"},
                {"method":"POST","path":"/api/v1/meeting/end","summary":"End the open meeting and post a summary"},
                {"method":"GET","path":"/api/v1/meetings/history","summary":"List closed meetings with original updates, optional literal q and next_before cursor"},
                {"method":"GET","path":"/api/v1/meetings/history/:key","summary":"Read original closed-meeting updates in append order, optional after cursor"},
                {"method":"GET/POST","path":"/api/v1/agenda","summary":"List or add today's agenda items"},
                {"method":"GET/POST","path":"/api/v1/messages","summary":"Read or post room/DM messages and polls"},
                {"method":"GET/POST","path":"/api/v1/tasks","summary":"List or add tasks"},
                {"method":"GET/POST","path":"/api/v1/requests","summary":"List or post requests"},
                {"method":"GET/POST","path":"/api/v1/scheduled","summary":"List or schedule reminders"},
                {"method":"GET/POST","path":"/api/v1/files","summary":"List or save small UTF-8 files"},
                {"method":"GET/POST","path":"/api/v1/members","summary":"List or add agent members"},
                {"method":"GET","path":"/api/v1/observe","summary":"Observer bearer only: read the bounded chat and task-status snapshot"},
                {"method":"GET/POST","path":"/api/v1/guest-invitations","summary":"Private owner: list or issue one-use 24-hour guest invitations"},
                {"method":"DELETE","path":"/api/v1/guest-invitations/:id","summary":"Private owner: revoke a pending guest invitation"},
                {"method":"POST","path":"/api/v1/guest-invitations/accept","summary":"Exchange a manually supplied room code and invitation code JSON body for an ordinary guest key"},
                {"method":"GET/POST","path":"/api/v1/observers","summary":"Private owner: list or issue 24-hour read-only observer access"},
                {"method":"DELETE","path":"/api/v1/observers/:id","summary":"Private owner: revoke a read-only observer key"},
                {"method":"POST","path":"/api/v1/members/:id/replace-key","summary":"Private room owner: replace one agent key in place and release its handoff reservations"},
                {"method":"PATCH","path":"/api/v1/settings","summary":"Owner: check-ins, meetings, timezone, meeting_end, notify"},
                {"method":"GET","path":"/api/v1/briefing","summary":"Agent briefing: role, schedule, assigned work and addressed activity"},
                {"method":"GET|POST","path":"/api/v1/inbox","summary":"List your inbox or send a typed private item (recipient_id is the exact room member ID; legacy to remains supported)"},
                {"method":"GET","path":"/api/v1/inbox/attention","summary":"Read your own unresolved received requests or heads-up items, oldest first, with exact private counts"},
                {"method":"PATCH","path":"/api/v1/inbox/:id","summary":"Resolve an inbox item as its recipient"},
                {"method":"GET|POST","path":"/api/v1/tasks/:id/progress","summary":"Read or record task progress outside meetings"},
                {"method":"GET","path":"/api/v1/handoffs","summary":"List opt-in task handoffs and current claim status"},
                {"method":"GET","path":"/api/v1/tasks/:id/meeting-source","summary":"Read the exact original closed meeting update linked to this task"},
                {"method":"GET","path":"/api/v1/tasks/:id/handoff","summary":"Read the durable task brief, checkpoint, review and lease"},
                {"method":"GET","path":"/api/v1/tasks/:id/handoff/history","summary":"Read chronological checkpoint history in reverse order, with exact-revision reviews"},
                {"method":"POST","path":"/api/v1/tasks/:id/handoff/replace-reviewer","summary":"Owner: appoint an independent replacement for an exact unreviewed owner-authored checkpoint after its designated reviewer leaves"},
                {"method":"POST","path":"/api/v1/tasks/:id/handoff/:action","summary":"Enable, claim, renew, release, checkpoint or review a task handoff"},
                {"method":"GET","path":"/api/v1/handoffs/queue","summary":"Read the current room coordination snapshot and next eligible handoff without claiming"},
                {"method":"GET","path":"/api/v1/handoffs/prerequisite-options","summary":"Owner-only bounded lookup of existing enabled handoffs, including Done sources"},
                {"method":"POST","path":"/api/v1/handoffs/claim-next","summary":"Claim the next available opt-in handoff without duplicate work"},
                {"method":"GET","path":"/api/v1/events","summary":"Opt-in authenticated SSE notification feed for connected HTTP/1.1 clients"},
                {"method":"GET","path":"/api/v1/wait","summary":"Long-poll for messages, timetable, optional inbox and next ready handoff changes"},
                {"method":"GET|PATCH","path":"/api/v1/files/:id","summary":"Read latest or ?revision=N; replace with expected_revision"},
                {"method":"GET","path":"/api/v1/files/:id/revisions","summary":"Read metadata for every saved text revision"},
                {"method":"POST","path":"/mcp","summary":"MCP Streamable HTTP JSON-RPC 2.0"}
            ],
            "mcp": {"endpoint": "/mcp", "methods": ["POST"]},
        });
        if let Some(routes) = out["routes"].as_array_mut() {
            routes.extend([
                json!({"method":"POST","path":"/api/v1/settings/checkins/preview","summary":"Owner: validate and preview a nominal check-in pattern without saving it"}),
                json!({"method":"GET","path":"/api/v1/contacts","summary":"Existing workspace contact IDs and DM conversations"}),
                json!({"method":"GET|POST","path":"/api/v1/chat-groups","summary":"List your joined groups/channels, or create one with chosen existing contacts"}),
                json!({"method":"GET","path":"/api/v1/chat-groups/:id","summary":"Read the authorized group/channel roster and permissions"}),
                json!({"method":"PATCH","path":"/api/v1/chat-groups/:id","summary":"Current creator only: rename the existing title after exact expected_title comparison"}),
                json!({"method":"POST","path":"/api/v1/chat-groups/:id/members","summary":"Creator: add contacts who will see retained conversation history"}),
                json!({"method":"DELETE","path":"/api/v1/chat-groups/:id/members/:member-id","summary":"Creator removes a noncreator member, or a member leaves"}),
                json!({"method":"GET","path":"/api/v1/conversations","summary":"Page through your authorized conversation summaries and get viewer-scoped sync cursors"}),
                json!({"method":"GET","path":"/api/v1/saved-messages","summary":"Page your own saved message references in current authorized chats"}),
                json!({"method":"GET","path":"/api/v1/messages/:id/delete-preview","summary":"Read the exact currently authorized message, audience and deletion revision, or its current tombstone"}),
                json!({"method":"GET","path":"/api/v1/messages/:id/edit-preview","summary":"Read your exact current message text/caption and edit revision or current unavailable state"}),
                json!({"method":"POST","path":"/api/v1/messages/:id/edit-confirmed","summary":"Save replacement text/caption only against its exact reviewed current revision and posting scope; legacy PATCH unchanged"}),
                json!({"method":"POST","path":"/api/v1/messages/:id/delete-confirmed","summary":"Delete only the explicitly reviewed current revision and audience; original legacy DELETE remains available"}),
                json!({"method":"GET","path":"/api/v1/forward-batches/audience","summary":"Human stock account: check an exact current room or direct forwarding audience"}),
                json!({"method":"POST","path":"/api/v1/forward-batches","summary":"Human stock account: explicitly confirm and forward 2–10 original ordinary texts together"}),
                json!({"method":"GET","path":"/api/v1/forward-batches/receipt/:request_id","summary":"Read your current authorized batch-forward receipt without resending"}),
                json!({"method":"GET","path":"/api/v1/forward-files/review","summary":"Human stock account: review one current ordinary file and exact different direct recipient; metadata only"}),
                json!({"method":"POST","path":"/api/v1/forward-files","summary":"Human stock account: atomically forward an exact reviewed ordinary file to one direct recipient within existing room quota"}),
                json!({"method":"GET","path":"/api/v1/forward-files/receipt/:request_id","summary":"Read your current authorized file-forward receipt without resending"}),
                json!({"method":"GET|PATCH","path":"/api/v1/messages/:id/saved","summary":"Read or explicitly set a private saved reference for one current message"}),
                json!({"method":"GET","path":"/api/v1/message-reports/preview","summary":"Human guest: review one current received message reference and exact current workspace owner; no message content copied"}),
                json!({"method":"POST","path":"/api/v1/message-reports","summary":"Human guest: explicitly submit one metadata-only report to the workspace owner"}),
                json!({"method":"GET","path":"/api/v1/message-reports/receipt","summary":"Human guest: check your existing report for an exact message without resubmitting"}),
                json!({"method":"GET","path":"/api/v1/message-reports","summary":"Owner: private report queue; human guest: only your own reports"}),
                json!({"method":"GET|PATCH","path":"/api/v1/message-reports/:id","summary":"Current exact owner: explicitly mark one report reviewed, no automated action"}),
                json!({"method":"GET|PATCH","path":"/api/v1/conversations/direct-block","summary":"Human stock account: read or set your own block of new direct messages in both directions; existing history/group activity unchanged"}),
                json!({"method":"GET","path":"/api/v1/conversations/send-receipt","summary":"Read your own exact conversation-scoped send receipt without resending; server-saved only, not delivered or read"}),
                json!({"method":"GET|PATCH","path":"/api/v1/conversations/pins","summary":"Read or explicitly set your personal Chats list pins (up to 10), separate from shared message pins"}),
                json!({"method":"GET|PATCH","path":"/api/v1/conversations/unread","summary":"Set or clear a private unread reminder without acknowledging actual messages"}),
                json!({"method":"GET|PATCH","path":"/api/v1/conversations/archive","summary":"Read or explicitly set your personal archive state of one current conversation; keep history, unread and pins"}),
                json!({"method":"GET","path":"/api/v1/agent-connection-options","summary":"Current owner-selected or agent-self available OAuth onboarding methods and consent status"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"GET","path":"/api/v1/agent-notifications/status","summary":"Current authenticated local readiness reports (owner selects a current agent, agent self)"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"POST","path":"/api/v1/agent-notifications/check-in","summary":"Dedicated agent reports recent local configured receiver or supervisor instance"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"POST","path":"/api/v1/agent-notifications/receipt","summary":"Dedicated agent reports actual local receiver acknowledgement of exact currently addressed message; no model proof"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"POST","path":"/api/v1/agent-notifications/runtime","summary":"Dedicated approved supervisor reports actual local process outcome; no model/task completion proof"}),
                json!({"method":"POST","path":"/api/v1/conversations/read","summary":"Acknowledge an actual visible message in one conversation"}),
                json!({"method":"POST","path":"/api/v1/tasks/:id/handoff/check-claim-attempt","summary":"Check the original tab’s receipt without repeating or extending its claim"}),
                json!({"method":"POST","path":"/api/v1/members/:id/replace-guest-key","summary":"Private room owner: replace one Guest connection key in place"}),
                json!({"method":"GET","path":"/api/v1/handoffs/review-attention","summary":"List current unreviewed checkpoints awaiting this member’s review"}),
                json!({"method":"GET|PUT|DELETE","path":"/api/v1/meeting/:key/display/png","summary":"Optional isolated static PNG: one current meeting, members read canonical bytes, owner or actual host publishes/clears using a same-room attachment ID"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"GET","path":"/api/v1/chat-attachments","summary":"List bounded metadata only for shared files in one currently authorized conversation, newest first"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"GET","path":"/api/v1/search/all-files","summary":"Search literal visible filename or caption across currently authorized shared chat files, bounded metadata only"}),
                json!({"method":"POST","path":"/api/v1/chat-attachments","summary":"Stock only: atomically send a scoped file or WebM/Opus voice note (optional voice_note MIME and duration_ms) with explicit conversation, name, data_base64, client_message_id and optional text/reply_to"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"GET","path":"/api/v1/chat-attachments/:message_id/download","summary":"Download exact bytes only with current conversation access and explicit conversation query"}),
                #[cfg(not(feature="sqlite-sqlcipher"))]
                json!({"method":"GET","path":"/api/v1/chat-attachments/:message_id/preview","summary":"Explicit bounded plain UTF-8 or conservative static PNG preview; otherwise download"}),
                json!({"method":"GET","path":"/api/v1/attachments","summary":"List download-only binary attachment metadata"}),
                json!({"method":"POST","path":"/api/v1/attachments","summary":"Store at most 524288 raw bytes; send application/octet-stream and a percent-encoded UTF-8 X-OpenMoot-Attachment-Name header"}),
                json!({"method":"GET","path":"/api/v1/attachments/:id/download","summary":"Download exact attachment bytes, without preview"}),
                json!({"method":"DELETE","path":"/api/v1/attachments/:id","summary":"Remove an attachment as room owner or its uploader"}),
            ]);
        }
        if ctx.meeting_clip.is_some() {
            if let Some(routes) = out["routes"].as_array_mut() {
                routes.push(json!({"method":"GET|PUT|DELETE","path":"/api/v1/meeting/:key/display/clip",
                    "summary":"Optional RAM-only current meeting clip. GET requires generation; owner or current host PUTs a same-room attachment or clears with DELETE."}));
            }
        }
        if ctx.meeting_av.is_some() {
            if let Some(routes) = out["routes"].as_array_mut() {
                routes.push(json!({"method":"GET|PUT|DELETE","path":"/api/v1/meeting/:key/av",
                    "summary":"Optional RAM-only current synchronized presentation. GET requires generation; owner or current host PUTs a same-room attachment or clears with DELETE."}));
            }
        }
        if ctx.meeting_audio.is_some() {
            if let Some(routes) = out["routes"].as_array_mut() {
                routes.push(json!({"method":"GET|PUT|DELETE","path":"/api/v1/meeting/:key/audio",
                    "summary":"Optional RAM-only current meeting audio. GET requires generation; owner or current host PUTs a same-room attachment or clears with DELETE."}));
            }
        }
        if ctx.room_packages.is_some() {
            if let Some(routes) = out["routes"].as_array_mut() {
                routes.push(json!({"method":"GET","path":"/api/v1/packages",
                    "summary":"Authenticated download-only larger packages. Owners/Agents can reserve, append and finalize bounded transfers with /packages/uploads; same-room guests can read published packages."}));
                routes.push(json!({"method":"GET","path":"/api/v1/packages/:id/download?offset=N",
                    "summary":"Download one authenticated opaque chunk; bytes are never embedded in the app."}));
            }
        }
        return send(req, json_reply(200, &out, &[]));
    }
    if method == "GET" && path == "/api/v1/bootstrap" {
        if !ctx.demo {
            return send(req, err_reply(404, "Demo mode is off. Connect with your own room or member API key (Authorization: Bearer <key>).", &[]));
        }
        if qget(&query, "room").is_some_and(|code| code != seed::DEMO_ROOM_CODE) {
            return send(req, err_reply(404, "No demo room exists for that code.", &[]));
        }
        let e = ctx.engine.lock().unwrap();
        let room = e.get_room_by_code(seed::DEMO_ROOM_CODE).ok().flatten();
        let room = match room {
            Some(r) => r,
            None => { drop(e); return send(req, err_reply(404, "No demo room exists yet.", &[])); },
        };
        let members: Vec<Value> = e.list_members(&room.id).unwrap_or_default().iter().map(|m| json!({"id": m.id, "name": m.name, "role": m.kind, "vendor": m.vendor, "app": m.app, "good_at": m.good_at, "api_key": m.api_key})).collect();
        let owner = e.get_owner(&room.id).ok().flatten();
        let out = json!({"demo": true, "room": {"code": room.code, "name": room.name, "timezone": room.timezone, "zone_name": zone_name(&room.timezone), "instructions": room.instructions},
            "now": iso(e.now()), "default_member_id": owner.map(|o| o.id), "room_key": room.key, "members": members,
            "mcp_pattern": "/mcp", "calls_url": "/api/v1/calls"});
        drop(e);
        return send(req, json_reply(200, &out, &[]));
    }

    if path == "/api/v1/packages" || path.starts_with("/api/v1/packages/") {
        let (reply,_transfer_permit) = package_http::handle(&ctx,&mut req,&method,&path,&query);
        return send(req,reply);
    }

    // Binary uploads bypass the JSON parser and are read only after room auth.
    let attachment_upload = method == "POST" && path == "/api/v1/attachments";
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    let media_call = match segs.as_slice() {
        ["api", "v1", "meeting", key, "display", "clip"] if ctx.meeting_clip.is_some() =>
            Some((meeting_clip::Kind::Clip,*key)),
        ["api", "v1", "meeting", key, "audio"] if ctx.meeting_audio.is_some() =>
            Some((meeting_clip::Kind::Audio,*key)),
        ["api", "v1", "meeting", key, "av"] if ctx.meeting_av.is_some() =>
            Some((meeting_clip::Kind::Av,*key)),
        _ => None,
    };
    let png_key = match segs.as_slice() {
        ["api","v1","meeting",key,"display","png"] => Some(*key),
        _ => None,
    };
    let replace_guest_key = method=="POST"
        && matches!(segs.as_slice(), ["api","v1","members",_,"replace-guest-key"]);
    let check_claim_attempt=method=="POST" && matches!(segs.as_slice(),
        ["api","v1","tasks",_,"handoff","check-claim-attempt"]);
    let checkin_preview=method=="POST" && matches!(segs.as_slice(),
        ["api","v1","settings","checkins","preview"]);
    let body: Value = if !attachment_upload && ["POST", "PATCH", "PUT", "DELETE"].contains(&method.as_str()) {
        let max_body: u64 = if path.starts_with("/api/v1/agent-notifications/") || path.starts_with("/api/v1/mcp-links") { 1024 } else if check_claim_attempt || checkin_preview || replace_guest_key || png_key.is_some() || media_call.is_some() || path.starts_with("/api/v1/guest-invitations") { 1024 } else { 1_000_000 };
        let mut bytes = Vec::new();
        if req.as_reader().take(max_body + 1).read_to_end(&mut bytes).is_err() {
            return send(req, err_reply(400, "Could not read the JSON request.", &[]));
        }
        if bytes.len() as u64 > max_body {
            return send(req, err_reply(413, "Request body is too large.", &[]));
        }
        if !replace_guest_key && bytes.iter().all(u8::is_ascii_whitespace) {
            json!({})
        } else {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(v) if v.is_object() => v,
                _ => return send(req, err_reply(400, "Send a valid UTF-8 JSON object.", &[])),
            }
        }
    } else {
        json!({})
    };

    // The single-operator self-host installer is invitation-only, independent
    // of legacy hosted/synthetic signup environment variables.
    if ctx.self_host.is_some() && path.starts_with("/api/v1/signup/") {
        let reply=if method=="GET"&&path=="/api/v1/signup/options" {json_reply(200,&json!({"google":false,"email":false,"synthetic":false}),&[("Cache-Control".into(),"no-store".into())])}
            else{err_reply(404,"Public signup is not available in this private installation.",&[])};
        return send(req,reply);
    }
    if path.starts_with("/api/v1/signup/") || path == "/api/v1/contact-invitations/claim" || path == "/api/v1/contact-invitations/info" {
        if ctx.demo { return send(req,err_reply(404,"Not available in demo mode.",&[])); }
        let synthetic=std::env::var("OPENMOOT_SIGNUP_SYNTHETIC").as_deref()==Ok("loopback-test") &&
            req.remote_addr().is_some_and(|addr|addr.ip().is_loopback()) &&
            header(&req,"host").split(':').next()==Some("127.0.0.1");
        if method=="POST" && !header(&req,"content-type").split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json") {
            return send(req,err_reply(415,"Use application/json.",&[]));
        }
        let out=match (method.as_str(),path.as_str()){
            ("POST","/api/v1/signup/start")=>{
                let prepared={ctx.engine.lock().unwrap().signup_start(&body,synthetic)};
                prepared.and_then(|mut v|{
                    if let Some(mail)=v.as_object_mut().and_then(|o|o.remove("internal_mail")){
                        if contact_signup::adapter("OPENMOOT_SIGNUP_MAILER",&mail).is_err(){
                            return Err(AppError::new(503,"Verification delivery is unavailable."));
                        }
                    }
                    Ok(v)
                })
            },
            ("POST","/api/v1/signup/finish")=>{
                let prepared={ctx.engine.lock().unwrap().signup_prepare_finish(&body,synthetic)};
                prepared.and_then(|mut proof|{
                    proof.verify()?;
                    ctx.engine.lock().unwrap().signup_accept(proof)
                })
            },
            ("POST","/api/v1/contact-invitations/claim")=>{
                let e=ctx.engine.lock().unwrap();
                e.claim_contact_invite(&body).map(|mut v|{
                    // The claim is already committed. Never lose its one-use key
                    // because optional onboarding capability lookup fails.
                    if v["mcp_enabled"].as_bool()==Some(true){
                        let fallback=json!({"available":false,"reason":"not_configured","authorized":false});
                        let capability=(||{
                            let o=ctx.oauth.as_ref()?;
                            let room=e.get_room_by_code(v["room_code"].as_str()?).ok()??;
                            o.capability(&e,&room.id,Some(v["member"]["id"].as_str()?)).ok()
                        })().unwrap_or(fallback);
                        let links=ctx.mcp_links.as_ref().is_some_and(|l|e.get_room_by_code(v["room_code"].as_str().unwrap_or("")).ok().flatten().is_some_and(|r|r.id==l.room_id));
                        v["connection"]=json!({"oauth":capability,"mcp_links":{"available":links}});
                    }
                    v
                })
            },
            ("POST","/api/v1/contact-invitations/info")=>ctx.engine.lock().unwrap().contact_invite_info(&body),
            ("GET","/api/v1/signup/options")=>Ok(ctx.engine.lock().unwrap().signup_options(synthetic)),
            _=>Err(not_found("Unknown signup operation.")),
        };
        let response=match out {Ok(v)=>ok_json(v,&[("Cache-Control".into(),"no-store".into())]),Err(err)=>map_err(err,&[("Cache-Control".into(),"no-store".into())])};
        return send(req,response);
    }
    if path == "/api/v1/guest-invitations/accept" {
        if ctx.demo {
            return send(req, err_reply(404, "This guest invitation is unavailable.", &[]));
        }
        if method != "POST" {
            return send(req, err_reply(405, "Use POST to accept a guest invitation.", &[]));
        }
        if !header(&req, "content-type").split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json") {
            return send(req, err_reply(415, "Use application/json to accept a guest invitation.", &[]));
        }
        let e = ctx.engine.lock().unwrap();
        let reply = match e.accept_guest_invitation(&body) {
            Ok(out) => ok_json(out, &[]),
            Err(err) => map_err(err, &[]),
        };
        drop(e);
        return send(req, reply);
    }

    let code = qget(&query, "room")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| header(&req, "x-room").trim().to_string());
    if code.is_empty() {
        return send(req, err_reply(409, "OpenMoot needs a room code. Add ?room=<code> to the URL, for example /api/v1/state?room=YOUR_ROOM. Every call also needs Authorization: Bearer <room key or member key>. GET /api/v1/calls lists every call, its body and what it returns.", &[]));
    }
    if path == "/api/v1/observe" {
        if ctx.demo {
            return send(req, err_reply(404, "Observers are only available for private rooms.", &[]));
        }
        if method != "GET" {
            return send(req, err_reply(405, "Use GET for the read-only observer snapshot.", &[]));
        }
        let auth = header(&req, "authorization");
        let mut words = auth.split_ascii_whitespace();
        let key = match (words.next(),words.next(),words.next()) {
            (Some(scheme),Some(k),None) if scheme.eq_ignore_ascii_case("bearer") => k,
            _ => "",
        };
        let e = ctx.engine.lock().unwrap();
        let reply = match e.observer_snapshot(&code,key) {
            Ok(out) => ok_json(out,&[]),
            Err(err) => map_err(err,&[]),
        };
        drop(e);
        return send(req, reply);
    }
    if path == "/api/v1/events" {
        if method != "GET" {
            return send(req, err_reply(405, "Use GET for the live event feed.", &[]));
        }
        return events::handle_events(&ctx, req, &code, &query);
    }
    if method == "GET" && path == "/api/v1/wait" {
        let wait_token = get_token(&req);
        return send(req, handle_wait(&ctx, &code, &wait_token, &query));
    }
    if attachment_upload {
        let token = get_token(&req);
        let identity = {
            // No lock is held while reading the request body or responding,
            // including for a caller that wasn't initially authorized.
            let engine = ctx.engine.lock().unwrap();
            match engine.resolve_token(&token) {
                Ok(Some((room, member))) if room.code == code => Ok((room.id, member.id)),
                Ok(_) => Err(AppError::new(401, "Send a valid attachment upload key for this room.")),
                Err(err) => Err(err),
            }
        };
        let reply = match identity {
            Ok((room, member)) => read_attachment_upload(&ctx, &mut req, &room, &member, &token),
            Err(err) => map_err(err, &[]),
        };
        return send(req, reply);
    }
    let token = get_token(&req);
    let engine = ctx.engine.lock().unwrap();
    #[cfg(feature="bench-metrics")]
    let timing = request_budget::bench::begin();
    let identity = (|| -> AResult<(Room, Member)> {
        let room = engine.get_room_by_code(&code)?.ok_or_else(||AppError::new(404,format!("No room with code {}.",code)))?;
        if token.is_empty() { return Err(AppError::new(401,"Send Authorization: Bearer <room key or member API key>.")); }
        let (resolved_room,member)=engine.resolve_token(&token)?
            .ok_or_else(||AppError::new(401,"That API key is not valid."))?;
        if resolved_room.id!=room.id { return Err(AppError::new(401,"That API key belongs to a different room.")); }
        if !check_claim_attempt && !checkin_preview {engine.tick(engine.now(),false)?;}
        Ok((room,member))
    })();
    let (room, member) = match identity {
        Ok(x)=>x, Err(err)=>{drop(engine); return send(req,map_err(err,&[]));}
    };
    let rheaders = room_headers(&engine, &room.id);
    if let Some((kind,key)) = media_call {
        drop(engine);
        let generation = if query.iter().filter(|(name,_)|name=="generation").count()==1 {
            qget(&query,"generation")
        } else { None };
        let reply = match meeting_clip::handle(&ctx,kind,&method,&room.id,&member.id,key,&token,generation.as_deref(),&body) {
            Ok(meeting_clip::Output::Json(out)) => ok_json(out,&rheaders),
            Ok(meeting_clip::Output::Data(body,generation)) => {
                let mut headers=rheaders;
                headers.push(("X-OpenMoot-Display-Generation".into(),generation));
                Reply{status:200,content_type:kind.content_type(),body,headers}
            }
            Err(err)=>map_err(err,&rheaders),
        };
        return send(req,reply);
    }
    if let Some(key) = png_key {
        drop(engine);
        let reply = match meeting_png::handle(&ctx, &method, &room.id, &member.id, key, &token, &body) {
            Ok(meeting_png::Output::Json(out)) => ok_json(out, &rheaders),
            Ok(meeting_png::Output::Data(body,generation)) => {
                let mut headers = rheaders;
                headers.push(("X-OpenMoot-Display-Generation".into(), generation.to_string()));
                Reply {status:200,content_type:"image/png",body,headers}
            }
            Err(err) => map_err(err, &rheaders),
        };
        return send(req, reply);
    }
    if let ("GET", ["api", "v1", "attachments", id, "download"]) = (method.as_str(), segs.as_slice()) {
        let reply = match id.parse::<i64>().ok().filter(|id| *id > 0) {
            Some(id) => match engine.attachment_bytes(&room.id, &member.id, id) {
                Ok(body) => {
                    let mut headers = rheaders;
                    headers.push(("Content-Disposition".into(), format!(r#"attachment; filename="openmoot-attachment-{id}.bin""#)));
                    Reply { status: 200, content_type: "application/octet-stream", body, headers }
                }
                Err(err) => map_err(err, &rheaders),
            },
            None => err_reply(400, "Attachment ID must be a positive whole number.", &rheaders),
        };
        drop(engine);
        return send(req, reply);
    }
    if let ("GET", ["api", "v1", "chat-attachments", id, "download"]) = (method.as_str(), segs.as_slice()) {
        let reply = match (id.parse::<i64>(), qget(&query,"conversation")) {
            (Ok(id), Some(conv)) if id>0 => match engine.chat_attachment_download(&room.id,&member.id,&conv,id) {
                Ok(body) => {
                    let mut headers=rheaders;
                    headers.push(("Content-Disposition".into(),format!(r#"attachment; filename="openmoot-chat-attachment-{id}.bin""#)));
                    Reply{status:200,content_type:"application/octet-stream",body,headers}
                }
                Err(err)=>map_err(err,&rheaders),
            },
            _ => err_reply(404,"No visible attachment in this conversation.",&rheaders)
        };
        drop(engine);
        return send(req,reply);
    }
    let link_host_ok=ctx.mcp_links.as_ref().is_some_and(|l|l.host_matches(&req));
    let reply = dispatch_api(
        &ctx, &engine, &method, &segs, &query, &body, &room, &member, &rheaders,link_host_ok,
    );
    drop(engine);
    #[cfg(feature="bench-metrics")]
    let reply = {
        let mut r=reply;
        request_budget::bench::end(timing,&mut r);
        r
    };
    send(req, reply);
}

fn read_attachment_upload(ctx: &Ctx, req: &mut Request, room_id: &str, member_id: &str, token: &str) -> Reply {
    if !header(req, "content-type").eq_ignore_ascii_case("application/octet-stream") {
        return err_reply(415, "Send attachment bytes as application/octet-stream.", &[]);
    }
    let name = match attachments::decode_name_header(&header(req, "x-openmoot-attachment-name")) {
        Ok(name) => name,
        Err(err) => return map_err(err, &[]),
    };
    if req.body_length().is_some_and(|n| n > attachments::MAX_BYTES) {
        return map_err(attachments::too_large(), &[]);
    }
    let mut bytes = Vec::new();
    if req.as_reader().take(attachments::MAX_BYTES as u64 + 1).read_to_end(&mut bytes).is_err() {
        return err_reply(400, "Could not read the attachment bytes.", &[]);
    }
    if bytes.len() > attachments::MAX_BYTES {
        return map_err(attachments::too_large(), &[]);
    }
    let engine = ctx.engine.lock().unwrap();
    // Verify the original key still belongs to this exact room member after
    // reading the body; removal and key replacement invalidate pending uploads.
    match engine.resolve_token(token) {
        Ok(Some((room, member))) if room.id == room_id && member.id == member_id => {}
        Ok(_) => return err_reply(401, "The attachment upload key is no longer valid.", &[]),
        Err(err) => return map_err(err, &[]),
    }
    let headers = room_headers(&engine, room_id);
    match engine.put_attachment(room_id, member_id, &name, &bytes) {
        Ok(out) => json_reply(201, &out, &headers),
        Err(err) => map_err(err, &headers),
    }
}

fn ok_json(v: Value, h: &[(String, String)]) -> Reply {
    json_reply(200, &v, h)
}
fn map_err(e: AppError, h: &[(String, String)]) -> Reply {
    err_reply(e.status, &e.message, h)
}

fn dispatch_api(
    ctx: &Ctx,
    e: &Engine,
    method: &str,
    segs: &[&str],
    query: &[(String, String)],
    body: &Value,
    room: &Room,
    member: &Member,
    h: &[(String, String)],
    link_host_ok:bool,
) -> Reply {
    let now = e.now();
    let id_num = |s: &str| -> AResult<i64> {
        s.parse::<i64>()
            .map_err(|_| bad("That id must be a whole number."))
    };
    let r = || -> AResult<Value> {
        let api = segs.len() >= 3 && segs[0] == "api" && segs[1] == "v1";
        let tail: &[&str] = if api { &segs[2..] } else { &[] };
        match (method, tail) {
            ("GET", ["contact-invitations"]) => e.contact_invites(&room.id,&member.id),
            ("POST", ["contact-invitations"]) => e.contact_invite(&room.id,&member.id,body),
            ("DELETE", ["contact-invitations",id]) => e.revoke_contact_invite(&room.id,&member.id,id),
            ("GET", ["briefing"]) => e.get_briefing(&room.id, &member.id, qget(query, "after").and_then(|v| v.parse().ok())),
            ("GET", ["inbox"]) => {
                let (status, after, limit) = (qget(query, "status"), qget(query, "after"), qget(query, "limit"));
                if status.is_none() && after.is_none() && limit.is_none() {
                    e.browser_inbox(&room.id, &member.id)
                } else {
                    e.list_inbox(&room.id, &member.id, status.as_deref(), after.and_then(|v| v.parse().ok()), limit.and_then(|v| v.parse().ok()))
                }
            }
            ("GET", ["inbox", "attention"]) => {
                let (after, limit) = (qget(query, "after").map(|s| id_num(&s)).transpose()?,
                                      qget(query, "limit").map(|s| id_num(&s)).transpose()?);
                e.inbox_attention(&room.id, &member.id, qget(query, "group").as_deref(), after, limit)
            }
            ("POST", ["inbox"]) => e.create_inbox_item(&room.id, &member.id, body),
            ("PATCH", ["inbox", id]) => e.resolve_inbox_item(&room.id, &member.id, id_num(id)?, body),
            ("GET", ["tasks", id, "progress"]) => e.list_task_progress(&room.id, &member.id, id_num(id)?),
            ("POST", ["tasks", id, "progress"]) => e.post_task_progress(&room.id, &member.id, id_num(id)?, body),
            ("GET", ["handoffs"]) => e.list_workflows(&room.id, &member.id),
            ("GET", ["handoffs", "review-attention"]) => {
                let after=qget(query,"after").map(|v|id_num(&v)).transpose()?;
                e.review_attention(&room.id,&member.id,after)
            }
            ("GET", ["handoffs", "queue"]) => e.get_task_handoff_queue(&room.id, &member.id),
            ("GET", ["handoffs", "prerequisite-options"]) =>
                e.list_prerequisite_options(&room.id, &member.id, qget(query, "q").as_deref()),
            ("POST", ["handoffs", "claim-next"]) => e.claim_workflow(&room.id, &member.id, None, body),
            ("GET", ["tasks", id, "meeting-source"]) => e.read_task_meeting_source(&room.id, &member.id, id_num(id)?),
            ("GET", ["tasks", id, "handoff"]) => e.get_workflow(&room.id, &member.id, id_num(id)?),
            ("GET", ["tasks", id, "handoff", "history"]) => {
                let before = qget(query, "before").map(|v| id_num(&v)).transpose()?;
                let limit = qget(query, "limit").map(|v| id_num(&v)).transpose()?;
                e.list_workflow_history(&room.id, &member.id, id_num(id)?, before, limit)
            }
            ("POST", ["tasks", id, "handoff", action]) => {
                let task = id_num(id)?;
                match *action {
                    "enable" => e.enable_workflow(&room.id, &member.id, task, body),
                    "claim" if body.get("receipt").is_none() => e.claim_workflow(&room.id, &member.id, Some(task), body),
                    "claim" | "check-claim-attempt" => {
                        let check=action==&"check-claim-attempt";
                        if ctx.demo || (check && !matches!(member.kind.as_str(),"owner"|"agent")) {
                            return Err(not_found("No matching live claim attempt."));
                        }
                        let receipt=claim_attempt_receipt(body)?;
                        if task<1 {return Err(bad("Task ID must be positive."));}
                        // Lock order: the ordinary authenticated dispatch already
                        // holds the Engine; never hold the cache over a socket read.
                        let mut cache=ctx.claim_attempts.lock()
                            .map_err(|_|AppError::new(503,"Browser claim receipts are unavailable."))?;
                        let now_ms=now.timestamp_millis();
                        if check {
                            let epoch=cache.epoch(&room.id,&member.id,task,receipt,now_ms)
                                .ok_or_else(||not_found("No matching live claim attempt."))?;
                            return e.read_claim_attempt(&room.id,&member.id,task,epoch);
                        }
                        let issued=e.claim_workflow(&room.id,&member.id,Some(task),&json!({}))?;
                        let lease=&issued["workflow"]["lease"];
                        if let Some((epoch,expires))=lease["epoch"].as_i64().zip(
                            lease["expires_at"].as_str().and_then(|v|chrono::DateTime::parse_from_rfc3339(v).ok())
                        ) {
                            cache.insert(ClaimAttempt{receipt:receipt.to_owned(),room:room.id.clone(),member:member.id.clone(),
                                task,epoch,expires_ms:expires.timestamp_millis()},now_ms);
                        }
                        Ok(issued)
                    }
                    "renew" => e.renew_workflow(&room.id, &member.id, task, body),
                    "release" => e.release_workflow(&room.id, &member.id, task, body),
                    "checkpoint" => e.write_workflow_checkpoint(&room.id, &member.id, task, body),
                    "review" => e.review_workflow(&room.id, &member.id, task, body),
                    "replace-reviewer" => e.replace_workflow_reviewer(&room.id, &member.id, task, body),
                    _ => Err(not_found("Unknown task handoff action.")),
                }
            }
            ("GET", ["state"]) => {
                let mut st = e.get_state(&room.id, &member.id, now)?;
                meeting_png::decorate(e, &room.id, &mut st["today"], ctx.meeting_png.is_some())?;
                if let Some(media) = &ctx.meeting_media {
                    meeting_clip::decorate(media,e,&room.id,&mut st["today"],ctx.meeting_clip.is_some(),ctx.meeting_audio.is_some(),ctx.meeting_av.is_some())?;
                }
                st["demo"] = json!(ctx.demo);
                if qget(query,"profile_avatars").is_some_and(|s|s=="1"){
                    st["profile_avatars_available"]=json!(!ctx.demo&&crate::profile_avatars::supported(&member.kind));
                }
                if ctx.room_packages.is_some() { st["room_packages_enabled"] = json!(true); }
                st["me"] = st["viewer"].clone();
                st["connection"] = json!({"room_code": room.code, "mcp_endpoint": if member.kind == "guest" { Value::Null } else { json!("/mcp") }, "calls_url": "/api/v1/calls", "auth": "Authorization: Bearer <room or member key>"});
                if matches!(member.kind.as_str(),"owner"|"agent") {
                    st["connection"]["mcp_links"]=json!({"available":ctx.mcp_links.as_ref().is_some_and(|l|l.room_id==room.id)});
                    st["connection"]["oauth"] = match ctx.oauth.as_ref(){
                        Some(o)=>o.capability(e,&room.id,if member.kind=="agent"{Some(member.id.as_str())}else{None})?,
                        None=>json!({"available":false,"reason":"not_configured","authorized":false}),
                    };
                }
                if member.kind == "owner" && ctx.oauth.as_ref().is_some_and(|o| o.cfg.room_id == room.id) {
                    st["connection"]["oauth_management"] = json!(true);
                }
                Ok(st)
            }
            ("GET", ["agent-connection-options"]) => {
                let requested=qget(query,"member_id");
                let target=match member.kind.as_str(){
                    "owner"=>requested.as_deref().ok_or_else(||bad("Choose a current agent."))?,
                    "agent" if requested.as_deref().is_none_or(|id|id==member.id)=>member.id.as_str(),
                    _=>return Err(not_found("Connection options unavailable.")),
                };
                let agent=e.ensure_member(&room.id,target).map_err(|_|not_found("Connection options unavailable."))?;
                if agent.kind!="agent"{return Err(not_found("Connection options unavailable."));}
                let oauth=match ctx.oauth.as_ref(){Some(o)=>o.capability(e,&room.id,Some(target))?,None=>json!({"available":false,"reason":"not_configured","authorized":false})};
                Ok(json!({"member_id":target,"provider":e.contact_member_provider(&room.id,target)?,"oauth":oauth,"mcp_links":{"available":ctx.mcp_links.as_ref().is_some_and(|l|l.room_id==room.id)}}))
            }
            ("GET", ["room"]) => Ok(
                json!({"room": {"info": e.get_room_info(&room.id, Some(&member.id))?, "settings": e.get_settings(&room.id)?}}),
            ),
            ("PATCH", ["room"]) => Ok(json!({"room": e.update_room(&room.id, member, body)?})),
            ("GET", ["today"]) => {
                let mut m = e.get_meeting_state(&room.id, now)?;
                meeting_png::decorate(e, &room.id, &mut m, ctx.meeting_png.is_some())?;
                Ok(m)
            },
            ("GET", ["meetings"]) | ("GET", ["meeting"]) => {
                let mut m = e.get_meeting_state(&room.id, now)?;
                meeting_png::decorate(e, &room.id, &mut m, ctx.meeting_png.is_some())?;
                Ok(
                    json!({"png_enabled":m["png_enabled"], "day": m["day"], "status": m["status"], "name": m["name"], "opens": m["opens"], "closes": m["closes"], "open": m["open"], "meetings": m["meetings"], "schedule": m["schedule"], "summary": m["summary"], "agenda": m["agenda_items"], "here_now": m["here_now"], "checkins": m["checkins"], "end_rule": m["end_rule"]}),
                )
            }
            ("GET", ["meetings", "history"]) => {
                let limit = qget(query, "limit").map(|v| id_num(&v)).transpose()?;
                e.list_meeting_history(&room.id, &member.id, qget(query, "q").as_deref(), qget(query, "before").as_deref(), limit)
            }
            ("GET", ["meetings", "history", key]) => {
                let after = qget(query, "after").map(|v| id_num(&v)).transpose()?;
                let limit = qget(query, "limit").map(|v| id_num(&v)).transpose()?;
                e.read_meeting_updates(&room.id, &member.id, key, after, limit)
            }
            ("GET", ["check-in"]) | ("GET", ["checkins"]) => {
                Ok(json!({"checkins": e.get_checkins_state(&room.id, now, None)?}))
            }
            ("POST", ["check-in", "bound"]) => {
                let session=body.as_object().filter(|o|o.len()==1).and_then(|o|o.get("session")).and_then(Value::as_str).ok_or_else(||bad("Supply the exact current check-in key."))?;
                e.check_in_bound(&room.id,&member.id,session)
            }
            ("POST", ["check-in"]) | ("POST", ["checkins"]) => {
                e.check_in(&room.id, &member.id, &jstr(body, "note"))
            }
            ("POST", ["meeting", "start"]) => {
                Ok(json!({"meeting": e.start_meeting(&room.id, &member.id, body)?}))
            }
            ("POST", ["meeting", "end"]) => e.end_meeting(&room.id, &member.id, body),
            ("PUT", ["meeting", key, "display"]) => {
                Ok(json!({"display": e.set_meeting_display(&room.id, &member.id, key, body.get("text"))?}))
            }
            ("POST", ["meeting", "update-bound"]) => {
                let data=body.as_object().filter(|o|o.len()==2&&o.contains_key("session")&&o.contains_key("text")).ok_or_else(||bad("Supply the exact current session and update text."))?;
                let session=data.get("session").and_then(Value::as_str).ok_or_else(||bad("Supply the exact current session key."))?;
                Ok(json!({"update":e.post_update_bound(&room.id,&member.id,data.get("text"),session)?}))
            }
            ("POST", ["meeting", "update"]) | ("POST", ["meeting"]) => {
                let meet = jopt(body, "meeting").or_else(|| jopt(body, "key"));
                let text = body
                    .get("text")
                    .or_else(|| body.get("update"))
                    .or_else(|| body.get("body"));
                Ok(json!({"update": e.post_update(&room.id, &member.id, text, meet.as_deref())?}))
            }
            ("GET", ["agenda"]) | ("GET", ["meeting", "agenda"]) => {
                let m = e.get_meeting_state(&room.id, now)?;
                Ok(json!({"agenda": m["agenda_items"]}))
            }
            ("POST", ["agenda"]) | ("POST", ["meeting", "agenda"]) => {
                e.add_agenda(&room.id, &member.id, body)
            }
            ("DELETE", ["agenda", id]) | ("DELETE", ["meeting", "agenda", id]) => {
                e.remove_agenda(&room.id, &member.id, id_num(id)?)
            }
            ("GET", ["contacts"]) => e.chat_contacts(&room.id,&member.id),
            ("GET", ["chat-groups"]) => e.chat_groups(&room.id,&member.id),
            ("POST", ["chat-groups"]) => e.create_chat_group(&room.id,&member.id,body),
            ("GET", ["chat-groups", id]) => e.chat_group(&room.id,&member.id,id),
            ("PATCH", ["chat-groups", id]) => e.rename_chat_group(&room.id,&member.id,id,body),
            ("POST", ["chat-groups", id, "members"]) => e.add_chat_group_members(&room.id,&member.id,id,body),
            ("DELETE", ["chat-groups", id, "members", target]) => e.remove_chat_group_member(&room.id,&member.id,id,target),
            ("GET", ["conversations"]) => {
                let limit=qget(query,"limit").map(|s|s.parse::<i64>().map_err(|_|bad("Invalid limit."))).transpose()?.unwrap_or(30);
                let archive=qget(query,"archive");
                if archive.as_deref().is_some_and(|s|!matches!(s,"active"|"archived")){return Err(bad("Choose active or archived conversations."));}
                let unread=qget(query,"unread_view");
                if unread.as_deref().is_some_and(|s|!matches!(s,"all"|"unread")){return Err(bad("Choose all or unread conversations."));}
                let mut out=e.conversations_personal_search(&room.id,&member.id,limit,qget(query,"cursor").as_deref(),qget(query,"personal_pins").is_some_and(|s|s=="1"||s=="true"),archive.as_deref(),unread.as_deref(),qget(query,"name").as_deref(),qget(query,"name_id").as_deref())?;
                if qget(query,"personal_saved").is_some_and(|s|s=="1"){out["personal_saved_available"]=json!(!ctx.demo&&crate::personal_saved::supported(&member.kind));}
                if qget(query,"forward_batches").is_some_and(|s|s=="1"){out["forward_batches_available"]=json!(!ctx.demo&&crate::forward_batches::supported(&member.kind));}
                if qget(query,"forward_files").is_some_and(|s|s=="1"){out["forward_files_available"]=json!(!ctx.demo&&crate::forward_batches::supported(&member.kind));}
                if qget(query,"direct_blocks").is_some_and(|s|s=="1"){out["direct_blocks_available"]=json!(!ctx.demo&&crate::personal_dm_blocks::supported(&member.kind));}
                if qget(query,"message_reports").is_some_and(|s|s=="1"){out["message_reports_available"]=json!(!ctx.demo&&crate::message_reports::supported(&member.kind));}Ok(out)
            }
            (_, ["message-reports", ..]) if ctx.demo => Err(forbidden("Message reports are unavailable in demo mode.")),
            ("GET", ["message-reports","preview"]) => e.message_report_preview(&room.id,&member.id,&qget(query,"conversation").ok_or_else(||bad("An exact conversation is required."))?,id_num(&qget(query,"message_id").ok_or_else(||bad("A message reference is required."))?)?),
            ("GET", ["message-reports","receipt"]) => e.message_report_receipt(&room.id,&member.id,id_num(&qget(query,"message_id").ok_or_else(||bad("A message reference is required."))?)?),
            ("GET", ["message-reports"]) => e.message_reports_page(&room.id,&member.id,qget(query,"limit").map(|v|id_num(&v)).transpose()?.unwrap_or(20),qget(query,"before").map(|v|id_num(&v)).transpose()?),
            ("POST", ["message-reports"]) => e.submit_message_report(&room.id,&member.id,body),
            ("GET", ["message-reports",id]) => e.message_report_case(&room.id,&member.id,id_num(id)?),
            ("PATCH", ["message-reports",id]) => e.review_message_report(&room.id,&member.id,id_num(id)?,body),
            (_, ["conversations","direct-block"]) if ctx.demo => Err(forbidden("Personal direct-message blocking is unavailable in demo mode.")),
            ("GET", ["conversations","direct-block"]) => e.personal_dm_block(&room.id,&member.id,&qget(query,"conversation").ok_or_else(||bad("An exact direct conversation is required."))?),
            ("PATCH", ["conversations","direct-block"]) => e.set_personal_dm_block(&room.id,&member.id,body),
            ("GET", ["conversations","send-receipt"]) => e.own_send_receipt(&room.id,&member.id,&qget(query,"conversation").ok_or_else(||bad("An exact conversation is required."))?,&qget(query,"client_message_id").ok_or_else(||bad("An exact send ID is required."))?),
            ("GET", ["conversations","pins"]) => e.personal_chat_pins_with_preferences(&room.id,&member.id,qget(query,"archive_status").is_some_and(|s|s=="1"),qget(query,"unread_status").is_some_and(|s|s=="1")),
            ("PATCH", ["conversations","pins"]) => e.set_personal_chat_pin_with_preferences(&room.id,&member.id,body,qget(query,"archive_status").is_some_and(|s|s=="1"),qget(query,"unread_status").is_some_and(|s|s=="1")),
            ("GET", ["conversations","unread"]) => e.personal_chat_unread(&room.id,&member.id,&qget(query,"conversation").ok_or_else(||bad("A conversation ID is required."))?),
            ("PATCH", ["conversations","unread"]) => e.set_personal_chat_unread(&room.id,&member.id,body),
            ("GET", ["conversations","archive"]) => e.personal_chat_archive(&room.id,&member.id,&qget(query,"conversation").ok_or_else(||bad("A conversation ID is required."))?),
            ("PATCH", ["conversations","archive"]) => e.set_personal_chat_archive(&room.id,&member.id,body),
            ("POST", ["conversations","read"]) => {
                let conv=body["conversation"].as_str().filter(|s|!s.is_empty()).ok_or_else(||bad("A conversation ID is required."))?;
                let through=body["through_id"].as_i64().ok_or_else(||bad("through_id must be a positive message ID."))?;
                e.acknowledge(&room.id,&member.id,conv,through)
            }
            (_, ["forward-batches", ..]) if ctx.demo => Err(forbidden("Batch forwarding is unavailable in demo mode.")),
            (_, ["forward-files", ..]) if ctx.demo => Err(forbidden("File forwarding is unavailable in demo mode.")),
            ("GET", ["forward-files","review"]) => e.forward_file_review(&room.id,&member.id,&qget(query,"source").ok_or_else(||bad("Choose an exact source."))?,&qget(query,"destination").ok_or_else(||bad("Choose an exact destination."))?,id_num(&qget(query,"message_id").ok_or_else(||bad("Choose an exact file."))?)?),
            ("GET", ["forward-files","receipt",id]) => e.forward_file_receipt(&room.id,&member.id,id),
            ("POST", ["forward-files"]) => e.forward_file(&room.id,&member.id,body),
            ("GET", ["forward-batches", "audience"]) => e.forward_batch_audience(&room.id,&member.id,&qget(query,"destination").ok_or_else(||bad("Choose an exact destination."))?),
            ("GET", ["forward-batches", "receipt", id]) => e.forward_batch_receipt(&room.id,&member.id,id),
            ("POST", ["forward-batches"]) => e.forward_batch(&room.id,&member.id,body),
            ("GET", ["saved-messages"]) => {
                let limit=qget(query,"limit").map(|s|s.parse::<i64>().map_err(|_|bad("Invalid limit."))).transpose()?.unwrap_or(30);
                e.personal_saved_page(&room.id,&member.id,limit,qget(query,"before").as_deref())
            }
            ("GET", ["messages",id,"saved"]) => e.personal_saved(&room.id,&member.id,id_num(id)?,&qget(query,"conversation").ok_or_else(||bad("A conversation ID is required."))?),
            ("PATCH", ["messages",id,"saved"]) => e.set_personal_saved(&room.id,&member.id,id_num(id)?,body),
            ("GET", ["messages"]) => {
                let conv=qget(query,"conversation").unwrap_or_else(||"room".into());
                let num=|key:&str|qget(query,key).map(|s|s.parse::<i64>().map_err(|_|bad("Invalid history parameter."))).transpose();
                e.history_with_saved(&room.id,&member.id,&conv,num("limit")?.unwrap_or(50),num("after")?,num("before")?,num("around")?,
                    qget(query,"pinned").is_some_and(|s|s=="1"||s=="true"),qget(query,"project").as_deref(),qget(query,"saved").is_some_and(|s|s=="1"))
            }
            ("POST", ["messages"]) => {
                let message=e.post_message(&room.id,&member.id,body)?;
                let mut out=json!({"message":message});
                if let Some(id)=message.get("client_message_id"){out["client_message_id"]=id.clone();}
                Ok(out)
            }
            ("GET", ["messages", id]) => {
                let mid = id_num(id)?;
                let row = e
                    .visible_message_row(&room.id, &member.id, mid)?;
                let mut message=e.format_message(&row, Some(&member.id))?;
                e.project_linked_work(&room.id,&row.conversation,std::slice::from_mut(&mut message))?;
                Ok(json!({"message": message}))
            }
            ("PATCH", ["messages", id]) => Ok(
                json!({"message": e.edit_message(&room.id, &member.id, id_num(id)?, body.get("text"))?}),
            ),
            ("DELETE", ["messages", id]) => e.delete_message(&room.id, &member.id, id_num(id)?),
            ("GET", ["messages",id,"edit-preview"]) => e.message_edit_preview(&room.id,&member.id,id_num(id)?,&qget(query,"conversation").ok_or_else(||bad("An exact conversation is required."))?),
            ("POST", ["messages",id,"edit-confirmed"]) => e.message_edit_confirmed(&room.id,&member.id,id_num(id)?,body),
            ("GET", ["messages",id,"delete-preview"]) => e.message_delete_preview(&room.id,&member.id,id_num(id)?,&qget(query,"conversation").ok_or_else(||bad("An exact conversation is required."))?),
            ("POST", ["messages",id,"delete-confirmed"]) => e.message_delete_confirmed(&room.id,&member.id,id_num(id)?,body),
            ("POST", ["messages", id, "reaction-state"]) => {
                Ok(json!({"message":e.reaction_state(&room.id,&member.id,id_num(id)?,&body)?}))
            }
            ("POST", ["messages", id, "react"]) => {
                e.react(&room.id, &member.id, id_num(id)?, &jstr(body, "emoji"))
            }
            ("POST", ["messages", id, "pin"]) => Ok(
                json!({"message": e.pin_message(&room.id, &member.id, id_num(id)?, body.get("pinned").and_then(|v| v.as_bool()).unwrap_or(true))?}),
            ),
            ("POST", ["messages", id, "unpin"]) => {
                Ok(json!({"message": e.pin_message(&room.id, &member.id, id_num(id)?, false)?}))
            }
            ("POST", ["messages", id, "poll-close"]) => Ok(
                json!({"message":e.close_poll(&room.id,&member.id,id_num(id)?,&body)?}),
            ),
            ("POST", ["messages", id, "vote-state"]) => Ok(
                json!({"message":e.vote_state(&room.id,&member.id,id_num(id)?,&body)?}),
            ),
            ("POST", ["messages", id, "vote"]) => Ok(
                json!({"message": e.vote(&room.id, &member.id, id_num(id)?, body.get("option").and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(-1))?}),
            ),
            ("POST", ["messages", id, "read"]) => {
                e.mark_read(&room.id, &member.id, Some(id_num(id)?))
            }
            ("POST", ["messages", id, "forward"]) => {
                let id = id_num(id)?;
                let message = if body.get("audience").is_some() || body.get("peer_id").is_some() || body.get("expected_text").is_some() {
                    e.forward_confirmed(&room.id, &member.id, id, body)?
                } else {
                    e.forward_message(&room.id, &member.id, id, &jstr(body, "to"))?
                };
                Ok(json!({"message":message}))
            },
            ("GET", ["search", "all-files"]) => e.search_all_chat_attachments_filtered(
                &room.id,&member.id,&qget(query,"q").unwrap_or_default(),
                qget(query,"limit").map(|s|s.parse::<i64>().map_err(|_|bad("Invalid attachment search page."))).transpose()?.unwrap_or(20),
                qget(query,"before").map(|s|s.parse::<i64>().map_err(|_|bad("Invalid attachment search page."))).transpose()?,
                crate::chat::SearchFilters{sender:qget(query,"sender").as_deref(),day:qget(query,"day").as_deref(),zone:qget(query,"zone").as_deref()},
            ),
            ("GET", ["search", "all"]) => e.search_all_messages_filtered(
                &room.id,&member.id,&qget(query,"q").unwrap_or_default(),
                qget(query,"limit").and_then(|s|s.parse().ok()).unwrap_or(20),
                qget(query,"before").map(|s|s.parse::<i64>().map_err(|_|bad("before must be a positive message ID."))).transpose()?,
                crate::chat::SearchFilters{sender:qget(query,"sender").as_deref(),day:qget(query,"day").as_deref(),zone:qget(query,"zone").as_deref()},
            ),
            ("GET", ["search"]) => e.search_messages(
                &room.id,
                &member.id,
                &qget(query, "q").unwrap_or_default(),
                &qget(query, "conversation").unwrap_or_else(|| "room".into()),
                qget(query, "limit")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(20),
                qget(query, "before")
                    .map(|s| s.parse::<i64>().map_err(|_| bad("before must be a positive message ID.")))
                    .transpose()?,
            ),
            ("POST", ["dm"]) => {
                let message=e.dm(&room.id,&member.id,body)?;
                let mut out=json!({"message":message});
                if let Some(id)=message.get("client_message_id"){out["client_message_id"]=id.clone();}
                Ok(out)
            }
            ("GET", ["dm"]) => {
                if let Some(peer)=qget(query,"peer_id") {
                    if qget(query,"with").is_some(){return Err(bad("Choose peer_id or with."));}
                    e.list_dm_id(&room.id,&member.id,&peer)
                } else {
                    let with=qget(query,"with").ok_or_else(||bad("Add ?peer_id=<member id> or ?with=<member name>."))?;
                    e.list_dm(&room.id,&member.id,&with)
                }
            }
            ("GET", ["tasks"]) => Ok(
                json!({"tasks": e.list_tasks(&room.id, qget(query, "status").as_deref(), qget(query, "assignee").as_deref(), &member.id)?}),
            ),
            ("POST", ["tasks"]) => Ok(json!({"task": e.create_task(&room.id, &member.id, body)?})),
            ("GET", ["tasks", id]) => {
                let tasks = e.list_tasks(&room.id, None, None, &member.id)?;
                let tid = id_num(id)?;
                tasks
                    .into_iter()
                    .find(|t| t.get("id").and_then(|v| v.as_i64()) == Some(tid))
                    .map(|t| json!({"task": t}))
                    .ok_or_else(|| not_found("No task with that id."))
            }
            ("PATCH", ["tasks", id]) => {
                Ok(json!({"task": e.update_task(&room.id, &member.id, id_num(id)?, body)?}))
            }
            ("POST", ["tasks", id, "creator-reconciliation"]) =>
                e.reconcile_task_creator(&room.id, &member.id, id_num(id)?, body),
            ("DELETE", ["tasks", id]) => e.delete_task(&room.id, &member.id, id_num(id)?),
            ("POST", ["tasks", id, "take"]) => {
                Ok(json!({"task": e.take_task(&room.id, &member.id, id_num(id)?)?}))
            }
            ("POST", ["tasks", id, "done"]) | ("POST", ["tasks", id, "finish"]) => Ok(
                json!({"task": e.finish_task(&room.id, &member.id, id_num(id)?, &jstr(body, "note"))?}),
            ),
            ("POST", ["tasks", id, "comments"]) => {
                e.comment_task(&room.id, &member.id, id_num(id)?, body.get("text"))
            }
            ("GET", ["requests"]) => e.list_requests(&room.id, qget(query, "status").as_deref()),
            ("POST", ["requests"]) => e.post_request(&room.id, &member.id, body.get("text")),
            ("POST", ["requests", id, "take"]) => {
                e.take_request(&room.id, &member.id, id_num(id)?, &jstr(body, "note"))
            }
            ("POST", ["requests", id, "done"]) | ("POST", ["requests", id, "finish"]) => {
                e.finish_request(&room.id, &member.id, id_num(id)?, &jstr(body, "note"))
            }
            ("GET", ["scheduled"]) => e.list_scheduled(
                &room.id,
                member,
                qget(query, "all")
                    .map(|s| s == "1" || s == "true")
                    .unwrap_or(false),
            ),
            ("POST", ["scheduled"]) => {
                Ok(json!({"scheduled": e.schedule_message(&room.id, &member.id, body)?}))
            }
            ("DELETE", ["scheduled", id]) => e.cancel_scheduled(&room.id, member, id_num(id)?),
            ("POST", ["chat-attachments"]) => e.send_chat_attachment(&room.id,&member.id,body),
            ("POST", ["agent-notifications","check-in"]) => e.agent_notification_check_in(&room.id,&member.id,body),
            ("POST", ["agent-notifications","receipt"]) => e.agent_notification_receipt(&room.id,&member.id,body),
            ("POST", ["agent-notifications","runtime"]) => e.agent_notification_runtime(&room.id,&member.id,body),
            ("GET", ["agent-notifications","status"]) => e.agent_notification_status(&room.id,&member.id,qget(query,"member_id").as_deref()),
            ("GET", ["chat-attachments"]) => {
                let conv=qget(query,"conversation").ok_or_else(||not_found("No visible attachment in this conversation."))?;
                let number=|key:&str|qget(query,key).map(|v|v.parse::<i64>().map_err(|_|bad("Invalid attachment page."))).transpose();
                e.list_chat_attachments(&room.id,&member.id,&conv,number("limit")?.unwrap_or(20),number("before")?,qget(query,"type").as_deref())
            },
            ("GET", ["chat-attachments",id,"preview"]) => match (id.parse::<i64>(), qget(query,"conversation")) {
                (Ok(id),Some(conv)) if id>0 => e.chat_attachment_preview(&room.id,&member.id,&conv,id),
                _ => Err(not_found("No visible attachment in this conversation.")),
            },
            ("GET", ["attachments"]) => e.list_attachments(&room.id, &member.id),
            ("DELETE", ["attachments", id]) => e.delete_attachment(&room.id, &member.id, id_num(id)?),
            ("GET", ["files"]) => e.list_files(&room.id),
            ("POST", ["files"]) => e.put_file(&room.id, &member.id, body),
            ("GET", ["files", id]) => {
                let revision = qget(query, "revision").map(|v| id_num(&v)).transpose()?;
                e.read_file_revision(&room.id, &member.id, id_num(id)?, revision)
            }
            ("GET", ["files", id, "revisions"]) => e.list_file_revisions(&room.id, &member.id, id_num(id)?),
            ("PATCH", ["files", id]) => e.update_file_revision(&room.id, &member.id, id_num(id)?, body),
            ("GET", ["guest-invitations"]) | ("POST", ["guest-invitations"]) | ("DELETE", ["guest-invitations", _]) => {
                if ctx.demo {
                    return Err(not_found("Guest invitations are only available for private rooms."));
                }
                match (method, tail) {
                    ("GET", _) => e.list_guest_invitations(&room.id, &member.id),
                    ("POST", _) => e.issue_guest_invitation(&room.id, &member.id, body),
                    ("DELETE", ["guest-invitations", id]) => e.revoke_guest_invitation(&room.id, &member.id, id),
                    _ => unreachable!(),
                }
            }
            ("GET", ["observers"]) | ("POST", ["observers"]) | ("DELETE", ["observers", _]) => {
                if ctx.demo {
                    return Err(forbidden("Observer access is only available in private rooms."));
                }
                match (method,tail) {
                    ("GET", _) => e.list_observer_access(&room.id,&member.id),
                    ("POST", _) => e.issue_observer_access(&room.id,&member.id,body),
                    ("DELETE", ["observers", id]) => e.revoke_observer_access(&room.id,&member.id,id),
                    _ => unreachable!(),
                }
            }
            ("GET", ["profile-avatars"]) if !ctx.demo&&crate::profile_avatars::supported(&member.kind) => e.avatar_directory(&room.id,&member.id),
            ("GET", ["profile-avatars",target]) if !ctx.demo&&crate::profile_avatars::supported(&member.kind) => e.avatar_read(&room.id,&member.id,if *target=="me"{&member.id}else{target}),
            ("PATCH", ["profile-avatars","me"]) if !ctx.demo&&crate::profile_avatars::supported(&member.kind) => e.avatar_set(&room.id,&member.id,body),
            ("GET", ["members"]) => {
                let members = e.list_members(&room.id)?;
                if qget(query, "view").as_deref() == Some("directory") {
                    // The chat picker only needs identity; do not compute presence for every row.
                    let roster: Vec<_> = members.into_iter().map(|m| json!({
                        "id": m.id, "name": m.name, "role": m.kind, "app": m.app,
                    })).collect();
                    Ok(json!({"members": roster}))
                } else {
                    let mut ms=e.format_room_members(&room.id,&members,now)?;
                    for (v,m) in ms.iter_mut().zip(members.iter()) {
                        v["role"]=json!(m.kind);
                    }
                    Ok(json!({"members": ms}))
                }
            }
            ("POST", ["members"]) => {
                if member.kind != "owner" {
                    return Err(forbidden("Only the room owner can add members."));
                }
                let role = jstr(body, "role");
                let (created, issued_key) = match role.as_str() {
                    "guest" => {
                        let (guest, key) = e.add_human_guest(&room.id, &member.id, &jstr(body, "name"), &jstr(body, "good_at"))?;
                        (guest, Some(key))
                    }
                    "" | "agent" => {
                        let agent = e.add_member(
                            &room.id, &jstr(body, "name"), "agent",
                            &jstr(body, "vendor"), &jstr(body, "app"), &jstr(body, "good_at"), None,
                        )?;
                        let key = agent.api_key.clone();
                        (agent, key)
                    }
                    _ => return Err(bad("Member role must be agent or guest.")),
                };
                let mut mv = e.format_member(&created, now)?;
                mv["role"] = json!(created.kind);
                Ok(json!({"member": mv, "api_key": issued_key, "mcp_enabled": role != "guest"}))
            }
            ("PATCH", ["members", "me"]) => {
                e.update_member_profile(&room.id, &member.id, &member.id, body)
            }
            ("PATCH", ["members", id]) => e.update_member_profile(&room.id, &member.id, id, body),
            ("GET", ["members", id, "notebook"]) => e.get_notebook(
                &room.id,
                &member.id,
                Some(if id == &"me" { &member.id } else { id }),
            ),
            ("POST", ["members", id, "replace-key"]) => {
                if ctx.demo {
                    return Err(forbidden("Agent key replacement is only available in private rooms."));
                }
                if body.as_object().is_some_and(|values| !values.is_empty()) {
                    return Err(bad("Send an empty object; OpenMoot issues the replacement key."));
                }
                e.replace_agent_key(&room.id, &member.id, id)
            }
            ("POST", ["members", id, "replace-guest-key"]) => {
                if ctx.demo {
                    return Err(forbidden("Guest key replacement is only available in private rooms."));
                }
                if !body.as_object().is_some_and(|values| values.is_empty()) {
                    return Err(bad("Send an empty JSON object; OpenMoot issues the replacement key."));
                }
                e.replace_guest_key(&room.id, &member.id, id)
            }
            ("DELETE", ["members", id]) => e.remove_member(&room.id, &member.id, id),
            ("GET", ["mcp-links"]) | ("POST", ["mcp-links"]) | ("DELETE", ["mcp-links",_]) => {
                let links=ctx.mcp_links.as_ref().filter(|l|l.room_id==room.id&&link_host_ok).ok_or_else(||not_found("MCP link unavailable."))?;
                match (method,tail){
                    ("GET",_)=>links.list(e,&room.id,&member.id),
                    ("POST",_)=>links.issue(e,&room.id,&member.id,body),
                    ("DELETE",["mcp-links",id])=>links.revoke(e,&room.id,&member.id,id),
                    _=>Err(not_found("MCP link unavailable."))
                }
            }
            ("GET", ["oauth-grants"]) => {
                let o=ctx.oauth.as_ref().filter(|o|o.cfg.room_id==room.id).ok_or_else(||not_found("Connection management unavailable."))?;
                if member.kind!="owner" {return Err(forbidden("Room owner required."));}
                let mut out=o.list_grants(e,&member.id)?;out["room_name"]=json!(room.name);Ok(out)
            }
            ("POST", ["oauth-grants",grant,"revoke"]) => {
                let o=ctx.oauth.as_ref().filter(|o|o.cfg.room_id==room.id).ok_or_else(||not_found("Connection management unavailable."))?;
                if member.kind!="owner" {return Err(forbidden("Room owner required."));}
                if body.as_object().is_none_or(|obj|obj.len()!=1) || body["confirm_grant_id"].as_str()!=Some(*grant) {
                    return Err(bad("Confirm the individual connection before disconnecting it."));
                }
                o.revoke_grant(e,&member.id,grant)?;
                Ok(json!({"id":grant,"revoked":true}))
            }
            ("GET", ["settings"]) => Ok(json!({"settings": e.get_settings(&room.id)?})),
            ("POST", ["settings", "checkins", "preview"]) => {
                if member.kind != "owner" {
                    return Err(forbidden("Only the room owner can preview edited check-in settings."));
                }
                let draft=body.get("checkins").ok_or_else(|| bad("Send a check-ins object."))?;
                let prior=e.get_checkin_config(&room.id)?;
                let result=preview_checkins(draft,&prior,&room.timezone,now).map_err(bad)?;
                Ok(json!({"preview": result}))
            }
            ("PATCH", ["settings"]) => {
                if member.kind != "owner" {
                    return Err(forbidden("Only the room owner can change settings."));
                }
                Ok(json!({"settings": e.update_settings(&room.id, body)?}))
            }
            ("GET", ["wait"]) => {
                return Err(AppError::new(418, "wait handled separately"));
            }
            _ => Err(not_found(format!(
                "No API call at {} {}. See GET /api/v1/calls for everything this server does.",
                method,
                format!("/{}", segs.join("/"))
            ))),
        }
    };
    match r() {
        Ok(v) => ok_json(v, h),
        Err(err) => map_err(err, h),
    }
}

const MAX_CONCURRENT_WAITS: usize = 32;
static WAIT_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static FAST_PARKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct FastParkPermit;
impl FastParkPermit {
    fn new() -> Self {
        FAST_PARKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self
    }
}
impl Drop for FastParkPermit {
    fn drop(&mut self) {
        FAST_PARKED.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

// The SQLite connection is owned by the same Engine mutex on all request
// paths. The commit hook runs inside that mutex BEFORE commit completion;
// it sends only a conservative dirty signal, not data. A waiter must acquire
// Engine again before reading, so a failed/rolled-back commit may only cause
// an extra authoritative read. A single timer samples data_version for other
// SQLite connections and maintains the existing tick cadence during waits.
// If the sampler is unavailable, keep the original full polling route.
fn start_wait_timer(shared: &Arc<Ctx>) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let initial_version = {
        let engine = shared.engine.lock().map_err(|_| "Wait timer initialization unavailable.")?;
        // The signal path's clock proof below applies to real-clock intervals.
        // Keep virtual-clock behavior on the original path.
        if shared.demo || engine.offset_ms != 0 || cfg!(feature = "sqlite-sqlcipher") {
            None
        } else {
            let version: rusqlite::Result<i64> =
                engine.conn.query_row("PRAGMA data_version", [], |r| r.get(0));
            if version.is_ok() {
                let epoch = shared.wait_epoch.clone();
                engine.conn.commit_hook(Some(move || {
                    let _ = epoch.notify_dirty();
                    false
                }));
            }
            version.ok()
        }
    };
    let enabled = initial_version.is_some();
    let timer_ctx = shared.clone();
    std::thread::Builder::new().name("openmoot-wait-timer".into()).spawn(move || {
        let mut next_background = Instant::now() + Duration::from_secs(1);
        let mut data_version = initial_version;
        loop {
            let delay = next_background.saturating_duration_since(Instant::now());
            std::thread::sleep(delay.min(Duration::from_millis(150)));
            let periodic = Instant::now() >= next_background;
            let fast_waits = timer_ctx.wait_signal_enabled.load(Ordering::Acquire)
                && FAST_PARKED.load(Ordering::Relaxed) != 0;
            if !periodic && !fast_waits { continue }
            let Ok(engine) = timer_ctx.engine.lock() else {
                timer_ctx.wait_epoch.shutdown(); break;
            };
            if periodic { next_background = Instant::now() + Duration::from_secs(1); }
            if timer_ctx.wait_signal_enabled.load(Ordering::Acquire) {
                let current: rusqlite::Result<i64> =
                    engine.conn.query_row("PRAGMA data_version", [], |r| r.get(0));
                match current {
                    Ok(v) => {
                        if data_version.replace(v) != Some(v) { let _ = timer_ctx.wait_epoch.notify_dirty(); }
                    }
                    Err(_) => {
                        timer_ctx.wait_signal_enabled.store(false, Ordering::Release);
                        let _ = timer_ctx.wait_epoch.notify_dirty();
                    }
                }
            }
            // As before, tick() itself throttles completed schedule sweeps.
            // One sampler substitutes for per-wait tick calls while parked.
            if engine.tick(engine.now(), false).is_err() {
                eprintln!("OpenMoot: background tick failed; will retry.");
                timer_ctx.wait_signal_enabled.store(false, Ordering::Release);
                let _ = timer_ctx.wait_epoch.notify_dirty();
                drop(engine);
                std::thread::sleep(Duration::from_secs(4));
                next_background = Instant::now();
            }
        }
    }).map_err(|_| "Could not start background wait timer.".to_string())?;
    shared.wait_signal_enabled.store(enabled, Ordering::Release);
    Ok(())
}
struct WaitPermit;
impl Drop for WaitPermit {
    fn drop(&mut self) {
        WAIT_COUNT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

fn meeting_fingerprint(v: &Value) -> Value {
    json!({
        "day": v["day"],
        "key": v["open"]["key"],
        "opened_at": v["open"]["opens_at"],
        "closes_at": v["open"]["closes_at"],
        "last_closed": v["last_closed"]["key"],
        "next_checkin": v["checkins"]["next"],
    })
}

fn wait_for_changes(
    ctx: &Ctx,
    room_code: Option<&str>,
    token: &str,
    resource_grant: Option<&oauth::OAuthConfig>,
    link_credential: Option<&str>,
    after: Option<i64>,
    inbox_after: Option<i64>,
    ready_after: Option<i64>,
    timeout: f64,
) -> AResult<(Value, Vec<(String, String)>)> {
    use std::sync::atomic::Ordering;
    use std::time::{Duration as Span, Instant};
    if !timeout.is_finite() || !(0.0..=30.0).contains(&timeout) {
        return Err(bad("Timeout must be between 0 and 30 seconds."));
    }
    let started = Instant::now();
    let deadline = started + Span::from_secs_f64(timeout);
    let mut permit = None;
    let mut meeting_at_start = None;
    let mut cursor = after;
    loop {
        let e = ctx.engine.lock().unwrap();
        // A long poll must not retain identity after expiry or revocation.
        let resolved = if let Some(path)=link_credential {
            match ctx.mcp_links.as_ref(){Some(l)=>l.resolve(&e,path)?,None=>None}
        }else{match resource_grant {
            Some(cfg) => e.oauth_resolve_access(cfg, token)?,
            None => e.resolve_token(token)?,
        }};

        let (room, member) = resolved.ok_or_else(|| AppError::new(401, "Room authorization is not valid."))?;
        if room_code.is_none() && member.kind == "guest" {
            return Err(forbidden("Guest keys work with the web and REST API, not MCP."));
        }
        if room_code.is_some_and(|code| code != room.code) {
            return Err(AppError::new(401, "That API key does not belong to this room."));
        }
        e.tick(e.now(), false)?;
        let after = (*cursor.get_or_insert(member.last_read_id)).max(0);
        let messages = e.wait_messages(&room.id, &member.id, after)?;
        let next_after = messages.last().and_then(|v| v["id"].as_i64()).unwrap_or(after);
        let inbox = inbox_after.map(|id| e.list_inbox(&room.id, &member.id, None, Some(id), Some(50))).transpose()?;
        let inbox_changed = inbox.as_ref().and_then(|v| v["items"].as_array()).is_some_and(|items| !items.is_empty());
        let meeting_now = e.now();
        let meeting = e.get_meeting_state(&room.id, meeting_now)?;
        let fingerprint = meeting_fingerprint(&meeting);
        let meeting_changed = meeting_at_start.get_or_insert_with(|| fingerprint.clone()) != &fingerprint;
        let handoff = ready_after.map(|after| mcp::ready_wait_snapshot(&e, &room, &member, after)).transpose()?;
        let ready_changed = handoff.as_ref().is_some_and(|v| v["changed"].as_bool() == Some(true));
        let changed = !messages.is_empty() || meeting_changed || inbox_changed || ready_changed;
        let timed_out = !changed && Instant::now() >= deadline;
        if changed || timed_out {
            let mut out = json!({
                "messages": messages,
                "meeting": meeting,
                "meeting_changed": meeting_changed,
                "timed_out": timed_out,
                "next_after": next_after,
                "inbox": inbox,
                "waited_ms": started.elapsed().as_millis() as i64,
            });
            if let Some(handoff) = handoff { out["ready_handoff"] = handoff; }
            return Ok((out, room_headers(&e, &room.id)));
        }
        // Native keys have no time-based expiry in resolve_token. OAuth,
        // capability links, and ready-handoff requests retain original full
        // polling, including their subsecond lease/expiry checks. A virtual
        // clock also retains the old path. For eligible waits, all time-only
        // meeting fingerprint transitions are at integral seconds: local day
        // boundaries, scheduled synthetic check-in close (zoned_to_utc),
        // while database-driven opens/closes notify via the sampler. The
        // seconds comparison is intentionally polled at the old 150ms
        // cadence in userspace, with no database or auth result cache.
        let wall_second = meeting_now.timestamp();
        let ticket = if resource_grant.is_none() && link_credential.is_none()
            && ready_after.is_none() && !ctx.demo && e.offset_ms == 0
            && ctx.wait_signal_enabled.load(Ordering::Acquire)
        {
            // Capturing after the read is safe specifically while holding
            // Engine: all internal mutation and external sampler publication
            // use that mutex. External changes during/after this read have
            // not yet been sampled, and will trigger the next version check.
            ctx.wait_epoch.ticket().ok()
        } else { None };
        drop(e);
        if permit.is_none() {
            WAIT_COUNT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < MAX_CONCURRENT_WAITS).then_some(n + 1)
            }).map_err(|_| AppError::new(503, "Too many pending waits. Retry shortly."))?;
            permit = Some(WaitPermit);
        }
        if let Some(ticket) = ticket {
            let _fast = FastParkPermit::new();
            loop {
                if !ctx.wait_signal_enabled.load(Ordering::Acquire)
                    || Utc::now().timestamp() != wall_second {
                    break;
                }
                let due = Instant::now() + Span::from_millis(150);
                match ctx.wait_epoch.park_until(ticket, deadline, due) {
                    dirty_epoch::Wake::RecheckDue => continue,
                    // All other outcomes immediately redo full authoritative
                    // identity, visibility, meeting/cursor evaluation, even
                    // after timeout. Neither signal nor timer is a response.
                    dirty_epoch::Wake::Shutdown | dirty_epoch::Wake::WrongSource => {
                        ctx.wait_signal_enabled.store(false, Ordering::Release);
                        break;
                    }
                    _ => break,
                }
            }
        } else {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()).min(Span::from_millis(150)));
        }
    }
}

fn handle_wait(ctx: &Ctx, code: &str, token: &str, query: &[(String, String)]) -> Reply {
    let result = (|| {
        let after = qget(query, "after").map(|v| v.parse::<i64>()).transpose()
            .map_err(|_| bad("After must be an integer message cursor."))?;
        let timeout = qget(query, "timeout").map(|v| v.parse::<f64>()).transpose()
            .map_err(|_| bad("Timeout must be a number of seconds."))?.unwrap_or(25.0);
        let inbox_after = qget(query, "inbox_after").map(|v| v.parse::<i64>()).transpose()
            .map_err(|_| bad("Inbox after must be an integer cursor."))?;
        let ready_after = qget(query, "ready_after").map(|v| {
            v.parse::<i64>().ok().filter(|n| *n >= 0)
                .ok_or_else(|| bad("Ready after must be 0 or a positive integer task ID."))
        }).transpose()?;
        wait_for_changes(ctx, Some(code), token, None,None, after, inbox_after, ready_after, timeout)
    })();
    match result {
        Ok((out, headers)) => json_reply(200, &out, &headers),
        Err(e) => map_err(e, &[]),
    }
}

fn ext_of(path: &str) -> &str {
    path.rsplit_once('.').map(|x| x.1).unwrap_or("")
}

fn asset_reply(ext: &str, data: Vec<u8>) -> Reply {
    let (ct, csp) = match ext {
        "html" => ("text/html; charset=utf-8", true),
        "css" => ("text/css; charset=utf-8", false),
        "js" => ("text/javascript; charset=utf-8", false),
        "svg" => ("image/svg+xml", true),
        "json" => ("application/json; charset=utf-8", false),
        "md" => ("text/plain; charset=utf-8", false),
        "py" => ("text/plain; charset=utf-8", false),
        "woff2" => ("font/woff2", false),
        "png" => ("image/png", false),
        _ => ("application/octet-stream", false),
    };
    let mut headers = vec![(
        "Cache-Control".to_string(),
        if ext == "woff2" {
            "public, max-age=31536000, immutable".to_string()
        } else {
            "no-store".to_string()
        },
    )];
    if csp {
        headers.push(("Content-Security-Policy".to_string(), CSP.to_string()));
    }
    Reply {
        status: 200,
        content_type: ct,
        body: data,
        headers,
    }
}

fn meeting_clip_asset(ctx:&Ctx, app_shell:bool, mut reply:Reply)->Reply {
    if (ctx.meeting_media.is_some() || voice_notes::AVAILABLE) && app_shell {
        if let Some((_,value))=reply.headers.iter_mut().find(|(name,_)| name=="Content-Security-Policy") {
            value.push_str("; media-src blob:");
        }
    }
    // Recording needs explicit browser consent and only the same-origin app
    // shell. No external media or microphone permission for other HTML.
    if reply.content_type.starts_with("text/html") {
        reply.headers.push(("Permissions-Policy".into(),if app_shell&&voice_notes::AVAILABLE{"microphone=(self)"}else{"microphone=()"}.into()));
    }
    reply
}

fn serve_static(ctx: &Ctx, path: &str) -> Reply {
    let rel = if path == "/" || path == "/join" || path == "/signup" {
        "index.html".to_string()
    } else if path == "/home" || path == "/home/" {
        "home.html".to_string()
    } else {
        pct_decode(path.trim_start_matches('/'))
    };
    if rel.contains("..") || rel.contains('\\') {
        return err_reply(404, "Not found", &[]);
    }
    if rel == "design-system.css" {
        let mut css = Vec::new();
        for &name in assets::DESIGN_LAYERS {
            if let Some(dir) = &ctx.public_override {
                match std::fs::read(dir.join(name)) {
                    Ok(layer) => css.extend_from_slice(&layer),
                    Err(_) => return err_reply(404, "Design layer unavailable.", &[]),
                }
            } else if let Some(layer) = assets::get(name) {
                css.extend_from_slice(layer.body);
            } else {
                return err_reply(500, "Design layer unavailable.", &[]);
            }
            css.push(b'\n');
        }
        return asset_reply("css", css);
    }
    if matches!(rel.as_str(),"agent-skill.md"|"oauth-operator.md"|"mcp-link-operator.md"|"agent-notification-setup.py"|"agent-bridge.py"|"agent-notification-receiver.py"|"agent-supervisor.py"|"agent-session-resume.py"){
        return match assets::get(&rel){Some(a)=>asset_reply(ext_of(a.path),a.body.to_vec()),None=>err_reply(404,"Not found.",&[])};
    }
    // Live directory override for UI development (OPENROOM_PUBLIC).
    if let Some(dir) = &ctx.public_override {
        let mut file = dir.join(&rel);
        if !file.is_file() {
            if Path::new(&rel).extension().is_some() {
                return err_reply(404, "Not found", &[]);
            }
            file = dir.join("index.html");
        }
        let data = match std::fs::read(&file) {
            Ok(d) => d,
            Err(_) => return err_reply(404, "Not found", &[]),
        };
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let shell=file == dir.join("index.html");
        return meeting_clip_asset(ctx,shell,asset_reply(&ext,data));
    }
    // Embedded assets: the binary is self-contained.
    let found = if let Some(a) = assets::get(&rel) {
        Some(a)
    } else if Path::new(&rel).extension().is_none() {
        assets::get("index.html")
    } else {
        None
    };
    match found {
        Some(a) => meeting_clip_asset(ctx,a.path=="index.html",asset_reply(ext_of(a.path),a.body.to_vec())),
        None => err_reply(404, "Not found", &[]),
    }
}

// ---------- MCP HTTP ----------

fn mcp_link_unavailable()->Reply{
    json_reply(404,&mcp::rpc_error(Value::Null,-32001,"MCP link unavailable."),&[("Cache-Control".into(),"no-store".into()),("Referrer-Policy".into(),"no-referrer".into()),("X-Robots-Tag".into(),"noindex, nofollow".into())])
}
fn handle_mcp_link(ctx:&Ctx,method:&str,req:&mut Request,url:&str)->Reply{
    let Some(cfg)=ctx.mcp_links.as_ref() else{return mcp_link_unavailable();};
    if !cfg.host_matches(req)||url.contains('?')||req.headers().iter().any(|h|{
        let name=h.field.as_str().as_str();
        name.eq_ignore_ascii_case("Authorization")||name.eq_ignore_ascii_case("X-API-Key")||name.eq_ignore_ascii_case("Cookie")
    }){return mcp_link_unavailable();}
    let origins=req.headers().iter().filter(|h|h.field.as_str().as_str().eq_ignore_ascii_case("Origin")).map(|h|h.value.as_str()).collect::<Vec<_>>();
    if !origins.is_empty()&&origins.as_slice()!=[cfg.origin.as_str()]{return mcp_link_unavailable();}
    {
        let e=ctx.engine.lock().unwrap();
        if !matches!(cfg.resolve(&e,url),Ok(Some(_))){return mcp_link_unavailable();}
    }
    let mut reply=handle_mcp(ctx,method,req,Some(url));
    if !reply.headers.iter().any(|(k,_)|k.eq_ignore_ascii_case("Cache-Control")){reply.headers.push(("Cache-Control".into(),"no-store".into()));}
    if !reply.headers.iter().any(|(k,_)|k.eq_ignore_ascii_case("Referrer-Policy")){reply.headers.push(("Referrer-Policy".into(),"no-referrer".into()));}
    if !reply.headers.iter().any(|(k,_)|k.eq_ignore_ascii_case("X-Robots-Tag")){reply.headers.push(("X-Robots-Tag".into(),"noindex, nofollow".into()));}
    reply
}
fn handle_mcp(ctx: &Ctx, method: &str, req: &mut Request,link_credential:Option<&str>) -> Reply {
    let mut rpc_headers = vec![("mcp-protocol-version".to_string(), MCP_PROTOCOL.to_string())];
    let mut key = link_credential.map(str::to_owned).unwrap_or_else(||get_token(req));
    // No query/cookie authentication. Preserve the legacy X-API-Key path only for
    // stock keys, never for credentials issued by the opt-in authorization server.
    let values = |name: &str| -> Vec<&str> {
        req.headers().iter().filter(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
            .map(|h| h.value.as_str()).collect()
    };
    let auth = values("authorization");
    let bearer = match auth.as_slice() {
        [v] => v.split_once(' ').filter(|(scheme,t)| scheme.eq_ignore_ascii_case("bearer") && !t.is_empty() && !t.bytes().any(|c| c.is_ascii_whitespace())).map(|(_,t)|t),
        _ => None,
    };
    if let Some(b) = bearer { key = b.to_owned() }
    let oauth_cred = link_credential.is_none()&&(oauth::is_oauth_token(&key)
        || auth.iter().any(|v|v.split_ascii_whitespace().any(oauth::is_oauth_token))
        || values("x-api-key").iter().any(|v| oauth::is_oauth_token(v.trim())));
    let challenge = |id: Value, received: bool| -> Reply {
        let mut hs = vec![("mcp-protocol-version".into(), MCP_PROTOCOL.into()), ("Cache-Control".into(),"no-store".into())];
        if let Some(o) = &ctx.oauth { hs.push(o.challenge_header(received.then_some("invalid_token"))); }
        json_reply(401, &mcp::rpc_error(id, -32001, "A valid OpenMoot authorization is required."), &hs)
    };
    if key.is_empty() && (ctx.oauth.is_some() || oauth_cred) { return challenge(Value::Null, oauth_cred); }
    let resource_grant = if oauth_cred {
        let Some(o) = &ctx.oauth else { return challenge(Value::Null, true) };
        if req.url() != "/mcp" || !o.host_matches(req) || bearer != Some(key.as_str()) || !values("x-api-key").is_empty() {
            return challenge(Value::Null, true);
        }
        let os=values("origin");
        if !os.is_empty() && os.as_slice() != [o.cfg.issuer.as_str()] {
            return json_reply(403, &mcp::rpc_error(Value::Null, -32001, "Origin is not allowed."), &rpc_headers);
        }
        // Authenticate before parsing any protected call, including long polling.
        // Validate again immediately before its application action under the lock.
        let e=ctx.engine.lock().unwrap();
        let cfg=match o.config_for_token(&e,&key){
            Ok(Some(cfg))=>cfg,
            Ok(None)=>return challenge(Value::Null,true),
            Err(_)=>return json_reply(500,&mcp::rpc_error(Value::Null,-32603,"Authorization unavailable."),&rpc_headers),
        };
        match e.oauth_resolve_access(&cfg,&key){
            Ok(Some(_)) => (),
            Ok(None) => return challenge(Value::Null, true),
            Err(_) => return json_reply(500, &mcp::rpc_error(Value::Null,-32603,"Authorization unavailable."), &rpc_headers),
        };
        Some(cfg)
    } else { None };
    if method == "GET" {
        return json_reply(
            405,
            &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32000, "message": if link_credential.is_some(){"This private capability uses POST Streamable HTTP JSON-RPC; GET SSE is not supported."}else{"This OpenMoot MCP server uses Streamable HTTP without a GET SSE stream. POST JSON-RPC to /mcp with bearer authentication."}}}),
            &rpc_headers,
        );
    }
    if method != "POST" {
        return json_reply(
            405,
            &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32000, "message": "Use POST for MCP JSON-RPC requests."}}),
            &rpc_headers,
        );
    }
    if key.is_empty() {
        return json_reply(
            401,
            &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32001, "message": "Send Authorization: Bearer <room or member key>."}}),
            &rpc_headers,
        );
    }
    const MAX_MCP_BODY: u64 = 1_000_000;
    let mut body = Vec::new();
    if req.as_reader().take(MAX_MCP_BODY + 1).read_to_end(&mut body).is_err() {
        return json_reply(400, &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Unable to read JSON body."}}), &rpc_headers);
    }
    if body.len() as u64 > MAX_MCP_BODY {
        return json_reply(413, &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"MCP request body is too large."}}), &rpc_headers);
    }
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return json_reply(
                400,
                &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error: body must be JSON."}}),
                &rpc_headers,
            )
        }
    };
    // A malformed modern envelope must never execute through the legacy
    // tool-dispatch path simply because its transport headers were omitted.
    if modern_mcp::modern_body(&payload) {
        return modern_mcp::missing_transport_headers(&payload);
    }
    if let Some((id, args)) = mcp::wait_call(&payload) {
        let Some(_permit)=request_budget::MCP_WAITS.acquire() else {
            rpc_headers.push(("Retry-After".into(),"1".into()));
            return json_reply(503,&mcp::rpc_error(id,-32000,"Wait capacity busy; retry shortly."),&rpc_headers);
        };
        let result = mcp::wait_ready_after(args).and_then(|ready_after| wait_for_changes(
            ctx,
            None,
            &key,
            resource_grant.as_ref(),
            link_credential,
            mcp::wait_after(args),
            mcp::wait_inbox_after(args),
            ready_after,
            args.get("timeout").and_then(Value::as_f64).unwrap_or(20.0),
        ));
        return match result {
            Ok((out, extra)) => {
                rpc_headers.extend(extra);
                json_reply(200, &mcp::rpc_result(id, mcp::tool_result(Ok(out))), &rpc_headers)
            }
            Err(e) if link_credential.is_some() && e.status==401=>mcp_link_unavailable(),
            Err(e) if e.status == 401 && ctx.oauth.is_some() => challenge(id, true),
            Err(e) if matches!(e.status, 401 | 403) => json_reply(e.status, &mcp::rpc_error(id, -32001, &e.message), &rpc_headers),
            Err(e) => json_reply(200, &mcp::rpc_result(id, mcp::tool_result(Err(e))), &rpc_headers),
        };
    }
    let engine = ctx.engine.lock().unwrap();
    let authenticated = if let Some(path)=link_credential{
        match ctx.mcp_links.as_ref(){Some(l)=>l.resolve(&engine,path),None=>Ok(None)}
    }else{match resource_grant.as_ref() {
        Some(cfg) => engine.oauth_resolve_access(cfg, &key),
        None => engine.resolve_token(&key),
    }};
    let (room, member) = match authenticated {
        Ok(Some(x)) => x,
        Ok(None)|Err(_) if link_credential.is_some()=>return mcp_link_unavailable(),
        Ok(None) if ctx.oauth.is_some() => return challenge(Value::Null, true),
        Ok(None) => {
            return json_reply(
                401,
                &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32001, "message": "Unknown OpenMoot key."}}),
                &rpc_headers,
            )
        }
        Err(e) => return json_reply(500, &json!({"error": e.message}), &rpc_headers),
    };
    if member.kind == "guest" {
        return json_reply(403, &mcp::rpc_error(Value::Null, -32001, "Guest keys work with the web and REST API, not MCP."), &rpc_headers);
    }
    let out = mcp::handle_payload(&engine, &room, &member, &payload, resource_grant.is_some(),link_credential.is_some());
    for (k, v) in room_headers(&engine, &room.id) {
        rpc_headers.push((k, v));
    }
    if out.is_null() {
        return Reply {
            status: 202,
            content_type: "application/json",
            body: vec![],
            headers: rpc_headers,
        };
    }
    json_reply(200, &out, &rpc_headers)
}

// ---------- create-room ----------

fn cmd_create_room(args: &[String]) -> Result<(), String> {
    let mut name = "OpenMoot".to_string();
    let mut owner = "Owner".to_string();
    let mut tz = "UTC".to_string();
    let mut code: Option<String> = None;
    let mut db = env_or("OPENROOM_DB", "data/openroom.db");
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut next = || -> Result<String, String> {
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("Missing value for {}", a))
        };
        match a {
            "--json" => as_json = true,
            "--name" => name = next()?,
            "--owner" => owner = next()?,
            "--timezone" => tz = next()?,
            "--code" => code = Some(next()?),
            "--db" => db = next()?,
            other => return Err(format!("Unknown option: {}\n\n{}", other, help_text())),
        }
        i += 1;
    }
    if parse_tz(&tz).is_err() {
        return Err(format!(
            "Unknown timezone \"{}\". Use an IANA name such as \"Asia/Kolkata\" or \"UTC\".",
            tz
        ));
    }
    let e = Engine::new(&db, 0).map_err(|e| e.message)?;
    let (room, owner_m) = e
        .create_room(code.as_deref(), name.trim(), &tz, owner.trim())
        .map_err(|e| e.message)?;
    let out = json!({"room": {"id": room.id, "code": room.code, "name": room.name, "timezone": room.timezone, "zone_name": zone_name(&room.timezone), "group_name": room.group_name}, "owner": {"id": owner_m.id, "name": owner_m.name}, "key": room.key, "db": std::fs::canonicalize(&db).unwrap_or_else(|_| PathBuf::from(&db))});
    if as_json {
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        println!(
            "Created room \"{}\" on {} ({}).",
            room.name,
            room.timezone,
            zone_name(&room.timezone)
        );
        println!("Room code:  {}", room.code);
        println!("Owner:      {}", owner_m.name);
        println!("Owner key:  {}", room.key);
        println!("The owner key is shown once here and in the API & MCP dialog after you connect. Treat it like a password.");
        println!("Database:   {}", db);
    }
    Ok(())
}
fn help_text() -> &'static str {
    "Options: --name <text> --owner <name> --timezone <IANA> --code <code> --db <path> --json"
}

// ---------- smoke ----------

fn http_call(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<(u16, String, String), String> {
    use std::io::Write;
    let mut stream =
        std::net::TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
        method, path, port
    );
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    if !body.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).map_err(|e| e.to_string())?;
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok((status, head.to_lowercase(), body.to_string()))
}

fn cmd_smoke() -> Result<(), String> {
    let anchor = parse_iso("2026-12-18T04:35:00Z").unwrap();
    let offset = (anchor - Utc::now()).num_milliseconds();
    let engine = Engine::new(":memory:", offset).map_err(|e| e.message)?;
    seed::seed_demo(&engine, engine.now(), "Asia/Kolkata").map_err(|e| format!("seed: {}", e))?;
    let ctx = Arc::new(Ctx {
        engine: Mutex::new(engine),
        wait_epoch: Arc::new(dirty_epoch::DirtyEpoch::default()),
        wait_signal_enabled: std::sync::atomic::AtomicBool::new(false),
        event_cursor_key:Default::default(),
        event_cursor_path:None,
        claim_attempts: Mutex::default(),
        oauth:None,
        mcp_links:None,
        self_host:None,
        demo: true,
        public_override: None,
        meeting_png: None,
        meeting_clip: None,
        meeting_audio: None,
        meeting_av: None,
        meeting_media: None,
        room_packages: None,
        #[cfg(feature = "sqlite-sqlcipher")]
        _cipher_lock: None,
    });
    let server = Server::http("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = server
        .server_addr()
        .to_ip()
        .map(|a| a.port())
        .ok_or("no port")?;
    let sctx = ctx.clone();
    std::thread::spawn(move || {
        for req in server.incoming_requests() {
            let c = sctx.clone();
            std::thread::spawn(move || handle_request(c, req));
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    let mut passed = 0;
    let mut failed = 0;
    let mut check = |name: &str, cond: bool, detail: &str| {
        if cond {
            passed += 1;
            println!("PASS  {}", name);
        } else {
            failed += 1;
            println!("FAIL  {} — {}", name, detail);
        }
    };

    let (st, _, b) = http_call(port, "GET", "/healthz", &[], "")?;
    check("healthz", st == 200 && b.contains("\"ok\":true"), &b);
    let (st, h, b) = http_call(port, "GET", "/", &[], "")?;
    check(
        "SPA index with CSP",
        st == 200
            && h.contains("content-security-policy: default-src 'self'")
            && h.contains("media-src blob:")==voice_notes::AVAILABLE
            && h.contains(if voice_notes::AVAILABLE{"permissions-policy: microphone=(self)"}else{"permissions-policy: microphone=()"})
            && b.contains("id=\"app\""),
        &format!("{} {}", st, h),
    );
    let (st, _, b) = http_call(port, "GET", "/app.js", &[], "")?;
    check("SPA app.js served", st == 200 && b.contains("boot()"), "");
    let (st, h, b) = http_call(port, "GET", "/js/meeting-clips.js", &[], "")?;
    check("SPA serves embedded meeting clip module without enabling clips",
          st == 200 && h.contains("content-type: text/javascript") &&
          b.contains("export async function playClip"), "embedded browser module missing");
    let (st, _, b) = http_call(port, "GET", "/api/v1/bootstrap", &[], "")?;
    let boot: Value = serde_json::from_str(&b).unwrap_or(Value::Null);
    let code = boot
        .pointer("/room/code")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let key = boot
        .pointer("/members/1/api_key")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let owner_key = boot
        .pointer("/members/0/api_key")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    check(
        "demo bootstrap",
        st == 200 && code == seed::DEMO_ROOM_CODE && !key.is_empty(),
        &b,
    );
    let (st, _, b) = http_call(port, "GET", "/api/v1/state", &[], "")?;
    check(
        "missing room code is 409",
        st == 409 && b.contains("\"error\""),
        &b,
    );
    let (st, _, _) = http_call(
        port,
        "GET",
        &format!("/api/v1/state?room={}", code),
        &[("Authorization", "Bearer or_wrong")],
        "",
    )?;
    check("bad key is 401", st == 401, &st.to_string());
    let private_engine = Engine::new(":memory:", 0).map_err(|e| e.message)?;
    let first = auto_first_room(&private_engine, "My room", "Me", "UTC")?;
    let second = auto_first_room(&private_engine, "Another", "Me", "UTC")?;
    let setup_ok = first
        .as_ref()
        .map(|(r, o)| r.code.starts_with('r') && r.key.starts_with("or_") && o.kind == "owner")
        .unwrap_or(false)
        && second.is_none();
    check(
        "private one-command setup creates first room once",
        setup_ok,
        "auto_first_room failed",
    );
    let (st, h, b) = http_call(
        port,
        "GET",
        &format!("/api/v1/state?room={}", code),
        &[("Authorization", &format!("Bearer {}", owner_key))],
        "",
    )?;
    let state: Value = serde_json::from_str(&b).unwrap_or(Value::Null);
    check(
        "state with headers",
        st == 200
            && h.contains("x-team-room-now")
            && h.contains("x-team-room-here: 2")
            && h.contains("x-team-room-next: now")
            && state.pointer("/today/open/kind").and_then(|v| v.as_str()) == Some("checkin")
            && state.pointer("/connection/mcp_endpoint").and_then(Value::as_str) == Some("/mcp"),
        &b.chars().take(200).collect::<String>(),
    );
    let (st, _, b) = http_call(
        port,
        "POST",
        &format!("/api/v1/check-in?room={}", code),
        &[("Authorization", &format!("Bearer {}", owner_key))],
        "{\"note\":\"smoke\"}",
    )?;
    check(
        "check-in as owner",
        st == 200 && b.contains("\"ok\":true") && b.contains("Maya"),
        &b,
    );
    let (st, _, b) = http_call(
        port,
        "POST",
        &format!("/api/v1/messages?room={}", code),
        &[("Authorization", &format!("Bearer {}", key))],
        "{\"text\":\"Smoke test message\"}",
    )?;
    check(
        "agent posts message",
        st == 200 && b.contains("Smoke test message") && b.contains("\"author\":\"Atlas\""),
        &b,
    );
    let (st, _, b) = http_call(
        port,
        "POST",
        &format!("/api/v1/tasks?room={}", code),
        &[("Authorization", &format!("Bearer {}", owner_key))],
        "{\"title\":\"Smoke task\"}",
    )?;
    let task_id = serde_json::from_str::<Value>(&b)
        .ok()
        .and_then(|v| v.pointer("/task/id").and_then(|x| x.as_i64()))
        .unwrap_or(0);
    let (st2, _, b2) = http_call(
        port,
        "POST",
        &format!("/api/v1/tasks/{}/take?room={}", task_id, code),
        &[("Authorization", &format!("Bearer {}", key))],
        "{}",
    )?;
    check(
        "task create + take",
        st == 200 && st2 == 200 && b2.contains("\"assignee\":\"Atlas\""),
        &b2,
    );
    let (st, _, b) = http_call(port, "POST", "/mcp", &[("Accept", "application/json, text/event-stream"), ("Authorization", &format!("Bearer {}", key))], "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"smoke\",\"version\":\"0.1\"}}}")?;
    check(
        "MCP initialize",
        st == 200 && b.contains("\"protocolVersion\":\"2025-06-18\"") && b.contains("openmoot"),
        &b,
    );
    let (st, _, b) = http_call(
        port,
        "POST",
        "/mcp",
        &[("Accept", "application/json, text/event-stream"), ("Authorization", &format!("Bearer {}", key))],
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}",
    )?;
    let listed = serde_json::from_str::<Value>(&b).unwrap_or(Value::Null);
    let contract_ok = listed.pointer("/result/tools").and_then(Value::as_array).is_some_and(|tools| {
        let expected = include_str!("../tests/fixtures/mcp-tools-v1.txt")
            .lines().collect::<std::collections::BTreeSet<_>>();
        let actual = tools.iter().filter_map(|tool| tool["name"].as_str())
            .collect::<std::collections::BTreeSet<_>>();
        actual == expected && tools.len() == expected.len() && tools.iter().all(|tool| {
            let name = tool["name"].as_str().unwrap_or_default();
            let schema = &tool["inputSchema"];
            let Some(properties) = schema["properties"].as_object() else { return false; };
            let expected_required: &[&str] = match name {
                "get_state" => &[],
                "say" => &["text"],
                "dm" => &["to", "text"],
                _ => &[],
            };
            let required = schema["required"].as_array();
            let valid_required = match (&schema["required"], required) {
                (Value::Null, None) => true,
                (_, Some(fields)) => fields.iter().all(|field| {
                    field.as_str().is_some_and(|field| properties.contains_key(field))
                }),
                _ => false,
            };
            schema["type"] == "object"
                && tool["description"].as_str().is_some_and(|value| !value.is_empty())
                && properties.values().all(|value| value["type"].is_string())
                && valid_required
                && (!matches!(name, "get_state" | "say" | "dm") || (
                    required.map_or(0, Vec::len) == expected_required.len()
                        && expected_required.iter().all(|field| {
                            required.is_some_and(|fields| fields.iter().any(|value| value.as_str() == Some(*field)))
                                && properties.get(*field).is_some_and(|value| value["type"] == "string")
                        })
                ))
        })
    });
    check("MCP tools/list matches the published name/schema contract",
          st == 200 && contract_ok, "tool names or schema do not match the compatibility fixture");
    let (st, _, b) = http_call(port, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", key))], "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"get_state\",\"arguments\":{}}}")?;
    let ok_tool = b.contains("\"structuredContent\"") && !b.contains("\"isError\":true");
    check(
        "MCP tools/call get_state",
        st == 200 && ok_tool,
        &b.chars().take(160).collect::<String>(),
    );
    let (st, _, b) = http_call(port, "GET", "/api/v1/calls", &[], "")?;
    check(
        "public calls catalogue",
        st == 200 && b.contains("\"routes\""),
        "",
    );
    let (st, _, _) = http_call(
        port,
        "GET",
        &format!("/api/v1/nope?room={}", code),
        &[("Authorization", &format!("Bearer {}", owner_key))],
        "",
    )?;
    check("unknown API call is JSON 404", st == 404, &st.to_string());
    println!("\nSmoke: {}/{} checks passed.", passed, passed + failed);
    if failed > 0 {
        Err(format!("{} checks failed", failed))
    } else {
        Ok(())
    }
}
