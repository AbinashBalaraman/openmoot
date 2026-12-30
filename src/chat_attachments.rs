//! Conversation attachments: one immutable bounded file per actual chat
//! message. The separate room-wide Files/Attachments catalogue is untouched.
use crate::attachments::{checked_name, decode_base64, encode_base64, MAX_BYTES};
use crate::engine::{bad, conflict, db_err, not_found, AResult, AppError, Engine, RawMessage};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

// Add lazily inside the first authorized send. Keeping this physical schema
// separate from room_attachments also keeps the old catalogue and downloads
// from accidentally disclosing an attachment with a guessed numeric ID.
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS chat_attachments (
  message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  conversation TEXT NOT NULL,
  author_id TEXT NOT NULL,
  name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 120),
  bytes BLOB NOT NULL,
  size INTEGER NOT NULL CHECK(size BETWEEN 1 AND 524288 AND length(bytes)=size),
  preview_kind TEXT NOT NULL CHECK(preview_kind IN ('text','png','none'))
);
CREATE INDEX IF NOT EXISTS idx_chat_attachment_room ON chat_attachments(room_id);
"#;
const ROOM_BYTES: i64 = 8 * 1024 * 1024;
const ROOM_ITEMS: i64 = 64;
const PREVIEW_BYTES: usize = 64 * 1024;

pub(crate) fn schema_available(db: &Connection) -> rusqlite::Result<bool> {
    let n: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE name IN ('chat_attachments','idx_chat_attachment_room')",
        [], |r| r.get(0))?;
    match n { 0 => Ok(false), 2 => Ok(true), _ => Err(rusqlite::Error::InvalidQuery) }
}

pub(crate) fn verify_schema(db: &Connection) -> rusqlite::Result<bool> {
    if !schema_available(db)? { return Ok(false); }
    let reference = Connection::open_in_memory()?;
    reference.execute_batch(SCHEMA)?;
    let q = "SELECT type,sql FROM sqlite_schema WHERE name=?1";
    for name in ["chat_attachments", "idx_chat_attachment_room"] {
        let expected: (String, String) = reference.query_row(q, [name], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let actual: (String, String) = db.query_row(q, [name], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if expected != actual { return Err(rusqlite::Error::InvalidQuery); }
    }
    Ok(true)
}

fn qualified() -> AResult<()> {
    #[cfg(feature="sqlite-sqlcipher")]
    return Err(not_found("Conversation attachments are unavailable in this storage profile."));
    #[cfg(not(feature="sqlite-sqlcipher"))]
    Ok(())
}

fn unavailable() -> AppError { not_found("No visible attachment in this conversation.") }

fn direction_control(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' |
        '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn safe_name(name: &str) -> AResult<&str> {
    let name = checked_name(name)?;
    if name.chars().any(|c| direction_control(c) || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')) ||
        name.ends_with('.') {
        return Err(bad("Use a plain file name without path, directional, or reserved file-name characters."));
    }
    Ok(name)
}

// No untrusted image decoder runs inside the server. Bounded text preview
// is literal text, never HTML/Markdown, document or executable content.
fn safe_preview_text<'a>(name: &str, data: &'a [u8]) -> Option<&'a str> {
    if data.len() > PREVIEW_BYTES { return None; }
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    if !matches!(ext.as_str(), "txt" | "md" | "csv" | "log" | "json") { return None; }
    let text = std::str::from_utf8(data).ok()?;
    if text.chars().any(|c| direction_control(c) ||
        (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))) { return None; }
    Some(text)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

// The browser may explicitly decode conservative, bounded static PNGs in
// an <img> (not a document/iframe). Validate the envelope and dimensions,
// ordering, checksums and a small set of non-compressed ancillary chunks.
// This intentionally does NOT decompress or certify IDAT as decodable:
// malformed image payloads can still fail in the browser. Download remains
// available for every stored opaque file.
fn bounded_png(name: &str, data: &[u8]) -> bool {
    if !name.rsplit_once('.').is_some_and(|(_, ext)|ext.eq_ignore_ascii_case("png"))
        || !data.starts_with(b"\x89PNG\r\n\x1a\n") || data.len()>MAX_BYTES {return false;}
    let mut pos=8usize;
    let mut chunks=0;
    let mut color=255;
    let mut depth=0;
    let mut palette=0usize;
    let mut idat=0usize;
    let mut ancillary=std::collections::BTreeSet::new();
    while pos<data.len() {
        let Some(header)=data.get(pos..pos+8) else {return false;};
        let length=u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        let Some(end)=pos.checked_add(12).and_then(|n|n.checked_add(length)) else {return false;};
        if end>data.len(){return false;}
        let kind:&[u8;4]=header[4..8].try_into().unwrap();
        let body=&data[pos+8..end-4];
        if crc32(&data[pos+4..end-4])!=u32::from_be_bytes(data[end-4..end].try_into().unwrap()){return false;}
        chunks+=1;
        if chunks>256 || (chunks==1 && kind!=b"IHDR"){return false;}
        match kind {
            b"IHDR" if chunks==1 && body.len()==13 => {
                let w=u32::from_be_bytes(body[..4].try_into().unwrap());
                let h=u32::from_be_bytes(body[4..8].try_into().unwrap());
                depth=body[8];color=body[9];
                if !(1..=2048).contains(&w) || !(1..=2048).contains(&h) ||
                    body[10..13]!=[0,0,0] ||
                    !((matches!(color,0|2|4|6) && depth==8) || (color==3 && matches!(depth,1|2|4|8))) {return false;}
            }
            b"PLTE" if idat==0 && color==3 && palette==0 && length>0 && length%3==0 && length/3<=1usize<<depth => {
                palette=length/3;
            }
            b"tRNS" if idat==0 && color==3 && palette>0 && length>0 && length<=palette => {
                if !ancillary.insert(*kind){return false;}
            }
            b"gAMA" | b"cHRM" | b"sRGB" | b"pHYs" if idat==0 => {
                let expected=match kind {b"gAMA"=>4,b"cHRM"=>32,b"sRGB"=>1,_=>9};
                if length!=expected || !ancillary.insert(*kind) {return false;}
            }
            b"IDAT" if length>0 && (color!=3 || palette>0) => {idat+=length;}
            b"IEND" if idat>=6 && length==0 => {return end==data.len();}
            _ => return false,
        }
        pos=end;
    }
    false
}

fn preview_kind(name: &str, data: &[u8]) -> &'static str {
    if safe_preview_text(name, data).is_some() {"text"}
    else if bounded_png(name,data) {"png"} else {"none"}
}

