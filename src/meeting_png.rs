//! Optional static meeting media. Only the isolated, operator-approved worker decodes PNGs.
use crate::{bad, conflict, db_err, forbidden, not_found, AResult, AppError, Engine};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

const CAP: usize = 524_288;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const PROTOCOL: &str = "openmoot-static-png/1";

pub struct Worker {
    python: PathBuf,
    launcher: PathBuf,
    args: Vec<String>,
    busy: AtomicBool,
}

struct Permit<'a>(&'a AtomicBool);
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn unavailable() -> AppError {
    AppError::new(503, "The isolated meeting PNG worker is unavailable.")
}

impl Worker {
    pub fn open(path: &Path) -> Result<Self, String> {
        const ERR: &str = "Meeting PNG configuration/preflight failed; check the trusted local worker configuration.";
        if !cfg!(target_os = "linux") || !path.is_absolute() || !path.is_file() {
            return Err(ERR.into());
        }
        let mut raw = Vec::new();
        std::fs::File::open(path).and_then(|f| f.take(8193).read_to_end(&mut raw)).map_err(|_| ERR)?;
        if raw.len() > 8192 { return Err(ERR.into()); }
        let v: Value = serde_json::from_slice(&raw).map_err(|_| ERR)?;
        let fields = [
            ("runtime_root", "--runtime-root"), ("python", "--python"), ("pillow_dir", "--pillow-dir"),
            ("bwrap", "--bwrap"), ("unshare", "--unshare"), ("prlimit", "--prlimit"),
            ("dependency_sha256", "--dependency-sha256"), ("pillow_version", "--pillow-version"),
            ("zlib_version", "--zlib-version"),
        ];
        if v.as_object().map(|o| o.len()) != Some(fields.len() + 1) {
            return Err(ERR.into());
        }
        let fixed_path = |key: &str| -> Result<PathBuf, String> {
            let p = PathBuf::from(v[key].as_str().ok_or(ERR)?);
            if !p.is_absolute() || !p.is_file() { return Err(ERR.into()); }
            p.canonicalize().map_err(|_| ERR.into())
        };
        let mut args = Vec::new();
        for (key, flag) in fields {
            let s = v[key].as_str().filter(|s| !s.is_empty() && s.len() <= 4096).ok_or(ERR)?;
            args.extend([flag.into(), s.into()]);
        }
        let out = Self {
            python: fixed_path("python")?, launcher: fixed_path("launcher")?,
            args, busy: AtomicBool::new(false),
        };
        let receipt = out.run("preflight", &[], 1024).map_err(|_| ERR)?;
        let expected = json!({"protocol":PROTOCOL, "pillow":v["pillow_version"], "zlib":v["zlib_version"]});
        if serde_json::from_slice::<Value>(&receipt).ok() != Some(expected) {
            return Err(ERR.into());
        }
        Ok(out)
    }

    fn run(&self, mode: &str, data: &[u8], cap: usize) -> AResult<Vec<u8>> {
        let mut child = Command::new(&self.python)
            .args(["-I", "-B", "-X", "pycache_prefix=/openmoot-disabled-cache"])
            .arg(&self.launcher).arg(mode).args(&self.args)
            .env_clear().current_dir("/")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn().map_err(|_| unavailable())?;
        // The fixed launcher owns the wall deadlines and kills/reaps its sandbox process group.
        // Read concurrently with writing and drop both pipes before waiting on every normal error.
        let mut input = child.stdin.take().expect("piped stdin");
        let mut output = child.stdout.take().expect("piped stdout");
        let mut bytes = Vec::new();
        let (sent, received) = std::thread::scope(|scope| {
            let send = scope.spawn(move || input.write_all(data));
            let receive = (&mut output).take(cap as u64 + 1).read_to_end(&mut bytes);
            drop(output);
            (send.join().unwrap_or_else(|_| Err(std::io::Error::other("PNG input writer failed"))), receive)
        });
        let status = child.wait().map_err(|_| unavailable())?;
        if status.code() == Some(3) {
            return Err(AppError::new(422, "The attachment could not be normalized as a supported static PNG."));
        }
        if !status.success() || sent.is_err() || received.is_err() || bytes.len() > cap {
            return Err(unavailable());
        }
        Ok(bytes)
    }

