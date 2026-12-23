//! H1 boundary only: an explicit, loopback, synthetic staging readiness harness.
//! Nothing in this module constructs the legacy Engine or serves application routes.
#[cfg(all(target_os = "linux", feature = "sqlite-bundled"))]
mod staging {
    use rusqlite::{Connection, OpenFlags};
    use serde::Deserialize;
    use std::ffi::CString;
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Take};
    use std::net::{Ipv4Addr, SocketAddrV4};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use tiny_http::{Header, Response, Server, StatusCode};

    const APPLICATION_ID: i64 = 0x4f4d4831; // OMH1: separate from all legacy stores
    const SCHEMA_VERSION: i64 = 1;
    const WORKER_PERIOD: Duration = Duration::from_secs(1);
    const FRESHNESS: Duration = Duration::from_secs(4);
    const STORE_DDL: &str = "CREATE TABLE hosted_h1_identity (singleton INTEGER PRIMARY KEY CHECK (singleton=1), store_id TEXT NOT NULL) STRICT";
    const PROBE_DDL: &str = "CREATE TABLE hosted_h1_probe (singleton INTEGER PRIMARY KEY CHECK (singleton=1), generation INTEGER NOT NULL CHECK (generation>=0)) STRICT";
    const FIXTURE_DDL: &str = "CREATE TABLE hosted_h1_fixture (id INTEGER PRIMARY KEY, snapshot TEXT NOT NULL) STRICT";

    #[derive(Deserialize)]
    #[serde(rename_all = "kebab-case")]
    enum Mode {
        SyntheticStaging,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Config {
        mode: Mode,
        listen: SocketAddrV4,
        origin: String,
        store_path: PathBuf,
        store_id: String,
        min_free_bytes: u64,
        staging_credential_fd: i32,
    }

    // Only an exact HTTPS origin, not a URL, wildcard, credential or trusted proxy claim.
    fn https_origin(origin: &str) -> bool {
        let Some(host) = origin.strip_prefix("https://") else { return false };
        host.len() <= 253
            && host.contains('.')
            && host.split('.').all(|label| {
                !label.is_empty() && label.len() <= 63
                    && !label.starts_with('-') && !label.ends_with('-')
                    && label.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            })
            && host.rsplit('.').next().is_some_and(|label| label.bytes().any(|c| c.is_ascii_lowercase()))
    }

    fn safe_path(path: &Path) -> bool {
        path.is_absolute() && fs::canonicalize(path).is_ok_and(|p| p.as_os_str() == path.as_os_str())
    }

    fn read_config(path: &Path) -> Result<Config, &'static str> {
        if !safe_path(path) || !path.is_file() { return Err("configuration unavailable"); }
        let mut raw = Vec::new();
        File::open(path).and_then(|f| f.take(8193).read_to_end(&mut raw))
            .map_err(|_| "configuration unavailable")?;
        if raw.len() > 8192 { return Err("configuration exceeds size limit"); }
        let config: Config = serde_json::from_slice(&raw).map_err(|_| "invalid staging configuration")?;
        let Mode::SyntheticStaging = config.mode;
        if *config.listen.ip() != Ipv4Addr::LOCALHOST || config.listen.port() == 0
            || !https_origin(&config.origin) || !(16..=80).contains(&config.store_id.len())
            || !config.store_id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || config.min_free_bytes < 1_048_576 || config.staging_credential_fd < 3
        { return Err("invalid staging configuration"); }
        Ok(config)
    }

    fn access(path: &Path, mode: libc::c_int) -> std::io::Result<()> {
        let s = CString::new(path.as_os_str().as_bytes()).map_err(|_| std::io::ErrorKind::InvalidInput)?;
        // SAFETY: the allocation keeps a NUL-terminated path valid for the call.
        if unsafe { libc::faccessat(libc::AT_FDCWD, s.as_ptr(), mode, libc::AT_EACCESS) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    fn immutable_launcher() -> Result<(), &'static str> {
        let path = std::env::current_exe().map_err(|_| "executable unavailable")?;
        if !safe_path(&path) { return Err("executable unavailable"); }
        // Check effective writability, including ACL grants. The synthetic test may
        // use a read-only direct parent; production packaging still requires a
        // root-owned/read-only installation path and isolated service identity.
        for candidate in [path.as_path(), path.parent().ok_or("executable unavailable")?] {
            match access(candidate, libc::W_OK) {
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied
                    || e.raw_os_error() == Some(libc::EROFS) => {}
                _ => return Err("executable and installation directory must be read-only to the service"),
            }
        }
        Ok(())
    }

    fn credential_gate(fd: i32) -> Result<(), &'static str> {
        let path = PathBuf::from(format!("/proc/self/fd/{fd}"));
        if !fs::metadata(&path).is_ok_and(|m| m.file_type().is_fifo()) {
            return Err("staging credential unavailable");
        }
        let pipe = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path).map_err(|_| "staging credential unavailable")?;
        let mut credential: Take<File> = pipe.take(33);
        let mut scratch = [0u8; 33];
        let result = (|| {
            credential.read_exact(&mut scratch[..32]).map_err(|_| "invalid staging credential")?;
            if credential.read(&mut scratch[32..]).map_err(|_| "invalid staging credential")? != 0 {
                return Err("invalid staging credential");
            }
            Ok(())
        })();
        // Bytes are only proof of inherited FD delivery for S0, not product authentication.
        scratch.fill(0);
        result
    }

    fn disk_reserve(path: &Path, min_free_bytes: u64) -> Result<(), &'static str> {
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| "storage unavailable")?;
        let mut out = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: valid NUL-terminated path and a writable statvfs-sized buffer.
        if unsafe { libc::statvfs(name.as_ptr(), out.as_mut_ptr()) } != 0 {
            return Err("storage unavailable");
        }
        // SAFETY: statvfs initialized the buffer on return 0.
        let info = unsafe { out.assume_init() };
        if (info.f_bavail as u128) * (info.f_frsize as u128) < min_free_bytes as u128 {
            return Err("storage reserve unavailable");
        }
        Ok(())
    }

    fn identity(path: &Path) -> Result<(u64, u64), &'static str> {
        let meta = fs::symlink_metadata(path).map_err(|_| "staging store unavailable")?;
        if !meta.is_file() { return Err("staging store unavailable"); }
        Ok((meta.dev(), meta.ino()))
    }

    fn probe(conn: &mut Connection, config: &Config, file_id: (u64, u64)) -> Result<(), &'static str> {
        if identity(&config.store_path)? != file_id { return Err("staging store changed"); }
        disk_reserve(&config.store_path, config.min_free_bytes)?;
        let fail = |_| "staging store query failed";
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(fail)?;
        let app: i64 = tx.pragma_query_value(None, "application_id", |r| r.get(0)).map_err(fail)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(fail)?;
        if (app, version) != (APPLICATION_ID, SCHEMA_VERSION) { return Err("unsupported staging store profile"); }
        {
            let mut stmt = tx.prepare("SELECT name,sql FROM sqlite_schema ORDER BY name LIMIT 4").map_err(fail)?;
            let actual = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(fail)?.collect::<rusqlite::Result<Vec<_>>>().map_err(fail)?;
            let expected = [
                ("hosted_h1_fixture", FIXTURE_DDL), ("hosted_h1_identity", STORE_DDL), ("hosted_h1_probe", PROBE_DDL),
            ];
            if !actual.iter().map(|(name, ddl)| (name.as_str(), ddl.as_str())).eq(expected) {
                return Err("unsupported staging store profile");
            }
        }
        let store_id: String = tx.query_row("SELECT store_id FROM hosted_h1_identity WHERE singleton=1", [], |r| r.get(0)).map_err(fail)?;
        if store_id != config.store_id { return Err("staging store identity mismatch"); }
        if tx.execute("UPDATE hosted_h1_probe SET generation=generation+1 WHERE singleton=1", []).map_err(fail)? != 1 {
            return Err("staging write probe unavailable");
        }
        tx.commit().map_err(fail)
    }

    pub(super) fn run(path: &Path) -> Result<(), &'static str> {
        let config = read_config(path)?;
        immutable_launcher()?;
        credential_gate(config.staging_credential_fd)?;
        if !safe_path(&config.store_path) { return Err("staging store unavailable"); }
        let file_id = identity(&config.store_path)?;
        let mut conn = Connection::open_with_flags(&config.store_path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(|_| "staging store unavailable")?;
        conn.busy_timeout(Duration::from_millis(150)).map_err(|_| "staging store unavailable")?;
        probe(&mut conn, &config, file_id)?;
        let latest = Arc::new(Mutex::new(Some(Instant::now())));
        let heartbeat = latest.clone();
        let listen = config.listen;
        let origin = config.origin.clone();
        let _worker = std::thread::Builder::new().name("staging-readiness".into()).spawn(move || loop {
            std::thread::sleep(WORKER_PERIOD);
            let result = probe(&mut conn, &config, file_id).ok().map(|_| Instant::now());
            if let Ok(mut status) = heartbeat.lock() { *status = result; } else { break; }
        }).map_err(|_| "could not start staging readiness worker")?;
        let server = Server::http(listen).map_err(|_| "could not bind staging loopback listener")?;
        eprintln!("hosted: synthetic staging health listener started");
        for req in server.incoming_requests() {
            let peer_ok = req.remote_addr().is_some_and(|p| p.ip().is_loopback());
            let mut origins = req.headers().iter().filter(|h| h.field.equiv("Origin"));
            let origin_ok = origins.next().is_none_or(|h| h.value.as_str() == origin) && origins.next().is_none();
            let (status, body) = if !peer_ok || !origin_ok {
                (403, "forbidden\n")
            } else if req.method() == &tiny_http::Method::Get && req.url() == "/healthz" {
                (200, "ok\n")
            } else if req.method() == &tiny_http::Method::Get && req.url() == "/readyz" {
                let ready = latest.lock().ok().and_then(|v| *v).is_some_and(|at| at.elapsed() < FRESHNESS);
                if ready { (200, "ready\n") } else { (503, "not ready\n") }
            } else {
                (404, "not found\n")
            };
            let mut response = Response::from_string(body).with_status_code(StatusCode(status));
            response.add_header(Header::from_bytes("Cache-Control", "no-store").expect("static header"));
            let _ = req.respond(response);
        }
        Ok(())
    }
}

pub fn run(path: &std::path::Path) -> Result<(), &'static str> {
    #[cfg(all(target_os = "linux", feature = "sqlite-bundled"))]
    return staging::run(path);
    #[cfg(not(all(target_os = "linux", feature = "sqlite-bundled")))]
    {
        let _ = path;
        Err("synthetic staging requires the Linux stock build; hosted production is not available")
    }
}
