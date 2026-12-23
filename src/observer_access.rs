// Read-only snapshots authenticate separately from room members. Scope is
// selected here by explicit projection, never by returning generic room state.
use crate::engine::*;
use chrono::Duration;
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const MAX_ACTIVE: i64 = 20;
const CHAT_ROWS: i64 = 20;
const BOARD_ROWS: i64 = 30;

impl Engine {
    fn ensure_observer_owner(&self, room: &str, actor: &str) -> AResult<()> {
        if self.ensure_member(room, actor)?.kind != "owner" {
            return Err(forbidden("Only the room owner can manage observer access."));
        }
        Ok(())
    }

    pub fn list_observer_access(&self, room: &str, actor: &str) -> AResult<Value> {
        self.ensure_observer_owner(room, actor)?;
        let mut stmt = self.conn.prepare(
            "SELECT id,label,expires_at FROM observer_access WHERE room_id=? AND expires_ms>?
             ORDER BY expires_ms DESC,id LIMIT ?",
        ).map_err(db_err)?;
        let rows = stmt.query_map(params![room,self.now().timestamp_millis(),MAX_ACTIVE], |r| {
            Ok(json!({"id":r.get::<_,String>(0)?,"label":r.get::<_,String>(1)?,"expires_at":r.get::<_,String>(2)?}))
        }).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        Ok(json!({"observers":rows,"max_active":MAX_ACTIVE}))
    }

