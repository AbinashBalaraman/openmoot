//! Opt-in, first-party, single pinned client/room/agent OAuth token lifecycle.
//! HTTP routing/consent validation is separate. This module does not resolve
//! OAuth tokens through the existing REST/stock bearer authentication path.
use crate::engine::{AppError, AResult, Engine, Member, Room};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const SCOPE: &str = "mcp:room";
const CODE_TTL: i64 = 120;
const ACCESS_TTL: i64 = 600;
const IDLE_TTL: i64 = 7 * 86400;
const FAMILY_TTL: i64 = 30 * 86400;
const MAX_GRANT_RECORDS: i64 = 128;
const MAX_ACTIVE_GRANTS: i64 = 32;
const MAX_ROTATIONS: i64 = 4096;

#[derive(Clone)]
pub struct OAuthConfig {
    pub issuer: String,
    pub resource: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub room_id: String,
    pub agent_id: String,
}

impl OAuthConfig {
    pub(crate) fn binding(&self) -> Vec<u8> {
        // JSON array encoding is unambiguous across the six pinned fields.
        digest(&serde_json::to_string(&[
            &self.issuer, &self.resource, &self.client_id,
            &self.redirect_uri, &self.room_id, &self.agent_id,
        ]).expect("string array encoding"))
    }
}

#[derive(Serialize)]
pub struct OAuthTokens {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub refresh_token: String,
    pub scope: &'static str,
}

// Only nonsecret management metadata is returned to a native room owner.
#[derive(Serialize)]
pub struct OAuthGrantInfo {
    pub id: String,
    pub client_id: String,
    pub room_id: String,
    pub agent_id: String,
    pub issued_at: Option<i64>,
    pub last_refreshed_at: Option<i64>,
    pub idle_expires_at: i64,
    pub absolute_expires_at: i64,
    pub revoked: bool,
    pub status: &'static str,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS oauth_grants (
  id TEXT PRIMARY KEY,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  agent_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  binding BLOB NOT NULL,
  credential_digest BLOB NOT NULL,
  code_digest BLOB NOT NULL UNIQUE,
  challenge TEXT NOT NULL,
  code_expires INTEGER NOT NULL,
  consumed INTEGER NOT NULL DEFAULT 0,
  family_expires INTEGER NOT NULL,
  idle_expires INTEGER,
  issued_at INTEGER,
  last_refreshed_at INTEGER,
  revoked INTEGER NOT NULL DEFAULT 0,
  access_digest BLOB UNIQUE,
  access_expires INTEGER,
  generation INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS oauth_grants_agent ON oauth_grants(room_id,agent_id,family_expires);
CREATE TABLE IF NOT EXISTS oauth_refresh_tokens (
  digest BLOB PRIMARY KEY,
  grant_id TEXT NOT NULL REFERENCES oauth_grants(id) ON DELETE CASCADE,
  generation INTEGER NOT NULL,
  consumed INTEGER NOT NULL DEFAULT 0,
  UNIQUE(grant_id,generation)
);
"#;

fn invalid_grant() -> AppError { AppError::new(400, "invalid_grant") }
fn invalid_client() -> AppError { AppError::new(400, "invalid_client") }
fn invalid_request() -> AppError { AppError::new(400, "invalid_request") }
fn server_error(_: rusqlite::Error) -> AppError { AppError::new(500, "server_error") }
fn unavailable() -> AppError { AppError::new(503, "temporarily_unavailable") }

fn digest(s: &str) -> Vec<u8> { Sha256::digest(s.as_bytes()).to_vec() }
fn equal(a: &[u8], b: &[u8]) -> bool { a.len()==b.len() && bool::from(a.ct_eq(b)) }
fn random_token(prefix: &str) -> AResult<String> {
    let mut bytes = [0u8; 32];
    OsRng.try_fill_bytes(&mut bytes).map_err(|_| unavailable())?;
    Ok(format!("{prefix}{}",URL_SAFE_NO_PAD.encode(bytes)))
}

pub fn valid_challenge(s: &str) -> bool {
    s.len()==43 && URL_SAFE_NO_PAD.decode(s).ok().is_some_and(|bytes|
        bytes.len()==32 && URL_SAFE_NO_PAD.encode(bytes)==s)
}
fn valid_token(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(valid_challenge)
}
pub fn is_oauth_token(s: &str) -> bool {
    s.starts_with("om_oauth_")
}
fn valid_verifier(s:&str)->bool {
    (43..=128).contains(&s.len()) && s.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'-'|b'.'|b'_'|b'~'))
}
fn verifier_matches(verifier:&str, challenge:&str)->bool {
    valid_verifier(verifier) && equal(URL_SAFE_NO_PAD.encode(digest(verifier)).as_bytes(),challenge.as_bytes())
}

struct Grant {
    id: String,
    room_id: String,
    agent_id: String,
    binding: Vec<u8>,
    credential_digest: Vec<u8>,
    challenge: String,
    code_expires: i64,
    consumed: bool,
    family_expires: i64,
    idle_expires: i64,
    issued_at: Option<i64>,
    last_refreshed_at: Option<i64>,
    revoked: bool,
    generation: i64,
}
const GRANT_COLS:&str="id,room_id,agent_id,binding,credential_digest,challenge,code_expires,consumed,family_expires,revoked,generation,idle_expires,issued_at,last_refreshed_at";
fn grant_from_row(r:&rusqlite::Row)->rusqlite::Result<Grant>{
    Ok(Grant{id:r.get(0)?,room_id:r.get(1)?,agent_id:r.get(2)?,binding:r.get(3)?,credential_digest:r.get(4)?,
        challenge:r.get(5)?,code_expires:r.get(6)?,consumed:r.get(7)?,family_expires:r.get(8)?,revoked:r.get(9)?,generation:r.get(10)?,idle_expires:r.get(11)?,issued_at:r.get(12)?,last_refreshed_at:r.get(13)?})
}

