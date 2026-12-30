// Chat projections are viewer-specific. Never use read positions as transport cursors.
use crate::engine::{bad, conflict, db_err, not_found, AResult, Engine};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use siphasher::sip128::SipHasher24;
use unicode_normalization::UnicodeNormalization;
use sha2::{Digest,Sha256};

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

// The sender's own immutable, conversation-scoped send ID. Reading this
// receipt never compares or exposes another person's read position, any
// message body, or a delivery claim. An absent receipt is not evidence that
// the message was never saved (e.g. a hard purge or a restored older DB).
impl Engine {
 pub(crate) fn own_send_receipt(&self,room:&str,viewer:&str,conv:&str,id:&str)->AResult<Value>{
    let input=json!({"client_message_id":id});
    let id=client_id(&input)?.ok_or_else(||bad("An exact send ID is required."))?;
    if conv.is_empty()||conv.len()>256{return Err(bad("An exact conversation is required."))}
    let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
    if self.validate_conversation(room,viewer,conv,None)?!=conv{return Err(bad("An exact conversation is required."))}
    let mid:Option<i64>=tx.query_row("SELECT message_id FROM chat_send_receipts WHERE room_id=?1 AND member_id=?2 AND conversation=?3 AND client_id=?4",params![room,viewer,conv,id],|r|r.get(0)).optional().map_err(db_err)?;
    let result=if let Some(mid)=mid{
        let row=self.visible_message_row(room,viewer,mid)?;
        if row.conversation!=conv||row.author_id.as_deref()!=Some(viewer){return Err(conflict("The send receipt cannot be verified."))}
        json!({"room_id":room,"viewer_id":viewer,"conversation":conv,"client_message_id":id,"state":if row.deleted_at.is_some(){"deleted"}else{"saved"},
            "message_id":mid,"kind":row.kind,"created_at":row.created_at,"deleted_at":row.deleted_at})
    }else{
        json!({"room_id":room,"viewer_id":viewer,"conversation":conv,"client_message_id":id,"state":"missing"})
    };
    tx.commit().map_err(db_err)?;Ok(result)
 }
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

// Archived DMs may be completely empty. Their independent cursor admits a
// zero latest ID; the existing ordinary v1 cursor still requires positive ID.
const ARCHIVED_PAGE: &str = ", ranked AS MATERIALIZED (
    SELECT peers.*, coalesce((SELECT max(id) FROM messages WHERE room_id=?1 AND conversation=peers.conv AND deleted_at IS NULL),0) AS latest
    FROM peers
), page AS MATERIALIZED (
    SELECT * FROM ranked WHERE EXISTS(SELECT 1 FROM personal_chat_archives a WHERE a.room_id=?1 AND a.viewer_id=?2 AND a.peer_id=ranked.peer_id)
    AND (?3 IS NULL OR latest<?3 OR (latest=?3 AND conv>?4))
    ORDER BY latest DESC,conv ASC LIMIT ?5
), visible AS MATERIALIZED (
    SELECT p.*,max(coalesce(cr.through_id,0),(SELECT message_id FROM conversation_history_boundary WHERE singleton=1)) AS floor
    FROM page p LEFT JOIN conversation_reads cr ON cr.room_id=?1 AND cr.member_id=?2 AND cr.conversation=p.conv
) SELECT p.conv,p.peer_id,p.name,p.role,msg.id,msg.author_id,substr(msg.text,1,120),msg.created_at,
    (SELECT count(*) FROM messages u WHERE u.room_id=?1 AND u.conversation=p.conv AND u.id>p.floor AND u.deleted_at IS NULL AND u.author_id IS NOT ?2),
    (SELECT min(u.id) FROM messages u WHERE u.room_id=?1 AND u.conversation=p.conv AND u.id>p.floor AND u.deleted_at IS NULL AND u.author_id IS NOT ?2)
  FROM visible p LEFT JOIN messages msg ON msg.id=p.latest
  ORDER BY p.latest DESC,p.conv ASC";
fn parse_archive_cursor(cursor:&str)->AResult<(i64,&str)>{
    let (n,c)=cursor.strip_prefix("va:").and_then(|s|s.split_once(':')).ok_or_else(||bad("Invalid archived conversation cursor."))?;
    let n=n.parse::<i64>().ok().filter(|n|*n>=0).ok_or_else(||bad("Invalid archived conversation cursor."))?;
    if !c.starts_with("dm:")||c.len()>256{return Err(bad("Invalid archived conversation cursor."))}Ok((n,c))
}
fn parse_cursor(cursor: &str)->AResult<(i64,&str)> {
    let (n,c)=cursor.strip_prefix("v1:").and_then(|s|s.split_once(':'))
        .ok_or_else(||bad("Invalid conversation cursor."))?;
    let n=n.parse::<i64>().ok().filter(|n|*n>0).ok_or_else(||bad("Invalid conversation cursor."))?;
    if !c.starts_with("dm:") || c.len()>256 {return Err(bad("Invalid conversation cursor."));}
    Ok((n,c))
}