    fn permit(&self) -> AResult<Permit<'_>> {
        self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map(|_| Permit(&self.busy))
            .map_err(|_| conflict("A meeting PNG is already being prepared. Try again after it finishes."))
    }

    fn normalize(&self, data: &[u8]) -> AResult<Vec<u8>> {
        let bytes = self.run("normalize", data, CAP)?;
        if bytes.len() < 33 || !bytes.starts_with(PNG_MAGIC) {
            return Err(unavailable());
        }
        Ok(bytes)
    }
}

struct Run {
    id: i64,
    generation: i64,
}

fn live(e: &Engine, room: &str, member: &str, key: &str, write: bool) -> AResult<Run> {
    let member = e.ensure_member(room, member)?;
    if !matches!(key.as_bytes().first(), Some(b'a' | b'r')) {
        return Err(not_found("Open meeting PNG unavailable."));
    }
    let Some((id, _, status)) = e.resolve_meeting_run(room, key)? else {
        return Err(not_found("Open meeting PNG unavailable."));
    };
    let instant = e.now();
    let now = crate::iso(instant);
    let room_record = e.get_room_by_id(room)?.ok_or_else(|| not_found("Open meeting PNG unavailable."))?;
    let (day, _, _) = crate::local_parts(instant, &room_record.timezone);
    let eligible: Option<(Option<String>, i64)> = e.conn.query_row(
        "SELECT d.host_id,COALESCE(g.generation,0)
         FROM meeting_runs r LEFT JOIN meeting_displays d ON d.run_id=r.id
         LEFT JOIN meeting_png_generation g ON g.run_id=r.id
         WHERE r.room_id=? AND r.id=? AND r.day=? AND r.status='open' AND r.opens_at<=? AND r.closes_at>?
           AND r.id=(SELECT id FROM meeting_runs WHERE room_id=r.room_id AND day=r.day AND status='open'
                     ORDER BY opens_at,id LIMIT 1)",
        params![room,id,day,now,now], |v| Ok((v.get(0)?,v.get(1)?)),
    ).optional().map_err(db_err)?;
    let Some((host, generation)) = eligible.filter(|_| status == "open") else {
        return Err(not_found("Open meeting PNG unavailable."));
    };
    if write && member.kind != "owner" && host.as_deref() != Some(member.id.as_str()) {
        return Err(forbidden("Only the room owner or this meeting's host can publish or clear a PNG."));
    }
    Ok(Run {id, generation})
}

fn bump(tx: &Transaction<'_>, id: i64) -> AResult<i64> {
    tx.query_row(
        "INSERT INTO meeting_png_generation(run_id,generation) VALUES (?,1)
         ON CONFLICT(run_id) DO UPDATE SET generation=generation+1 RETURNING generation",
        params![id], |r| r.get(0),
    ).map_err(db_err)
}

fn png_meta(e: &Engine, room: &str, run: i64) -> AResult<Value> {
    e.conn.query_row(
        "SELECT p.attachment_id,g.generation,length(p.bytes)
         FROM meeting_png p JOIN meeting_png_generation g ON g.run_id=p.run_id
         JOIN room_attachments a ON a.id=p.attachment_id AND a.room_id=p.room_id
         JOIN meeting_runs r ON r.id=p.run_id AND r.room_id=p.room_id
         WHERE p.room_id=? AND p.run_id=? AND r.status='open' AND r.opens_at<=? AND r.closes_at>?",
        params![room, run, crate::iso(e.now()), crate::iso(e.now())],
        |v| Ok(meta(v.get(0)?,v.get(1)?,v.get(2)?)),
    ).optional().map(|v| v.unwrap_or(Value::Null)).map_err(db_err)
}

fn meta(id: i64, generation: i64, size: usize) -> Value {
    json!({"attachment_id":id,"generation":generation,"size":size})
}

pub fn decorate(e: &Engine, room: &str, today: &mut Value, enabled: bool) -> AResult<()> {
    today["png_enabled"] = json!(enabled);
    // Meeting state has one selected open run; do not duplicate media metadata
    // onto agenda, historical or MCP records.
    if let Some(id) = today["open"]["run_id"].as_i64() {
        today["open"]["png"] = if enabled { png_meta(e, room, id)? } else { Value::Null };
    }
    Ok(())
}

