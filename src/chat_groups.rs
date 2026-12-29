// Membership-scoped conversations in the ordinary stock workspace. Existing
// room chat and canonical DMs retain their exact public contracts.
use crate::engine::{bad,conflict,db_err,forbidden,not_found,random_hex,require_text,AResult,Engine};
use rusqlite::{params,Connection,OptionalExtension,Transaction,TransactionBehavior};
use serde_json::{json,Value};
use std::collections::BTreeSet;

// Separate, lazy additive schema: stock databases without groups retain their
// earlier physical inventory. The staged encrypted profile is not silently
// upgraded, and its exact-inventory exporter refuses unqualified group tables.
pub(crate) const GROUP_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS chat_groups (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  conversation TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('group','channel')),
  title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND 80),
  creator_id TEXT REFERENCES members(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY(room_id,conversation)
);
CREATE TABLE IF NOT EXISTS chat_group_members (
  room_id TEXT NOT NULL,
  conversation TEXT NOT NULL,
  member_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  PRIMARY KEY(room_id,conversation,member_id),
  FOREIGN KEY(room_id,conversation) REFERENCES chat_groups(room_id,conversation) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_chat_group_member ON chat_group_members(room_id,member_id,conversation);
"#;
const MAX_MEMBERS:usize=100;
const MAX_GROUPS:usize=200;

pub(crate) fn is_group(conversation:&str)->bool {
    conversation.starts_with("group:") || conversation.starts_with("channel:")
}
pub(crate) fn schema_available(db:&Connection)->rusqlite::Result<bool> {
    let n:i64=db.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN ('chat_groups','chat_group_members','idx_chat_group_member')",[],|r|r.get(0))?;
    match n {0=>Ok(false),3=>Ok(true),_=>Err(rusqlite::Error::InvalidQuery)}
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<bool>{
    if !schema_available(db)? {return Ok(false)}
    let ref_db=Connection::open_in_memory()?;
    ref_db.execute_batch(GROUP_SCHEMA)?;
    let q="SELECT type,sql FROM sqlite_schema WHERE name=?1";
    for name in ["chat_groups","chat_group_members","idx_chat_group_member"] {
        let expected:(String,String)=ref_db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let actual:(String,String)=db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if expected!=actual {return Err(rusqlite::Error::InvalidQuery)}
    }
    Ok(true)
}

#[derive(Debug)]
struct Group {
    id:String, kind:String, title:String, creator:Option<String>, created_at:String,
}
impl Group {
    fn load(db:&Connection,room:&str,viewer:&str,id:&str)->AResult<Self>{
        if !is_group(id) || !schema_available(db).map_err(db_err)? {
            return Err(not_found("No visible group or channel."));
        }
        db.query_row("SELECT g.conversation,g.kind,g.title,g.creator_id,g.created_at
            FROM chat_groups g JOIN chat_group_members gm
              ON gm.room_id=g.room_id AND gm.conversation=g.conversation AND gm.member_id=?2
            JOIN members m ON m.room_id=g.room_id AND m.id=gm.member_id
            WHERE g.room_id=?1 AND g.conversation=?3", params![room,viewer,id],|r|Ok(Self{
                id:r.get(0)?,kind:r.get(1)?,title:r.get(2)?,creator:r.get(3)?,created_at:r.get(4)?
            })).optional().map_err(db_err)?.ok_or_else(||not_found("No visible group or channel."))
    }
    fn manages(&self,viewer:&str)->bool {self.creator.as_deref()==Some(viewer)}
    fn can_post(&self,viewer:&str)->bool {
        self.creator.is_some() && (self.kind=="group" || self.manages(viewer))
    }
    fn require_manager(&self,viewer:&str)->AResult<()> {
        if !self.manages(viewer){return Err(forbidden("Only the group or channel creator can manage it."))}
        Ok(())
    }
}

