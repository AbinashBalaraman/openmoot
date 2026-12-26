//! Owner-issued contact invitations and explicitly configured account enrollment.
//! Invitations and pending account proofs never enter a query string or logs.
use crate::engine::*;
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json,Value};
use sha2::{Sha256,Digest};
use base64::{Engine as _,engine::general_purpose::URL_SAFE_NO_PAD};
use std::io::{Read,Write};
use std::process::{Command,Stdio};
fn digest(s:&str)->String { format!("{:x}",Sha256::digest(s.as_bytes())) }
fn unavailable()->AppError { not_found("This invitation or verification is unavailable.") }
pub(crate) fn configured(key:&str)->Option<String> { std::env::var(key).ok().filter(|v|!v.is_empty()) }
// Setup choice is a declarative, owner-selected onboarding path. These
// labels are not evidence of provider authentication or a running agent.
const AGENT_SETUP_PROVIDERS: &[&str]=&["chatgpt","codex","opencode","claude-code","claude-managed","gemini-cli","custom","managed-other"];
fn contact_setup_provider(kind:&str,b:&Value)->AResult<Option<String>> {
    if kind=="human" {
        if b.get("provider").is_some(){return Err(bad("Human contacts do not have an agent setup provider."));}
        return Ok(None);
    }
    let provider=match b.get("provider") {
        None=>"custom",
        Some(Value::String(s))=>s.as_str(),
        _=>return Err(bad("Choose a supported agent setup provider.")),
    };
    if !AGENT_SETUP_PROVIDERS.contains(&provider){return Err(bad("Choose a supported agent setup provider."));}
    Ok(Some(provider.to_string()))
}
fn provider_profile(provider:Option<&str>)->(&'static str,&'static str){
    match provider {
        Some("chatgpt")=>("OpenAI","ChatGPT / Dots"),
        Some("codex")=>("OpenAI","Codex"),
        Some("opencode")=>("","OpenCode"),
        Some("claude-code")=>("Anthropic","Claude Code"),
        Some("claude-managed")=>("Anthropic","Claude web / desktop"),
        Some("gemini-cli")=>("Google","Gemini CLI"),
        Some("custom")=>("","Custom agent"),
        Some("managed-other")=>("","Managed agent"),
        _=>("",""),
    }
}

