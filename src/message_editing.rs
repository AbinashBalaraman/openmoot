// Ordinary browser edits are exact compare-and-write operations. The native
// legacy ID/text PATCH and its clients keep their existing contract. No
// persisted revision token, receipt, draft or additional schema is needed.
use crate::engine::{bad, conflict, db_err, forbidden, not_found, require_text, AResult, Engine, RawMessage};
use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest,Sha256};

#[derive(Clone)]
enum Mode { Text, Caption { empty:String } }
impl Mode {
    fn name(&self)->&'static str {match self{Self::Text=>"text",Self::Caption{..}=>"caption"}}
    fn display<'a>(&self,text:&'a str)->&'a str {match self{Self::Caption{empty} if empty==text=>"",_=>text}}
    fn wire(&self,text:&Value)->AResult<String>{
        match self {
            Self::Text=>require_text(Some(text),"A message",1,8000),
            Self::Caption{empty}=>{
                let caption=text.as_str().ok_or_else(||bad("The caption must be text."))?.trim();
                if caption.chars().count()>8000{return Err(bad("The caption is too long (max 8000 characters)."))}
                if caption.is_empty(){return Ok(empty.clone())}
                // The ordinary renderer deliberately hides the send-time
                // placeholder, so never silently accept it as a new caption.
                if caption==empty{return Err(bad("That label represents an empty caption. Use different caption text or leave it empty."))}
                Ok(caption.to_owned())
            }
        }
    }
}
fn mode(row:&RawMessage,message:&Value)->Option<Mode>{
    if row.poll_json.is_some(){return None}
    if matches!(row.kind.as_str(),"chat"|"dm"|"message"|"reply"|"forward"){return Some(Mode::Text)}
    if row.kind=="attachment"{
        let a=message.get("attachment")?;
        let name=a["name"].as_str()?;
        if a["message_id"].as_i64()!=Some(row.id){return None}
        return Some(Mode::Caption{empty:if a.get("voice_note").is_some(){"Voice message".to_owned()}else{format!("Attachment: {name}")}})
    }
    None
}
impl Engine {
    fn edit_review_row(&self,room:&str,viewer:&str,conv:&str,id:i64)->AResult<RawMessage>{
        self.ensure_member(room,viewer)?;
        if id<=0||conv.is_empty()||conv.len()>256||self.validate_conversation(room,viewer,conv,None)?!=conv{return Err(bad("Use an exact current message and conversation."))}
        let present:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE room_id=?1 AND conversation=?2 AND id=?3)",params![room,conv,id],|r|r.get(0)).map_err(db_err)?;
        if !present{return Err(not_found("That message is no longer available."))}
        let row=self.visible_message_row(room,viewer,id)?;
        if row.author_id.as_deref()!=Some(viewer){return Err(forbidden("You can only edit your own messages."))}
        Ok(row)
    }
    fn edit_review_current(&self,room:&str,viewer:&str,row:&RawMessage)->AResult<(Value,Option<Mode>)>{
        let id=row.id;let conv=&row.conversation;
        if row.deleted_at.is_some(){return Ok((json!({"viewer_id":viewer,"conversation":conv,"id":id,"state":"deleted","editable":false}),None))}
        let (audience,audience_revision)=self.message_review_audience(room,viewer,conv)?;
        let mut message=self.format_message(row,Some(viewer))?;
        self.project_linked_work(room,conv,std::slice::from_mut(&mut message))?;
        let kind=mode(row,&message);
        let posting=match self.require_group_post(room,viewer,conv){Ok(())=>true,Err(e) if e.status==403=>false,Err(e)=>return Err(e)};
        let reason=if !posting{Some("This conversation is read-only for you.")}else if kind.is_none(){Some(if row.poll_json.is_some(){"The poll question, choices and existing votes cannot be edited."}else{"This message type cannot be edited here."})}else{None};
        let mut out=json!({"viewer_id":viewer,"conversation":conv,"id":id,"state":"present","editable":reason.is_none(),"audience":audience,"message":message});
        if let Some(k)=&kind{out["mode"]=json!(k.name());out["edit_text"]=json!(k.display(&row.text));}
        if let Some(reason)=reason {out["reason"]=json!(reason);return Ok((out,None))}
        // Current source content, edit revision, own author, exact current
        // audience and relevant metadata are bound. Reaction counts are not.
        let source=json!([row.author_id,row.author_name,row.kind,row.text,row.created_at,row.edited_at,row.pinned,row.reply_to,row.project,message.get("attachment")]);
        let bound=json!(["openmoot-edit-v1",room,viewer,id,conv,audience_revision,source]);
        let revision=Sha256::digest(bound.to_string().as_bytes()).iter().map(|b|format!("{b:02x}")).collect::<String>();
        out["revision"]=json!(revision);Ok((out,kind))
    }
    pub(crate) fn message_edit_preview(&self,room:&str,viewer:&str,id:i64,conv:&str)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let row=self.edit_review_row(room,viewer,conv,id)?;let (out,_)=self.edit_review_current(room,viewer,&row)?;tx.commit().map_err(db_err)?;Ok(out)
    }
    pub(crate) fn message_edit_confirmed(&self,room:&str,viewer:&str,id:i64,body:&Value)->AResult<Value>{
        let o=body.as_object().filter(|o|o.len()==3&&o.contains_key("conversation")&&o.contains_key("expected_revision")&&o.contains_key("text")).ok_or_else(||bad("Confirm the exact current edit and replacement text."))?;
        let conv=o["conversation"].as_str().ok_or_else(||bad("Use an exact conversation."))?;
        let expected=o["expected_revision"].as_str().filter(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())).ok_or_else(||bad("Review the current message before saving."))?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let row=self.edit_review_row(room,viewer,conv,id)?;
        if row.deleted_at.is_some(){return Err(not_found("That message was deleted."))}
        let (mut current,kind)=self.edit_review_current(room,viewer,&row)?;
        let kind=kind.ok_or_else(||forbidden(current["reason"].as_str().unwrap_or("This message cannot be edited.")))?;
        if current["revision"].as_str()!=Some(expected){return Err(conflict("The message or audience changed. Review the current version before saving."))}
        let text=kind.wire(&o["text"])?;
        if text==row.text {current["changed"]=json!(false);tx.commit().map_err(db_err)?;return Ok(current)}
        // Same existing text/edited_at semantics, with no change to file bytes,
        // metadata, send receipt, reply, project, pin, poll or other messages.
        tx.execute("UPDATE messages SET text=?1,edited_at=?2 WHERE id=?3",params![text,self.now_iso(),id]).map_err(db_err)?;
        let new=self.edit_review_row(room,viewer,conv,id)?;let (mut out,_)=self.edit_review_current(room,viewer,&new)?;out["changed"]=json!(true);
        tx.commit().map_err(db_err)?;Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_unicode_edit_is_exact_and_old_revision_never_overwrites_new_text() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,own)=e.create_room(None,"Edit review","UTC","Owner").unwrap();
        let (guest,_)=e.add_human_guest(&r.id,&own.id,"Writer","").unwrap();
        let id=e.post_message(&r.id,&own.id,&json!({"text":"Original"})).unwrap()["id"].as_i64().unwrap();
        assert_eq!(e.message_edit_preview(&r.id,&guest.id,id,"room").unwrap_err().status,403);
        let p=e.message_edit_preview(&r.id,&own.id,id,"room").unwrap();
        let desired=format!("\u{feff}{}終","தமிழ் العربية 🪴𐐷".chars().cycle().take(7998).collect::<String>());
        assert_eq!(desired.chars().count(),8000);
        let body=|p:&Value,t:&str|json!({"conversation":"room","expected_revision":p["revision"],"text":t});
        assert_eq!(e.message_edit_confirmed(&r.id,&own.id,id,&body(&p,&format!("{desired}X"))).unwrap_err().status,400);
        assert_eq!(e.get_message(id).unwrap().unwrap().text,"Original");
        let saved=e.message_edit_confirmed(&r.id,&own.id,id,&body(&p,&format!("\u{85} {desired}\u{a0}\n"))).unwrap();
        assert_eq!(saved["changed"],true);assert_eq!(saved["edit_text"],desired);
        assert_eq!(e.get_message(id).unwrap().unwrap().text,desired);
        assert_eq!(e.message_edit_confirmed(&r.id,&own.id,id,&body(&p,"Stale replacement")).unwrap_err().status,409);
        let same=e.message_edit_confirmed(&r.id,&own.id,id,&body(&saved,&desired)).unwrap();assert_eq!(same["changed"],false);assert_eq!(same["revision"],saved["revision"]);
        e.add_human_guest(&r.id,&own.id,"New recipient","").unwrap();
        assert_eq!(e.message_edit_confirmed(&r.id,&own.id,id,&body(&saved,"Changed audience")).unwrap_err().status,409);
        assert_eq!(e.get_message(id).unwrap().unwrap().text,desired);
    }
}
