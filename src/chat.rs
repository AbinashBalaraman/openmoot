// Chat projections are viewer-specific. Never use read positions as transport cursors.
use crate::engine::{bad, conflict, db_err, not_found, AResult, Engine};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use siphasher::sip128::SipHasher24;

pub(crate) const CHAT_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS conversation_reads (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  member_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  conversation TEXT NOT NULL,
  through_id INTEGER NOT NULL CHECK(through_id > 0),
  PRIMARY KEY(room_id,member_id,conversation)
);
CREATE TABLE IF NOT EXISTS conversation_history_boundary (
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  message_id INTEGER NOT NULL CHECK(message_id>=0)
);
CREATE TABLE IF NOT EXISTS chat_send_receipts (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  member_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  conversation TEXT NOT NULL,
  client_id TEXT NOT NULL,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  salt BLOB NOT NULL CHECK(length(salt)=16),
  body_tag BLOB NOT NULL CHECK(length(body_tag)=16),
  PRIMARY KEY(room_id,member_id,conversation,client_id)
);
"#;

/// Run inside the caller's stock/keyed migration transaction. The legacy mixed
/// cursor is not evidence of reading any particular thread. Count new messages
/// from the cut without representing earlier history as read.
pub(crate) fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(CHAT_SCHEMA)?;
    conn.execute("INSERT OR IGNORE INTO conversation_history_boundary(singleton,message_id)
                  SELECT 1,coalesce(max(id),0) FROM messages", [])?;
    Ok(())
}

pub(crate) fn client_id(body: &Value) -> AResult<Option<&str>> {
    match body.get("client_message_id") {
        None => Ok(None),
        Some(Value::String(s)) if !s.is_empty() && s.len()<=128 &&
            s.bytes().all(|c|c.is_ascii_alphanumeric() || matches!(c,b'_'|b'-'|b'.'|b':')) => Ok(Some(s)),
        _ => Err(bad("client_message_id must be 1–128 ASCII letters, digits, or . _ - :.")),
    }
}

// A compact comparison tag, not an authentication credential. v1: SipHash-2-4
// 128, independently salted per receipt; the table never stores another copy
// of a private message body. Use only with the fully scoped immutable receipt.
fn tag(salt: &[u8;16], normalized: &[u8]) -> [u8;16] {
    SipHasher24::new_with_key(salt).hash(normalized).as_bytes()
}

pub(crate) fn replay(db: &Connection, room: &str, viewer: &str, conv: &str, id: &str, body: &[u8]) -> AResult<Option<i64>> {
    let row:Option<(i64,[u8;16],[u8;16])> = db.query_row(
        "SELECT message_id,salt,body_tag FROM chat_send_receipts
         WHERE room_id=?1 AND member_id=?2 AND conversation=?3 AND client_id=?4",
        params![room,viewer,conv,id], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .optional().map_err(db_err)?;
    match row {
        Some((mid,salt,old)) if tag(&salt,body)==old => Ok(Some(mid)),
        Some(_) => Err(conflict("This client_message_id was already used for a different message.")),
        None => Ok(None)
    }
}
pub(crate) fn record(db:&Connection, room:&str, viewer:&str, conv:&str, id:&str, mid:i64, body:&[u8]) -> AResult<()> {
    let salt:[u8;16]=rand::random();
    db.execute("INSERT INTO chat_send_receipts(room_id,member_id,conversation,client_id,message_id,salt,body_tag)
                VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![room,viewer,conv,id,mid,salt,tag(&salt,body)]).map_err(db_err)?;
    Ok(())
}

const PEERS: &str = "WITH peers AS (
    SELECT m.id AS peer_id,m.name,CASE WHEN hg.member_id IS NULL THEN m.kind ELSE 'guest' END AS role,
    CASE WHEN m.id<?2 THEN 'dm:'||m.id||'|'||?2 ELSE 'dm:'||?2||'|'||m.id END AS conv
    FROM members m LEFT JOIN human_guests hg ON hg.member_id=m.id
    WHERE m.room_id=?1 AND m.id<>?2
)";
// The subqueries over unread history use idx_messages_conv(room_id,conversation,id).
// Only the page of conversations selected by keyset is expanded into summaries.
const PAGE: &str = ", ranked AS MATERIALIZED (
    SELECT peers.*, (SELECT max(id) FROM messages WHERE room_id=?1 AND conversation=peers.conv AND deleted_at IS NULL) AS latest
    FROM peers
), page AS MATERIALIZED (
    SELECT * FROM ranked WHERE latest IS NOT NULL
    AND (?3 IS NULL OR latest<?3 OR (latest=?3 AND conv>?4))
    ORDER BY latest DESC,conv ASC LIMIT ?5
), visible AS MATERIALIZED (
    SELECT p.*,max(coalesce(cr.through_id,0),(SELECT message_id FROM conversation_history_boundary WHERE singleton=1)) AS floor
    FROM page p LEFT JOIN conversation_reads cr ON cr.room_id=?1 AND cr.member_id=?2 AND cr.conversation=p.conv
) SELECT p.conv,p.peer_id,p.name,p.role,msg.id,msg.author_id,substr(msg.text,1,120),msg.created_at,
    (SELECT count(*) FROM messages u WHERE u.room_id=?1 AND u.conversation=p.conv AND u.id>p.floor AND u.deleted_at IS NULL AND u.author_id IS NOT ?2),
    (SELECT min(u.id) FROM messages u WHERE u.room_id=?1 AND u.conversation=p.conv AND u.id>p.floor AND u.deleted_at IS NULL AND u.author_id IS NOT ?2)
  FROM visible p JOIN messages msg ON msg.id=p.latest
  ORDER BY msg.id DESC,p.conv ASC";

