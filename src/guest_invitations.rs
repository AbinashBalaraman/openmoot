// Owner-issued, expiring bootstrap credentials, separate from guest bearer keys.
use crate::engine::*;
use chrono::Duration;
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const MAX_PENDING: i64 = 20;
const CODE_PREFIX: &str = "om_inv_";

impl Engine {
    fn ensure_invitation_owner(&self, room: &str, actor: &str) -> AResult<()> {
        if self.ensure_member(room, actor)?.kind != "owner" {
            return Err(forbidden("Only the room owner can manage guest invitations."));
        }
        Ok(())
    }

    pub fn list_guest_invitations(&self, room: &str, actor: &str) -> AResult<Value> {
        self.ensure_invitation_owner(room, actor)?;
        let mut st = self.conn.prepare(
            "SELECT id,name,expires_at FROM guest_invitations
             WHERE room_id=? AND expires_ms>? ORDER BY expires_ms DESC,id LIMIT ?",
        ).map_err(db_err)?;
        let rows = st.query_map(params![room,self.now().timestamp_millis(),MAX_PENDING], |r| {
            Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"expires_at":r.get::<_,String>(2)?}))
        }).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        Ok(json!({"invitations":rows}))
    }

    pub fn issue_guest_invitation(&self, room: &str, actor: &str, body: &Value) -> AResult<Value> {
        self.ensure_invitation_owner(room, actor)?;
        let name = require_text(body.get("name"), "Guest name", 1, 40)?;
        let tx = Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let now = self.now();
        tx.execute("DELETE FROM guest_invitations WHERE room_id=? AND expires_ms<=?",
            params![room,now.timestamp_millis()]).map_err(db_err)?;
        if self.find_member(room, &name)?.is_some() {
            return Err(conflict("There is already someone with that name in this room."));
        }
        let (count, named): (i64, i64) = tx.query_row(
            "SELECT count(*),count(CASE WHEN name=? COLLATE NOCASE THEN 1 END)
             FROM guest_invitations WHERE room_id=?",
            params![name,room], |r| Ok((r.get(0)?,r.get(1)?)),
        ).map_err(db_err)?;
        if named > 0 {
            return Err(conflict("There is already a pending invitation for that name."));
        }
        if count >= MAX_PENDING {
            return Err(conflict("This room has 20 pending guest invitations. Revoke one first."));
        }
        let id = format!("inv_{}", random_hex(10));
        let code = format!("{}{}", CODE_PREFIX, random_hex(24));
        let expiry = now + Duration::hours(24);
        let expires_at = iso(expiry);
        tx.execute(
            "INSERT INTO guest_invitations (id,room_id,name,invite_code,expires_at,expires_ms) VALUES (?,?,?,?,?,?)",
            params![id,room,name,code,expires_at,expiry.timestamp_millis()],
        ).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"invitation":{"id":id,"name":name,"expires_at":expires_at},"invitation_code":code}))
    }

    pub fn revoke_guest_invitation(&self, room: &str, actor: &str, id: &str) -> AResult<Value> {
        self.ensure_invitation_owner(room, actor)?;
        if self.conn.execute("DELETE FROM guest_invitations WHERE room_id=? AND id=?",
            params![room,id]).map_err(db_err)? != 1
        {
            return Err(not_found("No such guest invitation in this room."));
        }
        Ok(json!({"revoked":true}))
    }

    pub fn accept_guest_invitation(&self, body: &Value) -> AResult<Value> {
        let unavailable = || not_found("This guest invitation is unavailable.");
        let room_code = body.get("room_code").and_then(Value::as_str).unwrap_or("").trim();
        let code = body.get("invitation_code").and_then(Value::as_str).unwrap_or("").trim();
        if room_code.is_empty() || room_code.len() > 64
            || !code.strip_prefix(CODE_PREFIX).is_some_and(|s| s.len() == 48 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        {
            return Err(unavailable());
        }
        let tx = Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let now = self.now();
        let (invitation_id, room, name): (String,String,String) = tx.query_row(
            "SELECT g.id,g.room_id,g.name FROM guest_invitations g JOIN rooms r ON r.id=g.room_id
             WHERE r.code=? AND g.invite_code=? AND g.expires_ms>?",
            params![room_code,code,now.timestamp_millis()], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
        ).optional().map_err(db_err)?.ok_or_else(unavailable)?;
        if self.find_member(&room, &name)?.is_some() {
            return Err(unavailable());
        }
        let id = format!("m-{}", random_hex(8));
        let key = format!("om_guest_{}", random_hex(24));
        tx.execute(
            "INSERT INTO members (id,room_id,name,kind,api_key,created_at) VALUES (?,?,?,'agent',NULL,?)",
            params![id,room,name,iso(now)],
        ).map_err(db_err)?;
        tx.execute("INSERT INTO human_guests (member_id,web_key) VALUES (?,?)", params![id,key]).map_err(db_err)?;
        tx.execute("DELETE FROM guest_invitations WHERE id=?", params![invitation_id]).map_err(db_err)?;
        let member = self.get_member(&id)?.ok_or_else(unavailable)?;
        let mut output = self.format_member(&member, now)?;
        output["role"] = json!("guest");
        tx.commit().map_err(db_err)?;
        Ok(json!({"member":output,"api_key":key,"mcp_enabled":false}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitation_is_owner_scoped_pending_until_claimed_and_revocable() {
        let mut e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None, "Invite fixture", "UTC", "Owner").unwrap();
        let (other, other_owner) = e.create_room(None, "Other fixture", "UTC", "Owner 2").unwrap();
        let a = e.add_member(&r.id, "Agent", "agent", "", "", "", None).unwrap();
        assert_eq!(e.issue_guest_invitation(&r.id, &a.id, &json!({"name":"Guest"})).unwrap_err().status, 403);
        let i = e.issue_guest_invitation(&r.id, &owner.id, &json!({"name":"Guest"})).unwrap();
        let id = i["invitation"]["id"].as_str().unwrap();
        let code = i["invitation_code"].as_str().unwrap();
        assert!(e.find_member(&r.id, "Guest").unwrap().is_none());
        assert!(e.resolve_token(code).unwrap().is_none());
        assert_eq!(e.list_guest_invitations(&r.id, &owner.id).unwrap()["invitations"], json!([i["invitation"]]));
        assert_eq!(e.revoke_guest_invitation(&other.id, &other_owner.id, id).unwrap_err().status, 404);
        assert_eq!(e.accept_guest_invitation(&json!({"room_code":other.code,"invitation_code":code})).unwrap_err().status, 404);
        let body = json!({"room_code":r.code,"invitation_code":code});
        let claim = e.accept_guest_invitation(&body).unwrap();
        let guest = claim["api_key"].as_str().unwrap();
        assert_eq!(claim["member"]["role"], "guest");
        assert_eq!(claim["mcp_enabled"], false);
        assert_eq!(e.resolve_token(guest).unwrap().unwrap().1.kind, "guest");
        assert_eq!(e.accept_guest_invitation(&body).unwrap_err().status, 404);
        assert_eq!(e.list_guest_invitations(&r.id, &owner.id).unwrap()["invitations"], json!([]));
        assert_eq!(e.revoke_guest_invitation(&r.id, &owner.id, id).unwrap_err().status, 404);

        let t = e.issue_guest_invitation(&r.id, &owner.id, &json!({"name":"One to revoke"})).unwrap();
        e.revoke_guest_invitation(&r.id, &owner.id, t["invitation"]["id"].as_str().unwrap()).unwrap();
        assert_eq!(e.accept_guest_invitation(&json!({"room_code":r.code,"invitation_code":t["invitation_code"]})).unwrap_err().status, 404);
        let j = e.issue_guest_invitation(&r.id, &owner.id, &json!({"name":"One to expire"})).unwrap();
        e.offset_ms += 24*60*60*1000+1000;
        assert_eq!(e.accept_guest_invitation(&json!({"room_code":r.code,"invitation_code":j["invitation_code"]})).unwrap_err().status, 404);
        assert_eq!(e.list_guest_invitations(&r.id, &owner.id).unwrap()["invitations"], json!([]));
    }
}