pub(crate) struct VerifiedSignup {provider:String, subject:Option<String>, name:String, google:Option<Value>}
impl VerifiedSignup {
    pub(crate) fn verify(&mut self)->AResult<()> {
        if let Some(request)=self.google.take(){
            let v=adapter("OPENMOOT_SIGNUP_GOOGLE_VERIFIER",&request)?;
            if v.get("verified").and_then(Value::as_bool)!=Some(true){return Err(unavailable());}
            self.subject=Some(require_text(v.get("subject"),"Verified subject",1,255)?);
        }
        Ok(())
    }
}
impl Engine {
    fn contact_schema(&self)->AResult<()> {
        if cfg!(feature="sqlite-sqlcipher") {return Err(AppError::new(503,"Contact enrollment is not qualified for this storage profile."));}
        self.conn.execute_batch("CREATE TABLE IF NOT EXISTS contact_invites (
            id TEXT PRIMARY KEY, room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            name TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('human','agent')),
            token_hash TEXT NOT NULL UNIQUE, expires INTEGER NOT NULL, expires_at TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS contact_invite_providers (
            invite_id TEXT PRIMARY KEY REFERENCES contact_invites(id) ON DELETE CASCADE,
            provider TEXT NOT NULL CHECK(provider IN ('chatgpt','codex','opencode','claude-code','claude-managed','gemini-cli','custom','managed-other')));
          CREATE TABLE IF NOT EXISTS contact_member_providers (
            member_id TEXT PRIMARY KEY REFERENCES members(id) ON DELETE CASCADE,
            provider TEXT NOT NULL CHECK(provider IN ('chatgpt','codex','opencode','claude-code','claude-managed','gemini-cli','custom','managed-other')));
          CREATE TABLE IF NOT EXISTS signup_proofs (
            challenge TEXT PRIMARY KEY, provider TEXT NOT NULL, email TEXT NOT NULL, name TEXT NOT NULL,
            verifier TEXT NOT NULL, proof_hash TEXT NOT NULL, expires INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS signup_accounts (
            provider TEXT NOT NULL, subject TEXT NOT NULL, room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            PRIMARY KEY(provider,subject));").map_err(db_err)
    }
    fn contact_owner(&self,room:&str,actor:&str)->AResult<()> {
        if self.ensure_member(room,actor)?.kind!="owner"{return Err(forbidden("Only the owner can invite contacts."));}
        self.contact_schema()
    }
    pub fn contact_invites(&self,room:&str,actor:&str)->AResult<Value>{
        self.contact_owner(room,actor)?;
        let mut q=self.conn.prepare("SELECT i.id,i.name,i.kind,i.expires_at,CASE WHEN i.kind='agent' THEN COALESCE(p.provider,'custom') END FROM contact_invites i LEFT JOIN contact_invite_providers p ON p.invite_id=i.id WHERE i.room_id=? AND i.expires>? ORDER BY i.expires,i.id").map_err(db_err)?;
        let rows=q.query_map(params![room,self.now().timestamp_millis()],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"kind":r.get::<_,String>(2)?,"expires_at":r.get::<_,String>(3)?,"provider":r.get::<_,Option<String>>(4)?}))).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        Ok(json!({"invitations":rows}))
    }
    pub fn contact_invite(&self,room:&str,actor:&str,b:&Value)->AResult<Value>{
        self.contact_owner(room,actor)?;
        let name=require_text(b.get("name"),"Contact name",1,40)?;
        let kind=jstr(b,"kind");
        if !["human","agent"].contains(&kind.as_str()){return Err(bad("Choose human or agent."));}
        let provider=contact_setup_provider(&kind,b)?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        tx.execute("DELETE FROM contact_invites WHERE room_id=? AND expires<=?",params![room,self.now().timestamp_millis()]).map_err(db_err)?;
        if self.find_member(room,&name)?.is_some(){return Err(conflict("A contact with this name already exists."));}
        let pending:(i64,i64)=tx.query_row("SELECT count(*),count(CASE WHEN name=? COLLATE NOCASE THEN 1 END) FROM contact_invites WHERE room_id=?",params![name,room],|r|Ok((r.get(0)?,r.get(1)?))).map_err(db_err)?;
        if pending.0>=20||pending.1>0 {return Err(conflict("Revoke an existing invitation first."));}
        let id=format!("ci_{}",random_hex(12)); let code=format!("om_join_{}",random_hex(24));
        let expiry=self.now()+chrono::Duration::hours(24); let expires_at=iso(expiry);
        tx.execute("INSERT INTO contact_invites VALUES(?,?,?,?,?,?,?)",params![id,room,name,kind,digest(&code),expiry.timestamp_millis(),expires_at]).map_err(db_err)?;
        if let Some(ref provider)=provider {
            tx.execute("INSERT INTO contact_invite_providers(invite_id,provider) VALUES(?,?)",params![id,provider]).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(json!({"invitation":{"id":id,"name":name,"kind":kind,"expires_at":expires_at,"provider":provider},"join_path":format!("/join#{code}")}))
    }
    pub fn revoke_contact_invite(&self,room:&str,actor:&str,id:&str)->AResult<Value>{
        self.contact_owner(room,actor)?;
        if self.conn.execute("DELETE FROM contact_invites WHERE room_id=? AND id=?",params![room,id]).map_err(db_err)?!=1{return Err(unavailable())}
        Ok(json!({"revoked":true}))
    }
    pub fn contact_invite_info(&self,b:&Value)->AResult<Value>{
        let code=jstr(b,"code");
        if !code.strip_prefix("om_join_").is_some_and(|s|s.len()==48&&s.bytes().all(|b|b.is_ascii_hexdigit())){return Err(unavailable());}
        self.contact_schema()?;
        self.conn.query_row("SELECT i.name,i.kind,i.expires_at,CASE WHEN i.kind='agent' THEN COALESCE(p.provider,'custom') END FROM contact_invites i LEFT JOIN contact_invite_providers p ON p.invite_id=i.id WHERE i.token_hash=? AND i.expires>?",params![digest(&code),self.now().timestamp_millis()],|r|Ok(json!({"name":r.get::<_,String>(0)?,"kind":r.get::<_,String>(1)?,"expires_at":r.get::<_,String>(2)?,"provider":r.get::<_,Option<String>>(3)?}))).optional().map_err(db_err)?.ok_or_else(unavailable)
    }
    pub fn claim_contact_invite(&self,b:&Value)->AResult<Value>{
        let code=jstr(b,"code"); if !code.strip_prefix("om_join_").is_some_and(|s|s.len()==48&&s.bytes().all(|b|b.is_ascii_hexdigit())){return Err(unavailable())}
        self.contact_schema()?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let (id,room,name,kind,provider):(String,String,String,String,Option<String>)=tx.query_row("SELECT i.id,i.room_id,i.name,i.kind,CASE WHEN i.kind='agent' THEN COALESCE(p.provider,'custom') END FROM contact_invites i LEFT JOIN contact_invite_providers p ON p.invite_id=i.id WHERE i.token_hash=? AND i.expires>?",params![digest(&code),self.now().timestamp_millis()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(db_err)?.ok_or_else(unavailable)?;
        if self.find_member(&room,&name)?.is_some(){return Err(unavailable());}
        let member_id=format!("m-{}",random_hex(8)); let key=format!("{}{}",if kind=="human"{"om_guest_"}else{"or_"},random_hex(24));
        let (vendor,app)=provider_profile(provider.as_deref());
        tx.execute("INSERT INTO members(id,room_id,name,kind,vendor,app,api_key,created_at) VALUES(?,?,?,'agent',?,?,?,?)",params![member_id,room,name,vendor,app,if kind=="agent"{Some(key.as_str())}else{None},self.now_iso()]).map_err(db_err)?;
        if let Some(ref provider)=provider {
            tx.execute("INSERT INTO contact_member_providers(member_id,provider) VALUES(?,?)",params![member_id,provider]).map_err(db_err)?;
        }
        if kind=="human"{tx.execute("INSERT INTO human_guests(member_id,web_key) VALUES(?,?)",params![member_id,key]).map_err(db_err)?;}
        if kind=="agent"{self.notification_registration_in_tx(&room,&member_id,"registration")?;}
        tx.execute("DELETE FROM contact_invites WHERE id=?",[id]).map_err(db_err)?;
        let r=self.get_room_by_id(&room)?.ok_or_else(unavailable)?;
        let member=self.get_member(&member_id)?.ok_or_else(unavailable)?;
        let output=self.format_member(&member,self.now())?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"room_code":r.code,"member":output,"api_key":key,"mcp_enabled":kind=="agent","provider":provider}))
    }
    /// Immutable owner-chosen onboarding path, independent of editable profile labels.
    /// Callers must separately authorize access to the target member in this room.
    pub(crate) fn contact_member_provider(&self,room:&str,member:&str)->AResult<Option<String>> {
        let exists=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='contact_member_providers')",[],|r|r.get::<_,bool>(0)).map_err(db_err)?;
        if !exists{return Ok(None);}
        self.conn.query_row("SELECT p.provider FROM contact_member_providers p JOIN members m ON m.id=p.member_id WHERE m.room_id=? AND m.id=?",params![room,member],|r|r.get(0)).optional().map_err(db_err)
    }
    pub fn signup_options(&self,synthetic:bool)->Value{
        if cfg!(feature="sqlite-sqlcipher") { return json!({"google":false,"email":false,"synthetic":false}); }
        json!({"google":synthetic||google_config().is_some(),"email":synthetic||configured("OPENMOOT_SIGNUP_MAILER").is_some(),"synthetic":synthetic})
    }
    pub fn signup_start(&self,b:&Value,synthetic:bool)->AResult<Value>{
        let provider=jstr(b,"provider");
        if !self.signup_options(synthetic).get(&provider).and_then(Value::as_bool).unwrap_or(false)||!["email","google"].contains(&provider.as_str()){return Err(not_found("Signup provider is not configured."));}
        let name=jtrim(b,"name"); if name.chars().count()>40{return Err(bad("Name is too long."));}
        let email=jtrim(b,"email").to_ascii_lowercase();
        if provider=="email"&&(email.len()>254||!email.contains('@')||email.starts_with('-')||email.chars().any(|c|c.is_whitespace()||c.is_control())){return Err(bad("Enter an email address."));}
        if synthetic&&provider=="email"&&!email.ends_with("@example.test"){return Err(bad("Synthetic enrollment uses example.test only."));}
        self.contact_schema()?;
        let now=self.now().timestamp_millis(); self.conn.execute("DELETE FROM signup_proofs WHERE expires<=?",[now]).map_err(db_err)?;
        let count:i64=self.conn.query_row("SELECT count(*) FROM signup_proofs",[],|r|r.get(0)).map_err(db_err)?;
        if count>=100{return Err(AppError::new(429,"Signup is busy. Try again later."));}
        if provider=="email"&&!synthetic&&self.conn.query_row("SELECT count(*) FROM signup_proofs WHERE email=? AND provider='email' AND expires>?",params![email,now+9*60*1000],|r|r.get::<_,i64>(0)).map_err(db_err)?>0{
            return Err(AppError::new(429,"Please wait before requesting another verification."));
        }
        // A 192-bit email verification value is never guessed with a short-code loop.
        let challenge=random_hex(24); let verifier=random_hex(32); let proof=random_hex(24);
        // Store a digest; google needs the PKCE verifier, a separately generated secret.
        self.conn.execute("INSERT INTO signup_proofs VALUES(?,?,?,?,?,?,?)",params![challenge,if synthetic{format!("test:{provider}")}else{provider.clone()},email,name,verifier,digest(&proof),now+10*60*1000]).map_err(db_err)?;
        let result=if synthetic {Ok(json!({"challenge":challenge,"state":"verify","test_code":proof}))}
        else if provider=="email" {
            Ok(json!({"challenge":challenge,"state":"verify","internal_mail":{"email":email,"code":proof}}))
        }else {
            let (client,redirect)=google_config().ok_or_else(unavailable)?;
            let pkce=URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            Ok(json!({"challenge":challenge,"state":"authorize","authorization_url":format!("https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope=openid%20email&state={}&code_challenge={}&code_challenge_method=S256",encode(&client),encode(&redirect),challenge,pkce)}))
        };
        if result.is_err(){let _=self.conn.execute("DELETE FROM signup_proofs WHERE challenge=?",[challenge]);}
        result
    }
    pub(crate) fn signup_prepare_finish(&self,b:&Value,synthetic:bool)->AResult<VerifiedSignup>{
        let challenge=jstr(b,"challenge");let code=jstr(b,"code");
        if challenge.len()!=48||!challenge.bytes().all(|c|c.is_ascii_hexdigit())||code.is_empty()||code.len()>2048{return Err(unavailable());}
        self.contact_schema()?;
        let (provider,email,name,verifier,hash):(String,String,String,String,String)=self.conn.query_row("SELECT provider,email,name,verifier,proof_hash FROM signup_proofs WHERE challenge=? AND expires>?",params![challenge,self.now().timestamp_millis()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(db_err)?.ok_or_else(unavailable)?;
        if synthetic!=provider.starts_with("test:"){return Err(unavailable());}
        let provider=provider.strip_prefix("test:").unwrap_or(&provider).to_string();
        // Consume each challenge at most once; wrong proof requires a new challenge.
        self.conn.execute("DELETE FROM signup_proofs WHERE challenge=?",[&challenge]).map_err(db_err)?;
        let (subject,google)=if synthetic||provider=="email"{
            if digest(&code)!=hash{return Err(unavailable());}
            let subject=if synthetic&&provider=="google"{if email.ends_with("@example.test"){email.clone()}else{format!("test-{}",challenge)}}else{email.clone()};
            (Some(subject),None)
        }else{
            let (_,redirect)=google_config().ok_or_else(unavailable)?;
            (None,Some(json!({"code":code,"code_verifier":verifier,"redirect_uri":redirect})))
        };
        let provider=if synthetic{format!("test:{provider}")}else{provider};
        Ok(VerifiedSignup{provider,subject,name,google})
    }
    #[cfg(test)]
    fn signup_finish(&self,b:&Value,synthetic:bool)->AResult<Value>{
        let mut proof=self.signup_prepare_finish(b,synthetic)?;
        proof.verify()?;
        self.signup_accept(proof)
    }
    pub(crate) fn signup_accept(&self,proof:VerifiedSignup)->AResult<Value>{
        let VerifiedSignup{provider,subject,name,google}=proof;
        if google.is_some(){return Err(unavailable());}
        let subject=subject.ok_or_else(unavailable)?;
        let existing:Option<String>=self.conn.query_row("SELECT room_id FROM signup_accounts WHERE provider=? AND subject=?",params![provider,subject],|r|r.get(0)).optional().map_err(db_err)?;
        let (room,owner)=if let Some(id)=existing{
            (self.get_room_by_id(&id)?.ok_or_else(unavailable)?,self.get_owner(&id)?.ok_or_else(unavailable)?)
        }else{
            let owner_name=if name.is_empty(){"Me".to_string()}else{name};
            let (room,owner)=self.create_room(None,"My chats","UTC",&owner_name)?;
            self.conn.execute("INSERT INTO signup_accounts VALUES(?,?,?)",params![provider,subject,room.id]).map_err(db_err)?;
            // New chat-only accounts should not call meetings without setup.
            self.conn.execute("DELETE FROM meeting_schedule WHERE room_id=?",[&room.id]).map_err(db_err)?;
            (room,owner)
        };
        Ok(json!({"room_code":room.code,"api_key":room.key,"member":self.format_member(&owner,self.now())?}))
    }
}
fn google_config()->Option<(String,String)>{
    let client=configured("OPENMOOT_SIGNUP_GOOGLE_CLIENT")?;
    let redirect=configured("OPENMOOT_SIGNUP_GOOGLE_REDIRECT")?;
    if !redirect.starts_with("https://")||!redirect.ends_with("/signup")||configured("OPENMOOT_SIGNUP_GOOGLE_VERIFIER").is_none(){return None;}
    Some((client,redirect))
}
fn encode(s:&str)->String{s.bytes().map(|b|if b.is_ascii_alphanumeric()||b"-._~".contains(&b){(b as char).to_string()}else{format!("%{b:02X}")}).collect()}
pub(crate) fn adapter(setting:&str,body:&Value)->AResult<Value>{
    let path=configured(setting).ok_or_else(unavailable)?;
    if !std::path::Path::new(&path).is_absolute(){return Err(unavailable())}
    // Operator-configured helper must enforce its own network timeout. No shell,
    // no credential command-line arguments, no provider diagnostics in replies.
    let mut child=Command::new(path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_|unavailable())?;
    child.stdin.take().ok_or_else(unavailable)?.write_all(body.to_string().as_bytes()).map_err(|_|unavailable())?;
    let mut output=String::new();
    child.stdout.take().ok_or_else(unavailable)?.take(8192).read_to_string(&mut output).map_err(|_|unavailable())?;
    if !child.wait().map_err(|_|unavailable())?.success(){return Err(unavailable());}
    serde_json::from_str(&output).map_err(|_|unavailable())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contact_capability_scoped_and_single_use() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let (other,other_owner)=e.create_room(None,"Other","UTC","Other").unwrap();
        let agent=e.add_member(&r.id,"Existing bot","agent","","","",None).unwrap();
        assert_eq!(e.contact_invite(&r.id,&agent.id,&json!({"kind":"agent","name":"X"})).unwrap_err().status,403);
        for (kind,name) in [("human","Human contact"),("agent","Assistant")] {
            let invite=e.contact_invite(&r.id,&owner.id,&json!({"kind":kind,"name":name})).unwrap();
            let key=invite["join_path"].as_str().unwrap().split('#').nth(1).unwrap();
            let id=invite["invitation"]["id"].as_str().unwrap();
            assert_eq!(e.contact_invite_info(&json!({"code":key})).unwrap()["kind"],kind);
            assert!(e.resolve_token(key).unwrap().is_none());
            assert_eq!(e.revoke_contact_invite(&other.id,&other_owner.id,id).unwrap_err().status,404);
            let out=e.claim_contact_invite(&json!({"code":key})).unwrap();
            assert_eq!(out["room_code"],r.code);
            assert_eq!(out["mcp_enabled"],kind=="agent");
            let (claimed,m)=e.resolve_token(out["api_key"].as_str().unwrap()).unwrap().unwrap();
            assert_eq!(claimed.id,r.id);
            assert_eq!(m.kind,if kind=="human"{"guest"}else{"agent"});
            assert_eq!(e.claim_contact_invite(&json!({"code":key})).unwrap_err().status,404);
            assert_eq!(e.contact_invite_info(&json!({"code":key})).unwrap_err().status,404);
        }
        let invite=e.contact_invite(&r.id,&owner.id,&json!({"kind":"agent","name":"Revoked"})).unwrap();
        e.revoke_contact_invite(&r.id,&owner.id,invite["invitation"]["id"].as_str().unwrap()).unwrap();
        assert!(e.claim_contact_invite(&json!({"code":invite["join_path"].as_str().unwrap().split('#').nth(1).unwrap()})).is_err());
    }
    #[test]
    fn provider_choice_is_owner_selected_scoped_and_single_use(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let (foreign,foreign_owner)=e.create_room(None,"Foreign","UTC","Foreign").unwrap();
        assert_eq!(e.contact_invite(&r.id,&foreign_owner.id,&json!({"kind":"agent","name":"Denied","provider":"chatgpt"})).unwrap_err().status,404);
        for bad_provider in [json!("ChatGPT"),json!("unsupported"),json!(null),json!(17),json!({"provider":"chatgpt"})] {
            assert_eq!(e.contact_invite(&r.id,&owner.id,&json!({"kind":"agent","name":"Denied","provider":bad_provider})).unwrap_err().status,400);
            assert_eq!(e.contact_invite(&r.id,&owner.id,&json!({"kind":"human","name":"Denied","provider":bad_provider})).unwrap_err().status,400);
        }
        assert_eq!(e.contact_invite(&r.id,&owner.id,&json!({"kind":"human","name":"Denied","provider":"chatgpt"})).unwrap_err().status,400);
        assert!(e.contact_invites(&r.id,&owner.id).unwrap()["invitations"].as_array().unwrap().is_empty());
        for provider in AGENT_SETUP_PROVIDERS {
            let name=format!("Agent {provider}");
            let invite=e.contact_invite(&r.id,&owner.id,&json!({"kind":"agent","name":name,"provider":provider})).unwrap();
            let id=invite["invitation"]["id"].as_str().unwrap();
            let code=invite["join_path"].as_str().unwrap().split('#').nth(1).unwrap();
            assert_eq!(invite["invitation"]["provider"],*provider);
            assert_eq!(e.contact_invites(&r.id,&owner.id).unwrap()["invitations"][0]["provider"],*provider);
            assert!(e.contact_invites(&foreign.id,&foreign_owner.id).unwrap()["invitations"].as_array().unwrap().is_empty());
            assert_eq!(e.revoke_contact_invite(&foreign.id,&foreign_owner.id,id).unwrap_err().status,404);
            let info=e.contact_invite_info(&json!({"code":code})).unwrap();
            assert_eq!(info["provider"],*provider); assert!(info.get("api_key").is_none());
            assert!(e.resolve_token(code).unwrap().is_none());
            // A recipient cannot alter the setup path by including other values.
            let claimed=e.claim_contact_invite(&json!({"code":code,"provider":"managed-other"})).unwrap();
            assert_eq!(claimed["provider"],*provider);
            let member=claimed["member"]["id"].as_str().unwrap();
            let (vendor,app)=provider_profile(Some(provider));
            assert_eq!(claimed["member"]["vendor"],vendor);
            assert_eq!(claimed["member"]["app"],app);
            assert_eq!(e.contact_member_provider(&r.id,member).unwrap().as_deref(),Some(*provider));
            assert_eq!(e.contact_member_provider(&foreign.id,member).unwrap(),None);
            assert_eq!(e.conn.query_row("SELECT count(*) FROM contact_invite_providers WHERE invite_id=?",[id],|row|row.get::<_,i64>(0)).unwrap(),0);
            let key=claimed["api_key"].as_str().unwrap();
            let (actual_room,actual_member)=e.resolve_token(key).unwrap().unwrap();
            assert_eq!(actual_member.id,member); assert_eq!(actual_room.id,r.id);
            assert_eq!(e.claim_contact_invite(&json!({"code":code})).unwrap_err().status,404);
            assert_eq!(e.contact_invite_info(&json!({"code":code})).unwrap_err().status,404);
            // User-visible provider metadata remains separate from mutable labels.
            e.conn.execute("UPDATE members SET vendor='Edited',app='Edited' WHERE id=?",[member]).unwrap();
            assert_eq!(e.contact_member_provider(&r.id,member).unwrap().as_deref(),Some(*provider));
            e.remove_member(&r.id,&owner.id,member).unwrap();
            assert_eq!(e.contact_member_provider(&r.id,member).unwrap(),None);
        }
        let human=e.contact_invite(&r.id,&owner.id,&json!({"kind":"human","name":"Human"})).unwrap();
        let code=human["join_path"].as_str().unwrap().split('#').nth(1).unwrap();
        assert!(human["invitation"]["provider"].is_null());
        assert!(e.contact_invite_info(&json!({"code":code})).unwrap()["provider"].is_null());
        let human_claim=e.claim_contact_invite(&json!({"code":code})).unwrap();
        assert!(human_claim["provider"].is_null());
        assert_eq!(human_claim["member"]["app"],"");
        assert_eq!(e.contact_member_provider(&r.id,human_claim["member"]["id"].as_str().unwrap()).unwrap(),None);
    }
    #[test]
    fn legacy_pending_contact_migration_preserves_invitation_and_expiry(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        assert_eq!(e.contact_member_provider(&r.id,&owner.id).unwrap(),None);
        // Original pre-provider schema, without creating or replacing any
        // provider table. A real existing join digest must remain claimable.
        e.conn.execute_batch("CREATE TABLE contact_invites (
            id TEXT PRIMARY KEY, room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            name TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('human','agent')),
            token_hash TEXT NOT NULL UNIQUE, expires INTEGER NOT NULL, expires_at TEXT NOT NULL)").unwrap();
        let expiry=e.now()+chrono::Duration::hours(24);
        for (id,kind,name,code) in [("legacy_agent","agent","Old agent",format!("om_join_{}",random_hex(24))),("legacy_human","human","Old human",format!("om_join_{}",random_hex(24)))] {
            e.conn.execute("INSERT INTO contact_invites VALUES(?,?,?,?,?,?,?)",params![id,r.id,name,kind,digest(&code),expiry.timestamp_millis(),iso(expiry)]).unwrap();
            let info=e.contact_invite_info(&json!({"code":code})).unwrap();
            assert_eq!(info["name"],name);
            assert_eq!(info["expires_at"],iso(expiry));
            assert_eq!(info["provider"],if kind=="agent"{json!("custom")}else{Value::Null});
            let claim=e.claim_contact_invite(&json!({"code":code})).unwrap();
            assert_eq!(claim["provider"],if kind=="agent"{json!("custom")}else{Value::Null});
            assert_eq!(claim["member"]["name"],name);
            assert_eq!(e.contact_member_provider(&r.id,claim["member"]["id"].as_str().unwrap()).unwrap().as_deref(),if kind=="agent"{Some("custom")}else{None});
        }
        let expired=e.contact_invite(&r.id,&owner.id,&json!({"kind":"agent","name":"Expired","provider":"codex"})).unwrap();
        let id=expired["invitation"]["id"].as_str().unwrap();
        let code=expired["join_path"].as_str().unwrap().split('#').nth(1).unwrap();
        e.conn.execute("UPDATE contact_invites SET expires=0 WHERE id=?",[id]).unwrap();
        assert_eq!(e.contact_invite_info(&json!({"code":code})).unwrap_err().status,404);
        assert_eq!(e.claim_contact_invite(&json!({"code":code})).unwrap_err().status,404);
        let fresh=e.contact_invite(&r.id,&owner.id,&json!({"kind":"agent","name":"Fresh","provider":"claude-code"})).unwrap();
        assert_eq!(e.conn.query_row("SELECT count(*) FROM contact_invite_providers WHERE invite_id=?",[id],|row|row.get::<_,i64>(0)).unwrap(),0);
        let fresh_id=fresh["invitation"]["id"].as_str().unwrap();
        e.revoke_contact_invite(&r.id,&owner.id,fresh_id).unwrap();
        assert_eq!(e.conn.query_row("SELECT count(*) FROM contact_invite_providers WHERE invite_id=?",[fresh_id],|row|row.get::<_,i64>(0)).unwrap(),0);
    }
    #[test]
    fn synthetic_identity_proofs_are_separate_single_use_and_return_same_room(){
        let e=Engine::new(":memory:",0).unwrap();
        for provider in ["email","google"]{
            let mut room=String::new();
            for _ in 0..2{
                let start=e.signup_start(&json!({"provider":provider,"name":"Fixture","email":"fixture@example.test"}),true).unwrap();
                let body=json!({"challenge":start["challenge"],"code":start["test_code"]});
                assert!(e.signup_finish(&body,false).is_err());
                let result=e.signup_finish(&body,true).unwrap();
                assert!(e.signup_finish(&body,true).is_err());
                let (r,member)=e.resolve_token(result["api_key"].as_str().unwrap()).unwrap().unwrap();
                assert_eq!(member.kind,"owner");
                assert!(room.is_empty()||room==r.code);
                room=r.code;
            }
        }
        let start=e.signup_start(&json!({"provider":"email","email":"another@example.test"}),true).unwrap();
        assert!(e.signup_finish(&json!({"challenge":start["challenge"],"code":"wrong"}),true).is_err());
        assert!(e.signup_finish(&json!({"challenge":start["challenge"],"code":start["test_code"]}),true).is_err());
    }
}
