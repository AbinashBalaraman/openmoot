// Ordinary browser deletion: an exact current snapshot, not an ID-only
// confirmation. The legacy native delete still uses the original tombstone
// and attachment reclamation transaction. No new schema or stored payload.
use crate::engine::{bad, conflict, db_err, forbidden, not_found, AResult, Engine, RawMessage};
use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest,Sha256};

impl Engine {
    fn confirmed_delete_row(&self,room:&str,viewer:&str,conv:&str,id:i64)->AResult<(RawMessage,bool)> {
        let actor=self.ensure_member(room,viewer)?;
        if id<=0||conv.is_empty()||conv.len()>256||self.validate_conversation(room,viewer,conv,None)?!=conv{return Err(bad("Use an exact current message and conversation."))}
        // Never lookup or distinguish an ID outside the already-authorized
        // conversation, including an attachment from another audience.
        let present:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE room_id=?1 AND conversation=?2 AND id=?3)",params![room,conv,id],|r|r.get(0)).map_err(db_err)?;
        if !present{return Err(not_found("That message is no longer available."))}
        let row=self.visible_message_row(room,viewer,id)?;
        let moderator=if crate::chat_groups::is_group(conv){self.group_manager(room,viewer,conv)?}else{actor.kind=="owner"};
        let own=row.author_id.as_deref()==Some(viewer);
        if (!own&&!moderator)||row.kind=="meeting-summary"{return Err(forbidden("Only the author or the permitted conversation moderator can delete this message."))}
        Ok((row,own))
    }
    pub(crate) fn message_review_audience(&self,room:&str,viewer:&str,conv:&str)->AResult<(Value,Value)> {
        // Scope has already been checked on the same connection/transaction.
        if conv=="room" {
            let title=self.get_room_by_id(room)?.ok_or_else(||not_found("Workspace unavailable."))?.name;
            let mut ids:Vec<String>=self.list_members(room)?.into_iter().map(|m|m.id).collect();ids.sort();
            return Ok((json!({"kind":"room","title":title,"member_count":ids.len()}),json!([title,ids])));
        }
        if crate::chat_groups::is_group(conv){
            let (kind,title,creator):(String,String,Option<String>)=self.conn.query_row("SELECT kind,title,creator_id FROM chat_groups WHERE room_id=?1 AND conversation=?2",params![room,conv],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(db_err)?;
            let mut st=self.conn.prepare("SELECT gm.member_id FROM chat_group_members gm JOIN members m ON m.id=gm.member_id AND m.room_id=gm.room_id WHERE gm.room_id=?1 AND gm.conversation=?2 ORDER BY gm.member_id").map_err(db_err)?;
            let ids=st.query_map(params![room,conv],|r|r.get::<_,String>(0)).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
            return Ok((json!({"kind":kind,"title":title,"member_count":ids.len()}),json!([kind,title,creator,ids])));
        }
        let (a,b)=conv.strip_prefix("dm:").and_then(|s|s.split_once('|')).ok_or_else(||bad("Use an exact direct conversation."))?;
        let peer=self.ensure_member(room,if a==viewer{b}else{a})?;
        Ok((json!({"kind":"dm","title":peer.name,"member_count":2,"peer_id":peer.id,"peer_role":peer.kind,"peer_app":peer.app}),json!([peer.id,peer.name,peer.kind,peer.app])))
    }
    fn deletion_preview_current(&self,room:&str,viewer:&str,row:&RawMessage,own:bool)->AResult<Value> {
        let id=row.id;let conv=&row.conversation;
        // A tombstone is positive current evidence only with current scope
        // and deletion authority. Missing/forbidden is never a receipt.
        if row.deleted_at.is_some(){return Ok(json!({"viewer_id":viewer,"conversation":conv,"id":id,"state":"deleted"}))}
        let (audience,audience_revision)=self.message_review_audience(room,viewer,conv)?;
        let mut message=self.format_message(row,Some(viewer))?;
        self.project_linked_work(room,conv,std::slice::from_mut(&mut message))?;
        // Bind reviewed source content and consequence-relevant state, not
        // rapidly changing reactions or poll vote counts (not shown in the
        // deletion preview). Existing poll definition/closure and pin state
        // are bound along with exact author, current audience and authority.
        let source=json!([row.author_id,row.author_name,row.kind,row.text,row.created_at,row.edited_at,row.pinned,row.reply_to,row.project,row.poll_json,message.get("attachment")]);
        let bound=json!(["openmoot-delete-v1",room,viewer,id,conv,own,audience_revision,source]);
        let revision=Sha256::digest(bound.to_string().as_bytes()).iter().map(|b|format!("{b:02x}")).collect::<String>();
        Ok(json!({"viewer_id":viewer,"conversation":conv,"id":id,"state":"present","revision":revision,"authority":if own{"author"}else{"moderator"},"audience":audience,"message":message}))
    }
    pub(crate) fn message_delete_preview(&self,room:&str,viewer:&str,id:i64,conv:&str)->AResult<Value> {
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let (row,own)=self.confirmed_delete_row(room,viewer,conv,id)?;
        let out=self.deletion_preview_current(room,viewer,&row,own)?;tx.commit().map_err(db_err)?;Ok(out)
    }
    pub(crate) fn message_delete_confirmed(&self,room:&str,viewer:&str,id:i64,body:&Value)->AResult<Value>{
        let o=body.as_object().filter(|o|o.len()==2&&o.contains_key("conversation")&&o.contains_key("expected_revision")).ok_or_else(||bad("Confirm the exact current deletion review."))?;
        let conv=o["conversation"].as_str().ok_or_else(||bad("Use an exact conversation."))?;
        let revision=o["expected_revision"].as_str().filter(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())).ok_or_else(||bad("Review the current message and audience first."))?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let (row,own)=self.confirmed_delete_row(room,viewer,conv,id)?;
        if row.deleted_at.is_some(){let out=json!({"viewer_id":viewer,"conversation":conv,"id":id,"state":"deleted","already":true});tx.commit().map_err(db_err)?;return Ok(out)}
        let current=self.deletion_preview_current(room,viewer,&row,own)?;
        if current["revision"].as_str()!=Some(revision){return Err(conflict("The message or audience changed. Review it again before deleting."))}
        self.tombstone_message_in_tx(&row)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"viewer_id":viewer,"conversation":conv,"id":id,"state":"deleted","already":false}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_revision_and_audience_or_exact_tombstone_not_missing() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Delete review","UTC","Owner").unwrap();
        let (guest,_)=e.add_human_guest(&r.id,&owner.id,"Writer","").unwrap();
        let msg=e.post_message(&r.id,&guest.id,&json!({"text":"Original text"})).unwrap()["id"].as_i64().unwrap();
        let snapshot=e.message_delete_preview(&r.id,&owner.id,msg,"room").unwrap();
        assert_eq!(snapshot["authority"],"moderator");assert_eq!(snapshot["audience"]["member_count"],2);
        assert!(e.message_delete_preview(&r.id,&owner.id,msg+99,"room").is_err());
        let body=|p:&Value|json!({"conversation":"room","expected_revision":p["revision"]});
        e.edit_message(&r.id,&guest.id,msg,Some(&json!("Changed"))).unwrap();
        assert_eq!(e.message_delete_confirmed(&r.id,&owner.id,msg,&body(&snapshot)).unwrap_err().status,409);
        assert!(e.get_message(msg).unwrap().unwrap().deleted_at.is_none());
        let new=e.message_delete_preview(&r.id,&owner.id,msg,"room").unwrap();
        let (other,_)=e.add_human_guest(&r.id,&owner.id,"New recipient","").unwrap();
        assert_eq!(e.message_delete_confirmed(&r.id,&owner.id,msg,&body(&new)).unwrap_err().status,409);
        assert_eq!(e.message_delete_preview(&r.id,&other.id,msg,"room").unwrap_err().status,403);
        let latest=e.message_delete_preview(&r.id,&owner.id,msg,"room").unwrap();
        let receipt=e.message_delete_confirmed(&r.id,&owner.id,msg,&body(&latest)).unwrap();assert_eq!(receipt["already"],false);
        let checked=e.message_delete_preview(&r.id,&owner.id,msg,"room").unwrap();assert_eq!(checked["state"],"deleted");assert!(checked.get("message").is_none());
        assert_eq!(e.message_delete_confirmed(&r.id,&owner.id,msg,&body(&snapshot)).unwrap()["already"],true);
        assert_eq!(e.delete_message(&r.id,&owner.id,msg).unwrap(),json!({"ok":true,"already":true,"id":msg}));
    }
}
