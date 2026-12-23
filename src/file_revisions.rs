use crate::engine::*;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

const MAX_BYTES: usize = 200_000;
const MAX_REVISION: i64 = 51;

fn revision_metadata(
    revision: i64, size: i64, editor_id: Option<String>, editor: String,
    updated_at: String, note: Option<String>,
) -> Value {
    json!({"revision":revision,"size":size,"editor_id":editor_id,
        "editor":editor,"updated_at":updated_at,"note":note})
}

impl Engine {
    pub fn read_file_revision(
        &self, room_id: &str, member_id: &str, file_id: i64, revision: Option<i64>,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let mut response = self.file_revision(room_id, file_id, revision)?;
        let file = &mut response["file"];
        file["can_edit"] = json!(file["revision"] == file["current_revision"] &&
            (member.kind == "owner" || file["author_id"].as_str() == Some(member_id)));
        Ok(response)
    }

    pub(crate) fn file_revision(
        &self, room_id: &str, file_id: i64, revision: Option<i64>,
    ) -> AResult<Value> {
        let base = self.conn.query_row(
            "SELECT name,mime,size,author_id,message_id,created_at,text_content FROM files WHERE room_id=?1 AND id=?2",
            params![room_id,file_id],
            |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,
                r.get::<_,Option<String>>(3)?,r.get::<_,Option<i64>>(4)?,
                r.get::<_,String>(5)?,r.get::<_,Option<String>>(6)?)),
        ).optional().map_err(db_err)?.ok_or_else(||not_found("No file with that id."))?;
        let original_author = match base.3.as_deref() {
            Some(id) => self.get_member(id)?.filter(|m|m.room_id == room_id).map(|m|m.name),
            _ => None
        }.unwrap_or_else(|| "OpenMoot".into());
        let current: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(revision),1) FROM file_revisions WHERE room_id=?1 AND file_id=?2",
            params![room_id,file_id], |r| r.get(0),
        ).map_err(db_err)?;
        let version = revision.unwrap_or(current);
        let (size, editor_id, editor, updated_at, note, text) = if version == 1 {
            (base.2,base.3.clone(),original_author.clone(),base.5.clone(),None,base.6.unwrap_or_default())
        } else {
            self.conn.query_row(
                "SELECT size,editor_id,editor,updated_at,note,text_content FROM file_revisions
                 WHERE room_id=?1 AND file_id=?2 AND revision=?3",
                params![room_id,file_id,version],
                |r| Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,String>(2)?,
                    r.get::<_,String>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,String>(5)?)),
            ).optional().map_err(db_err)?.ok_or_else(||not_found("No such file revision."))?
        };
        let mut file = revision_metadata(version,size,editor_id,editor,updated_at,note);
        file["current_revision"] = json!(current);
        file["id"] = json!(file_id);
        file["name"] = json!(base.0); file["mime"] = json!(base.1);
        file["author_id"] = json!(base.3); file["author"] = json!(original_author);
        file["message_id"] = json!(base.4); file["created_at"] = json!(base.5);
        file["text"] = json!(text);
        Ok(json!({"file":file}))
    }

    pub fn list_file_revisions(&self, room_id: &str, member_id: &str, file_id: i64) -> AResult<Value> {
        self.ensure_member(room_id, member_id)?;
        let base = self.file_revision(room_id,file_id,Some(1))?;
        let b = &base["file"];
        let mut stmt = self.conn.prepare(
            "SELECT revision,size,editor_id,editor,updated_at,note FROM file_revisions
             WHERE room_id=?1 AND file_id=?2 ORDER BY revision DESC",
        ).map_err(db_err)?;
        let mut revisions = stmt.query_map(params![room_id,file_id], |r| Ok(
            revision_metadata(r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)
        )).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        revisions.push(json!({"revision":1,"size":b["size"],"editor_id":b["editor_id"],
            "editor":b["editor"],"updated_at":b["updated_at"],"note":null}));
        Ok(json!({"file_id":file_id,"current_revision":b["current_revision"],"revisions":revisions}))
    }

    pub fn update_file_revision(&self, room_id: &str, member_id: &str, file_id: i64, body: &Value) -> AResult<Value> {
        let member=self.ensure_member(room_id,member_id)?;
        let expected = body.get("expected_revision").and_then(Value::as_i64).filter(|v|*v>0)
            .ok_or_else(||bad("Supply a positive integer expected_revision."))?;
        let text = body.get("text").and_then(Value::as_str)
            .filter(|v|!v.is_empty() && v.len() <= MAX_BYTES)
            .ok_or_else(||bad("Send non-empty UTF-8 text, up to 200 KB."))?;
        let note = match body.get("note") {
            None|Some(Value::Null) => None,
            Some(Value::String(v)) if v.trim().chars().count() <= 500 => Some(v.trim()).filter(|v|!v.is_empty()),
            _ => return Err(bad("Keep the optional change note to 500 characters.")),
        };
        let tx = rusqlite::Transaction::new_unchecked(&self.conn,rusqlite::TransactionBehavior::Immediate).map_err(db_err)?;
        let author_id: Option<String> = tx.query_row(
            "SELECT author_id FROM files WHERE room_id=?1 AND id=?2", params![room_id,file_id], |r| r.get(0),
        ).optional().map_err(db_err)?.ok_or_else(||not_found("No file with that id."))?;
        if member.kind != "owner" && author_id.as_deref() != Some(member_id) {
            return Err(forbidden("Only the uploader or room owner can replace this file."));
        }
        let current:i64 = tx.query_row(
            "SELECT COALESCE(MAX(revision),1) FROM file_revisions WHERE room_id=?1 AND file_id=?2",
            params![room_id,file_id], |r|r.get(0),
        ).map_err(db_err)?;
        if expected != current {
            return Err(conflict(format!("Current revision is {current}. Reopen it before saving; no text was changed.")));
        }
        if current>=MAX_REVISION {
            return Err(conflict("This file reached its 50-update limit. Save a new file to continue without losing history."));
        }
        tx.execute("INSERT INTO file_revisions(room_id,file_id,revision,text_content,size,editor_id,editor,updated_at,note)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![room_id,file_id,current+1,text,text.len() as i64,member_id,member.name,self.now_iso(),note]).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        self.read_file_revision(room_id,member_id,file_id,Some(current+1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_revisions_keep_original_and_reject_conflicting_or_oversize_edits() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None, "Studio", "UTC", "Owner").unwrap();
        let author = e.add_member(&r.id, "Author", "agent", "", "", "", None).unwrap();
        let observer = e.add_member(&r.id, "Observer", "agent", "", "", "", None).unwrap();
        let (other, outside) = e.create_room(None, "Other", "UTC", "Other owner").unwrap();
        let new=e.put_file(&r.id,&author.id,&json!({"name":"text.md","text":"original\n  " })).unwrap();
        let id=new["file"]["id"].as_i64().unwrap();
        assert_eq!(new["file"]["revision"],1);
        let draft=json!({"text":"வணக்கம் 📄\n  ","expected_revision":1,"note":"Add Tamil examples"});
        assert_eq!(e.update_file_revision(&r.id,&observer.id,id,&draft).unwrap_err().status,403);
        assert_eq!(e.update_file_revision(&other.id,&outside.id,id,&draft).unwrap_err().status,404);
        let saved=e.update_file_revision(&r.id,&owner.id,id,&draft).unwrap();
        assert_eq!(saved["file"]["editor"],owner.name);
        assert_eq!(saved["file"]["text"],draft["text"]);
        assert_eq!(saved["file"]["revision"],2);
        assert_eq!(e.update_file_revision(&r.id,&author.id,id,&draft).unwrap_err().status,409);
        assert_eq!(e.read_file_revision(&r.id,&observer.id,id,Some(1)).unwrap()["file"]["text"],"original\n  ");
        assert_eq!(e.read_file_revision(&r.id,&observer.id,id,None).unwrap()["file"]["can_edit"],false);
        assert_eq!(e.list_files(&r.id).unwrap()["files"][0]["revision"],2);
        assert_eq!(e.list_file_revisions(&r.id,&observer.id,id).unwrap()["revisions"][0]["note"],"Add Tamil examples");
        let oversized = json!({"text":"📝".repeat(50_001),"expected_revision":2});
        assert_eq!(e.update_file_revision(&r.id,&author.id,id,&oversized).unwrap_err().status,400);
        let at_limit = json!({"text":"📝".repeat(50_000),"expected_revision":2});
        let legal=e.update_file_revision(&r.id,&author.id,id,&at_limit).unwrap();
        assert_eq!(legal["file"]["size"],200_000);
        assert_eq!(legal["file"]["revision"],3);
    }

    #[test]
    fn older_database_reopens_with_original_and_then_persists_new_revision() {
        let path = std::env::temp_dir().join(format!("openmoot-file-revision-{}.db",random_hex(8)));
        let cleanup = |path: &std::path::Path| {
            let _ = std::fs::remove_file(path);
            for ext in ["db-wal","db-shm"] { let _ = std::fs::remove_file(path.with_extension(ext)); }
        };
        let (room, member, id) = {
            let e=Engine::new(path.to_str().unwrap(),0).unwrap();
            let (r,m)=e.create_room(None,"Studio","UTC","Owner").unwrap();
            let id=e.put_file(&r.id,&m.id,&json!({"name":"legacy.txt","text":"preserved"})).unwrap()["file"]["id"].as_i64().unwrap();
            e.conn.execute_batch("DROP TABLE file_revisions;").unwrap();
            (r.id,m.id,id)
        };
        {
            let e=Engine::new(path.to_str().unwrap(),0).unwrap();
            assert_eq!(e.read_file_revision(&room,&member,id,None).unwrap()["file"]["revision"],1);
            e.update_file_revision(&room,&member,id,&json!({"text":"new","expected_revision":1})).unwrap();
        }
        {
            let e=Engine::new(path.to_str().unwrap(),0).unwrap();
            assert_eq!(e.read_file_revision(&room,&member,id,None).unwrap()["file"]["text"],"new");
            assert_eq!(e.read_file_revision(&room,&member,id,Some(1)).unwrap()["file"]["text"],"preserved");
        }
        cleanup(&path);
    }
}