fn revalidate_identity(e: &Engine, token: &str, room: &str, member: &str) -> AResult<()> {
    if e.resolve_token(token)?.is_some_and(|(r, m)| r.id == room && m.id == member) {
        Ok(())
    } else {
        Err(AppError::new(401, "The meeting display key is no longer valid."))
    }
}

fn changed() -> AppError {
    conflict("The meeting display or its source changed while the PNG was being prepared.")
}

pub enum Output {
    Data(Vec<u8>, i64),
    Json(Value),
}

pub fn handle(
    ctx: &crate::Ctx, method: &str, room: &str, member: &str, key: &str, token: &str, body: &Value,
) -> AResult<Output> {
    let worker = ctx.meeting_png.as_ref().ok_or_else(unavailable)?;
    let e = ctx.engine.lock().unwrap();
    revalidate_identity(&e, token, room, member)?;
    e.tick(e.now(), true)?;
    let run = live(&e, room, member, key, method != "GET")?;
    match method {
        "GET" => {
            let bytes = e.conn.query_row(
                "SELECT p.bytes,g.generation FROM meeting_png p JOIN meeting_png_generation g ON g.run_id=p.run_id
                 JOIN room_attachments a ON a.id=p.attachment_id AND a.room_id=p.room_id
                 WHERE p.run_id=? AND p.room_id=?",
                params![run.id, room], |r| Ok((r.get(0)?,r.get(1)?)),
            ).optional().map_err(db_err)?
              .ok_or_else(|| not_found("Open meeting PNG unavailable."))?;
            Ok(Output::Data(bytes.0, bytes.1))
        }
        "DELETE" => {
            let tx = Transaction::new_unchecked(&e.conn, TransactionBehavior::Immediate).map_err(db_err)?;
            bump(&tx,run.id)?;
            tx.execute("DELETE FROM meeting_png WHERE run_id=? AND room_id=?", params![run.id,room]).map_err(db_err)?;
            tx.commit().map_err(db_err)?;
            Ok(Output::Json(json!({"png":null})))
        }
        "PUT" => {
            let id = body["attachment_id"].as_i64().filter(|id| *id > 0)
                .filter(|_| body.as_object().is_some_and(|o| o.len() == 1))
                .ok_or_else(|| bad("Send only an attachment_id positive whole number."))?;
            let permit = worker.permit()?;
            let original = e.attachment_bytes(room, member, id)?;
            drop(e);
            let derivative = worker.normalize(&original)?;
            let e = ctx.engine.lock().unwrap();
            revalidate_identity(&e, token, room, member)?;
            e.tick(e.now(), true)?;
            let tx = Transaction::new_unchecked(&e.conn, TransactionBehavior::Immediate).map_err(db_err)?;
            let fresh = match live(&e, room, member, key, true) {
                Err(err) if [404,403].contains(&err.status) => return Err(changed()),
                other => other?,
            };
            if fresh.id != run.id || fresh.generation != run.generation ||
                !tx.query_row("SELECT EXISTS(SELECT 1 FROM room_attachments WHERE id=? AND room_id=?)",
                              params![id,room], |r| r.get::<_,bool>(0)).map_err(db_err)? {
                return Err(changed());
            }
            let generation = bump(&tx,run.id)?;
            tx.execute("DELETE FROM meeting_png WHERE room_id=? AND run_id<>?", params![room,run.id]).map_err(db_err)?;
            tx.execute(
                "INSERT INTO meeting_png(run_id,room_id,attachment_id,bytes) VALUES (?,?,?,?)
                 ON CONFLICT(run_id) DO UPDATE SET attachment_id=excluded.attachment_id,bytes=excluded.bytes",
                params![run.id,room,id,&derivative],
            ).map_err(db_err)?;
            tx.commit().map_err(db_err)?;
            drop(permit);
            Ok(Output::Json(json!({"png":meta(id,generation,derivative.len())})))
        }
        _ => Err(AppError::new(405,"Use GET, PUT, or DELETE for the meeting PNG.")),
    }
}