fn parse_cursor(cursor: &str)->AResult<(i64,&str)> {
    let (n,c)=cursor.strip_prefix("v1:").and_then(|s|s.split_once(':'))
        .ok_or_else(||bad("Invalid conversation cursor."))?;
    let n=n.parse::<i64>().ok().filter(|n|*n>0).ok_or_else(||bad("Invalid conversation cursor."))?;
    if !c.starts_with("dm:") || c.len()>256 {return Err(bad("Invalid conversation cursor."));}
    Ok((n,c))
}

impl Engine {
    pub(crate) fn unread_for(&self, room:&str, viewer:&str, conv:&str) -> AResult<(i64,Option<i64>)> {
        self.conn.query_row("SELECT count(*),min(id) FROM messages WHERE room_id=?1 AND conversation=?3
            AND deleted_at IS NULL AND author_id IS NOT ?2 AND id>max(
                coalesce((SELECT through_id FROM conversation_reads WHERE room_id=?1 AND member_id=?2 AND conversation=?3),0),
                (SELECT message_id FROM conversation_history_boundary WHERE singleton=1))", params![room,viewer,conv],
            |r|Ok((r.get(0)?,r.get(1)?))).map_err(db_err)
    }
    pub fn conversations(&self,room:&str,viewer:&str,limit:i64,cursor:Option<&str>)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        self.ensure_member(room,viewer)?;
        let limit=limit.clamp(1,100);
        let bound=cursor.map(parse_cursor).transpose()?;
        let mut items:Vec<Value>={
            let mut st=tx.prepare(&format!("{PEERS}{PAGE}")).map_err(db_err)?;
            let rows=st.query_map(params![room,viewer,bound.map(|x|x.0),bound.map(|x|x.1),limit+1],|r|{
                Ok(json!({"id":r.get::<_,String>(0)?,"kind":"dm",
                "peer":{"id":r.get::<_,String>(1)?,"name":r.get::<_,String>(2)?,"role":r.get::<_,String>(3)?},
                "last_message":{"id":r.get::<_,i64>(4)?,"author_id":r.get::<_,Option<String>>(5)?,
                    "preview":r.get::<_,String>(6)?,"created_at":r.get::<_,String>(7)?},
                "unread":r.get::<_,i64>(8)?,"first_unread_id":r.get::<_,Option<i64>>(9)?}))
            }).map_err(db_err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(db_err)?
        };
        let next=if items.len()>limit as usize {
            items.pop();
            items.last().map(|i|format!("v1:{}:{}",i["last_message"]["id"],i["id"].as_str().unwrap_or("")))
        } else {None};
        let room_summary=if cursor.is_none(){
            let title:String=tx.query_row("SELECT name FROM rooms WHERE id=?1",[room],|r|r.get(0)).map_err(db_err)?;
            let last=tx.query_row("SELECT id,author_id,substr(text,1,120),created_at FROM messages WHERE room_id=?1
                AND conversation='room' AND deleted_at IS NULL ORDER BY id DESC LIMIT 1",[room],|r|Ok(json!({
                "id":r.get::<_,i64>(0)?,"author_id":r.get::<_,Option<String>>(1)?,
                "preview":r.get::<_,String>(2)?,"created_at":r.get::<_,String>(3)?}))).optional().map_err(db_err)?;
            let (unread,first)=self.unread_for(room,viewer,"room")?;
            Some(json!({"id":"room","kind":"room","title":title,"last_message":last,"unread":unread,"first_unread_id":first}))
        }else{None};
        let message_after:i64=tx.query_row(&format!("{PEERS}, allowed(conv) AS (SELECT 'room' UNION ALL SELECT conv FROM peers)
            SELECT coalesce(max((SELECT max(id) FROM messages WHERE room_id=?1 AND conversation=allowed.conv AND deleted_at IS NULL)),0)
            FROM allowed"),params![room,viewer],|r|r.get(0)).map_err(db_err)?;
        let inbox_after:i64=tx.query_row("SELECT max(coalesce((SELECT max(id) FROM coordination_inbox WHERE room_id=?1 AND sender_id=?2),0),
            coalesce((SELECT max(id) FROM coordination_inbox WHERE room_id=?1 AND recipient_id=?2),0))",params![room,viewer],|r|r.get(0)).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"room_id":room,"viewer_id":viewer,"room":room_summary,"items":items,"next_cursor":next,
            "snapshot":{"message_after":message_after,"inbox_after":inbox_after}}))
    }
    pub fn acknowledge(&self,room:&str,viewer:&str,conversation:&str,through:i64)->AResult<Value>{
        if through<1 {return Err(bad("through_id must be a positive message ID."));}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let conv=self.validate_conversation(room,viewer,conversation,None)?;
        let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND room_id=?2 AND conversation=?3 AND deleted_at IS NULL)",
                  params![through,room,conv],|r|r.get(0)).map_err(db_err)?;
        if !exists {return Err(not_found("No visible message at that position in this conversation."));}
        tx.execute("INSERT INTO conversation_reads(room_id,member_id,conversation,through_id) VALUES(?1,?2,?3,?4)
            ON CONFLICT(room_id,member_id,conversation) DO UPDATE SET through_id=max(through_id,excluded.through_id)",params![room,viewer,conv,through]).map_err(db_err)?;
        let accepted:i64=tx.query_row("SELECT through_id FROM conversation_reads WHERE room_id=?1 AND member_id=?2 AND conversation=?3",
            params![room,viewer,conv],|r|r.get(0)).map_err(db_err)?;
        let (unread,first)=self.unread_for(room,viewer,&conv)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"ok":true,"conversation":conv,"through_id":accepted,"unread":unread,"first_unread_id":first}))
    }

    pub fn history(&self,room:&str,viewer:&str,conversation:&str,limit:i64,
        after:Option<i64>,before:Option<i64>,around:Option<i64>,pinned:bool,project:Option<&str>)->AResult<Value>{
        if around.is_some() && (after.is_some() || before.is_some()) {return Err(bad("Use around on its own."));}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let conv=self.validate_conversation(room,viewer,conversation,None)?;
        let limit=limit.clamp(1,200);
        let fetch=|n,a,b|self.list_messages(room,viewer,&conv,n,a,b,false,pinned,project);
        let mut msgs=if let Some(anchor)=around{
            // Deleted anchors in this same thread still have a position but no
            // visible body; return their nearest surviving neighbors. A foreign
            // or nonexistent anchor is never evidence for a location.
            let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND room_id=?2 AND conversation=?3)",params![anchor,room,conv],|r|r.get(0)).map_err(db_err)?;
            if !valid{return Err(not_found("No anchor in this conversation."));}
            let left=limit/2;
            let mut prev=if left>0 {fetch(left,None,Some(anchor))?}else{vec![]};
            let forward=fetch(limit-prev.len() as i64,Some(anchor-1),None)?;
            if prev.len()+forward.len() < limit as usize && prev.len()==left as usize {
                prev=fetch(limit-forward.len() as i64,None,Some(anchor))?;
            }
            prev.into_iter().chain(forward).collect::<Vec<_>>()
        }else{fetch(limit,after,before)?};
        let has=|dir:&str,n:i64|->AResult<bool>{
            let sql=format!("SELECT EXISTS(SELECT 1 FROM messages WHERE room_id=?1 AND conversation=?2 AND deleted_at IS NULL
                AND (?3=0 OR pinned=1) AND (?4 IS NULL OR project=?4) AND id {dir} ?5)");
            tx.query_row(&sql,params![room,conv,pinned,project,n],|r|r.get(0)).map_err(db_err)
        };
        let older=if let Some(v)=msgs.first(){has("<",v["id"].as_i64().unwrap())?}
            else if let Some(n)=after {has("<=",n)?} else {false};
        let newer=if let Some(v)=msgs.last(){has(">",v["id"].as_i64().unwrap())?}
            else if let Some(n)=before {has(">=",n)?} else {false};
        // Label only messages already in this authorized, bounded projection.
        // The cut is never an acknowledgement and its numerical value is private.
        let boundary:i64=tx.query_row("SELECT message_id FROM conversation_history_boundary WHERE singleton=1",[],|r|r.get(0)).map_err(db_err)?;
        let mut contains_earlier=false;
        for msg in &mut msgs {
            if msg["id"].as_i64().is_some_and(|id|id<=boundary) {
                msg["earlier_history"]=json!(true);
                contains_earlier=true;
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(json!({"conversation":conv,"messages":msgs,"has_older":older,"has_newer":newer,
            "contains_earlier_history":contains_earlier}))
    }
}
