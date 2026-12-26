//! Opaque, room-scoped attachments. Separate from versioned UTF-8 files.
use crate::engine::{bad, conflict, db_err, forbidden, not_found, AResult, AppError, Engine};
use rusqlite::{params, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde_json::{json, Value};

pub const MAX_BYTES: usize = 512 * 1024;
pub const PAGE_BYTES: usize = 64 * 1024;
const ROOM_BYTES: i64 = 8 * 1024 * 1024;
const ROOM_ITEMS: i64 = 64;
const NAME_CHARS: usize = 120;
const NAME_HEADER_LIMIT: usize = NAME_CHARS * 4 * 3;
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn too_large() -> AppError {
    AppError::new(413, "An attachment can contain at most 524288 bytes.")
}

pub(crate) fn checked_name(name: &str) -> AResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_CHARS || matches!(name, "." | "..")
        || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(bad("Use a plain attachment name of 1 to 120 characters with no path separators or controls."));
    }
    Ok(name)
}

/// The header is a percent-encoded UTF-8 URI component, not a form field.
/// In particular '+' is literal and the decoder must not repair invalid UTF-8.
pub fn decode_name_header(value: &str) -> AResult<String> {
    let invalid = || bad("Send the attachment name as a percent-encoded UTF-8 X-OpenMoot-Attachment-Name header.");
    if value.is_empty() || value.len() > NAME_HEADER_LIMIT {
        return Err(invalid());
    }
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let input = value.as_bytes();
    let mut decoded = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        match input[i] {
            b'%' => {
                let pair = input.get(i + 1..i + 3).ok_or_else(invalid)?;
                decoded.push(hex(pair[0]).ok_or_else(invalid)? * 16 + hex(pair[1]).ok_or_else(invalid)?);
                i += 3;
            }
            b'!'..=b'~' => { decoded.push(input[i]); i += 1; }
            _ => return Err(invalid()),
        }
    }
    let decoded = String::from_utf8(decoded).map_err(|_| invalid())?;
    Ok(checked_name(&decoded)?.to_string())
}

fn base64_index(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Canonical padded standard Base64, accepting neither whitespace nor
/// alternate alphabet/padding forms. The encoded length is capped before allocation.
pub(crate) fn decode_base64(data: &str) -> AResult<Vec<u8>> {
    let invalid = || bad("Send canonical padded standard Base64 in data_base64.");
    let data = data.as_bytes();
    if data.len() > MAX_BYTES.div_ceil(3) * 4 { return Err(too_large()); }
    if data.is_empty() || data.len() % 4 != 0 { return Err(invalid()); }
    let padding = if data.ends_with(b"==") { 2 } else if data.ends_with(b"=") { 1 } else { 0 };
    let size = data.len() / 4 * 3 - padding;
    if size > MAX_BYTES { return Err(too_large()); }
    let mut decoded = Vec::with_capacity(size);
    for (i, chunk) in data.chunks_exact(4).enumerate() {
        let tail = (i + 1) * 4 == data.len();
        let a = base64_index(chunk[0]).ok_or_else(invalid)?;
        let b = base64_index(chunk[1]).ok_or_else(invalid)?;
        decoded.push((a << 2) | (b >> 4));
        if tail && padding == 2 {
            if b & 15 != 0 { return Err(invalid()); }
            continue;
        }
        let c = base64_index(chunk[2]).ok_or_else(invalid)?;
        decoded.push((b << 4) | (c >> 2));
        if tail && padding == 1 {
            if c & 3 != 0 { return Err(invalid()); }
            continue;
        }
        let d = base64_index(chunk[3]).ok_or_else(invalid)?;
        decoded.push((c << 6) | d);
    }
    debug_assert_eq!(decoded.len(), size);
    Ok(decoded)
}

pub(crate) fn encode_base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let a = chunk[0] as usize;
        let b = chunk.get(1).copied().unwrap_or(0) as usize;
        let c = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(B64[a >> 2] as char);
        out.push(B64[((a & 3) << 4) | (b >> 4)] as char);
        out.push(if chunk.len() >= 2 { B64[((b & 15) << 2) | (c >> 6)] as char } else { '=' });
        out.push(if chunk.len() == 3 { B64[c & 63] as char } else { '=' });
    }
    out
}

fn metadata(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id":row.get::<_,i64>(0)?, "name":row.get::<_,String>(1)?,
        "size":row.get::<_,i64>(2)?, "author_id":row.get::<_,Option<String>>(3)?,
        "created_at":row.get::<_,String>(4)?,
    }))
}

fn missing() -> AppError { not_found("No attachment with that ID in this room.") }