fn metadata(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({"message_id":row.get::<_,i64>(0)?, "name":row.get::<_,String>(1)?,
        "size":row.get::<_,i64>(2)?, "preview_kind":row.get::<_,String>(3)?}))
}

impl Engine {
    /// Insert the bytes, actual scoped message, and idempotency receipt in
    /// one committed SQLite transaction. No dangling unscoped upload.
    pub fn send_chat_attachment(&self, room: &str, viewer: &str, body: &Value) -> AResult<Value> {
        qualified()?;
        let objects = body.as_object().ok_or_else(||bad("Send an attachment object."))?;
        if objects.keys().any(|k| !matches!(k.as_str(), "conversation"|"name"|"data_base64"|"text"|"reply_to"|"client_message_id"|"voice_note")) {
            return Err(bad("Use an explicit conversation, file name, bytes, optional caption/reply/voice_note and client_message_id."));
        }
        let conv = body.get("conversation").and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 256).ok_or_else(||bad("Use an explicit canonical conversation ID."))?;
        let cid = crate::chat::client_id(body)?.ok_or_else(||bad("An attachment requires a client_message_id for safe retries."))?;
        let name = safe_name(body.get("name").and_then(Value::as_str)
            .ok_or_else(||bad("A file name is required."))?)?;
        let caption = match body.get("text") {
            None | Some(Value::Null) => "",
            Some(Value::String(s)) => s.trim(),
            _ => return Err(bad("The caption must be text.")),
        };
        if caption.chars().count() > 8000 {return Err(bad("The caption is too long (max 8000 characters)."));}
        let text = if caption.is_empty() {if body.get("voice_note").is_some(){"Voice message".to_owned()}else{format!("Attachment: {name}")}} else {caption.to_owned()};
        let reply_to = match body.get("reply_to") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_i64().filter(|n| *n > 0).ok_or_else(||bad("reply_to must be a positive message ID."))?),
        };

        // Current writer/recipient/group authorization is checked before
        // decoding untrusted input or installing any schema and held through commit.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let member = self.ensure_member(room, viewer)?;
        let actual = self.validate_conversation(room, viewer, conv, None)?;
        if actual != conv { return Err(bad("Use the exact canonical conversation ID.")); }
        self.require_group_post(room, viewer, conv)?;
        let data = decode_base64(body.get("data_base64").and_then(Value::as_str)
            .ok_or_else(||bad("Send canonical padded standard Base64 in data_base64."))?)?;
        let size = data.len() as i64;
        let voice=body.get("voice_note").map(|v|crate::voice_notes::parse(v,name,&data)).transpose()?;
        // Exact semantics including bytes, normalized destination and caption.
        // The shared receipt table prevents a text send with the same scoped ID.
        let digest = format!("{:x}", Sha256::digest(&data));
        // Preserve the original replay hash for every existing ordinary file.
        let normalized = if let Some(voice)=voice{json!(["chat-voice-note-v1",name,text,reply_to,size,digest,voice.value()])}else{json!(["chat-attachment-v1", name, text, reply_to, size, digest])}.to_string();
        if let Some(mid) = crate::chat::replay(&tx, room, viewer, conv, cid, normalized.as_bytes())? {
            let row = self.visible_message_row(room, viewer, mid)?;
            if row.deleted_at.is_some() {
                return Err(conflict("That attachment message has been deleted; it was not resent."));
            }
            let mut message = self.format_message(&row, Some(viewer))?;
            if row.kind != "attachment" || message.get("attachment").is_none() {
                return Err(conflict("The original attachment is unavailable; it was not resent."));
            }
            message["client_message_id"] = json!(cid);
            tx.commit().map_err(db_err)?;
            return Ok(json!({"message":message, "client_message_id":cid}));
        }
        self.require_new_direct_message(room,conv)?;
        if let Some(id) = reply_to {
            if !self.get_message(id)?.is_some_and(|p| p.room_id==room && p.conversation==conv && p.deleted_at.is_none()) {
                return Err(bad("That message isn't here to reply to."));
            }
        }
        if !verify_schema(&tx).map_err(db_err)? { tx.execute_batch(SCHEMA).map_err(db_err)?; }
        let (count, bytes): (i64, i64) = tx.query_row(
            "SELECT count(*),coalesce(sum(size),0) FROM chat_attachments WHERE room_id=?1",
            [room], |r| Ok((r.get(0)?,r.get(1)?))).map_err(db_err)?;
        if count >= ROOM_ITEMS || size > ROOM_BYTES-bytes {
            return Err(conflict("This room's chat attachment quota is full (64 files or 8 MiB)."));
        }
        let at = self.now_iso();
        tx.execute("INSERT INTO messages(room_id,conversation,author_id,author_name,text,kind,reply_to,created_at)
            VALUES(?1,?2,?3,?4,?5,'attachment',?6,?7)",
            params![room,conv,viewer,member.name,text,reply_to,at]).map_err(db_err)?;
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO chat_attachments(message_id,room_id,conversation,author_id,name,bytes,size,preview_kind)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![id,room,conv,viewer,name,data,size,if voice.is_some(){"none"}else{preview_kind(name,&data)}]).map_err(db_err)?;
        if let Some(voice)=voice{crate::voice_notes::insert(&tx,id,voice)?;}
        tx.execute("UPDATE members SET last_seen_at=?1,active_at=?1 WHERE id=?2 AND room_id=?3",
            params![at,viewer,room]).map_err(db_err)?;
        crate::chat::record(&tx, room, viewer, conv, cid, id, normalized.as_bytes())?;
        let row = self.get_message(id)?.ok_or_else(unavailable)?;
        let mut message = self.format_message(&row, Some(viewer))?;
        if message.get("attachment").is_none() { return Err(unavailable()); }
        message["client_message_id"] = json!(cid);
        tx.commit().map_err(db_err)?;
        Ok(json!({"message":message, "client_message_id":cid}))
    }

    // Called only inside the forwarding review/write transaction. Never
    // returns bytes to the client or treats a guessed ID as authorization.
    pub(crate) fn forward_file_source(&self, room:&str, viewer:&str, conv:&str, id:i64) -> AResult<(Value,Vec<u8>)> {
        qualified()?;
        if self.validate_conversation(room,viewer,conv,None).map_err(|_|unavailable())?!=conv ||
            !verify_schema(&self.conn).map_err(db_err)? {return Err(unavailable());}
        let mut file=self.conn.query_row(
            "SELECT a.message_id,a.name,a.size,a.preview_kind,a.bytes FROM chat_attachments a JOIN messages m
              ON m.id=a.message_id AND m.room_id=a.room_id AND m.conversation=a.conversation AND m.author_id=a.author_id
             WHERE a.message_id=?1 AND a.room_id=?2 AND a.conversation=?3 AND m.kind='attachment'
               AND m.deleted_at IS NULL AND a.size BETWEEN 1 AND ?4 AND length(a.bytes)=a.size",
            params![id,room,conv,MAX_BYTES as i64],|r|Ok((metadata(r)?,r.get::<_,Vec<u8>>(4)?)))
            .optional().map_err(db_err)?.ok_or_else(unavailable)?;
        crate::voice_notes::project(&self.conn,id,&mut file.0)?;
        if file.0.get("voice_note").is_some(){return Err(bad("Voice messages cannot be forwarded here."));}
        let name=safe_name(file.0["name"].as_str().ok_or_else(unavailable)?)?;
        // Do not widen preview permissions beyond the ordinary attachment validator.
        if file.0["preview_kind"]!=preview_kind(name,&file.1){return Err(unavailable());}
        Ok(file)
    }

    pub(crate) fn insert_forwarded_file(&self,room:&str,viewer:&str,member_name:&str,dest:&str,file:&Value,data:&[u8])->AResult<i64>{
        let name=file["name"].as_str().ok_or_else(unavailable)?;
        let size=data.len() as i64;
        let (count,bytes):(i64,i64)=self.conn.query_row(
            "SELECT count(*),coalesce(sum(size),0) FROM chat_attachments WHERE room_id=?1",[room],|r|Ok((r.get(0)?,r.get(1)?))).map_err(db_err)?;
        if count>=ROOM_ITEMS||size>ROOM_BYTES-bytes{return Err(conflict("This room's chat attachment quota is full (64 files or 8 MiB)."));}
        let now=self.now_iso();
        self.conn.execute("INSERT INTO messages(room_id,conversation,author_id,author_name,text,kind,created_at)
            VALUES(?1,?2,?3,?4,?5,'attachment',?6)",params![room,dest,viewer,member_name,format!("Attachment: {name}"),now]).map_err(db_err)?;
        let id=self.conn.last_insert_rowid();
        self.conn.execute("INSERT INTO chat_attachments(message_id,room_id,conversation,author_id,name,bytes,size,preview_kind)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![id,room,dest,viewer,name,data,size,file["preview_kind"].as_str().ok_or_else(unavailable)?]).map_err(db_err)?;
        self.conn.execute("UPDATE members SET last_seen_at=?1,active_at=?1 WHERE id=?2 AND room_id=?3",params![now,viewer,room]).map_err(db_err)?;
        Ok(id)
    }

    /// This deliberately adds metadata only to an authenticated currently
    /// visible, nondeleted attachment message. No payload in ordinary states.
    pub(crate) fn chat_attachment_metadata(&self, row: &RawMessage, viewer: Option<&str>) -> AResult<Option<Value>> {
        if row.deleted_at.is_some() || row.kind != "attachment" || qualified().is_err() {return Ok(None);}
        let Some(viewer) = viewer else {return Ok(None);};
        if self.validate_conversation(&row.room_id, viewer, &row.conversation, None).is_err() {return Ok(None);}
        if !schema_available(&self.conn).map_err(db_err)? {return Ok(None);}
        let mut result=self.conn.query_row(
            "SELECT a.message_id,a.name,a.size,a.preview_kind FROM chat_attachments a JOIN messages m
              ON m.id=a.message_id AND m.room_id=a.room_id AND m.conversation=a.conversation AND m.author_id=a.author_id
             WHERE a.message_id=?1 AND a.room_id=?2 AND a.conversation=?3 AND a.author_id=?4
               AND m.kind='attachment' AND m.deleted_at IS NULL",
            params![row.id,row.room_id,row.conversation,row.author_id], metadata)
            .optional().map_err(db_err)?;
        if let Some(ref mut meta)=result{crate::voice_notes::project(&self.conn,row.id,meta)?;}
        Ok(result)
    }

    /// Read-only file catalogue. The existing room quota bounds the candidate
    /// set; only metadata is projected and every page rechecks current access.
    pub fn list_chat_attachments(&self, room: &str, viewer: &str, conv: &str, limit: i64, before: Option<i64>, file_type: Option<&str>) -> AResult<Value> {
        qualified()?;
        if conv.is_empty() || conv.len()>256 {return Err(unavailable());}
        if !(1..=20).contains(&limit) || before.is_some_and(|n|n<=0) {return Err(bad("Invalid attachment page."));}
        let kind=file_type.unwrap_or("all");
        if !matches!(kind,"all"|"images"|"voice"|"other") {return Err(bad("Invalid attachment type."));}
        let tx=Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred).map_err(db_err)?;
        let actual=self.validate_conversation(room,viewer,conv,None).map_err(|_| unavailable())?;
        if actual!=conv {return Err(unavailable());}
        let mut rows=Vec::new();
        if schema_available(&tx).map_err(db_err)? {
            {
                // Only classify already-visible metadata. Images are a filename
                // convention, not a content inspection. Structured voice wins
                // over suffixes, and a fresh pre-voice store needs no migration.
                let (voice_join,voice)=if kind!="all" && crate::voice_notes::schema_available(&tx).map_err(db_err)? {
                    (" LEFT JOIN chat_voice_notes vn ON vn.message_id=a.message_id", "vn.message_id IS NOT NULL")
                }else{("","0")};
                let image="(lower(a.name) LIKE '%.png' OR lower(a.name) LIKE '%.jpg' OR lower(a.name) LIKE '%.jpeg' OR lower(a.name) LIKE '%.gif' OR lower(a.name) LIKE '%.webp' OR lower(a.name) LIKE '%.avif' OR lower(a.name) LIKE '%.heic' OR lower(a.name) LIKE '%.heif' OR lower(a.name) LIKE '%.bmp' OR lower(a.name) LIKE '%.tif' OR lower(a.name) LIKE '%.tiff')";
                let predicate=match kind {
                    "images"=>format!("NOT ({voice}) AND {image}"),
                    "voice"=>voice.to_string(),
                    "other"=>format!("NOT ({voice}) AND NOT {image}"),
                    _=>"1".into(),
                };
                let sql=format!("SELECT a.message_id,a.name,a.size,a.preview_kind,m.author_name,m.created_at
                    FROM chat_attachments a JOIN messages m ON m.id=a.message_id AND m.room_id=a.room_id
                     AND m.conversation=a.conversation AND m.author_id=a.author_id{voice_join}
                    WHERE a.room_id=?1 AND a.conversation=?2 AND m.kind='attachment' AND m.deleted_at IS NULL
                     AND (?3 IS NULL OR a.message_id<?3) AND ({predicate}) ORDER BY a.message_id DESC LIMIT ?4");
                let mut query=tx.prepare(&sql).map_err(db_err)?;
                let mapped=query.query_map(params![room,conv,before,limit+1],|r|{
                    Ok(json!({"id":r.get::<_,i64>(0)?,"kind":"attachment","conversation":conv,
                      "author":r.get::<_,String>(4)?,"created_at":r.get::<_,String>(5)?,"attachment":metadata(r)?}))
                }).map_err(db_err)?;
                for row in mapped {rows.push(row.map_err(db_err)?);}
            }
        }
        let more=rows.len()>limit as usize;rows.truncate(limit as usize);
        for row in &mut rows {
            let id=row["id"].as_i64().ok_or_else(unavailable)?;
            crate::voice_notes::project(&tx,id,&mut row["attachment"])?;
        }
        let next=if more {rows.last().and_then(|v|v["id"].as_i64())}else{None};
        tx.commit().map_err(db_err)?;
        let mut result=json!({"conversation":conv,"attachments":rows,"next_before":next});
        // Old unfiltered callers keep the exact response shape. A typed client
        // must see the explicit type acknowledgement before showing results.
        if file_type.is_some(){result["type"]=json!(kind);}
        Ok(result)
    }

    /// Cross-chat search over only currently authorized ordinary file metadata.
    /// Never select payload bytes, inspect content, activate schema, or expose
    /// the generated internal filename of a voice note.
    pub fn search_all_chat_attachments(&self,room:&str,viewer:&str,q:&str,limit:i64,before:Option<i64>)->AResult<Value>{
        self.search_all_chat_attachments_filtered(room,viewer,q,limit,before,crate::chat::SearchFilters::default())
    }
    pub(crate) fn search_all_chat_attachments_filtered(&self,room:&str,viewer:&str,q:&str,limit:i64,before:Option<i64>,filters:crate::chat::SearchFilters<'_>)->AResult<Value>{
        qualified()?;
        if !(1..=20).contains(&limit)||before.is_some_and(|n|n<=0){return Err(bad("Invalid attachment search page."));}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        self.ensure_member(room,viewer)?;
        let (term,day_sql,echo)=filters.prepare(&tx,room,q)?;
        let day_sql=day_sql.as_deref().unwrap_or("");
        let literal=term.replace('\\',"\\\\").replace('%',"\\%").replace('_',"\\_");
        let mut hits=Vec::new();
        if schema_available(&tx).map_err(db_err)?{
            let scope=crate::chat::search_scope_sql(&tx)?;
            let (voice_join,visible_name)=if crate::voice_notes::schema_available(&tx).map_err(db_err)? {
                (" LEFT JOIN chat_voice_notes vn ON vn.message_id=f.message_id",
                 "CASE WHEN vn.message_id IS NOT NULL THEN 'Voice message' ELSE f.name END")
            }else{("","f.name")};
            let sql=format!("{scope} SELECT m.id,m.conversation,a.kind,a.title,a.peer_id,m.author_name,m.created_at,m.text,
                {visible_name},f.size,m.author_id
                FROM allowed a JOIN messages m ON m.room_id=?1 AND m.conversation=a.conv
                JOIN chat_attachments f ON f.message_id=m.id AND f.room_id=m.room_id AND f.conversation=m.conversation AND f.author_id=m.author_id
                {voice_join}
                WHERE m.kind='attachment' AND m.deleted_at IS NULL AND (?3 IS NULL OR m.id<?3)
                 AND (({visible_name}) LIKE ?4 ESCAPE '\\' OR m.text LIKE ?4 ESCAPE '\\')
                AND (?6 IS NULL OR (m.author_id=?6 AND EXISTS(SELECT 1 FROM members s WHERE s.room_id=?1 AND s.id=?6))){day_sql}
                ORDER BY m.id DESC LIMIT ?5");
            {
                let mut st=tx.prepare(&sql).map_err(db_err)?;
                let rows=st.query_map(params![room,viewer,before,format!("%{}%",literal),limit+1,filters.sender],|r|{let mut hit=json!({
                    "id":r.get::<_,i64>(0)?,"conversation":r.get::<_,String>(1)?,
                    "kind":r.get::<_,String>(2)?,"title":r.get::<_,String>(3)?,"peer_id":r.get::<_,Option<String>>(4)?,
                    "author":r.get::<_,String>(5)?,"created_at":r.get::<_,String>(6)?,"text":r.get::<_,String>(7)?,
                    "file_name":r.get::<_,String>(8)?,"file_size":r.get::<_,i64>(9)?
                });if filters.sender.is_some(){hit["sender_id"]=json!(r.get::<_,Option<String>>(10)?);}Ok(hit)}).map_err(db_err)?;
                hits=rows.collect::<rusqlite::Result<_>>().map_err(db_err)?;
            }
        }
        for h in &hits{
            self.validate_conversation(room,viewer,h["conversation"].as_str().unwrap_or(""),None)?;
            safe_name(h["file_name"].as_str().ok_or_else(unavailable)?)?;
        }
        let next=if hits.len()>limit as usize{hits.pop();hits.last().and_then(|h|h["id"].as_i64())}else{None};
        tx.commit().map_err(db_err)?;
        let mut out=json!({"room_id":room,"viewer_id":viewer,"query":term,"hits":hits,"next_before":next});
        if filters.selected(){out["filters"]=echo;}
        Ok(out)
    }

    // All errors that might disclose membership or an attachment ID are
    // collapsed to one 404 for guessed IDs, mismatching scopes or removed users.
    fn authorized_chat_attachment(&self, room: &str, viewer: &str, conv: &str, id: i64) -> AResult<(Value, Vec<u8>)> {
        qualified()?;
        if id <= 0 || conv.is_empty() || conv.len()>256 {return Err(unavailable());}
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred).map_err(db_err)?;
        let actual = self.validate_conversation(room, viewer, conv, None).map_err(|_| unavailable())?;
        if actual != conv || !schema_available(&tx).map_err(db_err)? {return Err(unavailable());}
        let mut value = tx.query_row(
            "SELECT a.message_id,a.name,a.size,a.preview_kind,a.bytes FROM chat_attachments a JOIN messages m
              ON m.id=a.message_id AND m.room_id=a.room_id AND m.conversation=a.conversation AND m.author_id=a.author_id
             WHERE a.message_id=?1 AND a.room_id=?2 AND a.conversation=?3
               AND m.kind='attachment' AND m.deleted_at IS NULL AND a.size BETWEEN 1 AND ?4 AND length(a.bytes)=a.size",
            params![id,room,conv,MAX_BYTES as i64], |r| Ok((metadata(r)?, r.get::<_,Vec<u8>>(4)?)))
            .optional().map_err(db_err)?.ok_or_else(unavailable)?;
        crate::voice_notes::project(&tx,id,&mut value.0)?;
        tx.commit().map_err(db_err)?;
        Ok(value)
    }

    pub fn chat_attachment_download(&self, room: &str, viewer: &str, conv: &str, id: i64) -> AResult<Vec<u8>> {
        Ok(self.authorized_chat_attachment(room,viewer,conv,id)?.1)
    }

    pub fn chat_attachment_preview(&self, room: &str, viewer: &str, conv: &str, id: i64) -> AResult<Value> {
        let (attachment, bytes) = self.authorized_chat_attachment(room,viewer,conv,id)?;
        let name = attachment["name"].as_str().ok_or_else(unavailable)?;
        if attachment["preview_kind"]=="text" {
            if let Some(text)=safe_preview_text(name,&bytes) {
                return Ok(json!({"attachment":attachment,"text":text}));
            }
        } else if attachment["preview_kind"]=="png" && bounded_png(name,&bytes) {
            return Ok(json!({"attachment":attachment,"media_type":"image/png","data_base64":encode_base64(&bytes)}));
        }
        Err(AppError::new(415,"Preview is unavailable for this file. Download the original instead."))
    }

    // Called in the same transaction as the existing authorized message
    // tombstone; keeping the tombstone/receipt prevents an uncertain retry
    // from recreating a deliberately deleted file. Existing external copies
    // and backups are not wiped by this operation.
    pub(crate) fn reclaim_chat_attachment(&self, row: &RawMessage) -> AResult<()> {
        if row.kind=="attachment" && qualified().is_ok() && schema_available(&self.conn).map_err(db_err)? {
            self.conn.execute("DELETE FROM chat_attachments WHERE message_id=?1 AND room_id=?2 AND conversation=?3 AND author_id=?4",
                params![row.id,row.room_id,row.conversation,row.author_id]).map_err(db_err)?;
        }
        Ok(())
    }
}

#[cfg(all(test, not(feature="sqlite-sqlcipher")))]
mod tests {
    use super::*;
    use crate::engine::Engine;

    fn body(conv: &str, name: &str, raw: &[u8], cid: &str) -> Value {
        json!({"conversation":conv,"name":name,"data_base64":encode_base64(raw),"client_message_id":cid})
    }
    fn mid(out: &Value) -> i64 { out["message"]["id"].as_i64().unwrap() }

    #[test]
    fn all_file_search_empty_does_not_activate_attachment_or_group_schema(){
        let e=Engine::new(":memory:",0).unwrap();
        let(r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        e.post_message(&r.id,&o.id,&json!({"text":"ordinary needle"})).unwrap();
        let initial=e.search_all_chat_attachments(&r.id,&o.id,"needle",20,None).unwrap();
        assert_eq!(initial["hits"],json!([]));assert!(initial["next_before"].is_null());
        assert!(!schema_available(&e.conn).unwrap());assert!(!crate::chat_groups::schema_available(&e.conn).unwrap());
        let mut input=body("room","File 10%_ தமிழ்.txt",b"payload-only marker","exact");
        input["text"]=json!("Separate caption");
        let id=mid(&e.send_chat_attachment(&r.id,&o.id,&input).unwrap());
        for term in ["10%_ தமிழ்","Separate caption"] {
            let h=e.search_all_chat_attachments(&r.id,&o.id,term,20,None).unwrap();
            assert_eq!(h["hits"][0]["id"],id);assert_eq!(h["hits"][0]["file_name"],"File 10%_ தமிழ்.txt");
            assert_eq!(h["hits"][0]["text"],"Separate caption");assert!(!h.to_string().contains("payload-only marker"));
        }
        assert_eq!(e.search_all_chat_attachments(&r.id,&o.id,"payload-only marker",20,None).unwrap()["hits"],json!([]));
        assert!(!crate::voice_notes::schema_available(&e.conn).unwrap());
        assert_eq!(e.conn.query_row("SELECT count(*) FROM conversation_reads",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn exact_private_attachment_send_read_replay_and_delete() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let (other,other_owner)=e.create_room(None,"Other","UTC","Other owner").unwrap();
        let sender=e.add_member(&r.id,"Sender","agent","","","",None).unwrap();
        let peer=e.add_member(&r.id,"Peer","agent","","","",None).unwrap();
        let conv=e.validate_conversation(&r.id,&sender.id,"",Some(&peer.id)).unwrap();
        let old=e.put_attachment(&r.id,&owner.id,"Shared.txt",b"old room catalogue").unwrap();
        let old_id=old["attachment"]["id"].as_i64().unwrap();
        assert!(!schema_available(&e.conn).unwrap());
        let mut input=body(&conv,"private தமிழ்.txt",b"<script>not executable</script>\n","attempt-1");
        let source=e.post_message(&r.id,&sender.id,&json!({"conversation":conv,"text":"Parent"})).unwrap()["id"].as_i64().unwrap();
        input["reply_to"]=json!(source);
        input["text"]=json!("A private caption");
        let sent=e.send_chat_attachment(&r.id,&sender.id,&input).unwrap();
        let id=mid(&sent);
        assert!(verify_schema(&e.conn).unwrap());
        assert_eq!(sent["message"]["conversation"],conv);
        assert_eq!(sent["message"]["reply_to"],source);
        assert_eq!(sent["message"]["kind"],"attachment");
        assert_eq!(sent["message"]["attachment"],json!({"message_id":id,"name":"private தமிழ்.txt","size":32,"preview_kind":"text"}));
        assert_eq!(sent["message"]["text"],"A private caption");
        assert_eq!(mid(&e.send_chat_attachment(&r.id,&sender.id,&input).unwrap()),id);
        let mut mutated=input.clone();mutated["data_base64"]=json!(encode_base64(b"new"));
        assert_eq!(e.send_chat_attachment(&r.id,&sender.id,&mutated).unwrap_err().status,409);
        assert_eq!(e.post_message(&r.id,&sender.id,&json!({"conversation":conv,"text":"text","client_message_id":"attempt-1"})).unwrap_err().status,409);
        assert_eq!(e.post_message(&r.id,&sender.id,&json!({"conversation":conv,"text":"fake","kind":"attachment"})).unwrap_err().status,400);
        let msgs=e.history(&r.id,&peer.id,&conv,20,None,None,None,false,None).unwrap();
        assert_eq!(msgs["messages"].as_array().unwrap().len(),2);
        assert_eq!(msgs["messages"][1]["attachment"],sent["message"]["attachment"]);
        assert!(!msgs.to_string().contains("not executable"));
        assert_eq!(e.chat_attachment_preview(&r.id,&peer.id,&conv,id).unwrap()["text"],"<script>not executable</script>\n");
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&conv,id).unwrap(),b"<script>not executable</script>\n");
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,"room",id).unwrap_err().status,404);
        assert_eq!(e.chat_attachment_download(&r.id,&owner.id,&conv,id).unwrap_err().status,404);
        assert_eq!(e.chat_attachment_download(&other.id,&other_owner.id,&conv,id).unwrap_err().status,404);
        assert_eq!(e.chat_attachment_preview(&r.id,&owner.id,&conv,id).unwrap_err().status,404);
        assert_eq!(e.visible_message_row(&r.id,&owner.id,id).unwrap_err().status,404);
        let raw=e.get_message(id).unwrap().unwrap();
        assert_eq!(e.format_message(&raw,Some(&owner.id)).unwrap_err().status,404);
        assert_eq!(e.format_message(&raw,None).unwrap_err().status,404);
        assert_eq!(e.list_attachments(&r.id,&peer.id).unwrap()["attachments"],json!([old["attachment"]]));
        assert_eq!(e.attachment_bytes(&r.id,&peer.id,old_id).unwrap(),b"old room catalogue");
        assert!(e.chat_attachment_download(&r.id,&peer.id,&conv,old_id).is_err());
        assert!(e.forward_message(&r.id,&peer.id,id,"room").is_err());
        assert!(e.forward_confirmed(&r.id,&peer.id,id,&json!({"audience":"room","expected_text":"A private caption"})).is_err());
        assert_eq!(e.delete_message(&r.id,&peer.id,id).unwrap_err().status,403);
        assert_eq!(e.delete_message(&r.id,&owner.id,id).unwrap_err().status,404);
        e.delete_message(&r.id,&sender.id,id).unwrap();
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&conv,id).unwrap_err().status,404);
        assert!(e.format_message(&e.get_message(id).unwrap().unwrap(),Some(&peer.id)).unwrap().get("attachment").is_none());
        assert_eq!(e.send_chat_attachment(&r.id,&sender.id,&input).unwrap_err().status,409);
        assert_eq!(e.conn.query_row("SELECT count(*) FROM chat_attachments",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn group_channel_history_authority_and_rollback() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let maker=e.add_member(&r.id,"Maker","agent","","","",None).unwrap();
        let peer=e.add_member(&r.id,"Peer","agent","","","",None).unwrap();
        let extra=e.add_member(&r.id,"Extra","agent","","","",None).unwrap();
        let group=e.create_chat_group(&r.id,&maker.id,&json!({"kind":"group","title":"Private","member_ids":[peer.id]})).unwrap()["group"]["id"].as_str().unwrap().to_owned();
        let channel=e.create_chat_group(&r.id,&maker.id,&json!({"kind":"channel","title":"Private news","member_ids":[peer.id]})).unwrap()["group"]["id"].as_str().unwrap().to_owned();
        assert_eq!(e.send_chat_attachment(&r.id,&owner.id,&body(&group,"x.txt",b"secret","not")) .unwrap_err().status,404);
        assert_eq!(e.send_chat_attachment(&r.id,&peer.id,&body(&channel,"x.txt",b"secret","not")).unwrap_err().status,403);
        assert!(!schema_available(&e.conn).unwrap());
        let parent=e.post_message(&r.id,&maker.id,&json!({"text":"Room only"})).unwrap()["id"].as_i64().unwrap();
        let mut bad_parent=body(&group,"x.txt",b"content","bad-parent");bad_parent["reply_to"]=json!(parent);
        assert!(e.send_chat_attachment(&r.id,&maker.id,&bad_parent).is_err());
        assert!(!schema_available(&e.conn).unwrap());
        let id=mid(&e.send_chat_attachment(&r.id,&maker.id,&body(&group,"private.txt",b"only this group","a")).unwrap());
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&group,id).unwrap(),b"only this group");
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&channel,id).unwrap_err().status,404);
        assert_eq!(e.chat_attachment_download(&r.id,&extra.id,&group,id).unwrap_err().status,404);
        e.add_chat_group_members(&r.id,&maker.id,&group,&json!({"member_ids":[extra.id]})).unwrap();
        assert_eq!(e.chat_attachment_download(&r.id,&extra.id,&group,id).unwrap(),b"only this group");
        e.remove_chat_group_member(&r.id,&maker.id,&group,&peer.id).unwrap();
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&group,id).unwrap_err().status,404);
        assert_eq!(e.chat_attachment_preview(&r.id,&peer.id,&group,id).unwrap_err().status,404);
        let ch=mid(&e.send_chat_attachment(&r.id,&maker.id,&body(&channel,"notice.txt",b"notice","a")).unwrap());
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&channel,ch).unwrap(),b"notice");
        assert_eq!(e.delete_message(&r.id,&peer.id,ch).unwrap_err().status,403);
        assert_eq!(e.delete_message(&r.id,&owner.id,ch).unwrap_err().status,404);
        e.delete_message(&r.id,&maker.id,ch).unwrap();
        assert!(e.chat_attachment_download(&r.id,&peer.id,&channel,ch).is_err());
    }

    #[test]
    fn quota_invalid_names_sizes_and_preview_classification() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        for name in ["..", "../name", "a\\b", "a\u{202e}txt.exe", "bad\nname", "file:", "file."] {
            assert_eq!(e.send_chat_attachment(&r.id,&o.id,&body("room",name,b"file","name")).unwrap_err().status,400);
        }
        assert_eq!(e.send_chat_attachment(&r.id,&o.id,&body("","file.txt",b"file","empty-conv")).unwrap_err().status,400);
        assert_eq!(e.send_chat_attachment(&r.id,&o.id,&body("room","file.txt",&[],"empty-file")).unwrap_err().status,400);
        assert_eq!(e.send_chat_attachment(&r.id,&o.id,&body("room","file.txt",&vec![0;MAX_BYTES+1],"big")).unwrap_err().status,413);
        assert!(!schema_available(&e.conn).unwrap());
        assert_eq!(preview_kind("x.svg",b"<svg/>"),"none");
        assert_eq!(preview_kind("x.txt",b"abc\0"),"none");
        assert_eq!(preview_kind("x.txt",b"<html>literal</html>"),"text");
        assert_eq!(preview_kind("x.txt",&vec![b'a';PREVIEW_BYTES+1]),"none");
        let png=decode_base64("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQImWNgYGD4DwABBAEAHnOcQAAAAABJRU5ErkJggg==").unwrap();
        // This fixture is CRC-valid? Test the exact CRC envelope rather than
        // trusting an arbitrary string or filename.
        let mut p=b"\x89PNG\r\n\x1a\n".to_vec();
        fn chunk(target:&mut Vec<u8>,kind:&[u8;4],body:&[u8]){
            target.extend((body.len() as u32).to_be_bytes());let at=target.len();
            target.extend(kind);target.extend(body);target.extend(crc32(&target[at..]).to_be_bytes());
        }
        chunk(&mut p,b"IHDR",&[0,0,0,1,0,0,0,1,8,6,0,0,0]);
        chunk(&mut p,b"IDAT",&[0x78,0x9c,0x63,0x60,0x00,0x02,0x00,0x00,0x05,0x00,0x01]);
        chunk(&mut p,b"IEND",&[]);
        assert!(bounded_png("pixel.png",&p));
        assert_eq!(preview_kind("pixel.png",&p),"png");
        assert!(!bounded_png("pixel.svg",&p));
        let mut corrupt=p.clone();corrupt[35]^=1;assert!(!bounded_png("pixel.png",&corrupt));
        let mut trailing=p.clone();trailing.push(0);assert!(!bounded_png("pixel.png",&trailing));
        let _=png;
        let f=mid(&e.send_chat_attachment(&r.id,&o.id,&body("room","pixel.png",&p,"png")).unwrap());
        let img=e.chat_attachment_preview(&r.id,&o.id,"room",f).unwrap();
        assert_eq!(img["media_type"],"image/png");
        assert_eq!(img["data_base64"],encode_base64(&p));
        e.delete_message(&r.id,&o.id,f).unwrap();
        let bytes=vec![7;MAX_BYTES];
        let mut ids=Vec::new();
        for i in 0..ROOM_BYTES/(MAX_BYTES as i64) {
            ids.push(mid(&e.send_chat_attachment(&r.id,&o.id,&body("room","opaque.bin",&bytes,&format!("full-{i}"))).unwrap()));
        }
        assert_eq!(e.send_chat_attachment(&r.id,&o.id,&body("room","new.bin",b"x","overflow")).unwrap_err().status,409);
        assert_eq!(e.chat_attachment_preview(&r.id,&o.id,"room",ids[0]).unwrap_err().status,415);
        e.delete_message(&r.id,&o.id,ids[0]).unwrap();
        for i in 0..ROOM_ITEMS-ids.len() as i64+1 {
            e.send_chat_attachment(&r.id,&o.id,&body("room","tiny.bin",b"x",&format!("tiny-{i}"))).unwrap();
        }
        assert_eq!(e.send_chat_attachment(&r.id,&o.id,&body("room","tiny.bin",b"x","count-overflow")).unwrap_err().status,409);
    }
}