    pub fn issue_observer_access(&self, room: &str, actor: &str, body: &Value) -> AResult<Value> {
        let label = require_text(body.get("label"), "Observer label", 1, 40)?;
        let tx = Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.ensure_observer_owner(room, actor)?;
        let now = self.now();
        tx.execute("DELETE FROM observer_access WHERE room_id=? AND expires_ms<=?",
            params![room,now.timestamp_millis()]).map_err(db_err)?;
        let count: i64 = tx.query_row("SELECT count(*) FROM observer_access WHERE room_id=?",
            params![room], |r| r.get(0)).map_err(db_err)?;
        if count>=MAX_ACTIVE {
            return Err(conflict("This room has 20 active observer keys. Revoke one first."));
        }
        let id = format!("ob_{}", random_hex(10));
        let key = format!("om_obs_{}", random_hex(24));
        let expiry = now + Duration::hours(24);
        let expires_at = iso(expiry);
        tx.execute("INSERT INTO observer_access (id,room_id,label,access_key,expires_at,expires_ms) VALUES (?,?,?,?,?,?)",
            params![id,room,label,key,expires_at,expiry.timestamp_millis()]).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"observer":{"id":id,"label":label,"expires_at":expires_at},"observer_key":key,
            "page":"/observe.html"}))
    }

    pub fn revoke_observer_access(&self, room: &str, actor: &str, id: &str) -> AResult<Value> {
        self.ensure_observer_owner(room, actor)?;
        let removed = self.conn.execute("DELETE FROM observer_access WHERE room_id=? AND id=?",
            params![room,id]).map_err(db_err)?;
        if removed != 1 {
            return Err(not_found("No such observer access in this room."));
        }
        Ok(json!({"revoked":true}))
    }

    pub fn observer_snapshot(&self, code: &str, key: &str) -> AResult<Value> {
        let denied = || AppError::new(401,"This observer key does not work for this room, or it has expired.");
        if key.is_empty() {
            return Err(denied());
        }
        let tx = Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let now = self.now();
        let row: Option<(String,String,String,String)> = tx.query_row(
            "SELECT r.id,r.name,a.label,a.expires_at FROM observer_access a
             JOIN rooms r ON r.id=a.room_id WHERE r.code=? AND a.access_key=? AND a.expires_ms>?",
            params![code,key,now.timestamp_millis()], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
        ).optional().map_err(db_err)?;
        let (id,name,label,expiry) = row.ok_or_else(denied)?;
        let mut messages = {
            let mut stmt = tx.prepare(
                "SELECT author_name,text,created_at FROM messages
                 WHERE room_id=? AND conversation='room' AND kind='chat' AND author_id IS NOT NULL
                   AND deleted_at IS NULL AND poll_json IS NULL
                 ORDER BY id DESC LIMIT ?",
            ).map_err(db_err)?;
            let rows = stmt.query_map(params![id,CHAT_ROWS], |r| {
                Ok(json!({"author":r.get::<_,Option<String>>(0)?,"text":r.get::<_,String>(1)?,"created_at":r.get::<_,String>(2)?}))
            }).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
            rows
        };
        messages.reverse();
        let tasks = {
            let mut stmt = tx.prepare(
                "SELECT title,status FROM tasks WHERE room_id=? ORDER BY updated_at DESC,id DESC LIMIT ?",
            ).map_err(db_err)?;
            let rows = stmt.query_map(params![id,BOARD_ROWS], |r| {
                Ok(json!({"title":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?}))
            }).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
            rows
        };
        tx.commit().map_err(db_err)?;
        Ok(json!({"room":{"name":name},"observer":{"label":label,"expires_at":expiry},
            "messages":messages,"tasks":tasks,"checked_at":iso(now),"chat_limit":CHAT_ROWS,"task_limit":BOARD_ROWS}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observer_snapshot_is_separate_bounded_revocable_and_expires() {
        let mut e = Engine::new(":memory:",0).unwrap();
        let (room, owner) = e.create_room(None,"Fixture room","UTC","Owner").unwrap();
        let (other, other_owner) = e.create_room(None,"Different room","UTC","Other owner").unwrap();
        let helper=e.add_member(&room.id,"Maker","agent","","","",None).unwrap();
        let share=e.issue_observer_access(&room.id,&owner.id,&json!({"label":"Review only"})).unwrap();
        let key=share["observer_key"].as_str().unwrap();
        let id=share["observer"]["id"].as_str().unwrap();
        assert_eq!(e.issue_observer_access(&room.id,&helper.id,&json!({"label":"No"})).unwrap_err().status,403);
        assert!(e.resolve_token(key).unwrap().is_none());
        assert!(!e.list_observer_access(&room.id,&owner.id).unwrap().to_string().contains(key));
        assert_eq!(e.observer_snapshot(&other.code,key).unwrap_err().status,401);
        assert_eq!(e.observer_snapshot(&room.code,&room.key).unwrap_err().status,401);
        assert_eq!(e.revoke_observer_access(&other.id,&other_owner.id,id).unwrap_err().status,404);
        e.post_message(&room.id,&owner.id,&json!({"text":"Inert room note"})).unwrap();
        e.post_message(&room.id,&owner.id,&json!({"to":helper.id,"text":"Inert DM, not shared"})).unwrap();
        e.create_task(&room.id,&owner.id,&json!({"title":"Status is visible","note":"Inert private working detail"})).unwrap();
        let snapshot=e.observer_snapshot(&room.code,key).unwrap();
        assert_eq!(snapshot["messages"].as_array().unwrap().len(),1);
        assert_eq!(snapshot["messages"][0]["text"],"Inert room note");
        assert_eq!(snapshot["tasks"][0],json!({"title":"Status is visible","status":"open"}));
        e.revoke_observer_access(&room.id,&owner.id,id).unwrap();
        assert_eq!(e.observer_snapshot(&room.code,key).unwrap_err().status,401);
        let next=e.issue_observer_access(&room.id,&owner.id,&json!({"label":"Expires"})).unwrap();
        e.offset_ms+=24*60*60*1000+1000;
        assert_eq!(e.observer_snapshot(&room.code,next["observer_key"].as_str().unwrap()).unwrap_err().status,401);
        assert_eq!(e.list_observer_access(&room.id,&owner.id).unwrap()["observers"],json!([]));
    }
}