impl Engine {
    pub fn put_attachment(&self, room: &str, member: &str, name: &str, data: &[u8]) -> AResult<Value> {
        self.ensure_member(room, member)?;
        let name = checked_name(name)?;
        if data.is_empty() { return Err(bad("An attachment cannot be empty.")); }
        if data.len() > MAX_BYTES { return Err(too_large()); }
        let size = data.len() as i64;
        let at = self.now_iso();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let (count, bytes): (i64, i64) = tx.query_row(
            "SELECT count(*),coalesce(sum(size),0) FROM room_attachments WHERE room_id=?1",
            params![room], |r| Ok((r.get(0)?,r.get(1)?)),
        ).map_err(db_err)?;
        if count >= ROOM_ITEMS || size > ROOM_BYTES - bytes {
            return Err(conflict("This room's attachment quota is full (64 items or 8 MiB). Delete an authorized attachment before uploading another."));
        }
        tx.execute("INSERT INTO room_attachments(room_id,name,bytes,size,author_id,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![room,name,data,size,member,at]).map_err(db_err)?;
        let id = tx.last_insert_rowid();
        tx.commit().map_err(db_err)?;
        Ok(json!({"attachment":{"id":id,"name":name,"size":size,"author_id":member,"created_at":at}}))
    }

    pub fn put_attachment_base64(&self, room: &str, member: &str, name: &str, data: &str) -> AResult<Value> {
        self.ensure_member(room, member)?;
        self.put_attachment(room, member, name, &decode_base64(data)?)
    }

    pub fn list_attachments(&self, room: &str, member: &str) -> AResult<Value> {
        self.ensure_member(room, member)?;
        let mut stmt = self.conn.prepare(
            "SELECT id,name,size,author_id,created_at FROM room_attachments WHERE room_id=?1 ORDER BY id DESC LIMIT ?2",
        ).map_err(db_err)?;
        let rows = stmt.query_map(params![room,ROOM_ITEMS], metadata).map_err(db_err)?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        Ok(json!({"attachments":rows}))
    }

    pub fn attachment_bytes(&self, room: &str, member: &str, id: i64) -> AResult<Vec<u8>> {
        self.ensure_member(room, member)?;
        self.conn.query_row(
            "SELECT bytes FROM room_attachments WHERE room_id=?1 AND id=?2 AND length(bytes) BETWEEN 1 AND ?3",
            params![room,id,MAX_BYTES as i64], |r| r.get(0),
        ).optional().map_err(db_err)?.ok_or_else(missing)
    }

    pub fn attachment_page(&self, room: &str, member: &str, id: i64, offset: i64) -> AResult<Value> {
        self.ensure_member(room, member)?;
        let bad_offset = || AppError::new(416,"The offset must point to a byte inside the attachment.");
        if !(0..MAX_BYTES as i64).contains(&offset) { return Err(bad_offset()); }
        let (meta, size, data): (Value,i64,Vec<u8>) = self.conn.query_row(
            "SELECT id,name,size,author_id,created_at,substr(bytes,?3,?4) FROM room_attachments WHERE room_id=?1 AND id=?2",
            params![room,id,offset+1,PAGE_BYTES as i64],
            |r| Ok((metadata(r)?,r.get(2)?,r.get(5)?)),
        ).optional().map_err(db_err)?.ok_or_else(missing)?;
        if offset >= size || data.is_empty() { return Err(bad_offset()); }
        let next = offset + data.len() as i64;
        Ok(json!({"attachment":meta,"offset":offset,"data_base64":encode_base64(&data),
            "next_offset":(next < size).then_some(next)}))
    }

    pub fn delete_attachment(&self, room: &str, member: &str, id: i64) -> AResult<Value> {
        let actor = self.ensure_member(room, member)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let author: Option<String> = tx.query_row(
            "SELECT author_id FROM room_attachments WHERE room_id=?1 AND id=?2", params![room,id], |r| r.get(0),
        ).optional().map_err(db_err)?.ok_or_else(missing)?;
        if actor.kind != "owner" && author.as_deref() != Some(member) {
            return Err(forbidden("Only the room owner or the original uploader can delete this attachment."));
        }
        tx.execute("DELETE FROM room_attachments WHERE room_id=?1 AND id=?2",params![room,id]).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"ok":true,"removed":id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_name_and_base64_are_strict() {
        assert_eq!(decode_name_header("caf%C3%A9%20+%25.bin").unwrap(), "café +%.bin");
        for invalid in ["bad%","%FF","x%0Ay","a%2Fb","a%5Cb","%2e%2e","name with space"] {
            assert_eq!(decode_name_header(invalid).unwrap_err().status,400);
        }
        for (encoded, raw) in [("Zg==",&b"f"[..]),("Zm8=",&b"fo"[..]),("Zm9v",&b"foo"[..]),("AP+A",&[0,255,128][..])] {
            assert_eq!(decode_base64(encoded).unwrap(),raw);
            assert_eq!(encode_base64(raw),encoded);
        }
        for invalid in ["","AB==","AAF=","AA-_","Zg=","Zm=8","Zg==Zg==","Zg==\n"] {
            assert_eq!(decode_base64(invalid).unwrap_err().status,400);
        }
        assert_eq!(decode_base64(&encode_base64(&vec![0;MAX_BYTES+1])).unwrap_err().status,413);
    }

    #[test]
    fn scoped_attachment_pages_and_deliberate_removal_do_not_change_text_files() {
        let e = Engine::new(":memory:",0).unwrap();
        let (r,owner) = e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let (foreign,outside) = e.create_room(None,"Other","UTC","Other owner").unwrap();
        let (guest,_) = e.add_human_guest(&r.id,&owner.id,"Uploader","").unwrap();
        let agent = e.add_member(&r.id,"Agent","agent","","","",None).unwrap();
        let text = e.put_file(&r.id,&owner.id,&json!({"name":"Legacy","text":"Text fixture"})).unwrap();
        let bytes: Vec<u8> = (0..PAGE_BYTES+17).map(|n| (n % 251) as u8).collect();
        let added = e.put_attachment(&r.id,&guest.id,"opaque.bin",&bytes).unwrap();
        let id = added["attachment"]["id"].as_i64().unwrap();
        assert_eq!(e.list_attachments(&r.id,&agent.id).unwrap(),json!({"attachments":[added["attachment"]]}));
        assert_eq!(e.list_attachments(&foreign.id,&outside.id).unwrap()["attachments"],json!([]));
        assert_eq!(e.attachment_bytes(&foreign.id,&outside.id,id).unwrap_err().status,404);
        assert_eq!(e.attachment_page(&foreign.id,&outside.id,id,0).unwrap_err().status,404);
        assert_eq!(e.delete_attachment(&foreign.id,&outside.id,id).unwrap_err().status,404);
        assert_eq!(e.attachment_bytes(&r.id,&agent.id,id).unwrap(),bytes);
        let first = e.attachment_page(&r.id,&agent.id,id,0).unwrap();
        let second = e.attachment_page(&r.id,&owner.id,id,first["next_offset"].as_i64().unwrap()).unwrap();
        assert_eq!(decode_base64(first["data_base64"].as_str().unwrap()).unwrap(),bytes[..PAGE_BYTES]);
        assert_eq!(first["next_offset"],PAGE_BYTES);
        assert_eq!(decode_base64(second["data_base64"].as_str().unwrap()).unwrap(),bytes[PAGE_BYTES..]);
        assert!(second["next_offset"].is_null());
        assert_eq!(e.attachment_page(&r.id,&agent.id,id,bytes.len() as i64).unwrap_err().status,416);
        assert_eq!(e.delete_attachment(&r.id,&agent.id,id).unwrap_err().status,403);
        assert_eq!(e.delete_attachment(&r.id,&guest.id,id).unwrap(),json!({"ok":true,"removed":id}));
        assert_eq!(e.attachment_bytes(&r.id,&agent.id,id).unwrap_err().status,404);
        let file_id = text["file"]["id"].as_i64().unwrap();
        assert_eq!(e.read_file_revision(&r.id,&owner.id,file_id,Some(1)).unwrap()["file"]["text"],"Text fixture");
    }

    #[test]
    fn attachment_quotas_bound_storage_and_delete_releases_it() {
        let e = Engine::new(":memory:",0).unwrap();
        let (r,owner) = e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let full = vec![0;MAX_BYTES];
        for _ in 0..(ROOM_BYTES as usize / MAX_BYTES) {
            e.put_attachment(&r.id,&owner.id,"fixture.bin",&full).unwrap();
        }
        assert_eq!(e.put_attachment(&r.id,&owner.id,"one-byte",&[0]).unwrap_err().status,409);
        let id = e.list_attachments(&r.id,&owner.id).unwrap()["attachments"][0]["id"].as_i64().unwrap();
        e.delete_attachment(&r.id,&owner.id,id).unwrap();
        let listed = e.list_attachments(&r.id,&owner.id).unwrap();
        for _ in listed["attachments"].as_array().unwrap().len() as i64..ROOM_ITEMS {
            e.put_attachment(&r.id,&owner.id,"one-byte",&[0]).unwrap();
        }
        assert_eq!(e.put_attachment(&r.id,&owner.id,"one-byte",&[0]).unwrap_err().status,409);
        assert_eq!(e.put_attachment(&r.id,&owner.id,"oversize",&vec![0;MAX_BYTES+1]).unwrap_err().status,413);
    }
}