// Shared exact search scope for text and metadata-only attachment search.
pub(crate) fn search_scope_sql(db:&Connection)->AResult<String>{
    let groups=if crate::chat_groups::schema_available(db).map_err(db_err)? {
        " UNION ALL SELECT g.conversation,g.kind,g.title,NULL FROM chat_groups g
          JOIN chat_group_members gm ON gm.room_id=g.room_id AND gm.conversation=g.conversation AND gm.member_id=?2
          JOIN members m ON m.room_id=g.room_id AND m.id=gm.member_id
          WHERE g.room_id=?1 AND (substr(g.conversation,1,6)='group:' OR substr(g.conversation,1,8)='channel:')"
    }else{""};
    Ok(format!("{PEERS}, allowed(conv,kind,title,peer_id) AS MATERIALIZED (
        SELECT 'room','room',name,NULL FROM rooms WHERE id=?1
        UNION ALL SELECT conv,'dm',name,peer_id FROM peers{groups}
    )"))
}

// Canonical eligibility is search-only; names/IDs are never rewritten.
fn directory_name_fold(s:&str)->String{s.nfc().collect::<String>().to_lowercase().nfc().collect()}
fn directory_name_matches(s:&str,folded:&str)->bool{directory_name_fold(s).contains(folded)}
/// Optional constraints are exact current-directory identity and room-local
/// calendar day. They never add a conversation or expose a historical roster.
#[derive(Default)]
pub(crate) struct SearchFilters<'a> {
    pub sender: Option<&'a str>,
    pub day: Option<&'a str>,
    pub zone: Option<&'a str>,
}
impl SearchFilters<'_> {
    pub(crate) fn prepare(&self, db: &Connection, room: &str, q: &str) -> AResult<(String, Option<String>, Value)> {
        if self.sender.is_some_and(|id| id.is_empty() || id.len()>128) {return Err(bad("Invalid sender filter."));}
        if self.zone.is_some() && self.day.is_none() {return Err(bad("A timezone requires a date filter."));}
        let term=if q.trim().is_empty() && (self.sender.is_some() || self.day.is_some()) {String::new()}
            else {crate::engine::require_text(Some(&json!(q)), "A search term",1,120)?};
        let mut echo=json!({"sender":self.sender,"day":self.day,"zone":null});
        let day_sql=if let Some(day)=self.day {
            let date=chrono::NaiveDate::parse_from_str(day,"%Y-%m-%d")
                .ok().filter(|d|day.len()==10 && d.format("%Y-%m-%d").to_string()==day && !day.starts_with("0000"))
                .ok_or_else(||bad("Choose a valid calendar date."))?;
            let zone:String=db.query_row("SELECT timezone FROM rooms WHERE id=?1",[room],|r|r.get(0)).map_err(db_err)?;
            if self.zone.is_some_and(|expected|expected!=zone) {return Err(conflict("Room timezone changed. Reopen search and choose the date again."));}
            let tz=crate::parse_tz(&zone).map_err(|_|bad("Invalid room timezone."))?;
            echo["zone"]=json!(zone);
            // Exact predicate before the page limit: no midnight fallback or
            // guessed 24-hour duration. Handles repeated hours, skipped local
            // dates and legacy naive UTC using the existing native parser.
            use rusqlite::functions::FunctionFlags;
            db.create_scalar_function("om_search_local_day",1,FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_DIRECTONLY,
                move |ctx| {
                    let wire=ctx.get::<String>(0)?;
                    Ok(crate::engine::parse_iso(&wire).is_some_and(|dt|dt.with_timezone(&tz).date_naive()==date))
                }).map_err(db_err)?;
            Some(" AND om_search_local_day(m.created_at)".into())
        }else{None};
        Ok((term,day_sql,echo))
    }
    pub(crate) fn selected(&self)->bool { self.sender.is_some() || self.day.is_some() }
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
        self.conversations_with_pins(room,viewer,limit,cursor,false)
    }
    pub(crate) fn conversations_with_pins(&self,room:&str,viewer:&str,limit:i64,cursor:Option<&str>,include_pins:bool)->AResult<Value>{
        self.conversations_personal_view(room,viewer,limit,cursor,include_pins,None)
    }
    pub(crate) fn conversations_personal_view(&self,room:&str,viewer:&str,limit:i64,cursor:Option<&str>,include_pins:bool,archive_mode:Option<&str>)->AResult<Value>{
        self.conversations_personal_filtered(room,viewer,limit,cursor,include_pins,archive_mode,None)
    }
    pub(crate) fn conversations_personal_filtered(&self,room:&str,viewer:&str,limit:i64,cursor:Option<&str>,include_pins:bool,archive_mode:Option<&str>,unread_mode:Option<&str>)->AResult<Value>{
        self.conversations_personal_search(room,viewer,limit,cursor,include_pins,archive_mode,unread_mode,None,None)
    }
    pub(crate) fn conversations_personal_search(&self,room:&str,viewer:&str,limit:i64,cursor:Option<&str>,include_pins:bool,archive_mode:Option<&str>,unread_mode:Option<&str>,name_query:Option<&str>,name_id:Option<&str>)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let actor=self.ensure_member(room,viewer)?;
        let name=if let Some(q)=name_query{Some(crate::engine::require_text(Some(&json!(q)),"A chat name",1,120)?)}else{None};
        let folded=name.as_deref().map(directory_name_fold);
        let exact_peer=if let Some(id)=name_id{
            if name.is_none()||cursor.is_some()||id.len()>256||self.validate_conversation(room,viewer,id,None)?!=id{return Err(bad("Use one current exact chat name result."));}
            Some(if let Some((a,b))=id.strip_prefix("dm:").and_then(|d|d.split_once('|')){if a==viewer{b}else{a}}else{""})
        }else{None};
        if name.is_some(){
            use rusqlite::functions::FunctionFlags;
            tx.create_scalar_function("om_chat_name_contains",2,FunctionFlags::SQLITE_UTF8|FunctionFlags::SQLITE_DETERMINISTIC|FunctionFlags::SQLITE_DIRECTONLY,
                |ctx|Ok(directory_name_matches(&ctx.get::<String>(0)?,&ctx.get::<String>(1)?))).map_err(db_err)?;
        }
        let limit=limit.clamp(1,100);
        let archived=archive_mode==Some("archived");
        let base=archive_mode.is_some()&&crate::personal_chat_archive::supported(&actor.kind)&&crate::personal_chat_archive::available(&tx).map_err(db_err)?.0;
        let unread_flags=if unread_mode.is_some()&&crate::personal_chat_unread::supported(&actor.kind){crate::personal_chat_unread::available(&tx).map_err(db_err)?}else{(false,false)};
        let base_cursor=match (archive_mode,unread_mode){(Some("archived"),Some("unread"))=>"vau",(Some("archived"),Some(_))=>"vam",(_,Some("unread"))=>"vmu",(_,Some(_))=>"vm",(_,None) if archived=>"va",_=>"v1"};
        let cursor_prefix=if let Some(term)=folded.as_deref(){format!("vn:{base_cursor}:{:x}",Sha256::digest(term.as_bytes()))}else{base_cursor.to_string()};
        let bound=if unread_mode.is_some()||name.is_some(){
            cursor.map(|c|{let (n,id)=c.strip_prefix(cursor_prefix.as_str()).and_then(|s|s.strip_prefix(':')).and_then(|s|s.split_once(':')).ok_or_else(||bad("Invalid personal conversation cursor."))?;
                let n=n.parse::<i64>().ok().filter(|n|*n>=0).ok_or_else(||bad("Invalid personal conversation cursor."))?;
                if !id.starts_with("dm:")||id.len()>256{return Err(bad("Invalid personal conversation cursor."))}Ok((n,id))}).transpose()?
        }else if archived{cursor.map(parse_archive_cursor).transpose()?}else{cursor.map(parse_cursor).transpose()?};
        let page=if unread_mode.is_some(){
            // Filter before keyset LIMIT. Manual markers may exist on empty
            // direct contacts; actual unread is determined by the same native
            // incoming message boundary used in the ordinary summary.
            let mark=if unread_flags.0{"EXISTS(SELECT 1 FROM personal_chat_unread u WHERE u.room_id=?1 AND u.viewer_id=?2 AND u.peer_id=ranked.peer_id)"}else{"0"};
            let actual="EXISTS(SELECT 1 FROM messages u WHERE u.room_id=?1 AND u.conversation=ranked.conv AND u.deleted_at IS NULL AND u.author_id IS NOT ?2 AND u.id>max(coalesce((SELECT through_id FROM conversation_reads WHERE room_id=?1 AND member_id=?2 AND conversation=ranked.conv),0),(SELECT message_id FROM conversation_history_boundary WHERE singleton=1)))";
            let archive=if base{if archived{"EXISTS(SELECT 1 FROM personal_chat_archives a WHERE a.room_id=?1 AND a.viewer_id=?2 AND a.peer_id=ranked.peer_id)"}else{"NOT EXISTS(SELECT 1 FROM personal_chat_archives a WHERE a.room_id=?1 AND a.viewer_id=?2 AND a.peer_id=ranked.peer_id)"}}else{"1"};
            let visible=if unread_mode==Some("unread"){format!("({mark} OR {actual})")}else if archived{"1".into()}else{format!("(latest>0 OR {mark})")};
            ARCHIVED_PAGE.replace("WHERE EXISTS(SELECT 1 FROM personal_chat_archives a WHERE a.room_id=?1 AND a.viewer_id=?2 AND a.peer_id=ranked.peer_id)",&format!("WHERE {archive} AND {visible}"))
        }else if archived{ARCHIVED_PAGE.to_string()}else if base{
            // Apply the archive predicate before LIMIT/cursor, never after
            // paging the ordinary active list. Default legacy SQL is unchanged.
            PAGE.replace("WHERE latest IS NOT NULL","WHERE latest IS NOT NULL AND NOT EXISTS(SELECT 1 FROM personal_chat_archives a WHERE a.room_id=?1 AND a.viewer_id=?2 AND a.peer_id=ranked.peer_id)")
        }else{PAGE.to_string()};
        let mut items:Vec<Value>=if archived&&!base{Vec::new()}else{
            // Name matching is evaluated within current room peers before
            // latest-message ranking / archive and unread keyset pagination.
            let peers=if name.is_some(){PEERS.replace("WHERE m.room_id=?1 AND m.id<>?2","WHERE m.room_id=?1 AND m.id<>?2 AND om_chat_name_contains(m.name,?6) AND (?7 IS NULL OR m.id=?7)")}else{PEERS.to_string()};
            let mut st=tx.prepare(&format!("{peers}{page}")).map_err(db_err)?;
            let before=bound.map(|x|x.0);let before_id=bound.map(|x|x.1);let page_limit=limit+1;
            let mut args:Vec<&dyn rusqlite::ToSql>=vec![&room,&viewer,&before,&before_id,&page_limit];
            if name.is_some(){args.push(&folded);args.push(&exact_peer);}
            let rows=st.query_map(args.as_slice(),|r|{
                let last=if let Some(id)=r.get::<_,Option<i64>>(4)?{json!({"id":id,"author_id":r.get::<_,Option<String>>(5)?,"preview":r.get::<_,String>(6)?,"created_at":r.get::<_,String>(7)?})}else{Value::Null};
                Ok(json!({"id":r.get::<_,String>(0)?,"kind":"dm",
                "peer":{"id":r.get::<_,String>(1)?,"name":r.get::<_,String>(2)?,"role":r.get::<_,String>(3)?},
                "last_message":last,"unread":r.get::<_,i64>(8)?,"first_unread_id":r.get::<_,Option<i64>>(9)?}))
            }).map_err(db_err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(db_err)?
        };
        let next=if items.len()>limit as usize {
            items.pop();
            items.last().map(|i|format!("{}:{}:{}",cursor_prefix,i["last_message"]["id"].as_i64().unwrap_or(0),i["id"].as_str().unwrap_or("")))
        } else {None};
        if unread_mode.is_some(){for row in &mut items{
            let id=row["id"].as_str().unwrap_or("");
            row["marked_unread"]=json!(crate::personal_chat_unread::present(&tx,room,viewer,id,unread_flags)?);
        }}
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
        // A membership listing includes vacant chats as well as a latest ID,
        // because newly invited contacts may have no messages to preview.
        let group_info=self.chat_groups(room,viewer)?;
        let group_last=group_info["groups"].as_array().into_iter().flatten()
            .filter_map(|g|g["last_message"]["id"].as_i64()).max().unwrap_or(0);
        let message_after=message_after.max(group_last);
        let inbox_after:i64=tx.query_row("SELECT max(coalesce((SELECT max(id) FROM coordination_inbox WHERE room_id=?1 AND sender_id=?2),0),
            coalesce((SELECT max(id) FROM coordination_inbox WHERE room_id=?1 AND recipient_id=?2),0))",params![room,viewer],|r|r.get(0)).map_err(db_err)?;
        let pins=if (include_pins||name_id.is_some())&&cursor.is_none(){let mut pins=self.personal_pins_current(room,viewer)?;if archive_mode.is_some(){self.annotate_personal_pin_archives(room,viewer,&mut pins)?;}if unread_mode.is_some(){self.annotate_personal_pin_unread(room,viewer,&mut pins)?;}Some(pins)}else{None};
        let archive=if let Some(mode)=archive_mode.filter(|_|cursor.is_none()){Some(self.personal_archive_projection(room,viewer,mode)?)}else{None};
        let personal_unread=if let Some(mode)=unread_mode.filter(|_|cursor.is_none()){Some(self.personal_unread_projection(room,viewer,mode)?)}else{None};
        let name_match=if let (Some(id),Some(folded))=(name_id,folded.as_deref()){
            let pinned=pins.as_ref().and_then(|p|p["items"].as_array()).into_iter().flatten().find(|r|r["id"]==id);
            let row=if id=="room"{room_summary.as_ref()}else if crate::chat_groups::is_group(id){group_info["groups"].as_array().into_iter().flatten().find(|r|r["id"]==id)}else{items.iter().find(|r|r["id"]==id).or(pinned)};
            Some(row.is_some_and(|r|{
                let title=r["peer"]["name"].as_str().or_else(||r["title"].as_str()).unwrap_or("");
                let archived_flag=if id=="room"{archive.as_ref().and_then(|p|p["room_archived"].as_bool()).unwrap_or(false)}else if crate::chat_groups::is_group(id){archive.as_ref().and_then(|p|p["archived_group_ids"].as_array()).is_some_and(|ids|ids.iter().any(|x|x==id))}else{if items.iter().any(|x|x["id"]==id){archived}else{r["archived_for_me"].as_bool().unwrap_or(false)}};
                let marked_flag=if id=="room"{personal_unread.as_ref().and_then(|p|p["room_marked_unread"].as_bool()).unwrap_or(false)}else if crate::chat_groups::is_group(id){personal_unread.as_ref().and_then(|p|p["marked_group_ids"].as_array()).is_some_and(|ids|ids.iter().any(|x|x==id))}else{r["marked_unread"].as_bool().unwrap_or(false)};
                directory_name_matches(title,folded)&&(archive_mode.is_none()||archived_flag==archived)&&(unread_mode!=Some("unread")||marked_flag||r["unread"].as_i64().unwrap_or(0)>0)
            }))
        }else{None};
        tx.commit().map_err(db_err)?;
        let mut result=json!({"room_id":room,"viewer_id":viewer,"room":room_summary,"items":items,"next_cursor":next,
            "groups":group_info["groups"],"snapshot":{"message_after":message_after,"inbox_after":inbox_after}});
        if let Some(pins)=pins{result["personal_pins"]=pins;}
        if let Some(mode)=archive_mode{result["archive_mode"]=json!(mode);}
        if let Some(state)=archive{result["personal_archive"]=state;}
        if let Some(mode)=unread_mode{result["unread_mode"]=json!(mode);}
        if let Some(state)=personal_unread{result["personal_unread"]=state;}
        if let Some(name)=name{result["name_query"]=json!(name);}
        if let Some(id)=name_id{result["name_id"]=json!(id);result["name_match"]=json!(name_match.unwrap_or(false));}
        Ok(result)
    }
    /// Literal text search over the same current ordinary conversation scope.
    /// Never enumerate or activate group schema in a database without groups.
    /// Results carry only normal message text and currently visible chat labels.
    pub fn search_all_messages(&self,room:&str,viewer:&str,q:&str,limit:i64,before:Option<i64>)->AResult<Value>{
        self.search_all_messages_filtered(room,viewer,q,limit,before,SearchFilters::default())
    }
    pub(crate) fn search_all_messages_filtered(&self,room:&str,viewer:&str,q:&str,limit:i64,before:Option<i64>,filters:SearchFilters<'_>)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        self.ensure_member(room,viewer)?;
        let (term,day_sql,echo)=filters.prepare(&tx,room,q)?;
        let day_sql=day_sql.as_deref().unwrap_or("");
        let limit=limit.clamp(1,50);
        let upper=match before{Some(n) if n>0=>n-1,Some(_)=>return Err(bad("before must be a positive message ID.")),None=>i64::MAX};
        let literal=term.replace('\\',"\\\\").replace('%',"\\%").replace('_',"\\_");
        let scope=search_scope_sql(&tx)?;
        let sql=format!("{scope} SELECT m.id,m.conversation,a.kind,a.title,a.peer_id,m.author_name,m.created_at,m.text,m.author_id
            FROM allowed a JOIN messages m ON m.room_id=?1 AND m.conversation=a.conv
            WHERE m.id<=?3 AND m.deleted_at IS NULL AND m.text LIKE ?4 ESCAPE '\\'
              AND (?6 IS NULL OR (m.author_id=?6 AND EXISTS(SELECT 1 FROM members s WHERE s.room_id=?1 AND s.id=?6))){day_sql}
            ORDER BY m.id DESC LIMIT ?5");
        let mut hits={
            let mut st=tx.prepare(&sql).map_err(db_err)?;
            let rows=st.query_map(params![room,viewer,upper,format!("%{}%",literal),limit+1,filters.sender],|r|{let mut hit=json!({
                "id":r.get::<_,i64>(0)?,"conversation":r.get::<_,String>(1)?,
                "kind":r.get::<_,String>(2)?,"title":r.get::<_,String>(3)?,"peer_id":r.get::<_,Option<String>>(4)?,
                "author":r.get::<_,String>(5)?,"created_at":r.get::<_,String>(6)?,"text":r.get::<_,String>(7)?
            });if filters.sender.is_some(){hit["sender_id"]=json!(r.get::<_,Option<String>>(8)?);}Ok(hit)}).map_err(db_err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        // Defense in depth for the exact same current conversation contract.
        for h in &hits {self.validate_conversation(room,viewer,h["conversation"].as_str().unwrap_or(""),None)?;}
        let next=if hits.len()>limit as usize{hits.pop();hits.last().and_then(|h|h["id"].as_i64())}else{None};
        tx.commit().map_err(db_err)?;
        let mut out=json!({"room_id":room,"viewer_id":viewer,"query":term,"hits":hits,"next_before":next});
        if filters.selected(){out["filters"]=echo;}
        Ok(out)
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

    // Native visual hint for only this already-authorized, bounded room
    // history page. No task rows, titles, assignments or cross-room IDs leave
    // this projection. The separate task picker still verifies its exact source.
    pub(crate) fn project_linked_work(&self,room:&str,conv:&str,messages:&mut [Value])->AResult<()> {
        if conv!="room" || messages.is_empty(){return Ok(())}
        let ids:Vec<i64>=messages.iter().filter_map(|m|{
            (m["conversation"]=="room" && m["kind"]=="chat" &&
             m["deleted_at"].is_null() && m["poll"].is_null() &&
             m["author_id"].as_str().is_some_and(|a|!a.is_empty()))
                .then(||m["id"].as_i64()).flatten().filter(|id|*id>0)
        }).collect();
        if ids.is_empty(){return Ok(())}
        if ids.len()>200{return Err(bad("Linked work history page too large."))}
        // Stock installs the index as an additive schema object. A pre-existing
        // keyed database is deliberately not auto-migrated; until explicitly
        // upgraded, omit the hint and retain its fresh exact-source menu.
        #[cfg(feature="sqlite-sqlcipher")]
        {
            let indexed:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name='idx_task_chat_source_message')",[],|r|r.get(0)).map_err(db_err)?;
            if !indexed{return Ok(())}
        }
        let placeholders=std::iter::repeat_n("?",ids.len()).collect::<Vec<_>>().join(",");
        let sql=format!("SELECT DISTINCT s.message_id FROM task_chat_sources s INDEXED BY idx_task_chat_source_message
            JOIN tasks t ON t.id=s.task_id AND t.room_id=s.room_id
            JOIN messages m ON m.id=s.message_id AND m.room_id=s.room_id
            WHERE s.room_id=? AND s.message_id IN ({placeholders})
              AND m.conversation='room' AND m.kind='chat' AND m.deleted_at IS NULL
              AND m.poll_json IS NULL AND m.author_id IS NOT NULL");
        let mut bind:Vec<rusqlite::types::Value>=vec![room.to_string().into()];
        bind.extend(ids.iter().copied().map(Into::into));
        let linked:std::collections::HashSet<i64>={
            let mut st=self.conn.prepare(&sql).map_err(db_err)?;
            let rows=st.query_map(rusqlite::params_from_iter(bind.iter()),|r|r.get(0)).map_err(db_err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(db_err)?
        };
        let eligible:std::collections::HashSet<i64>=ids.into_iter().collect();
        for msg in messages {
            if let Some(id)=msg["id"].as_i64().filter(|id|eligible.contains(id)) {
                msg["linked_work"]=json!(linked.contains(&id));
            }
        }
        Ok(())
    }

    pub fn history(&self,room:&str,viewer:&str,conversation:&str,limit:i64,
        after:Option<i64>,before:Option<i64>,around:Option<i64>,pinned:bool,project:Option<&str>)->AResult<Value>{
        self.history_with_saved(room,viewer,conversation,limit,after,before,around,pinned,project,false)
    }
    pub fn history_with_saved(&self,room:&str,viewer:&str,conversation:&str,limit:i64,
        after:Option<i64>,before:Option<i64>,around:Option<i64>,pinned:bool,project:Option<&str>,with_saved:bool)->AResult<Value>{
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
        self.project_linked_work(room,&conv,&mut msgs)?;
        let saved=if with_saved{Some(self.annotate_personal_saved(room,viewer,&conv,&mut msgs)?)}else{None};
        tx.commit().map_err(db_err)?;
        let mut out=json!({"conversation":conv,"messages":msgs,"has_older":older,"has_newer":newer,
            "contains_earlier_history":contains_earlier});
        if let Some(enabled)=saved{out["personal_saved_available"]=json!(enabled);}
        Ok(out)
    }
}

#[cfg(test)]
mod all_search_tests {
    use super::*;
    #[test]
    fn all_search_is_read_only_without_lazy_group_schema() {
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Room","UTC","Owner").unwrap();
        let (guest,_)=e.add_human_guest(&room.id,&owner.id,"Guest","").unwrap();
        let (peer,_)=e.add_human_guest(&room.id,&owner.id,"Peer","").unwrap();
        let (foreign,outside)=e.create_room(None,"Elsewhere","UTC","Outside").unwrap();
        let term="10%_ தமிழ்";
        let visible=e.post_message(&room.id,&owner.id,&json!({"text":term})).unwrap()["id"].as_i64().unwrap();
        let dm=e.post_message(&room.id,&guest.id,&json!({"text":term,"to":peer.id})).unwrap()["id"].as_i64().unwrap();
        e.post_message(&room.id,&owner.id,&json!({"text":term,"to":peer.id})).unwrap();
        e.post_message(&foreign.id,&outside.id,&json!({"text":term})).unwrap();
        assert!(!crate::chat_groups::schema_available(&e.conn).unwrap());
        let first=e.search_all_messages(&room.id,&guest.id,term,1,None).unwrap();
        assert_eq!(first["hits"][0]["id"],dm);assert_eq!(first["next_before"],dm);
        let older=e.search_all_messages(&room.id,&guest.id,term,1,Some(dm)).unwrap();
        assert_eq!(older["hits"][0]["id"],visible);assert!(older["next_before"].is_null());
        assert!(!crate::chat_groups::schema_available(&e.conn).unwrap());
        assert_eq!(e.conn.query_row("SELECT count(*) FROM conversation_reads",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert!(e.search_all_messages(&room.id,&outside.id,term,5,None).is_err());
    }
}

#[cfg(test)]
mod linked_work_projection_tests {
    use super::*;
    #[test]
    fn linked_work_hint_is_live_bounded_and_room_scoped() {
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Room","UTC","Owner").unwrap();
        let (guest,_)=e.add_human_guest(&room.id,&owner.id,"Guest","").unwrap();
        let agent=e.add_member(&room.id,"Agent","agent","","","",None).unwrap();
        let (outside,outsider)=e.create_room(None,"Other","UTC","Other owner").unwrap();
        let send=|body|e.post_message(&room.id,&owner.id,&body).unwrap()["id"].as_i64().unwrap();
        let source=send(json!({"text":"Visible linked source"}));
        let ordinary=send(json!({"text":"Other shared message"}));
        let dm=send(json!({"text":"Private message","to":guest.id}));
        let poll=send(json!({"poll":{"question":"Poll?","options":["Yes","No"]}}));
        let foreign=e.post_message(&outside.id,&outsider.id,&json!({"text":"Other room source"})).unwrap()["id"].as_i64().unwrap();
        let page_for=|who:&str|e.history(&room.id,who,"room",50,None,None,None,false,None).unwrap()["messages"].as_array().unwrap().clone();
        let field=|page:&[Value],id:i64|page.iter().find(|m|m["id"]==id).and_then(|m|m.get("linked_work")).cloned();
        assert_eq!(field(&page_for(&guest.id),source),Some(json!(false)));
        let one=e.create_task(&room.id,&owner.id,&json!({"title":"Source task","source_chat_message_id":source})).unwrap()["id"].as_i64().unwrap();
        let two=e.create_task(&room.id,&owner.id,&json!({"title":"Another task","source_chat_message_id":source})).unwrap()["id"].as_i64().unwrap();
        let foreign_task=e.create_task(&outside.id,&outsider.id,&json!({"title":"Other task","source_chat_message_id":foreign})).unwrap();
        for member in [&owner.id,&guest.id,&agent.id] {
            let page=page_for(member);
            assert_eq!(field(&page,source),Some(json!(true)));
            assert_eq!(field(&page,ordinary),Some(json!(false)));
            assert_eq!(field(&page,poll),None);
            assert!(!page.iter().any(|m|m["id"]==dm||m["id"]==foreign));
            assert!(!serde_json::to_string(&page).unwrap().contains("Source task"));
        }
        assert!(e.history(&room.id,&outsider.id,"room",50,None,None,None,false,None).is_err());
        assert!(e.history(&outside.id,&guest.id,"room",50,None,None,None,false,None).is_err());
        let dm_conv=format!("dm:{}|{}",[&owner.id,&guest.id].iter().min().unwrap(),[&owner.id,&guest.id].iter().max().unwrap());
        let dm_page=e.history(&room.id,&guest.id,&dm_conv,50,None,None,None,false,None).unwrap();
        assert_eq!(dm_page["messages"][0]["id"],dm);
        assert!(dm_page["messages"][0].get("linked_work").is_none());
        let bounded=e.history(&room.id,&guest.id,"room",1,None,Some(source+1),None,false,None).unwrap();
        assert_eq!(bounded["messages"].as_array().unwrap().len(),1);
        assert_eq!(bounded["messages"][0]["id"],source);
        assert_eq!(bounded["messages"][0]["linked_work"],true);
        let row=e.visible_message_row(&room.id,&guest.id,source).unwrap();
        let mut projection=e.format_message(&row,Some(&guest.id)).unwrap();
        e.project_linked_work(&room.id,&row.conversation,std::slice::from_mut(&mut projection)).unwrap();
        assert_eq!(projection["linked_work"],true);
        e.delete_task(&room.id,&owner.id,one).unwrap();
        assert_eq!(field(&page_for(&guest.id),source),Some(json!(true)));
        e.delete_task(&room.id,&owner.id,two).unwrap();
        assert_eq!(field(&page_for(&guest.id),source),Some(json!(false)));
        let linked=e.create_task(&room.id,&owner.id,&json!({"title":"Delete source","source_chat_message_id":ordinary})).unwrap();
        e.delete_message(&room.id,&owner.id,ordinary).unwrap();
        let row=e.visible_message_row(&room.id,&guest.id,ordinary).unwrap();
        let mut tombstone=e.format_message(&row,Some(&guest.id)).unwrap();
        e.project_linked_work(&room.id,&row.conversation,std::slice::from_mut(&mut tombstone)).unwrap();
        assert!(tombstone.get("linked_work").is_none());
        assert!(!page_for(&guest.id).iter().any(|m|m["id"]==ordinary));
        assert_eq!(e.list_tasks(&room.id,None,None,&owner.id).unwrap().into_iter().find(|t|t["id"]==linked["id"]).unwrap()["source_chat_message_id"],ordinary);
        assert_eq!(e.list_tasks(&outside.id,None,None,&outsider.id).unwrap().into_iter().find(|t|t["id"]==foreign_task["id"]).unwrap()["source_chat_message_id"],foreign);
    }
}

#[cfg(test)]
mod directory_name_tests{
    use super::*;
    #[test]
    fn canonical_literal_name_precedes_page_and_exact_scope(){
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Directory","UTC","Owner").unwrap();
        let (a,_)=e.add_human_guest(&room.id,&owner.id,"Café A","").unwrap();
        let (b,_)=e.add_human_guest(&room.id,&owner.id,"Cafe\u{301} A","").unwrap();
        let (d,_)=e.add_human_guest(&room.id,&owner.id,"Budget %_","").unwrap();
        let (z,_)=e.add_human_guest(&room.id,&owner.id,"Budget AX","").unwrap();
        let dm=|peer:&str|e.validate_conversation(&room.id,&owner.id,"",Some(peer)).unwrap();
        let (ac,bc,dc,zc)=(dm(&a.id),dm(&b.id),dm(&d.id),dm(&z.id));
        e.post_message(&room.id,&a.id,&json!({"conversation":ac,"text":"older incoming"})).unwrap();
        e.post_message(&room.id,&owner.id,&json!({"conversation":bc,"text":"own message"})).unwrap();
        e.post_message(&room.id,&owner.id,&json!({"conversation":dc,"text":"literal name"})).unwrap();
        e.post_message(&room.id,&owner.id,&json!({"conversation":zc,"text":"Café A %_ body decoy"})).unwrap();
        let plain=e.conversations(&room.id,&owner.id,1,None).unwrap();
        assert_eq!(plain["items"][0]["id"],zc);
        let search=|term:&str,archive:&str,view:&str,limit:i64,cursor:Option<&str>,id:Option<&str>|e.conversations_personal_search(&room.id,&owner.id,limit,cursor,true,Some(archive),Some(view),Some(term),id);
        let first=search("CAFÉ A","active","all",1,None,None).unwrap();assert_eq!(first["items"][0]["id"],bc);let cur=first["next_cursor"].as_str().unwrap();
        let second=search("Cafe\u{301} A","active","all",1,Some(cur),None).unwrap();assert_eq!(second["items"][0]["id"],ac);
        assert!(search("%_","active","all",1,Some(cur),None).is_err());
        assert_eq!(search("%_","active","all",1,None,None).unwrap()["items"][0]["id"],dc);
        assert_eq!(search("café","active","unread",10,None,None).unwrap()["items"][0]["id"],ac);
        assert_eq!(search("Café A","active","all",1,None,Some(&ac)).unwrap()["name_match"],true);
        assert_eq!(search("Café A","active","all",1,None,Some(&zc)).unwrap()["name_match"],false);
        e.set_personal_chat_archive(&room.id,&owner.id,&json!({"conversation":bc,"archived":true})).unwrap();
        assert_eq!(search("café A","active","all",1,None,Some(&bc)).unwrap()["name_match"],false);
        assert_eq!(search("café A","archived","all",1,None,Some(&bc)).unwrap()["name_match"],true);
        let group=e.create_chat_group(&room.id,&owner.id,&json!({"kind":"group","title":"Café group","member_ids":[a.id]})).unwrap()["group"]["id"].as_str().unwrap().to_string();
        assert_eq!(search("Cafe\u{301} group","active","all",1,None,Some(&group)).unwrap()["name_match"],true);
        assert!(e.conversations_personal_search(&room.id,&z.id,1,None,true,Some("active"),Some("all"),Some("café"),Some(&group)).is_err());
        assert_eq!(e.conversations(&room.id,&owner.id,1,None).unwrap()["items"],plain["items"]);
        assert!(search(&"x".repeat(121),"active","all",1,None,None).is_err());
    }
}

#[cfg(test)]
mod own_send_receipt_tests{
 use super::*;
 #[test]
 fn own_receipt_exact_scope_and_tombstone_never_recipient_state(){
  let e=Engine::new(":memory:",0).unwrap();
  let (room,owner)=e.create_room(None,"Receipt fixture","UTC","Owner").unwrap();
  let (peer,_)=e.add_human_guest(&room.id,&owner.id,"Peer","").unwrap();
  let (other,_)=e.add_human_guest(&room.id,&owner.id,"Other","").unwrap();
  let conv=e.validate_conversation(&room.id,&owner.id,"",Some(&peer.id)).unwrap();
  let cid="same-client-id";
  assert_eq!(e.own_send_receipt(&room.id,&owner.id,&conv,cid).unwrap()["state"],"missing");
  let a=e.post_message(&room.id,&owner.id,&json!({"conversation":conv,"text":"private body","client_message_id":cid})).unwrap()["id"].as_i64().unwrap();
  let b=e.post_message(&room.id,&peer.id,&json!({"conversation":conv,"text":"peer body","client_message_id":cid})).unwrap()["id"].as_i64().unwrap();
  let first=e.own_send_receipt(&room.id,&owner.id,&conv,cid).unwrap();
  assert_eq!(first["message_id"],a);assert_eq!(first["state"],"saved");
  assert!(!first.to_string().contains("private body"));assert!(first.get("through_id").is_none());
  assert_eq!(e.own_send_receipt(&room.id,&peer.id,&conv,cid).unwrap()["message_id"],b);
  assert_eq!(e.own_send_receipt(&room.id,&owner.id,"room",cid).unwrap()["state"],"missing");
  assert!(e.own_send_receipt(&room.id,&other.id,&conv,cid).is_err());
  assert!(e.own_send_receipt(&room.id,&owner.id,&conv,"invalid space").is_err());
  e.delete_message(&room.id,&owner.id,a).unwrap();
  let deleted=e.own_send_receipt(&room.id,&owner.id,&conv,cid).unwrap();
  assert_eq!(deleted["message_id"],a);assert_eq!(deleted["state"],"deleted");
  e.conn.execute("DELETE FROM messages WHERE id=?1",[a]).unwrap();
  assert_eq!(e.own_send_receipt(&room.id,&owner.id,&conv,cid).unwrap()["state"],"missing");
  e.remove_member(&room.id,&owner.id,&peer.id).unwrap();
  assert!(e.own_send_receipt(&room.id,&owner.id,&conv,cid).is_err());
 }
}
