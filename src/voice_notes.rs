//! Stock-only chat voice notes. Audio is an immutable, scoped attachment;
//! only a conservative WebM/Opus envelope is accepted. No server decoder,
//! transcoder, automatic playback, metadata URL or broad audio type support.
use crate::engine::{bad, db_err, AResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(crate) const AVAILABLE:bool=cfg!(not(feature="sqlite-sqlcipher"));
pub(crate) const MIME:&str="audio/webm;codecs=opus";
const MAX_DURATION_MS:i64=60_000;
const MAX_ELEMENTS:usize=8192;
const SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS chat_voice_notes (
 message_id INTEGER PRIMARY KEY REFERENCES chat_attachments(message_id) ON DELETE CASCADE,
 mime_type TEXT NOT NULL CHECK(mime_type='audio/webm;codecs=opus'),
 duration_ms INTEGER NOT NULL CHECK(duration_ms BETWEEN 1 AND 60000)
);
"#;
#[derive(Clone,Copy,Debug)]
pub(crate) struct VoiceNote {pub duration_ms:i64}
impl VoiceNote {
    pub(crate) fn value(self)->Value{json!({"mime_type":MIME,"duration_ms":self.duration_ms})}
}
pub(crate) fn schema_available(db:&Connection)->rusqlite::Result<bool>{
    let n:i64=db.query_row("SELECT count(*) FROM sqlite_schema WHERE name='chat_voice_notes'",[],|r|r.get(0))?;
    if n==0{Ok(false)}else if n==1&&crate::chat_attachments::schema_available(db)?{Ok(true)}else{Err(rusqlite::Error::InvalidQuery)}
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<bool>{
    if !schema_available(db)?{return Ok(false)}
    let reference=Connection::open_in_memory()?;reference.execute_batch(SCHEMA)?;
    let q="SELECT type,sql FROM sqlite_schema WHERE name='chat_voice_notes'";
    let expected:(String,String)=reference.query_row(q,[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let actual:(String,String)=db.query_row(q,[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    if expected!=actual{return Err(rusqlite::Error::InvalidQuery)}
    // Reject a broken relationship on startup instead of projecting orphaned
    // metadata. A normal attachment remains byte-compatible with old builds.
    let invalid:i64=db.query_row("SELECT count(*) FROM chat_voice_notes v LEFT JOIN chat_attachments a ON a.message_id=v.message_id WHERE a.message_id IS NULL OR a.preview_kind<>'none'",[],|r|r.get(0))?;
    if invalid!=0{return Err(rusqlite::Error::InvalidQuery)}
    Ok(true)
}
pub(crate) fn insert(db:&Connection,id:i64,voice:VoiceNote)->AResult<()>{
    if !verify_schema(db).map_err(db_err)?{db.execute_batch(SCHEMA).map_err(db_err)?;}
    db.execute("INSERT INTO chat_voice_notes(message_id,mime_type,duration_ms) VALUES(?,?,?)",params![id,MIME,voice.duration_ms]).map_err(db_err)?;
    Ok(())
}
pub(crate) fn project(db:&Connection,id:i64,metadata:&mut Value)->AResult<()>{
    if !AVAILABLE||!schema_available(db).map_err(db_err)?{return Ok(())}
    if let Some((mime,duration))=db.query_row("SELECT mime_type,duration_ms FROM chat_voice_notes WHERE message_id=?",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).optional().map_err(db_err)?{
        if mime!=MIME||!(1..=MAX_DURATION_MS).contains(&duration)||metadata["preview_kind"]!="none"{return Err(bad("Voice note metadata is unavailable."))}
        metadata["voice_note"]=VoiceNote{duration_ms:duration}.value();
    }
    Ok(())
}
pub(crate) fn parse(meta:&Value,name:&str,data:&[u8])->AResult<VoiceNote>{
    let invalid=||bad("Voice note must be an audio-only WebM/Opus recording of at most 60 seconds.");
    let o=meta.as_object().ok_or_else(invalid)?;
    if o.len()!=2||!o.keys().all(|k|matches!(k.as_str(),"mime_type"|"duration_ms"))||
       !meta["mime_type"].as_str().is_some_and(|m|matches!(m,MIME|"audio/webm"))||
       !name.rsplit_once('.').is_some_and(|(_,s)|s.eq_ignore_ascii_case("webm")){return Err(invalid())}
    let duration_ms=meta["duration_ms"].as_i64().filter(|v|(1..=MAX_DURATION_MS).contains(v)).ok_or_else(invalid)?;
    let end_us=bounded_webm(data).ok_or_else(invalid)?;
    // Browser timing is an estimate (no server-side decoder). Bound the
    // actual container timestamps separately and reject gross mismatch. A
    // little capture/final-packet jitter is normal and deliberately allowed.
    if end_us>duration_ms as u64*1000+1_500_000||duration_ms as u64*1000>end_us+3_000_000{return Err(invalid())}
    Ok(VoiceNote{duration_ms})
}

// A streaming-size-aware parser for the restricted recorder envelope. EBML
// IDs retain the marker; size VINTs remove it and may use unknown-size only
// for Segment and Cluster. All finite payloads stay within their parent.
#[derive(Clone,Copy)]
struct Element<'a>{id:u32,data:&'a [u8],start:usize,end:usize,unknown:bool}
fn vint(bytes:&[u8],id:bool)->Option<(u64,usize,bool)>{
    let first=*bytes.first()?;if first==0{return None}
    let n=first.leading_zeros() as usize+1;if n>if id{4}else{8}{return None}
    let mut value=0u64;for x in bytes.get(..n)?{value=(value<<8)|u64::from(*x)}
    if id{return Some((value,n,false))}
    let mask=(1u64<<(7*n))-1;value&=mask;Some((value,n,value==mask))
}
fn element<'a>(data:&'a [u8],at:usize,limit:usize,count:&mut usize)->Option<Element<'a>>{
    *count=count.checked_add(1)?;if *count>MAX_ELEMENTS||at>=limit{return None}
    let rest=data.get(at..limit)?;let (id,a,_)=vint(rest,true)?;let (size,b,unknown)=vint(rest.get(a..)?,false)?;
    let start=at.checked_add(a)?.checked_add(b)?;
    let end=if unknown{limit}else{start.checked_add(usize::try_from(size).ok()?)?};
    if end>limit||start>end{return None}
    Some(Element{id:id as u32,data:data.get(start..end)?,start,end,unknown})
}
fn finite_elements<'a>(data:&'a [u8],count:&mut usize)->Option<Vec<Element<'a>>>{
    let mut pos=0;let mut result=Vec::new();while pos<data.len(){let e=element(data,pos,data.len(),count)?;if e.unknown{return None}pos=e.end;result.push(e)}Some(result)
}
fn int(data:&[u8])->Option<u64>{if data.is_empty()||data.len()>8{return None}let mut n=0u64;for b in data{n=(n<<8)|u64::from(*b)}Some(n)}
fn float(data:&[u8])->Option<f64>{match data.len(){4=>Some(f32::from_be_bytes(data.try_into().ok()?) as f64),8=>Some(f64::from_be_bytes(data.try_into().ok()?)),_=>None}.filter(|f|f.is_finite())}
fn simple_text(data:&[u8],max:usize)->bool{!data.is_empty()&&data.len()<=max&&std::str::from_utf8(data).is_ok_and(|s|!s.chars().any(|c|c.is_control()))}
fn ebml_header(data:&[u8],count:&mut usize)->Option<()>{
    let mut seen=BTreeSet::new();let mut webm=false;
    for e in finite_elements(data,count)?{
        if !seen.insert(e.id){return None}
        match e.id{
            0x4282 if e.data==b"webm"=>webm=true,
            0x4286|0x42f7 if int(e.data)?==1=>(),
            0x42f2 if int(e.data)?<=4&&int(e.data)?>=1=>(),
            0x42f3 if int(e.data)?<=8&&int(e.data)?>=1=>(),
            0x4287|0x4285 if (1..=4).contains(&int(e.data)?)=>(),
            _=>return None,
        }
    }
    webm.then_some(())
}
fn info(data:&[u8],count:&mut usize)->Option<()>{
    let mut seen=BTreeSet::new();for e in finite_elements(data,count)?{
        if !seen.insert(e.id){return None}
        match e.id{
            0x2ad7b1 if int(e.data)?==1_000_000=>(), // default ms timecode also allowed
            0x4d80|0x5741 if simple_text(e.data,128)=>(),
            0x4489 if float(e.data)?>0.0&&float(e.data)?<=MAX_DURATION_MS as f64=>(),
            _=>return None,
        }
    }
    Some(())
}
fn audio(data:&[u8],count:&mut usize)->Option<u8>{
    let mut seen=BTreeSet::new();let mut sample=false;let mut channels=None;
    for e in finite_elements(data,count)?{
        if !seen.insert(e.id){return None}
        match e.id{
            0xb5 if float(e.data)?==48_000.0=>sample=true,
            0x78b5 if float(e.data)?==48_000.0=>(),
            0x9f if (1..=2).contains(&int(e.data)?)=>channels=Some(int(e.data)? as u8),
            0x6264 if matches!(int(e.data)?,16|24|32)=>(),
            _=>return None,
        }
    }
    if !sample{return None}channels
}
fn opus_head(data:&[u8])->Option<u8>{
    if data.len()!=19||!data.starts_with(b"OpusHead")||data[8]!=1||!(1..=2).contains(&data[9])||data[18]!=0{return None}
    let skip=u16::from_le_bytes(data[10..12].try_into().ok()?);let rate=u32::from_le_bytes(data[12..16].try_into().ok()?);
    if skip>3840||rate!=48_000{return None}Some(data[9])
}
fn single_track(data:&[u8],count:&mut usize)->Option<u64>{
    let tracks=finite_elements(data,count)?;if tracks.len()!=1||tracks[0].id!=0xae{return None}
    let mut seen=BTreeSet::new();let(mut track,mut channels,mut head)=(None,None,None);let(mut is_audio,mut codec)=(false,false);
    for e in finite_elements(tracks[0].data,count)?{
        if !seen.insert(e.id){return None}
        match e.id{
            0xd7 if (1..=126).contains(&int(e.data)?)=>track=Some(int(e.data)?),
            0x73c5 if int(e.data)?>0=>(),
            0x83 if int(e.data)?==2=>is_audio=true,
            0x86 if e.data==b"A_OPUS"=>codec=true,
            0x63a2=>head=Some(opus_head(e.data)?),
            0xe1=>channels=Some(audio(e.data,count)?),
            0x9c|0xb9|0x88|0x55aa if int(e.data)?<=1=>(),
            0x23e383 if (1..=120_000_000).contains(&int(e.data)?)=>(),
            0x56aa if int(e.data)?<=120_000_000=>(),
            0x56bb if int(e.data)?<=1_000_000_000=>(),
            0x22b59c if simple_text(e.data,32)=>(),
            _=>return None,
        }
    }
    if !is_audio||!codec||channels.is_none()||channels!=head{return None}track
}
// Check the TOC duration without decoding compressed frames. This limits
// timeline extension; a malformed compressed payload may still fail in the
// browser. We do not certify packet audio or codec decoder safety.
fn opus_duration_us(packet:&[u8])->Option<u64>{
    let toc=*packet.first()?;if packet.len()>4096{return None}
    let config=toc>>3;
    let frame=if config<12{[10_000,20_000,40_000,60_000][(config&3) as usize]}
       else if config<16{[10_000,20_000][(config&1) as usize]}
       else{[2500,5000,10_000,20_000][(config&3) as usize]};
    let frames=match toc&3{0=>1,1|2=>2,_=>u64::from(*packet.get(1)?&0x3f)};
    let duration=frame*frames;if !(1..=120_000).contains(&duration){return None}Some(duration)
}
fn block(data:&[u8],track:u64,cluster_time:u64,last_end:&mut Option<u64>,total_us:&mut u64)->Option<u64>{
    let (n,w,unknown)=vint(data,false)?;if unknown||n!=track||data.len()<w+4{return None}
    let relative=i16::from_be_bytes(data.get(w..w+2)?.try_into().ok()?);
    // SimpleBlock recorder audio only; no laced frames, encryption or unknown control flags.
    if data[w+2]&!0x80!=0{return None}
    let time=i64::try_from(cluster_time).ok()?.checked_add(i64::from(relative))?;
    if !(0..=MAX_DURATION_MS).contains(&time){return None}
    let us=time as u64*1000;
    let packet_us=opus_duration_us(&data[w+3..])?;
    // Whole-millisecond WebM timestamps can round a fractional Opus frame
    // boundary by up to one ms. Real recorder packets do not overlap beyond
    // that. In particular duplicate/same-time packets cannot evade the cap.
    if last_end.is_some_and(|p|us.saturating_add(1_000)<p){return None}
    let end=us.checked_add(packet_us)?;
    let cumulative=total_us.checked_add(packet_us)?;
    // Bound timeline AND sum of packet durations, not just timestamps. One
    // final Opus packet may extend slightly across the UI stop instant.
    let limit=MAX_DURATION_MS as u64*1000+120_000;
    if end>limit||cumulative>limit{return None}
    *last_end=Some(end);*total_us=cumulative;Some(end)
}
fn cluster(data:&[u8],outer:Element<'_>,track:u64,count:&mut usize,last:&mut Option<u64>,max_end:&mut u64,total_us:&mut u64)->Option<usize>{
    let mut pos=outer.start;let mut time=None;let mut blocks=0usize;
    while pos<outer.end{
        // Unknown-size streaming Cluster ends at the next top-level Cluster.
        // Do not swallow data in opaque lengths or perform a magic-byte scan.
        if outer.unknown && vint(data.get(pos..outer.end)?,true)?.0==0x1f43b675{break}
        let e=element(data,pos,outer.end,count)?;if e.unknown{return None}pos=e.end;
        match e.id{
            0xe7 if time.is_none()&&blocks==0=>{let ts=int(e.data)?;if ts>MAX_DURATION_MS as u64{return None}time=Some(ts)},
            0xa3=>{let end=block(e.data,track,time?,last,total_us)?;*max_end=(*max_end).max(end);blocks+=1},
            _=>return None,
        }
    }
    if blocks==0||time.is_none(){return None}Some(pos)
}
fn bounded_webm(data:&[u8])->Option<u64>{
    if data.is_empty()||data.len()>crate::attachments::MAX_BYTES{return None}
    let mut count=0;let h=element(data,0,data.len(),&mut count)?;
    if h.id!=0x1a45dfa3||h.unknown||h.data.len()>256{return None}
    ebml_header(h.data,&mut count)?;
    let seg=element(data,h.end,data.len(),&mut count)?;
    if seg.id!=0x18538067||seg.end!=data.len(){return None}
    let mut pos=seg.start;let(mut got_info,mut track,mut last)=(false,None,None);let mut max_end=0;let mut total_us=0;
    while pos<seg.end{
        let e=element(data,pos,seg.end,&mut count)?;
        match e.id{
            0x1549a966 if !e.unknown&&!got_info&&track.is_none()&&last.is_none()=>{info(e.data,&mut count)?;got_info=true;pos=e.end},
            0x1654ae6b if !e.unknown&&got_info&&track.is_none()=>{track=Some(single_track(e.data,&mut count)?);pos=e.end},
            0x1f43b675=>{pos=cluster(data,e,track?,&mut count,&mut last,&mut max_end,&mut total_us)?},
            _=>return None,
        }
    }
    if !got_info||track.is_none()||last.is_none()||max_end==0{return None}Some(max_end.max(total_us))
}

#[cfg(all(test,not(feature="sqlite-sqlcipher")))]
mod tests{
    use super::*;
    use crate::{attachments::{decode_base64,encode_base64},engine::Engine};
    const FIXTURE:&str=include_str!("../tests/fixtures/voice-note-chromium-silence.b64");
    fn sample()->Vec<u8>{decode_base64(FIXTURE.trim()).unwrap()}
    fn input(conv:&str,cid:&str,bytes:&[u8])->Value{json!({"conversation":conv,"name":"voice-note.webm","data_base64":encode_base64(bytes),"client_message_id":cid,"voice_note":{"mime_type":MIME,"duration_ms":1600}})}
    fn mid(reply:&Value)->i64{reply["message"]["id"].as_i64().unwrap()}
    #[test]
    fn actual_streaming_chromium_recorder_envelope_and_negative_controls(){
        let b=sample();let end=bounded_webm(&b).unwrap();assert!((1_300_000..=1_900_000).contains(&end));
        let valid=json!({"mime_type":MIME,"duration_ms":1600});assert_eq!(parse(&valid,"voice.webm",&b).unwrap().value(),valid);
        assert_eq!(parse(&json!({"mime_type":"audio/webm","duration_ms":1600}),"voice.WEBM",&b).unwrap().value(),valid);
        for meta in [json!({"mime_type":"audio/mp4","duration_ms":1600}),json!({"mime_type":"audio/ogg;codecs=opus","duration_ms":1600}),json!({"mime_type":MIME,"duration_ms":0}),json!({"mime_type":MIME,"duration_ms":60001}),json!({"mime_type":MIME,"duration_ms":1.5}),json!({"mime_type":MIME,"duration_ms":1600,"url":"https://invalid.example"})]{assert!(parse(&meta,"voice.webm",&b).is_err());}
        assert!(parse(&valid,"voice.svg",&b).is_err());assert!(parse(&json!({"mime_type":MIME,"duration_ms":59000}),"voice.webm",&b).is_err());
        assert!(bounded_webm(b"\x1a\x45\xdf\xa3<script>").is_none());assert!(bounded_webm(&b[..100]).is_none());
        let mut trailing=b.clone();trailing.extend_from_slice(b"<html>");assert!(bounded_webm(&trailing).is_none());
        let at=b.windows(3).position(|s|s==[0x83,0x81,0x02]).unwrap();let mut video=b.clone();video[at+2]=1;assert!(bounded_webm(&video).is_none());
        let at=b.windows(6).position(|s|s==b"A_OPUS").unwrap();let mut wrong=b.clone();wrong[at..at+6].copy_from_slice(b"A_FAKE");assert!(bounded_webm(&wrong).is_none());
        let at=b.windows(8).position(|s|s==b"OpusHead").unwrap();let mut wrong=b.clone();wrong[at+9]=2;assert!(bounded_webm(&wrong).is_none());
        // Negative control: last cluster timestamp beyond 60s, same finite
        // length (two-byte timestamp) and no full media decoding needed.
        let at=b.windows(4).rposition(|s|s==[0xe7,0x82,0x05,0x96]).unwrap();let mut far=b.clone();far[at+2..at+4].copy_from_slice(&60_001u16.to_be_bytes());assert!(bounded_webm(&far).is_none());
        // Repeat an entire first SimpleBlock at the same timestamp inside
        // the streaming cluster: structurally valid but overlapping audio.
        let at=b.windows(6).position(|s|s==[0xa3,0x8c,0x81,0,0,0x80]).unwrap();let packet=b[at..at+14].to_vec();
        let mut repeated=b.clone();repeated.splice(at..at,packet.clone());assert!(bounded_webm(&repeated).is_none());
        // A separately enforced cumulative cap also catches attempts to
        // abuse the rounding tolerance, even on a plausible timestamp.
        let mut last=None;let mut total=60_100_000;assert!(block(&packet[2..],1,1000,&mut last,&mut total).is_none());assert_eq!(total,60_100_000);
        assert!(bounded_webm(&vec![0;crate::attachments::MAX_BYTES+1]).is_none());
    }
    #[test]
    fn all_file_search_uses_ordinary_voice_label_not_hidden_generated_name(){
        let e=Engine::new(":memory:",0).unwrap();let(r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let peer=e.add_member(&r.id,"Peer","agent","","","",None).unwrap();let stranger=e.add_member(&r.id,"Stranger","agent","","","",None).unwrap();
        let conv=e.validate_conversation(&r.id,&o.id,"",Some(&peer.id)).unwrap();let b=sample();
        let mut msg=input(&conv,"voice-search",&b);msg["name"]=json!("internal-generated-voice.webm");msg["text"]=json!("Ordinary voice caption");
        let id=mid(&e.send_chat_attachment(&r.id,&o.id,&msg).unwrap());
        for term in ["Voice message","Ordinary voice caption"]{
            let h=e.search_all_chat_attachments(&r.id,&peer.id,term,20,None).unwrap();
            assert_eq!(h["hits"][0]["id"],id);assert_eq!(h["hits"][0]["file_name"],"Voice message");
            assert!(!h.to_string().contains("internal-generated-voice"));assert!(!h.to_string().contains(&encode_base64(&b)));
        }
        assert_eq!(e.search_all_chat_attachments(&r.id,&peer.id,"internal-generated-voice",20,None).unwrap()["hits"],json!([]));
        assert_eq!(e.search_all_chat_attachments(&r.id,&stranger.id,"Ordinary voice caption",20,None).unwrap()["hits"],json!([]));
    }

    #[test]
    fn voice_scoped_metadata_and_exact_replay_tombstone_and_normal_files(){
        let e=Engine::new(":memory:",0).unwrap();let(r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let peer=e.add_member(&r.id,"Peer","agent","","","",None).unwrap();let stranger=e.add_member(&r.id,"Stranger","agent","","","",None).unwrap();
        let conv=e.validate_conversation(&r.id,&o.id,"",Some(&peer.id)).unwrap();let b=sample();
        let mut plain=input(&conv,"ordinary",&b);plain.as_object_mut().unwrap().remove("voice_note");
        let ordinary=e.send_chat_attachment(&r.id,&o.id,&plain).unwrap();assert!(ordinary["message"]["attachment"].get("voice_note").is_none());assert!(!schema_available(&e.conn).unwrap());
        let mut unusable=input(&conv,"bad",&b);unusable["voice_note"]["mime_type"]=json!("audio/ogg");assert!(e.send_chat_attachment(&r.id,&o.id,&unusable).is_err());assert!(!schema_available(&e.conn).unwrap());
        let msg=input(&conv,"voice",&b);let sent=e.send_chat_attachment(&r.id,&o.id,&msg).unwrap();let id=mid(&sent);
        assert!(verify_schema(&e.conn).unwrap());assert_eq!(sent["message"]["text"],"Voice message");assert_eq!(sent["message"]["attachment"]["voice_note"],msg["voice_note"]);
        assert_eq!(sent["message"]["attachment"]["preview_kind"],"none");assert_eq!(mid(&e.send_chat_attachment(&r.id,&o.id,&msg).unwrap()),id);
        let mut alias=msg.clone();alias["voice_note"]["mime_type"]=json!("audio/webm");assert_eq!(mid(&e.send_chat_attachment(&r.id,&o.id,&alias).unwrap()),id);
        let mut changed=msg.clone();changed["voice_note"]["duration_ms"]=json!(1601);assert_eq!(e.send_chat_attachment(&r.id,&o.id,&changed).unwrap_err().status,409);
        changed.as_object_mut().unwrap().remove("voice_note");assert_eq!(e.send_chat_attachment(&r.id,&o.id,&changed).unwrap_err().status,409);
        let view=e.history(&r.id,&peer.id,&conv,20,None,None,None,false,None).unwrap();assert!(view.to_string().contains(MIME));assert!(!view.to_string().contains(&encode_base64(&b)));
        assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&conv,id).unwrap(),b);assert_eq!(e.chat_attachment_preview(&r.id,&peer.id,&conv,id).unwrap_err().status,415);
        assert_eq!(e.chat_attachment_download(&r.id,&stranger.id,&conv,id).unwrap_err().status,404);assert_eq!(e.chat_attachment_download(&r.id,&peer.id,"room",id).unwrap_err().status,404);
        e.delete_message(&r.id,&o.id,id).unwrap();assert_eq!(e.chat_attachment_download(&r.id,&peer.id,&conv,id).unwrap_err().status,404);assert_eq!(e.send_chat_attachment(&r.id,&o.id,&msg).unwrap_err().status,409);
        let n:i64=e.conn.query_row("SELECT count(*) FROM chat_voice_notes",[],|r|r.get(0)).unwrap();assert_eq!(n,0);
        assert_eq!(mid(&e.send_chat_attachment(&r.id,&o.id,&plain).unwrap()),mid(&ordinary));
    }
    #[test]
    fn sidecar_schema_is_lazy_and_exact(){
        let e=Engine::new(":memory:",0).unwrap();let(r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        assert!(!verify_schema(&e.conn).unwrap());
        let mut plain=input("room","plain",&sample());plain.as_object_mut().unwrap().remove("voice_note");e.send_chat_attachment(&r.id,&o.id,&plain).unwrap();assert!(!verify_schema(&e.conn).unwrap());
        e.conn.execute_batch("CREATE TABLE chat_voice_notes(message_id INTEGER PRIMARY KEY,duration_ms INTEGER)").unwrap();assert!(verify_schema(&e.conn).is_err());
    }
}