impl Engine {
    /// Lookup an opaque grant binding without granting authority. Caller must
    /// match approved client configuration and then perform the existing
    /// code/PKCE, refresh family, or access validation under the same lock.
    pub(crate) fn oauth_binding_for_token(&self,token:&str)->AResult<Option<(String,String,Vec<u8>)>> {
        let sql=if valid_token(token,"om_oauth_c_") {
            "SELECT room_id,agent_id,binding FROM oauth_grants WHERE code_digest=?"
        }else if valid_token(token,"om_oauth_a_") {
            "SELECT room_id,agent_id,binding FROM oauth_grants WHERE access_digest=?"
        }else if valid_token(token,"om_oauth_r_") {
            "SELECT g.room_id,g.agent_id,g.binding FROM oauth_grants g JOIN oauth_refresh_tokens t ON t.grant_id=g.id WHERE t.digest=?"
        }else{return Ok(None)};
        self.conn.query_row(sql,[digest(token)],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(server_error)
    }
    pub(crate) fn oauth_bindings_for_room(&self,room:&str)->AResult<Vec<(String,Vec<u8>)>> {
        let mut st=self.conn.prepare("SELECT DISTINCT agent_id,binding FROM oauth_grants WHERE room_id=? ORDER BY agent_id,binding").map_err(server_error)?;
        let rows=st.query_map([room],|r|Ok((r.get(0)?,r.get(1)?))).map_err(server_error)?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(server_error)?;
        Ok(rows)
    }
    pub(crate) fn oauth_binding_for_grant(&self,room:&str,id:&str)->AResult<Option<(String,Vec<u8>)>> {
        if !valid_token(id,"g_"){return Ok(None)}
        self.conn.query_row("SELECT agent_id,binding FROM oauth_grants WHERE room_id=? AND id=?",params![room,id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(server_error)
    }
    pub(crate) fn oauth_init_registration(&self)->AResult<()> {
        self.conn.execute_batch("CREATE TABLE IF NOT EXISTS oauth_registered_public_clients (
            issuer TEXT NOT NULL, resource TEXT NOT NULL, room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            client_id TEXT PRIMARY KEY, redirect_uri TEXT NOT NULL, created_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS oauth_registered_clients_scope ON oauth_registered_public_clients(issuer,resource,room_id,created_at)").map_err(server_error)
    }
    /// Operator allowlists exact callback URIs outside this routine. Public
    /// registration is optional and bounded, never carries room authority.
    pub(crate) fn oauth_register_public_client(&self,cfg:&OAuthConfig,redirect:&str)->AResult<String>{
        let now=Utc::now().timestamp();
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(server_error)?;
        let (total,recent):(i64,i64)=tx.query_row("SELECT COUNT(*),coalesce(sum(created_at>=?),0) FROM oauth_registered_public_clients WHERE issuer=? AND resource=? AND room_id=?",params![now-3600,cfg.issuer,cfg.resource,cfg.room_id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(server_error)?;
        if total>=64||recent>=8{return Err(AppError::new(429,"temporarily_unavailable"))}
        let id=random_token("om_client_")?;
        tx.execute("INSERT INTO oauth_registered_public_clients(issuer,resource,room_id,client_id,redirect_uri,created_at) VALUES(?,?,?,?,?,?)",params![cfg.issuer,cfg.resource,cfg.room_id,id,redirect,now]).map_err(server_error)?;
        tx.commit().map_err(server_error)?;
        Ok(id)
    }
    pub(crate) fn oauth_registered_clients(&self,cfg:&OAuthConfig)->AResult<Vec<(String,String)>>{
        let mut st=self.conn.prepare("SELECT client_id,redirect_uri FROM oauth_registered_public_clients WHERE issuer=? AND resource=? AND room_id=? ORDER BY created_at,client_id LIMIT 64").map_err(server_error)?;
        let rows=st.query_map(params![cfg.issuer,cfg.resource,cfg.room_id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(server_error)?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(server_error)?;
        Ok(rows)
    }
    pub fn oauth_init(&self)->AResult<()> {
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(server_error)?;
        tx.execute_batch(SCHEMA).map_err(server_error)?;
        // Earlier P6 stored only an absolute 24h family expiration. The
        // upgrade never extends it: the new idle deadline starts at exactly
        // that preexisting cap, and unknown historical timestamps stay NULL.
        let columns:Vec<String>={
            let mut q=tx.prepare("PRAGMA table_info(oauth_grants)").map_err(server_error)?;
            let rows=q.query_map([],|r|r.get(1)).map_err(server_error)?
                .collect::<rusqlite::Result<_>>().map_err(server_error)?;
            rows
        };
        for (name,sql) in [
            ("idle_expires","ALTER TABLE oauth_grants ADD COLUMN idle_expires INTEGER"),
            ("issued_at","ALTER TABLE oauth_grants ADD COLUMN issued_at INTEGER"),
            ("last_refreshed_at","ALTER TABLE oauth_grants ADD COLUMN last_refreshed_at INTEGER"),
        ] {
            if !columns.iter().any(|c|c==name) {tx.execute(sql,[]).map_err(server_error)?;}
        }
        if !columns.iter().any(|c|c=="idle_expires") {
            tx.execute("UPDATE oauth_grants SET idle_expires=family_expires WHERE idle_expires IS NULL",[]).map_err(server_error)?;
        }
        // Partial/corrupt post-migration rows must not silently receive a new
        // deadline on startup.
        let invalid:i64=tx.query_row("SELECT COUNT(*) FROM oauth_grants WHERE idle_expires IS NULL OR idle_expires>family_expires",[],|r|r.get(0)).map_err(server_error)?;
        if invalid!=0 {return Err(AppError::new(500,"server_error"))}
        tx.commit().map_err(server_error)
    }
    fn oauth_agent(&self,cfg:&OAuthConfig)->AResult<Option<Member>> {
        let Some(m) = self.get_member(&cfg.agent_id)? else { return Ok(None) };
        if m.room_id!=cfg.room_id || m.kind!="agent" || m.api_key.as_ref().is_none_or(|key|key.is_empty()) {
            return Ok(None)
        }
        Ok(Some(m))
    }
    fn oauth_grant_valid(&self,cfg:&OAuthConfig,g:&Grant,now:i64)->AResult<bool> {
        if g.revoked || now>=g.family_expires || now>=g.idle_expires || g.room_id!=cfg.room_id || g.agent_id!=cfg.agent_id ||
           !equal(&g.binding,&cfg.binding()) {return Ok(false)}
        Ok(self.oauth_agent(cfg)?.is_some_and(|m|
            equal(&g.credential_digest,&digest(m.api_key.as_deref().unwrap_or("")))))
    }

    pub(crate) fn oauth_binding_authorized(&self,cfg:&OAuthConfig)->AResult<bool>{
        let Some(agent)=self.oauth_agent(cfg)? else{return Ok(false)};
        let now=Utc::now().timestamp();
        let count:i64=self.conn.query_row("SELECT count(*) FROM oauth_grants WHERE room_id=? AND agent_id=? AND binding=? AND credential_digest=? AND consumed=1 AND revoked=0 AND family_expires>? AND idle_expires>?",params![cfg.room_id,cfg.agent_id,cfg.binding(),digest(agent.api_key.as_deref().unwrap_or("")),now,now],|r|r.get(0)).map_err(server_error)?;
        Ok(count>0)
    }

    pub fn oauth_authorize(&self,cfg:&OAuthConfig,owner_id:&str,challenge:&str)->AResult<String> {
        self.oauth_authorize_at(cfg,owner_id,challenge,Utc::now().timestamp())
    }
    fn oauth_authorize_at(&self,cfg:&OAuthConfig,owner_id:&str,challenge:&str,now:i64)->AResult<String>{
        if !valid_challenge(challenge) {return Err(invalid_request())}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(server_error)?;
        let owner=self.ensure_member(&cfg.room_id,owner_id).map_err(|_|AppError::new(403,"access_denied"))?;
        if owner.kind!="owner" {return Err(AppError::new(403,"access_denied"))}
        let agent=self.oauth_agent(cfg)?.ok_or_else(||AppError::new(403,"access_denied"))?;
        // Keep a bounded, visible history of expired and revoked records.
        // A key replacement invalidates old grants immediately; these records
        // no longer count toward the active cap, without hiding their history.
        let credential_digest=digest(agent.api_key.as_deref().unwrap_or(""));
        let active:i64=tx.query_row("SELECT COUNT(*) FROM oauth_grants WHERE room_id=? AND agent_id=? AND
            revoked=0 AND family_expires>? AND idle_expires>? AND (consumed=1 OR code_expires>?)
            AND credential_digest=? AND binding=?",
            params![cfg.room_id,cfg.agent_id,now,now,now,credential_digest,cfg.binding()],|r|r.get(0)).map_err(server_error)?;
        if active>=MAX_ACTIVE_GRANTS {return Err(unavailable())}
        // Scope retention to this pinned client/room/agent. Remove only
        // inactive rows when necessary, never a currently usable grant.
        let records:i64=tx.query_row("SELECT COUNT(*) FROM oauth_grants WHERE room_id=? AND agent_id=? AND binding=?",
            params![cfg.room_id,cfg.agent_id,cfg.binding()],|r|r.get(0)).map_err(server_error)?;
        if records>=MAX_GRANT_RECORDS {
            tx.execute("DELETE FROM oauth_grants WHERE id IN (
                SELECT id FROM oauth_grants WHERE room_id=? AND agent_id=? AND binding=? AND
                (revoked=1 OR family_expires<=? OR idle_expires<=? OR (consumed=0 AND code_expires<=?) OR credential_digest<>?)
                ORDER BY code_expires,id LIMIT ?)",
                params![cfg.room_id,cfg.agent_id,cfg.binding(),now,now,now,credential_digest,records-MAX_GRANT_RECORDS+1]).map_err(server_error)?;
        }
        let id=random_token("g_")?;
        let code=random_token("om_oauth_c_")?;
        tx.execute(
            "INSERT INTO oauth_grants(id,room_id,agent_id,binding,credential_digest,code_digest,challenge,code_expires,family_expires,idle_expires,issued_at)
            VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![id,cfg.room_id,cfg.agent_id,cfg.binding(),credential_digest,
              digest(&code),challenge,now+CODE_TTL,now+FAMILY_TTL,now+IDLE_TTL,now]
        ).map_err(server_error)?;
        tx.commit().map_err(server_error)?;
        Ok(code)
    }

    pub fn oauth_exchange_code(&self,cfg:&OAuthConfig,client_id:&str,redirect_uri:&str,resource:&str,code:&str,verifier:&str)->AResult<OAuthTokens>{
        self.oauth_exchange_at(cfg,client_id,redirect_uri,resource,code,verifier,Utc::now().timestamp())
    }
    fn oauth_exchange_at(&self,cfg:&OAuthConfig,client_id:&str,redirect_uri:&str,resource:&str,code:&str,verifier:&str,now:i64)->AResult<OAuthTokens> {
        if client_id!=cfg.client_id {return Err(invalid_client())}
        if redirect_uri!=cfg.redirect_uri || resource!=cfg.resource || !valid_token(code,"om_oauth_c_") || !valid_verifier(verifier) {return Err(invalid_grant())}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(server_error)?;
        let sql=format!("SELECT {GRANT_COLS} FROM oauth_grants WHERE code_digest=?");
        let g=tx.query_row(&sql,params![digest(code)],grant_from_row).optional().map_err(server_error)?.ok_or_else(invalid_grant)?;
        if !self.oauth_grant_valid(cfg,&g,now)? || !verifier_matches(verifier,&g.challenge) {return Err(invalid_grant())}
        if g.consumed {
            tx.execute("UPDATE oauth_grants SET revoked=1 WHERE id=?",params![g.id]).map_err(server_error)?;
            tx.commit().map_err(server_error)?;
            return Err(invalid_grant())
        }
        if now>=g.code_expires {return Err(invalid_grant())}
        let tokens=self.oauth_issue(&tx,&g,now,1,false)?;
        tx.commit().map_err(server_error)?;
        Ok(tokens)
    }
    fn oauth_issue(&self,tx:&Transaction,g:&Grant,now:i64,generation:i64,refreshing:bool)->AResult<OAuthTokens>{
        let access_token=random_token("om_oauth_a_")?;
        let refresh_token=random_token("om_oauth_r_")?;
        let idle_expires=if refreshing { (now+IDLE_TTL).min(g.family_expires) } else { g.idle_expires };
        let expires_in=ACCESS_TTL.min(g.family_expires-now).min(idle_expires-now);
        if expires_in<=0 {return Err(invalid_grant())}
        let changed=tx.execute(
            "UPDATE oauth_grants SET consumed=1,access_digest=?,access_expires=?,generation=?,idle_expires=?,last_refreshed_at=? WHERE id=? AND revoked=0 AND generation=?",
            params![digest(&access_token),now+expires_in,generation,idle_expires,if refreshing {Some(now)} else {g.last_refreshed_at},g.id,g.generation]
        ).map_err(server_error)?;
        if changed!=1 {return Err(invalid_grant())}
        tx.execute("INSERT INTO oauth_refresh_tokens(digest,grant_id,generation) VALUES(?,?,?)",params![digest(&refresh_token),g.id,generation]).map_err(server_error)?;
        Ok(OAuthTokens{access_token,refresh_token,token_type:"Bearer",expires_in,scope:SCOPE})
    }

    pub fn oauth_refresh(&self,cfg:&OAuthConfig,client_id:&str,resource:&str,refresh_token:&str)->AResult<OAuthTokens>{
        self.oauth_refresh_at(cfg,client_id,resource,refresh_token,Utc::now().timestamp())
    }
    fn oauth_refresh_at(&self,cfg:&OAuthConfig,client_id:&str,resource:&str,refresh_token:&str,now:i64)->AResult<OAuthTokens>{
        if client_id!=cfg.client_id {return Err(invalid_client())}
        if resource!=cfg.resource || !valid_token(refresh_token,"om_oauth_r_") {return Err(invalid_grant())}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(server_error)?;
        let hash=digest(refresh_token);
        let (grant_id,generation,used):(String,i64,bool)=tx.query_row(
            "SELECT grant_id,generation,consumed FROM oauth_refresh_tokens WHERE digest=?",params![hash],
            |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
        ).optional().map_err(server_error)?.ok_or_else(invalid_grant)?;
        let sql=format!("SELECT {GRANT_COLS} FROM oauth_grants WHERE id=?");
        let g=tx.query_row(&sql,params![grant_id],grant_from_row).map_err(server_error)?;
        if !self.oauth_grant_valid(cfg,&g,now)? {return Err(invalid_grant())}
        if used || generation!=g.generation || generation>=MAX_ROTATIONS {
            tx.execute("UPDATE oauth_grants SET revoked=1 WHERE id=?",params![g.id]).map_err(server_error)?;
            tx.commit().map_err(server_error)?;
            return Err(invalid_grant())
        }
        let changed=tx.execute("UPDATE oauth_refresh_tokens SET consumed=1 WHERE digest=? AND consumed=0",params![hash]).map_err(server_error)?;
        if changed!=1 {return Err(invalid_grant())}
        let tokens=self.oauth_issue(&tx,&g,now,generation+1,true)?;
        tx.commit().map_err(server_error)?;
        Ok(tokens)
    }

    pub fn oauth_revoke(&self,cfg:&OAuthConfig,client_id:&str,token:&str)->AResult<()> {
        if client_id!=cfg.client_id {return Err(invalid_client())}
        if !valid_token(token,"om_oauth_a_") && !valid_token(token,"om_oauth_r_") {return Ok(())}
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(server_error)?;
        // RFC7009: unknown/already-revoked tokens produce the same success.
        tx.execute("UPDATE oauth_grants SET revoked=1 WHERE binding=? AND room_id=? AND agent_id=? AND
            (access_digest=? OR id IN (SELECT grant_id FROM oauth_refresh_tokens WHERE digest=?))",
            params![cfg.binding(),cfg.room_id,cfg.agent_id,digest(token),digest(token)]).map_err(server_error)?;
        tx.commit().map_err(server_error)?;
        Ok(())
    }

    fn oauth_owner(&self,cfg:&OAuthConfig,owner_id:&str)->AResult<()> {
        let owner=self.ensure_member(&cfg.room_id,owner_id)
            .map_err(|_|AppError::new(403,"access_denied"))?;
        if owner.kind!="owner" {return Err(AppError::new(403,"access_denied"))}
        Ok(())
    }

    pub fn oauth_list_grants(&self,cfg:&OAuthConfig,owner_id:&str)->AResult<Vec<OAuthGrantInfo>>{
        self.oauth_list_grants_at(cfg,owner_id,Utc::now().timestamp())
    }
    fn oauth_list_grants_at(&self,cfg:&OAuthConfig,owner_id:&str,now:i64)->AResult<Vec<OAuthGrantInfo>>{
        self.oauth_owner(cfg,owner_id)?;
        let agent_digest=self.oauth_agent(cfg)?.map(|m|digest(m.api_key.as_deref().unwrap_or("")));
        let sql=format!("SELECT {GRANT_COLS} FROM oauth_grants WHERE room_id=? AND agent_id=? AND binding=? ORDER BY code_expires DESC,id DESC LIMIT {MAX_GRANT_RECORDS}");
        let mut st=self.conn.prepare(&sql).map_err(server_error)?;
        let records=st.query_map(params![cfg.room_id,cfg.agent_id,cfg.binding()],grant_from_row).map_err(server_error)?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(server_error)?;
        Ok(records.into_iter().map(|g|{
            let status=if g.revoked {"revoked"}
                else if now>=g.family_expires || now>=g.idle_expires || (!g.consumed&&now>=g.code_expires) {"expired"}
                else if !agent_digest.as_ref().is_some_and(|d|equal(&g.credential_digest,d)) {"invalidated"}
                else if !g.consumed {"pending"}
                else {"active"};
            OAuthGrantInfo{id:g.id,client_id:cfg.client_id.clone(),room_id:g.room_id,agent_id:g.agent_id,
                issued_at:g.issued_at,last_refreshed_at:g.last_refreshed_at,idle_expires_at:g.idle_expires,
                absolute_expires_at:g.family_expires,revoked:g.revoked,status}
        }).collect())
    }

    pub fn oauth_revoke_grant(&self,cfg:&OAuthConfig,owner_id:&str,grant_id:&str)->AResult<()>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(server_error)?;
        self.oauth_owner(cfg,owner_id)?;
        if !valid_token(grant_id,"g_"){return Err(AppError::new(404,"not_found"))}
        let updated=tx.execute("UPDATE oauth_grants SET revoked=1 WHERE id=? AND room_id=? AND agent_id=? AND binding=?",
            params![grant_id,cfg.room_id,cfg.agent_id,cfg.binding()]).map_err(server_error)?;
        if updated!=1 {return Err(AppError::new(404,"not_found"))}
        tx.commit().map_err(server_error)?;
        Ok(())
    }

    pub fn oauth_resolve_access(&self,cfg:&OAuthConfig,token:&str)->AResult<Option<(Room,Member)>> {
        self.oauth_resolve_at(cfg,token,Utc::now().timestamp())
    }
    fn oauth_resolve_at(&self,cfg:&OAuthConfig,token:&str,now:i64)->AResult<Option<(Room,Member)>> {
        if !valid_token(token,"om_oauth_a_") {return Ok(None)}
        let sql=format!("SELECT {GRANT_COLS} FROM oauth_grants WHERE access_digest=? AND access_expires>?");
        let Some(g)=self.conn.query_row(&sql,params![digest(token),now],grant_from_row).optional().map_err(server_error)? else {return Ok(None)};
        if !self.oauth_grant_valid(cfg,&g,now)? {return Ok(None)}
        let Some(mut member)=self.oauth_agent(cfg)? else {return Ok(None)};
        let Some(mut room)=self.get_room_by_id(&g.room_id)? else {return Ok(None)};
        // Preserve identity, not stock credentials, in the MCP OAuth context.
        member.api_key=None;
        room.key.clear();
        Ok(Some((room,member)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW:i64=1_800_000_000;
    const VERIFIER:&str="dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE:&str="E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    fn fixture(path:&str)->(Engine,OAuthConfig,Member,Member) {
        let e=Engine::new(path,0).unwrap();
        // Default-off schema verified in ordinary stock engine creation.
        let tables:i64=e.conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'oauth_%' AND type='table'",[],|r|r.get(0)).unwrap();
        assert_eq!(tables,0);
        e.oauth_init().unwrap();
        let (r,o)=e.create_room(None,"Synthetic room","UTC","Owner").unwrap();
        let a=e.add_member(&r.id,"Dedicated MCP","agent","","","",None).unwrap();
        let c=OAuthConfig{issuer:"https://moot.example.test".into(),resource:"https://moot.example.test/mcp".into(),
            client_id:"fixture-client".into(),redirect_uri:"https://client.example.test/callback".into(),room_id:r.id,agent_id:a.id.clone()};
        (e,c,o,a)
    }
    fn code(e:&Engine,c:&OAuthConfig,o:&Member,now:i64)->String {
        e.oauth_authorize_at(c,&o.id,CHALLENGE,now).unwrap()
    }
    fn exchange(e:&Engine,c:&OAuthConfig,code:&str,now:i64)->AResult<OAuthTokens>{
        e.oauth_exchange_at(c,&c.client_id,&c.redirect_uri,&c.resource,code,VERIFIER,now)
    }
    fn refresh(e:&Engine,c:&OAuthConfig,token:&str,now:i64)->AResult<OAuthTokens>{
        e.oauth_refresh_at(c,&c.client_id,&c.resource,token,now)
    }
    fn resolve(e:&Engine,c:&OAuthConfig,token:&str,now:i64)->bool {
        e.oauth_resolve_at(c,token,now).unwrap().is_some()
    }
    #[test]
    fn pkce_scope_token_lifecycle_expiry_and_replay() {
        let (e,c,o,a)=fixture(":memory:");
        assert!(valid_challenge(CHALLENGE) && verifier_matches(VERIFIER,CHALLENGE));
        assert!(!valid_challenge("plain") && !valid_challenge(&"A".repeat(42)) && !valid_challenge(&("A".repeat(42)+"B")));
        assert!(e.oauth_authorize_at(&c,&o.id,"plain",NOW).is_err());
        assert!(e.oauth_authorize_at(&c,&a.id,CHALLENGE,NOW).is_err());
        let g=e.add_human_guest(&c.room_id,&o.id,"Guest","").unwrap().0;
        let (other,other_owner)=e.create_room(None,"Other","UTC","Other owner").unwrap();
        let other_agent=e.add_member(&other.id,"Other agent","agent","","","",None).unwrap();
        assert!(e.oauth_authorize_at(&c,&g.id,CHALLENGE,NOW).is_err());
        assert!(e.oauth_authorize_at(&c,&other_owner.id,CHALLENGE,NOW).is_err());
        for id in [&o.id,&g.id,&other_agent.id]{
            let mut wrong=c.clone();wrong.agent_id=id.clone();
            assert!(e.oauth_authorize_at(&wrong,&o.id,CHALLENGE,NOW).is_err());
        }
        let k=code(&e,&c,&o,NOW);
        assert!(e.oauth_exchange_at(&c,"other",&c.redirect_uri,&c.resource,&k,VERIFIER,NOW).is_err());
        assert!(e.oauth_exchange_at(&c,&c.client_id,"https://wrong.example.test/",&c.resource,&k,VERIFIER,NOW).is_err());
        assert!(e.oauth_exchange_at(&c,&c.client_id,&c.redirect_uri,"https://wrong.example.test/mcp",&k,VERIFIER,NOW).is_err());
        assert!(e.oauth_exchange_at(&c,&c.client_id,&c.redirect_uri,&c.resource,&k,&"x".repeat(43),NOW).is_err());
        assert!(exchange(&e,&c,&k,NOW+CODE_TTL).is_err());
        let k=code(&e,&c,&o,NOW);
        let t=exchange(&e,&c,&k,NOW+CODE_TTL-1).unwrap();
        let issued=NOW+CODE_TTL-1;
        assert_eq!(t.expires_in,ACCESS_TTL);
        assert_eq!(t.scope,SCOPE);
        assert_eq!(t.token_type,"Bearer");
        let (room,member)=e.oauth_resolve_at(&c,&t.access_token,issued).unwrap().unwrap();
        assert_eq!((&room.id,&member.id),(&c.room_id,&c.agent_id));
        assert_eq!(member.kind,"agent");assert!(member.api_key.is_none() && room.key.is_empty());
        assert!(e.resolve_token(&t.access_token).unwrap().is_none());
        assert!(e.resolve_token(&t.refresh_token).unwrap().is_none());
        assert!(e.resolve_token(&k).unwrap().is_none());
        assert!(e.resolve_token(a.api_key.as_deref().unwrap()).unwrap().is_some());
        assert!(!resolve(&e,&c,&k,issued) && !resolve(&e,&c,&t.refresh_token,issued));
        assert!(!resolve(&e,&c,a.api_key.as_deref().unwrap(),issued));
        assert!(resolve(&e,&c,&t.access_token,issued+ACCESS_TTL-1));
        assert!(!resolve(&e,&c,&t.access_token,issued+ACCESS_TTL));
        let mut wrong=c.clone();wrong.resource="https://wrong.example.test/mcp".into();
        assert!(!resolve(&e,&wrong,&t.access_token,issued));
        assert!(exchange(&e,&wrong,&k,issued).is_err());
        let mut wrong=c.clone();wrong.agent_id=other_agent.id;
        assert!(!resolve(&e,&wrong,&t.access_token,issued));
        let mut wrong=c.clone();wrong.room_id=other.id;
        assert!(!resolve(&e,&wrong,&t.access_token,issued));

        // Actual repeat valid code must not produce a second grant and revokes family.
        assert!(exchange(&e,&c,&k,issued+1).is_err());
        assert!(!resolve(&e,&c,&t.access_token,issued+1));
        assert!(refresh(&e,&c,&t.refresh_token,issued+1).is_err());

        let k=code(&e,&c,&o,NOW);
        let t=exchange(&e,&c,&k,NOW).unwrap();
        assert!(e.oauth_refresh_at(&c,"other",&c.resource,&t.refresh_token,NOW+1).is_err());
        assert!(e.oauth_refresh_at(&c,&c.client_id,"https://wrong.example.test/mcp",&t.refresh_token,NOW+1).is_err());
        let t2=refresh(&e,&c,&t.refresh_token,NOW+1).unwrap();
        assert!(!resolve(&e,&c,&t.access_token,NOW+1));
        assert!(resolve(&e,&c,&t2.access_token,NOW+1));
        assert_ne!(t.refresh_token,t2.refresh_token);
        assert!(refresh(&e,&c,&t.refresh_token,NOW+2).is_err());
        assert!(!resolve(&e,&c,&t2.access_token,NOW+2));
        assert!(refresh(&e,&c,&t2.refresh_token,NOW+2).is_err());

        let k=code(&e,&c,&o,NOW);
        let t=exchange(&e,&c,&k,NOW).unwrap();
        assert!(refresh(&e,&c,&t.refresh_token,NOW+IDLE_TTL).is_err());
        let mut t=exchange(&e,&c,&code(&e,&c,&o,NOW),NOW).unwrap();
        for day in [6,12,18,24,29] {
            t=refresh(&e,&c,&t.refresh_token,NOW+day*86400).unwrap();
        }
        let t2=refresh(&e,&c,&t.refresh_token,NOW+FAMILY_TTL-1).unwrap();
        assert_eq!(t2.expires_in,1);
        assert!(resolve(&e,&c,&t2.access_token,NOW+FAMILY_TTL-1));
        assert!(!resolve(&e,&c,&t2.access_token,NOW+FAMILY_TTL));
        assert!(refresh(&e,&c,&t2.refresh_token,NOW+FAMILY_TTL).is_err());
    }

    #[test]
    fn oauth_revoke_credentials_removal_and_at_rest_digests() {
        let (e,c,o,a)=fixture(":memory:");
        let k=code(&e,&c,&o,NOW);
        let t=exchange(&e,&c,&k,NOW).unwrap();
        let (cd,ad):(Vec<u8>,Vec<u8>)=e.conn.query_row("SELECT code_digest,access_digest FROM oauth_grants WHERE code_digest=?",params![digest(&k)],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        let rd:Vec<u8>=e.conn.query_row("SELECT digest FROM oauth_refresh_tokens",[],|r|r.get(0)).unwrap();
        assert_eq!(cd,digest(&k));assert_eq!(ad,digest(&t.access_token));assert_eq!(rd,digest(&t.refresh_token));
        assert_ne!(cd,k.as_bytes());assert_ne!(ad,t.access_token.as_bytes());assert_ne!(rd,t.refresh_token.as_bytes());
        assert!(e.oauth_revoke(&c,"other",&t.refresh_token).is_err());
        assert!(resolve(&e,&c,&t.access_token,NOW));
        e.oauth_revoke(&c,&c.client_id,"unknown").unwrap();
        e.oauth_revoke(&c,&c.client_id,&t.refresh_token).unwrap();
        e.oauth_revoke(&c,&c.client_id,&t.refresh_token).unwrap();
        assert!(!resolve(&e,&c,&t.access_token,NOW));
        assert!(refresh(&e,&c,&t.refresh_token,NOW).is_err());
        let t=exchange(&e,&c,&code(&e,&c,&o,NOW),NOW).unwrap();
        e.oauth_revoke(&c,&c.client_id,&t.access_token).unwrap();
        assert!(!resolve(&e,&c,&t.access_token,NOW));
        assert!(refresh(&e,&c,&t.refresh_token,NOW).is_err());
        let t=exchange(&e,&c,&code(&e,&c,&o,NOW),NOW).unwrap();
        e.replace_agent_key(&c.room_id,&o.id,&a.id).unwrap();
        assert!(!resolve(&e,&c,&t.access_token,NOW));
        assert!(refresh(&e,&c,&t.refresh_token,NOW).is_err());
        let t=exchange(&e,&c,&code(&e,&c,&o,NOW),NOW).unwrap();
        // Ordinary native membership deletion enforces FK cascade.
        e.conn.execute("DELETE FROM members WHERE id=?",params![a.id]).unwrap();
        assert!(!resolve(&e,&c,&t.access_token,NOW));
        assert!(refresh(&e,&c,&t.refresh_token,NOW).is_err());
        let n:i64=e.conn.query_row("SELECT COUNT(*) FROM oauth_grants",[],|r|r.get(0)).unwrap();
        assert_eq!(n,0);
    }

    #[test]
    fn owner_connection_metadata_and_precise_revocation_with_rolling_idle() {
        let (e,c,o,a)=fixture(":memory:");
        let guest=e.add_human_guest(&c.room_id,&o.id,"Guest","").unwrap().0;
        let (outside,outside_owner)=e.create_room(None,"Outside","UTC","Outside owner").unwrap();
        let other=e.add_member(&outside.id,"Other agent","agent","","","",None).unwrap();
        let mut outside_cfg=c.clone();outside_cfg.room_id=outside.id;outside_cfg.agent_id=other.id;
        let outside_tokens=exchange(&e,&outside_cfg,&code(&e,&outside_cfg,&outside_owner,NOW),NOW).unwrap();

        let one=exchange(&e,&c,&code(&e,&c,&o,NOW),NOW).unwrap();
        let two=exchange(&e,&c,&code(&e,&c,&o,NOW+1),NOW+1).unwrap();
        let rows=e.oauth_list_grants_at(&c,&o.id,NOW+1).unwrap();
        assert_eq!(rows.len(),2);
        assert_eq!(rows[0].issued_at,Some(NOW+1));
        assert_eq!(rows[0].idle_expires_at,NOW+1+IDLE_TTL);
        assert_eq!(rows[0].absolute_expires_at,NOW+1+FAMILY_TTL);
        assert_eq!(rows[0].last_refreshed_at,None);
        assert_eq!(rows[0].status,"active");
        assert!(!rows[0].revoked);
        let first_id=rows[1].id.clone();
        let second_id=rows[0].id.clone();
        let encoded=serde_json::to_value(&rows).unwrap();
        let keys:std::collections::BTreeSet<_>=encoded[0].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys,["id","client_id","room_id","agent_id","issued_at","last_refreshed_at",
            "idle_expires_at","absolute_expires_at","revoked","status"].into_iter().collect());
        let json=encoded.to_string();
        assert!(!json.contains(&one.access_token) && !json.contains(&one.refresh_token));
        for denied in [&guest.id,&a.id,&outside_owner.id] {
            assert_eq!(e.oauth_list_grants_at(&c,denied,NOW).err().unwrap().status,403);
            assert_eq!(e.oauth_revoke_grant(&c,denied,&first_id).err().unwrap().status,403);
        }
        assert_eq!(e.oauth_revoke_grant(&outside_cfg,&outside_owner.id,&first_id).err().unwrap().status,404);
        let mut changed=c.clone();changed.client_id="different".into();
        assert!(e.oauth_list_grants_at(&changed,&o.id,NOW).unwrap().is_empty());
        assert_eq!(e.oauth_revoke_grant(&changed,&o.id,&first_id).err().unwrap().status,404);
        e.oauth_revoke_grant(&c,&o.id,&first_id).unwrap();
        e.oauth_revoke_grant(&c,&o.id,&first_id).unwrap();
        assert!(!resolve(&e,&c,&one.access_token,NOW+1));
        assert!(refresh(&e,&c,&one.refresh_token,NOW+1).is_err());
        assert!(resolve(&e,&c,&two.access_token,NOW+1));
        assert!(resolve(&e,&outside_cfg,&outside_tokens.access_token,NOW+1));
        let rows=e.oauth_list_grants_at(&c,&o.id,NOW+1).unwrap();
        assert_eq!(rows[1].id,first_id);
        assert_eq!(rows[1].status,"revoked");
        assert!(rows[1].revoked);
        let rolled=NOW+1+IDLE_TTL-1;
        let two=refresh(&e,&c,&two.refresh_token,rolled).unwrap();
        let row=e.oauth_list_grants_at(&c,&o.id,rolled).unwrap().into_iter().find(|g|g.id==second_id).unwrap();
        assert_eq!(row.last_refreshed_at,Some(rolled));
        assert_eq!(row.idle_expires_at,rolled+IDLE_TTL);
        assert_eq!(row.absolute_expires_at,NOW+1+FAMILY_TTL);
        assert!(resolve(&e,&c,&two.access_token,rolled+ACCESS_TTL-1));
        assert!(!resolve(&e,&c,&two.access_token,rolled+ACCESS_TTL));
        assert!(refresh(&e,&c,&two.refresh_token,rolled+IDLE_TTL).is_err());
        let expired=e.oauth_list_grants_at(&c,&o.id,rolled+IDLE_TTL).unwrap().into_iter().find(|g|g.id==second_id).unwrap();
        assert_eq!(expired.status,"expired");
        let pending_code=code(&e,&c,&o,rolled+IDLE_TTL);
        let pending=e.oauth_list_grants_at(&c,&o.id,rolled+IDLE_TTL).unwrap().into_iter().next().unwrap();
        assert_eq!(pending.status,"pending");
        e.oauth_revoke_grant(&c,&o.id,&pending.id).unwrap();
        assert!(exchange(&e,&c,&pending_code,rolled+IDLE_TTL).is_err());
    }

    #[test]
    fn legacy_p6_expiry_migration_never_extends_old_grant_and_is_idempotent() {
        // Construct exact previous schema, then populate one previously issued
        // grant using genuine old digest format and old fixed 24h deadline.
        let e=Engine::new(":memory:",0).unwrap();
        let old_schema=SCHEMA.replace("  idle_expires INTEGER,\n","").replace("  issued_at INTEGER,\n","").replace("  last_refreshed_at INTEGER,\n","");
        e.conn.execute_batch(&old_schema).unwrap();
        let (r,o)=e.create_room(None,"Legacy room","UTC","Owner").unwrap();
        let a=e.add_member(&r.id,"Legacy agent","agent","","","",None).unwrap();
        let c=OAuthConfig{issuer:"https://legacy.example.test".into(),resource:"https://legacy.example.test/mcp".into(),
            client_id:"legacy-client".into(),redirect_uri:"https://client.example.test/callback".into(),room_id:r.id,agent_id:a.id.clone()};
        let id=random_token("g_").unwrap();let k=random_token("om_oauth_c_").unwrap();
        let access=random_token("om_oauth_a_").unwrap();let refresh_token=random_token("om_oauth_r_").unwrap();
        let old_cap=NOW+86400;
        e.conn.execute("INSERT INTO oauth_grants(id,room_id,agent_id,binding,credential_digest,code_digest,challenge,
            code_expires,consumed,family_expires,access_digest,access_expires,generation) VALUES(?,?,?,?,?,?,?,?,1,?,?,?,1)",
            params![id,c.room_id,c.agent_id,c.binding(),digest(a.api_key.as_deref().unwrap()),digest(&k),CHALLENGE,NOW+120,old_cap,digest(&access),NOW+600]).unwrap();
        e.conn.execute("INSERT INTO oauth_refresh_tokens(digest,grant_id,generation) VALUES(?,?,1)",params![digest(&refresh_token),id]).unwrap();
        e.oauth_init().unwrap();e.oauth_init().unwrap();
        let row=e.oauth_list_grants_at(&c,&o.id,NOW).unwrap().pop().unwrap();
        assert_eq!(row.issued_at,None);
        assert_eq!(row.last_refreshed_at,None);
        assert_eq!((row.idle_expires_at,row.absolute_expires_at),(old_cap,old_cap));
        assert!(resolve(&e,&c,&access,NOW));
        let issued=refresh(&e,&c,&refresh_token,old_cap-1).unwrap();
        assert_eq!(issued.expires_in,1);
        let row=e.oauth_list_grants_at(&c,&o.id,old_cap-1).unwrap().pop().unwrap();
        assert_eq!(row.last_refreshed_at,Some(old_cap-1));
        assert_eq!((row.idle_expires_at,row.absolute_expires_at),(old_cap,old_cap));
        assert!(resolve(&e,&c,&issued.access_token,old_cap-1));
        assert!(!resolve(&e,&c,&issued.access_token,old_cap));
        assert!(refresh(&e,&c,&issued.refresh_token,old_cap).is_err());
        // A subsequent ordinary grant gets new time policy, not the migrated one.
        let now=old_cap+1;
        let _=exchange(&e,&c,&code(&e,&c,&o,now),now).unwrap();
        let rows=e.oauth_list_grants_at(&c,&o.id,now).unwrap();
        assert_eq!(rows[0].idle_expires_at,now+IDLE_TTL);
        assert_eq!(rows[0].absolute_expires_at,now+FAMILY_TTL);
        // Corrupt/new schema missing a deadline fails startup, rather than extending.
        e.conn.execute("UPDATE oauth_grants SET idle_expires=NULL WHERE id=?",params![id]).unwrap();
        assert!(e.oauth_init().is_err());
    }

    #[test]
    fn oauth_atomic_code_and_refresh_races_across_connections() {
        use std::sync::{Arc,Barrier};
        struct Work(std::path::PathBuf);
        impl Drop for Work{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
        let work=Work(std::env::temp_dir().join(random_token("oauth-fixture-").unwrap()));
        std::fs::create_dir(&work.0).unwrap();
        let path=work.0.join("fixture.sqlite");
        let (e,c,o,_)=fixture(path.to_str().unwrap());
        let k=code(&e,&c,&o,NOW);
        let parallel=|token:String,is_refresh:bool| {
            let barrier=Arc::new(Barrier::new(2));
            let mut jobs=vec![];
            for _ in 0..2 {
                let p=path.clone();let b=barrier.clone();let cfg=c.clone();let t=token.clone();
                jobs.push(std::thread::spawn(move||{
                    let e=Engine::new(p.to_str().unwrap(),0).unwrap();
                    b.wait();
                    if is_refresh {refresh(&e,&cfg,&t,NOW+1)} else {exchange(&e,&cfg,&t,NOW)}
                }));
            }
            jobs.into_iter().map(|j|j.join().unwrap()).collect::<Vec<_>>()
        };
        let results=parallel(k,false);
        assert_eq!(results.iter().filter(|r|r.is_ok()).count(),1);
        assert_eq!(results.iter().filter(|r|r.as_ref().err().is_some_and(|err|err.message=="invalid_grant")).count(),1);
        let issued=results.into_iter().find_map(Result::ok).unwrap();
        assert!(!resolve(&e,&c,&issued.access_token,NOW));
        let t=exchange(&e,&c,&code(&e,&c,&o,NOW),NOW).unwrap();
        let results=parallel(t.refresh_token,true);
        assert_eq!(results.iter().filter(|r|r.is_ok()).count(),1);
        assert_eq!(results.iter().filter(|r|r.as_ref().err().is_some_and(|err|err.message=="invalid_grant")).count(),1);
        let issued=results.into_iter().find_map(Result::ok).unwrap();
        assert!(!resolve(&e,&c,&issued.access_token,NOW+1));
        assert!(refresh(&e,&c,&issued.refresh_token,NOW+1).is_err());
    }
}