fn requested_ids(body:&Value,required:bool)->AResult<BTreeSet<String>> {
    let Some(v)=body.get("member_ids") else {return if required {Err(bad("Choose contact IDs."))}else{Ok(BTreeSet::new())}};
    let ids=v.as_array().ok_or_else(||bad("member_ids must be an array of contact IDs."))?;
    if ids.len()>MAX_MEMBERS{return Err(bad("At most 100 member IDs are allowed."))}
    let mut out=BTreeSet::new();
    for v in ids {
        let id=v.as_str().filter(|s|!s.is_empty() && s.len()<=80)
            .ok_or_else(||bad("Use exact contact IDs."))?;
        out.insert(id.to_owned());
    }
    Ok(out)
}
fn current_groups(db:&Connection,room:&str,member:&str)->AResult<usize>{
    db.query_row("SELECT count(*) FROM chat_group_members WHERE room_id=?1 AND member_id=?2",params![room,member],|r|r.get(0)).map_err(db_err)
}

impl Engine {
    pub(crate) fn group_visible(&self,room:&str,viewer:&str,id:&str)->AResult<()> {
        Group::load(&self.conn,room,viewer,id).map(|_|())
    }
    pub(crate) fn require_group_post(&self,room:&str,viewer:&str,id:&str)->AResult<()> {
        if is_group(id) && !Group::load(&self.conn,room,viewer,id)?.can_post(viewer) {
            return Err(forbidden("This group or channel is read-only for you."));
        }
        Ok(())
    }
    pub(crate) fn group_manager(&self,room:&str,viewer:&str,id:&str)->AResult<bool> {
        Ok(Group::load(&self.conn,room,viewer,id)?.manages(viewer))
    }
    pub fn chat_contacts(&self,room:&str,viewer:&str)->AResult<Value>{
        self.ensure_member(room,viewer)?;
        let contacts=self.list_members(room)?.into_iter().filter(|m|m.id!=viewer).map(|m|{
            let id=if m.id.as_str()<viewer {format!("dm:{}|{}",m.id,viewer)}else{format!("dm:{}|{}",viewer,m.id)};
            json!({"id":m.id,"name":m.name,"role":m.kind,"conversation":id})
        }).collect::<Vec<_>>();
        Ok(json!({"contacts":contacts}))
    }
    fn group_info(&self,room:&str,viewer:&str,g:Group)->AResult<Value> {
        let members:Vec<Value>={
            let mut st=self.conn.prepare("SELECT m.id,m.name,CASE WHEN hg.member_id IS NULL THEN m.kind ELSE 'guest' END
                FROM chat_group_members gm JOIN members m ON m.id=gm.member_id AND m.room_id=gm.room_id
                LEFT JOIN human_guests hg ON hg.member_id=m.id
                WHERE gm.room_id=?1 AND gm.conversation=?2 ORDER BY m.name COLLATE NOCASE,m.id").map_err(db_err)?;
            let rows=st.query_map(params![room,g.id],|r|Ok(json!({"id":r.get::<_,String>(0)?,
                "name":r.get::<_,String>(1)?,"role":r.get::<_,String>(2)?}))).map_err(db_err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(db_err)?
        };
        let member_ids:Vec<&Value>=members.iter().map(|m|&m["id"]).collect();
        let last=self.conn.query_row("SELECT id,author_id,substr(text,1,120),created_at FROM messages
            WHERE room_id=?1 AND conversation=?2 AND deleted_at IS NULL ORDER BY id DESC LIMIT 1",
            params![room,g.id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"author_id":r.get::<_,Option<String>>(1)?,
                "preview":r.get::<_,String>(2)?,"created_at":r.get::<_,String>(3)?}))).optional().map_err(db_err)?;
        let (unread,first)=self.unread_for(room,viewer,&g.id)?;
        Ok(json!({"id":g.id,"kind":g.kind,"title":g.title,"created_at":g.created_at,"creator_id":g.creator,
            "can_post":g.can_post(viewer),"can_manage":g.manages(viewer),"archived":g.creator.is_none(),
            "members":members,"member_ids":member_ids,"last_message":last,"unread":unread,"first_unread_id":first}))
    }
    pub fn chat_groups(&self,room:&str,viewer:&str)->AResult<Value>{
        self.ensure_member(room,viewer)?;
        if !schema_available(&self.conn).map_err(db_err)? {return Ok(json!({"groups":[]}))}
        let ids:Vec<String>={
            let mut st=self.conn.prepare("SELECT conversation FROM chat_group_members WHERE room_id=?1 AND member_id=?2 ORDER BY conversation").map_err(db_err)?;
            let rows=st.query_map(params![room,viewer],|r|r.get(0)).map_err(db_err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(db_err)?
        };
        let mut groups:Vec<Value>=ids.into_iter().map(|id|{
            self.group_info(room,viewer,Group::load(&self.conn,room,viewer,&id)?)
        }).collect::<AResult<_>>()?;
        groups.sort_by(|a,b|b["last_message"]["id"].as_i64().unwrap_or(0).cmp(&a["last_message"]["id"].as_i64().unwrap_or(0))
            .then_with(||b["created_at"].as_str().cmp(&a["created_at"].as_str())).then_with(||a["id"].as_str().cmp(&b["id"].as_str())));
        Ok(json!({"groups":groups}))
    }
    pub fn chat_group(&self,room:&str,viewer:&str,id:&str)->AResult<Value>{
        self.ensure_member(room,viewer)?;
        Ok(json!({"group":self.group_info(room,viewer,Group::load(&self.conn,room,viewer,id)?)?}))
    }
    pub fn create_chat_group(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{
        self.ensure_member(room,viewer)?;
        let kind=body["kind"].as_str().filter(|s|["group","channel"].contains(s)).ok_or_else(||bad("Choose group or channel."))?;
        let title=require_text(body.get("title"),"A title",1,80)?;
        if title.chars().any(char::is_control) {return Err(bad("A title cannot include control characters."))}
        let mut ids=requested_ids(body,false)?;
        ids.insert(viewer.to_owned());
        if ids.len()>MAX_MEMBERS {return Err(bad("A group or channel can have at most 100 members."))}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        if !verify_schema(&tx).map_err(db_err)? {
            #[cfg(feature="sqlite-sqlcipher")]
            return Err(conflict("Group chat requires a qualified stock workspace profile."));
            #[cfg(not(feature="sqlite-sqlcipher"))]
            tx.execute_batch(GROUP_SCHEMA).map_err(db_err)?;
        }
        for id in &ids {
            self.ensure_member(room,id)?;
            if current_groups(&tx,room,id)? >=MAX_GROUPS {return Err(conflict("A contact has reached the 200-group limit."))}
        }
        let group=format!("{kind}:{}",random_hex(12));
        tx.execute("INSERT INTO chat_groups(room_id,conversation,kind,title,creator_id,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![room,group,kind,title,viewer,self.now_iso()]).map_err(db_err)?;
        for id in ids {
            tx.execute("INSERT INTO chat_group_members(room_id,conversation,member_id) VALUES(?1,?2,?3)",params![room,group,id]).map_err(db_err)?;
        }
        let out=self.chat_group(room,viewer,&group)?;
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
    /// Compare and update only the existing stock title. The current creator
    /// is the sole writer; a room owner is not an implicit group manager.
    pub fn rename_chat_group(&self,room:&str,viewer:&str,id:&str,body:&Value)->AResult<Value>{
        let fields=body.as_object().ok_or_else(||bad("Supply the current and new name."))?;
        if fields.len()!=2||fields.keys().any(|k|!matches!(k.as_str(),"expected_title"|"title")){
            return Err(bad("Supply only expected_title and title."));
        }
        let expected=body["expected_title"].as_str().filter(|s|!s.is_empty()&&s.chars().count()<=80)
            .ok_or_else(||bad("Supply the exact current name."))?;
        let title=require_text(body.get("title"),"A title",1,80)?;
        if title.chars().any(char::is_control){return Err(bad("A title cannot include control characters."));}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.ensure_member(room,viewer)?;
        let g=Group::load(&tx,room,viewer,id)?;
        g.require_manager(viewer)?;
        if g.title!=expected{return Err(conflict("The name has changed. Check the current name."));}
        if title!=g.title {
            let changed=tx.execute("UPDATE chat_groups SET title=?1 WHERE room_id=?2 AND conversation=?3 AND creator_id=?4 AND title=?5",
                params![title,room,id,viewer,expected]).map_err(db_err)?;
            if changed!=1{return Err(conflict("The name has changed. Check the current name."));}
        }
        let result=self.chat_group(room,viewer,id)?;
        tx.commit().map_err(db_err)?;
        Ok(result)
    }
    pub fn add_chat_group_members(&self,room:&str,viewer:&str,id:&str,body:&Value)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.ensure_member(room,viewer)?;
        let g=Group::load(&tx,room,viewer,id)?;
        g.require_manager(viewer)?;
        let ids=requested_ids(body,true)?;
        let existing:BTreeSet<String>={
            let mut st=tx.prepare("SELECT member_id FROM chat_group_members WHERE room_id=?1 AND conversation=?2").map_err(db_err)?;
            let rows=st.query_map(params![room,id],|r|r.get(0)).map_err(db_err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(db_err)?
        };
        if existing.union(&ids).count()>MAX_MEMBERS{return Err(conflict("A group or channel can have at most 100 members."))}
        for target in ids.difference(&existing) {
            self.ensure_member(room,target)?;
            if current_groups(&tx,room,target)? >=MAX_GROUPS {return Err(conflict("A contact has reached the 200-group limit."))}
            // A newly invited member gets full retained history; the caller must
            // disclose that audience change explicitly before submitting.
            tx.execute("INSERT INTO chat_group_members(room_id,conversation,member_id) VALUES(?1,?2,?3)",params![room,id,target]).map_err(db_err)?;
        }
        let out=self.chat_group(room,viewer,id)?;
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
    pub fn remove_chat_group_member(&self,room:&str,viewer:&str,id:&str,target:&str)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.ensure_member(room,viewer)?;
        let g=Group::load(&tx,room,viewer,id)?;
        if viewer!=target {g.require_manager(viewer)?}
        if g.creator.as_deref()==Some(target){return Err(conflict("The creator cannot leave their own group or channel."))}
        let count=tx.execute("DELETE FROM chat_group_members WHERE room_id=?1 AND conversation=?2 AND member_id=?3",params![room,id,target]).map_err(db_err)?;
        if count==0{return Err(not_found("No group member with that ID."))}
        let out=if viewer==target {json!({"left":true,"id":id})}else{self.chat_group(room,viewer,id)?};
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp;
    #[test]
    fn private_chat_groups_authorized_history_actions_and_revocation() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Test workspace","UTC","Owner").unwrap();
        let agent=e.add_member(&r.id,"Maker","agent","","","",None).unwrap();
        let peer=e.add_member(&r.id,"Reader","agent","","","",None).unwrap();
        let (guest,_)=e.add_human_guest(&r.id,&owner.id,"Guest","").unwrap();
        let (outside,outsider)=e.create_room(None,"Other","UTC","Outside").unwrap();
        let contacts=e.chat_contacts(&r.id,&agent.id).unwrap();
        assert_eq!(contacts["contacts"].as_array().unwrap().len(),3);
        assert!(!contacts.to_string().contains("api_key"));
        assert!(!contacts.to_string().contains(&outsider.id));
        assert!(!schema_available(&e.conn).unwrap());
        let rejected=e.create_chat_group(&r.id,&agent.id,&json!({"kind":"group","title":"Bad invite","member_ids":[outsider.id,peer.id]}));
        assert!(rejected.is_err());
        assert!(!schema_available(&e.conn).unwrap()); // including rolled-back schema install
        let group=e.create_chat_group(&r.id,&agent.id,&json!({"kind":"group","title":"Private review","member_ids":[guest.id,peer.id,peer.id]})).unwrap()["group"].clone();
        let conv=group["id"].as_str().unwrap();
        assert!(conv.starts_with("group:"));
        assert_eq!(group["member_ids"].as_array().unwrap().len(),3);
        assert!(verify_schema(&e.conn).unwrap());
        assert_eq!(e.chat_groups(&r.id,&owner.id).unwrap()["groups"],json!([]));
        assert_eq!(e.chat_group(&r.id,&peer.id,conv).unwrap()["group"]["can_post"],true);
        assert_eq!(e.chat_group(&r.id,&peer.id,conv).unwrap()["group"]["can_manage"],false);
        assert!(e.chat_group(&r.id,&owner.id,conv).is_err());
        assert!(e.chat_group(&outside.id,&outsider.id,conv).is_err());
        assert!(e.add_chat_group_members(&r.id,&peer.id,conv,&json!({"member_ids":[owner.id]})).is_err());
        let room_msg=e.post_message(&r.id,&owner.id,&json!({"text":"Public status"})).unwrap()["id"].as_i64().unwrap();
        let first=e.post_message(&r.id,&agent.id,&json!({"conversation":conv,"text":"Scoped marker 10%_"})).unwrap();
        let id=first["id"].as_i64().unwrap();
        let reply=e.post_message(&r.id,&guest.id,&json!({"conversation":conv,"text":"Scoped marker reply","reply_to":id})).unwrap()["id"].as_i64().unwrap();
        assert!(e.post_message(&r.id,&guest.id,&json!({"conversation":conv,"text":"Bad parent","reply_to":room_msg})).is_err());
        assert!(e.post_message(&r.id,&agent.id,&json!({"text":"Bad public reply","reply_to":id})).is_err());
        assert!(e.post_message(&r.id,&owner.id,&json!({"conversation":conv,"text":"No private membership"})).is_err());
        assert!(e.post_message(&r.id,&agent.id,&json!({"conversation":conv,"to":guest.id,"text":"Ambiguous"})).is_err());
        let poll=e.post_message(&r.id,&guest.id,&json!({"conversation":conv,"poll":{"question":"Private poll?","options":["Yes","No"]}})).unwrap()["id"].as_i64().unwrap();
        let voted=e.vote(&r.id,&peer.id,poll,1).unwrap();
        assert_eq!(voted["poll"]["my_vote"],1);
        assert!(e.vote(&r.id,&owner.id,poll,0).is_err());
        assert!(e.react(&r.id,&owner.id,id,"👍").is_err());
        assert!(e.pin_message(&r.id,&guest.id,id,true).is_err());
        assert!(e.pin_message(&r.id,&agent.id,id,true).is_ok());
        assert!(e.react(&r.id,&peer.id,id,"👍").is_ok());
        assert!(e.edit_message(&r.id,&peer.id,id,Some(&json!("Not mine"))).is_err());
        assert!(e.delete_message(&r.id,&peer.id,id).is_err());
        assert!(e.edit_message(&r.id,&agent.id,id,Some(&json!("Scoped marker updated 10%_"))).is_ok());
        assert_eq!(e.history(&r.id,&guest.id,conv,10,None,None,Some(id),false,None).unwrap()["messages"].as_array().unwrap().len(),3);
        assert_eq!(e.search_messages(&r.id,&guest.id,"Scoped marker",conv,1,None).unwrap()["next_before"],reply);
        assert_eq!(e.search_messages(&r.id,&guest.id,"10%_",conv,20,None).unwrap()["messages"][0]["id"],id);
        let ids=|who:&str| e.wait_messages(&r.id,who,0).unwrap().into_iter().map(|m|m["id"].as_i64().unwrap()).collect::<Vec<_>>();
        assert!(ids(&peer.id).contains(&id) && ids(&peer.id).contains(&poll));
        assert!(!ids(&owner.id).contains(&id));
        assert!(e.get_briefing(&r.id,&agent.id,Some(0)).unwrap()["addressed"].as_array().unwrap().iter().any(|m|m["id"]==reply));
        assert!(e.acknowledge(&r.id,&guest.id,conv,id).is_ok());
        assert!(e.acknowledge(&r.id,&owner.id,conv,id).is_err());
        let denied=|who:&str|{
            assert!(e.visible_message_row(&r.id,who,id).is_err());
            assert!(e.history(&r.id,who,conv,20,None,None,None,false,None).is_err());
            assert!(e.search_messages(&r.id,who,"Scoped",conv,20,None).is_err());
            assert!(e.forward_message(&r.id,who,id,"room").is_err());
            assert!(!ids(who).contains(&id));
            assert!(!e.conversations(&r.id,who,20,None).unwrap()["groups"].to_string().contains(conv));
            assert!(!e.get_state(&r.id,who,e.now()).unwrap().to_string().contains("Scoped marker"));
        };
        denied(&owner.id);
        let obs=e.issue_observer_access(&r.id,&owner.id,&json!({"label":"Observer"})).unwrap();
        assert!(!e.observer_snapshot(&r.code,obs["observer_key"].as_str().unwrap()).unwrap().to_string().contains("Scoped marker"));
        assert!(e.create_task(&r.id,&owner.id,&json!({"title":"Unsafe source","source_chat_message_id":id})).is_err());
        let got=mcp::call_tool(&e,&r,&peer,"search_messages",&json!({"q":"Scoped","conversation":conv}));
        assert_eq!(got["structuredContent"]["messages"].as_array().unwrap().len(),2);
        let bad=mcp::call_tool(&e,&r,&owner,"read",&json!({"conversation":conv}));
        assert_eq!(bad["isError"],true);
        e.remove_chat_group_member(&r.id,&agent.id,conv,&peer.id).unwrap();
        denied(&peer.id);
        assert!(e.vote(&r.id,&peer.id,poll,0).is_err());
        assert!(e.react(&r.id,&peer.id,id,"👍").is_err());
        assert!(e.add_chat_group_members(&r.id,&agent.id,conv,&json!({"member_ids":[owner.id]})).is_ok());
        assert!(ids(&owner.id).contains(&id)); // intentional full-history grant
        assert!(e.delete_message(&r.id,&owner.id,id).is_err()); // room owner is not group admin
        e.remove_chat_group_member(&r.id,&guest.id,conv,&guest.id).unwrap();
        denied(&guest.id);
        assert!(e.remove_chat_group_member(&r.id,&agent.id,conv,&agent.id).is_err());
        assert!(e.delete_message(&r.id,&agent.id,poll).is_ok());
    }

    #[test]
    fn channel_subscribers_read_react_vote_but_cannot_publish_and_creator_removal_archives() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Channel workspace","UTC","Owner").unwrap();
        let maker=e.add_member(&r.id,"Publisher","agent","","","",None).unwrap();
        let (guest,_)=e.add_human_guest(&r.id,&owner.id,"Subscriber","").unwrap();
        let channel=e.create_chat_group(&r.id,&maker.id,&json!({"kind":"channel","title":"Updates","member_ids":[guest.id]})).unwrap()["group"].clone();
        let id=channel["id"].as_str().unwrap();
        assert_eq!(e.chat_group(&r.id,&guest.id,id).unwrap()["group"]["can_post"],false);
        let make=e.post_message(&r.id,&maker.id,&json!({"conversation":id,"text":"Announcement","client_message_id":"abc"})).unwrap()["id"].as_i64().unwrap();
        let retry=e.post_message(&r.id,&maker.id,&json!({"conversation":id,"text":"Announcement","client_message_id":"abc"})).unwrap();
        assert_eq!(retry["id"],make);
        assert!(e.post_message(&r.id,&guest.id,&json!({"conversation":id,"text":"Unauthorized publish","reply_to":make})).is_err());
        assert!(e.react(&r.id,&guest.id,make,"👍").is_ok());
        assert!(e.visible_message_row(&r.id,&owner.id,make).is_err());
        assert_eq!(e.history(&r.id,&guest.id,id,20,None,None,None,false,None).unwrap()["messages"][0]["id"],make);
        e.remove_member(&r.id,&owner.id,&maker.id).unwrap();
        let archived=e.chat_group(&r.id,&guest.id,id).unwrap()["group"].clone();
        assert_eq!(archived["archived"],true);
        assert_eq!(archived["can_post"],false);
        assert_eq!(archived["member_ids"],json!([guest.id]));
        assert!(e.post_message(&r.id,&guest.id,&json!({"conversation":id,"text":"Archived!"})).is_err());
        assert!(e.add_chat_group_members(&r.id,&guest.id,id,&json!({"member_ids":[owner.id]})).is_err());
        assert_eq!(e.history(&r.id,&guest.id,id,20,None,None,None,false,None).unwrap()["messages"][0]["id"],make);
        assert!(e.remove_chat_group_member(&r.id,&guest.id,id,&guest.id).is_ok());
        assert!(e.chat_group(&r.id,&guest.id,id).is_err());
    }
}
