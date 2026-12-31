// Explicitly configured public OAuth clients, private stock only. Optional
// constrained DCR compatibility; no remote metadata fetch/provider secrets.
use crate::{Engine, Reply, json_reply};
use crate::engine::{AResult, AppError, Room, Member};
use rand::{rngs::OsRng,RngCore};
use crate::oauth::{OAuthConfig, SCOPE, valid_challenge};
use serde::{Deserialize,Deserializer,de::{IgnoredAny,MapAccess,Visitor}};
use serde_json::{json,Value};
use sha2::{Sha256,Digest};
use subtle::ConstantTimeEq;
use std::{collections::HashMap,io::Read,path::Path,sync::Mutex,time::{Duration,Instant}};
use tiny_http::Request;

const COOKIE:&str="__Secure-openmoot-oauth";
const LIMIT:usize=16_384;
const EXP:Duration=Duration::from_secs(300);
const CAP:usize=64;
const BAD_CONFIG:&str="Invalid private OAuth config; exact canonical HTTPS issuer/resource, existing room, and explicit public client or callback allowlist required.";
const POLICY:&str="default-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'; style-src 'none'";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyConfigFile { issuer:String, resource:String, client_id:String, redirect_uri:String, room_id:String, agent_id:String }
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientConfig { client_id:String, redirect_uri:String, #[serde(default)] provider:Option<String> }
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
struct RedirectRule{redirect_uri:String,#[serde(default)] provider:Option<String>}
#[derive(Deserialize)]
#[serde(untagged)]
enum RedirectInput{Uri(String),Rule(RedirectRule)}
fn provider_valid(p:Option<&str>)->bool{p.is_none_or(|v|matches!(v,"chatgpt"|"codex"|"opencode"|"claude-code"|"claude-managed"|"gemini-cli"|"custom"|"managed-other"))}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MultiConfigFile { issuer:String, resource:String, room_id:String, clients:Vec<ClientConfig>, #[serde(default)] dynamic_redirects:Vec<RedirectInput> }
// RFC 7591 clients may send unfamiliar optional metadata. It is not an
// authorization policy: only the exact fields below are understood/used.
// Reject duplicates, bounded field-count/name violations and explicit
// unsupported security requests; discard all other values without storing,
// returning, displaying, dereferencing, or logging them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    redirect_uris:Vec<String>,token_endpoint_auth_method:String,grant_types:Vec<String>,
    response_types:Vec<String>,client_name:Option<String>,application_type:Option<String>,scope:Option<String>,
}
fn registration_field(name:&str)->bool{
    matches!(name,"redirect_uris"|"token_endpoint_auth_method"|"grant_types"|"response_types"|"client_name"|"application_type"|"scope")
}
fn unsupported_registration_flag(name:&str)->bool{
    matches!(name,"dpop_bound_access_tokens"|"tls_client_certificate_bound_access_tokens"|
        "require_pushed_authorization_requests"|"require_signed_request_object")
}
fn unsupported_registration_security(name:&str)->bool{
    // JSON field names are case-sensitive. Do not let case variants of a
    // recognized security field or unsupported protocol request masquerade
    // as harmless extension metadata.
    let name=name.to_ascii_lowercase();
    matches!(name.as_str(),
        "redirect_uris"|"redirect_uri"|"token_endpoint_auth_method"|"token_endpoint_auth_methods_supported"|
        "token_endpoint_authentication_method"|"token_endpoint_auth_signing_alg"|"grant_types"|"grant_type"|
        "response_types"|"response_type"|"application_type"|"scope"|
        "client_id"|"client_secret"|"client_secret_expires_at"|"client_id_issued_at"|
        "client_assertion"|"client_assertion_type"|"registration_access_token"|"registration_client_uri"|
        "software_statement"|"jwks"|"jwks_uri"|"resource"|"resource_uri"|"audience"|"audiences"|
        "issuer"|"authorization_servers"|"authorization_details"|"code_challenge"|"code_challenge_method"|
        "code_verifier"|"code_challenge_methods_supported"|"require_pkce"|
        "request"|"request_uri"|"request_uris"|"response_mode"|"response_modes"|
        "client_id_metadata_document"|"client_id_metadata_document_url"|"client_id_metadata_document_uri"|"metadata_url"|
        "subject_type"|"sector_identifier_uri"|"default_max_age"|"require_auth_time"|"default_acr_values"|
        "initiate_login_uri"|"post_logout_redirect_uri"|"post_logout_redirect_uris"|
        "frontchannel_logout_uri"|"backchannel_logout_uri")
    || unsupported_registration_flag(&name)
    || name.starts_with("tls_client_auth_") || name.starts_with("id_token_")
    || name.starts_with("userinfo_") || name.starts_with("request_object_")
    || name.starts_with("authorization_signed_") || name.starts_with("authorization_encrypted_")
    || name.starts_with("backchannel_authentication_") || name.starts_with("backchannel_token_")
}
struct RegistrationFields(serde_json::Map<String,Value>);
impl<'de> Deserialize<'de> for RegistrationFields {
    fn deserialize<D:Deserializer<'de>>(deserializer:D)->Result<Self,D::Error>{
        struct FieldsVisitor;
        impl<'de> Visitor<'de> for FieldsVisitor {
            type Value=RegistrationFields;
            fn expecting(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("bounded registration metadata object")}
            fn visit_map<M:MapAccess<'de>>(self,mut map:M)->Result<Self::Value,M::Error>{
                let mut accepted=serde_json::Map::new();
                let mut seen=std::collections::HashSet::new();
                while let Some(name)=map.next_key::<String>()?{
                    if seen.len()>=64||!safe_text(&name,128)||!seen.insert(name.clone()){
                        return Err(serde::de::Error::custom("invalid registration field names"));
                    }
                    if registration_field(&name){
                        accepted.insert(name,map.next_value::<Value>()?);
                    }else if unsupported_registration_flag(&name){
                        // Explicitly disabled optional protections do not
                        // request unsupported enforcement. True, null or
                        // nonboolean values are rejected. PKCE is mandatory
                        // independently and cannot be configured here.
                        if map.next_value::<bool>()?{
                            return Err(serde::de::Error::custom("unsupported registration requirement"));
                        }
                    }else if unsupported_registration_security(&name){
                        return Err(serde::de::Error::custom("unsupported registration metadata"));
                    }else{
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(RegistrationFields(accepted))
            }
        }
        deserializer.deserialize_map(FieldsVisitor)
    }
}
fn parse_registration(raw:&[u8])->Option<Registration>{
    let RegistrationFields(fields)=serde_json::from_slice::<RegistrationFields>(raw).ok()?;
    serde_json::from_value(Value::Object(fields)).ok()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ConfigFile { Legacy(LegacyConfigFile), Multi(MultiConfigFile) }
#[derive(Clone)]
struct AgentChoice { id:String, name:String, stamp:[u8;32] }
#[derive(Clone)]
struct Identified { owner_id:String, agents:Vec<AgentChoice>, room_name:String, room_code:String, owner_name:String }
struct Pending {
    binding:String, csrf:String, state:String, challenge:String, expires:Instant,
    cfg:OAuthConfig, identified:Option<Identified>,
}
pub(crate) struct OAuthHttp {
    pub(crate) cfg:OAuthConfig,
    authority:String,
    clients:Vec<ClientConfig>,
    dynamic_redirects:Vec<RedirectRule>,
    pinned:bool,
    pending:Mutex<HashMap<String,Pending>>,
}

fn canonical_authority(s:&str)->Option<&str> {
    if s.len()>253 || !s.is_ascii() {return None;}
    let (host,port)=match s.split_once(':') {
        Some((h,p))=>{let n=p.parse::<u16>().ok()?;if n==0 || n.to_string()!=p {return None;} (h,Some(p))},
        None=>(s,None),
    };
    if port==Some("443") {return None;} // canonical default port omitted
    if host.is_empty() || host.split('.').any(|l| l.is_empty()||l.len()>63||
        !l.as_bytes()[0].is_ascii_alphanumeric()||!l.as_bytes()[l.len()-1].is_ascii_alphanumeric()||
        !l.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'-')) {return None;}
    // Explicitly restricted to canonical ASCII DNS or canonical IPv4, not ambiguous IP forms.
    if host.bytes().all(|b|b.is_ascii_digit()||b==b'.') && host.parse::<std::net::Ipv4Addr>().is_err(){return None;}
    // Browsers can interpret a final numeric or hexadecimal label as an IPv4 literal.
    if host.parse::<std::net::Ipv4Addr>().is_err() {
        let last=host.rsplit('.').next()?;
        if last.bytes().all(|b|b.is_ascii_digit()) || (last.starts_with("0x")&&last[2..].bytes().all(|b|b.is_ascii_hexdigit())) {return None;}
    }
    Some(s)
}
fn https_origin(s:&str)->Option<&str> {canonical_authority(s.strip_prefix("https://")?)}
fn valid_redirect(s:&str)->bool {
    let Some(rest)=s.strip_prefix("https://") else{return false};
    let Some((authority,path))=rest.split_once('/') else{return false};
    canonical_authority(authority).is_some() && path.len()<=1024 && !path.is_empty() &&
        path.split('/').all(|p|!p.is_empty() && p!="." && p!=".." &&
            p.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'|b'.'|b'~')))
}
fn safe_text(s:&str,max:usize)->bool {!s.is_empty()&&s.len()<=max&&!s.chars().any(char::is_control)}
// Optional OIDC UI-language preference sent by managed OAuth clients. We
// don't implement localized consent or use this hint for identity: only admit
// a bounded language-tag list and discard it after input validation.
fn valid_ui_locales(s:&str)->bool {
    s.len()<=128 && s.split(' ').all(|tag|{
        let mut parts=tag.split('-');
        let language=parts.next().unwrap_or("");
        (1..=8).contains(&language.len()) && language.bytes().all(|b|b.is_ascii_alphabetic()) &&
            parts.all(|part|(1..=8).contains(&part.len())&&part.bytes().all(|b|b.is_ascii_alphanumeric()))
    })
}
fn ct(a:&str,b:&str)->bool {a.as_bytes().ct_eq(b.as_bytes()).into()}
fn random_nonce()->Option<String>{let mut b=[0u8;32];OsRng.try_fill_bytes(&mut b).ok()?;Some(b.iter().map(|v|format!("{v:02x}")).collect())}
fn id_valid(s:&str)->bool {s.len()==64&&s.bytes().all(|b|matches!(b,b'0'..=b'9'|b'a'..=b'f'))}
fn html(s:&str)->String {
    let mut out=String::new();
    for c in s.chars(){match c{'&'=>out.push_str("&amp;"),'<'=>out.push_str("&lt;"),'>'=>out.push_str("&gt;"),'"'=>out.push_str("&quot;"),'\''=>out.push_str("&#39;"),_=>out.push(c)}}
    out
}
fn form_encode(s:&str)->String {
    let mut out=String::new();
    for b in s.bytes(){if b.is_ascii_alphanumeric()||matches!(b,b'-'|b'.'|b'_'|b'~'){out.push(b as char)}else{out.push_str(&format!("%{b:02X}"))}}
    out
}
fn decode(s:&str)->Option<String> {
    let bytes=s.as_bytes();let mut out=Vec::new();let mut i=0;
    while i<bytes.len(){match bytes[i]{
        b'%'=>{let h=bytes.get(i+1..i+3)?;let h=std::str::from_utf8(h).ok()?;out.push(u8::from_str_radix(h,16).ok()?);i+=3;},
        b'+'=>{out.push(b' ');i+=1;},b=>{out.push(b);i+=1;}
    }}
    let out=String::from_utf8(out).ok()?;
    if out.chars().any(char::is_control){return None;} Some(out)
}
type Fields=HashMap<String,String>;
fn fields(s:&str)->Option<Fields> {
    if s.is_empty() || s.len()>LIMIT{return None;}
    let mut out=Fields::new();
    for pair in s.split('&') {
        let (k,v)=pair.split_once('=')?;
        let k=decode(k)?;let v=decode(v)?;
        if k.is_empty()||k.len()>64||!k.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_') || out.insert(k,v).is_some(){return None;}
    }
    Some(out)
}
fn get<'a>(m:&'a Fields,k:&str)->&'a str {m.get(k).map(String::as_str).unwrap_or("")}
fn allowed(m:&Fields,keys:&[&str])->bool {m.keys().all(|k|keys.contains(&k.as_str()))}
fn single_header(req:&Request,name:&str)->Option<String> {
    let mut iter=req.headers().iter().filter(|h|h.field.as_str().as_str().eq_ignore_ascii_case(name));
    let value=iter.next()?.value.as_str().to_string();if iter.next().is_some(){None}else{Some(value)}
}
fn absent_header(req:&Request,name:&str)->bool {!req.headers().iter().any(|h|h.field.as_str().as_str().eq_ignore_ascii_case(name))}
fn cookie_binding(req:&Request)->Option<String> {
    let h=single_header(req,"Cookie")?;let mut hit=None;
    for part in h.split(';') {
        let (k,v)=part.trim().split_once('=')?;
        if k==COOKIE{if hit.is_some()||!id_valid(v){return None;}hit=Some(v.to_string())}
    }
    hit
}
fn body(req:&mut Request)->Option<Fields> {
    let content=single_header(req,"Content-Type")?;
    let mut types=content.split(';');if !types.next()?.trim().eq_ignore_ascii_case("application/x-www-form-urlencoded"){return None;}
    if let Some(p)=types.next(){if !p.trim().eq_ignore_ascii_case("charset=utf-8") || types.next().is_some(){return None;}}
    let mut raw=Vec::new(); req.as_reader().take((LIMIT+1) as u64).read_to_end(&mut raw).ok()?;
    if raw.len()>LIMIT{return None;}
    fields(std::str::from_utf8(&raw).ok()?)
}
fn headers()->Vec<(String,String)> {
    vec![("Content-Security-Policy".into(),POLICY.into()),("Referrer-Policy".into(),"no-referrer".into()),
         ("Cache-Control".into(),"no-store".into()),("Pragma".into(),"no-cache".into())]
}
fn err(status:u16,error:&str)->Reply {json_reply(status,&json!({"error":error}),&headers())}
fn html_reply(title:&str,content:String,extra:Vec<(String,String)>)->Reply {
    let mut h=headers();
    // HTML navigation forms must send the browser-generated Origin on a same-site
    // POST. "no-referrer" causes Chromium to send Origin:null. Expose at most
    // the origin, never the request path/query. JSON and redirects remain no-referrer.
    for (name,value) in &mut h { if name=="Referrer-Policy" {*value="strict-origin".into();} }
    h.extend(extra);
    Reply{status:200,content_type:"text/html; charset=utf-8",
        body:format!("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{}</title><main><h1>{}</h1>{}</main></html>",html(title),html(title),content).into_bytes(),headers:h}
}
fn hidden(name:&str,value:&str)->String {format!("<input type=\"hidden\" name=\"{}\" value=\"{}\">",name,html(value))}
fn cookie(value:&str)->(String,String) {("Set-Cookie".into(),format!("{COOKIE}={value}; Path=/oauth/; Secure; HttpOnly; SameSite=Strict; Max-Age=300"))}
fn clear_cookie()->(String,String) {("Set-Cookie".into(),format!("{COOKIE}=; Path=/oauth/; Secure; HttpOnly; SameSite=Strict; Max-Age=0"))}
fn stamp(r:&Room,o:&Member,a:&Member)->[u8;32] {
    let mut h=Sha256::new();for v in [&r.id,&r.code,&r.name,&r.key,&o.id,&o.name,&a.id,&a.name]{
        h.update((v.len() as u64).to_be_bytes());h.update(v.as_bytes());
    }
    for k in [&o.api_key,&a.api_key] {if let Some(k)=k {h.update((k.len() as u64).to_be_bytes());h.update(k.as_bytes());}else{h.update(0u64.to_be_bytes());}}
    h.finalize().into()
}

impl OAuthHttp {
    pub(crate) fn load(path:&Path,e:&Engine,expected_room_code:&str)->Result<Self,String>{
        if !path.is_absolute(){return Err(BAD_CONFIG.into())}
        let meta=std::fs::symlink_metadata(path).map_err(|_|BAD_CONFIG.to_string())?;
        if !meta.is_file()||meta.len()>LIMIT as u64 {return Err(BAD_CONFIG.into());}
        #[cfg(unix)] {use std::os::unix::fs::PermissionsExt;if meta.permissions().mode()&0o022!=0{return Err(BAD_CONFIG.into());}}
        let mut raw=Vec::new();std::fs::File::open(path).map_err(|_|BAD_CONFIG.to_string())?.take((LIMIT+1)as u64).read_to_end(&mut raw).map_err(|_|BAD_CONFIG.to_string())?;
        if raw.len()>LIMIT{return Err(BAD_CONFIG.into());}
        let parsed:ConfigFile=serde_json::from_slice(&raw).map_err(|_|BAD_CONFIG.to_string())?;
        let (issuer,resource,room_id,agent_id,clients,dynamic_redirects,pinned)=match parsed{
            ConfigFile::Legacy(c)=>(c.issuer,c.resource,c.room_id,c.agent_id,vec![ClientConfig{client_id:c.client_id,redirect_uri:c.redirect_uri,provider:None}],vec![],true),
            ConfigFile::Multi(c)=>(c.issuer,c.resource,c.room_id,String::new(),c.clients,c.dynamic_redirects.into_iter().map(|r|match r{RedirectInput::Uri(redirect_uri)=>RedirectRule{redirect_uri,provider:None},RedirectInput::Rule(r)=>r}).collect::<Vec<_>>(),false),
        };
        let authority=https_origin(&issuer).ok_or_else(||BAD_CONFIG.to_string())?.to_string();
        if resource!=format!("{}/mcp",issuer)||!safe_text(&room_id,128)||
            (clients.is_empty()&&dynamic_redirects.is_empty())||clients.len()>16||dynamic_redirects.len()>8||
            clients.iter().any(|c|!safe_text(&c.client_id,256)||!valid_redirect(&c.redirect_uri)||!provider_valid(c.provider.as_deref())||(!pinned&&c.client_id.starts_with("om_client_")))||
            clients.iter().enumerate().any(|(i,c)|clients[..i].iter().any(|x|x.client_id==c.client_id))||
            dynamic_redirects.iter().enumerate().any(|(i,r)|!valid_redirect(&r.redirect_uri)||!provider_valid(r.provider.as_deref())||dynamic_redirects[..i].iter().any(|x|x.redirect_uri==r.redirect_uri)){
            return Err(BAD_CONFIG.into());
        }
        let room=e.get_room_by_id(&room_id).map_err(|_|BAD_CONFIG.to_string())?.ok_or_else(||BAD_CONFIG.to_string())?;
        if room.code!=expected_room_code{return Err(BAD_CONFIG.into());}
        if pinned {
            let agent=e.ensure_member(&room.id,&agent_id).map_err(|_|BAD_CONFIG.to_string())?;
            if agent.kind!="agent"||agent.api_key.is_none()||!safe_text(&agent_id,128){return Err(BAD_CONFIG.into());}
        }
        e.oauth_init().map_err(|_|"OAuth storage initialization failed.".to_string())?;
        if !dynamic_redirects.is_empty(){e.oauth_init_registration().map_err(|_|"OAuth registration initialization failed.".to_string())?;}
        let (client_id,redirect_uri)=clients.first().map(|c|(c.client_id.clone(),c.redirect_uri.clone())).unwrap_or_default();
        Ok(Self{authority,pending:Mutex::new(HashMap::new()),cfg:OAuthConfig{issuer,resource,client_id,redirect_uri,room_id,agent_id},clients,dynamic_redirects,pinned})
    }
    fn current_clients(&self,e:&Engine)->AResult<Vec<ClientConfig>>{
        let mut clients=self.clients.clone();
        if !self.dynamic_redirects.is_empty(){
            clients.extend(e.oauth_registered_clients(&self.cfg)?.into_iter().filter_map(|(client_id,redirect_uri)|{let r=self.dynamic_redirects.iter().find(|r|r.redirect_uri==redirect_uri)?;client_id.starts_with("om_client_").then(||ClientConfig{client_id,redirect_uri,provider:r.provider.clone()})}));
        }
        Ok(clients)
    }
    fn cfg_for(&self,client:&ClientConfig,agent:&str)->OAuthConfig{
        let mut cfg=self.cfg.clone();cfg.client_id=client.client_id.clone();cfg.redirect_uri=client.redirect_uri.clone();cfg.agent_id=agent.into();cfg
    }
    fn client_eligible(&self,e:&Engine,provider:Option<&str>,agent:&str)->AResult<bool>{
        if !self.eligible(e,agent){return Ok(false)}
        Ok(provider.is_none()||e.contact_member_provider(&self.cfg.room_id,agent)?.as_deref()==provider)
    }
    fn match_binding(&self,e:&Engine,clients:&[ClientConfig],agent:&str,binding:&[u8])->AResult<Option<OAuthConfig>>{
        for c in clients{
            let cfg=self.cfg_for(c,agent);
            if cfg.binding().as_slice()==binding&&self.client_eligible(e,c.provider.as_deref(),agent)?{return Ok(Some(cfg));}
        }
        Ok(None)
    }
    pub(crate) fn config_for_token(&self,e:&Engine,token:&str)->AResult<Option<OAuthConfig>>{
        let Some((room,agent,binding))=e.oauth_binding_for_token(token)? else{return Ok(None)};
        if room!=self.cfg.room_id{return Ok(None)}
        self.match_binding(e,&self.current_clients(e)?,&agent,&binding)
    }
    fn eligible(&self,e:&Engine,agent:&str)->bool{
        (!self.pinned||agent==self.cfg.agent_id)&&e.ensure_member(&self.cfg.room_id,agent).is_ok_and(|m|m.kind=="agent"&&m.api_key.as_deref().is_some_and(|k|!k.is_empty()))
    }
    pub(crate) fn capability(&self,e:&Engine,room:&str,agent:Option<&str>)->AResult<Value>{
        if room!=self.cfg.room_id{return Ok(json!({"available":false,"reason":"not_configured","authorized":false}));}
        if agent.is_some_and(|a|!self.eligible(e,a)){return Ok(json!({"available":false,"reason":"agent_not_eligible","authorized":false}));}
        let mut clients=Vec::new();for c in &self.clients{
            if match agent{Some(a)=>self.client_eligible(e,c.provider.as_deref(),a)?,None=>true}{clients.push(c);}
        }
        let mut dcr_rules=Vec::new();for r in &self.dynamic_redirects{
            if match agent{Some(a)=>self.client_eligible(e,r.provider.as_deref(),a)?,None=>true}{dcr_rules.push(r);}
        }
        let dcr=!dcr_rules.is_empty();
        if clients.is_empty()&&!dcr{return Ok(json!({"available":false,"reason":"agent_not_eligible","authorized":false}));}
        let mut registration=Vec::new();if !clients.is_empty(){registration.push("provided");}if dcr{registration.push("dcr");}
        let authorized=if let Some(agent)=agent{
            let mut active=false;
            for c in self.current_clients(e)?{if self.client_eligible(e,c.provider.as_deref(),agent)?&&e.oauth_binding_authorized(&self.cfg_for(&c,agent))?{active=true;break;}}
            active
        }else{false};
        let all_providers=["chatgpt","codex","opencode","claude-code","claude-managed","gemini-cli","custom","managed-other"];
        let eligible_providers=all_providers.into_iter().filter(|p|clients.iter().any(|c|c.provider.as_deref().is_none_or(|v|v==*p))||dcr_rules.iter().any(|r|r.provider.as_deref().is_none_or(|v|v==*p))).collect::<Vec<_>>();
        let dcr_eligible_providers=all_providers.into_iter().filter(|p|dcr_rules.iter().any(|r|r.provider.as_deref().is_none_or(|v|v==*p))).collect::<Vec<_>>();
        let mut v=json!({"available":true,"registration":registration,"resource":self.cfg.resource,"issuer":self.cfg.issuer,"eligible_providers":eligible_providers,"dcr_eligible_providers":dcr_eligible_providers,
            "agent_selection":if self.pinned{"pinned"}else{"owner"},"agent_id":if self.pinned{Some(&self.cfg.agent_id)}else{None},
            "clients":clients.iter().map(|c|json!({"client_id":c.client_id,"redirect_uri":c.redirect_uri,"provider":c.provider})).collect::<Vec<_>>(),"authorized":authorized});
        if dcr{v["registration_endpoint"]=json!(format!("{}/oauth/register",self.cfg.issuer));}
        Ok(v)
    }
    pub(crate) fn list_grants(&self,e:&Engine,owner:&str)->AResult<Value>{
        if e.ensure_member(&self.cfg.room_id,owner)?.kind!="owner"{return Err(AppError::new(403,"access_denied"));}
        if self.pinned{
            // Preserve the established six-field operator configuration and
            // exact owner management response for existing installations.
            let connections=e.oauth_list_grants(&self.cfg,owner)?;
            return Ok(json!({"connections":connections,"agent_name":e.ensure_member(&self.cfg.room_id,&self.cfg.agent_id)?.name,"room_id":self.cfg.room_id,"client_id":self.cfg.client_id}));
        }
        let clients=self.current_clients(e)?;let mut connections=Vec::new();
        for (agent,binding) in e.oauth_bindings_for_room(&self.cfg.room_id)?{
            let Some(cfg)=self.match_binding(e,&clients,&agent,&binding)? else{continue};
            let name=e.ensure_member(&cfg.room_id,&agent)?.name;
            for grant in e.oauth_list_grants(&cfg,owner)?{
                let mut v=serde_json::to_value(grant).map_err(|_|AppError::new(500,"server_error"))?;
                v["agent_name"]=json!(name);connections.push(v);
            }
        }
        connections.sort_by_key(|v|std::cmp::Reverse(v["issued_at"].as_i64().unwrap_or(0)));
        let truncated=connections.len()>512;connections.truncate(512);
        Ok(json!({"connections":connections,"truncated":truncated,"agent_name":if self.pinned{e.ensure_member(&self.cfg.room_id,&self.cfg.agent_id).ok().map(|m|m.name)}else{None},"room_id":self.cfg.room_id,"client_id":if self.pinned{Some(&self.cfg.client_id)}else{None}}))
    }
    pub(crate) fn revoke_grant(&self,e:&Engine,owner:&str,id:&str)->AResult<()>{
        if e.ensure_member(&self.cfg.room_id,owner)?.kind!="owner"{return Err(AppError::new(403,"access_denied"));}
        let (agent,binding)=e.oauth_binding_for_grant(&self.cfg.room_id,id)?.ok_or_else(||AppError::new(404,"not_found"))?;
        let cfg=self.match_binding(e,&self.current_clients(e)?,&agent,&binding)?.ok_or_else(||AppError::new(404,"not_found"))?;
        e.oauth_revoke_grant(&cfg,owner,id)
    }
    pub(crate) fn host_matches(&self,req:&Request)->bool {single_header(req,"Host").as_deref()==Some(self.authority.as_str())}
    pub(crate) fn resource_metadata_url(&self)->String{format!("{}/.well-known/oauth-protected-resource/mcp",self.cfg.issuer)}
    pub(crate) fn challenge_header(&self,error:Option<&str>)->(String,String){
        let error=match error {Some("invalid_token")=>", error=\"invalid_token\"",Some("insufficient_scope")=>", error=\"insufficient_scope\"",_=>""};
        ("WWW-Authenticate".into(),format!("Bearer resource_metadata=\"{}\", scope=\"{}\"{}",self.resource_metadata_url(),SCOPE,error))
    }
    fn redirect(&self,cfg:&OAuthConfig,state:&str,code:Result<&str,&str>,clear:bool)->Reply {
        let (kind,value)=match code {Ok(code)=>("code",code),Err(error)=>("error",error)};
        let location=format!("{}?{}={}&state={}&iss={}",cfg.redirect_uri,kind,form_encode(value),form_encode(state),form_encode(&self.cfg.issuer));
        let mut h=headers();h.push(("Location".into(),location));if clear {h.push(clear_cookie());}
        Reply{status:303,content_type:"text/plain; charset=utf-8",body:Vec::new(),headers:h}
    }
    fn metadata(&self,path:&str)->Reply {
        let mut m=if path=="/.well-known/oauth-authorization-server" {
            json!({"issuer":self.cfg.issuer,"authorization_endpoint":format!("{}/oauth/authorize",self.cfg.issuer),
             "token_endpoint":format!("{}/oauth/token",self.cfg.issuer),"revocation_endpoint":format!("{}/oauth/revoke",self.cfg.issuer),
             "response_types_supported":["code"],"response_modes_supported":["query"],"grant_types_supported":["authorization_code","refresh_token"],
             "token_endpoint_auth_methods_supported":["none"],"revocation_endpoint_auth_methods_supported":["none"],
             "code_challenge_methods_supported":["S256"],"scopes_supported":[SCOPE],"authorization_response_iss_parameter_supported":true})
        }else{json!({"resource":self.cfg.resource,"authorization_servers":[self.cfg.issuer],"scopes_supported":[SCOPE],"bearer_methods_supported":["header"]})};
        if path=="/.well-known/oauth-authorization-server"&&!self.dynamic_redirects.is_empty(){m["registration_endpoint"]=json!(format!("{}/oauth/register",self.cfg.issuer));}
        json_reply(200,&m,&headers())
    }
    fn authorize(&self,e:&Mutex<Engine>,req:&Request)->Reply {
        let Some(raw)=req.url().split_once('?').map(|x|x.1) else{return err(400,"invalid_request");};
        let Some(f)=fields(raw) else{return err(400,"invalid_request");};
        let clients=match e.lock(){Ok(e)=>match self.current_clients(&e){Ok(c)=>c,Err(_)=>return err(503,"server_error")},Err(_)=>return err(503,"server_error")};
        let Some(client)=clients.iter().find(|c|c.client_id==get(&f,"client_id")&&c.redirect_uri==get(&f,"redirect_uri")) else{return err(400,"invalid_request")};
        let cfg=self.cfg_for(client,&self.cfg.agent_id);
        let state=get(&f,"state");if !safe_text(state,1024){return err(400,"invalid_request");}
        if !allowed(&f,&["client_id","redirect_uri","response_type","state","scope","resource","code_challenge","code_challenge_method","ui_locales"])||
            f.get("ui_locales").is_some_and(|s|!valid_ui_locales(s))||
            get(&f,"response_type")!="code"||get(&f,"resource")!=self.cfg.resource||get(&f,"code_challenge_method")!="S256"||
            !valid_challenge(get(&f,"code_challenge")) {return self.redirect(&cfg,state,Err("invalid_request"),false);}
        if get(&f,"scope")!=SCOPE{return self.redirect(&cfg,state,Err("invalid_scope"),false);}
        let (Some(id),Some(csrf),Some(binding))=(random_nonce(),random_nonce(),random_nonce()) else{return err(503,"server_error");};
        let Ok(mut pending)=self.pending.lock() else{return err(503,"server_error");};
        let now=Instant::now();pending.retain(|_,p|p.expires>now);
        if pending.len()>=CAP{return self.redirect(&cfg,state,Err("temporarily_unavailable"),false);}
        pending.insert(id.clone(),Pending{binding:binding.clone(),csrf:csrf.clone(),state:state.into(),challenge:get(&f,"code_challenge").into(),expires:now+EXP,cfg:cfg.clone(),identified:None});
        let content=format!("<p>Client: <strong>{}</strong></p><p>Resource: <code>{}</code></p><p>Sign in privately as the owner of the configured room with your room code and your Owner key. An agent key or OAuth client ID cannot sign in as owner. The intended agent must already be registered in Contacts: finish the original private invitation only after the compatible connection route is confirmed. Signing in alone will not authorize the connection. You will select the registered agent and give explicit consent.</p><form method=\"post\" action=\"/oauth/identify\" autocomplete=\"off\">{}{}<p><label>Room code <input name=\"room_code\" type=\"text\" maxlength=\"64\" required></label></p><p><label>Owner key <input name=\"owner_key\" type=\"password\" maxlength=\"256\" autocomplete=\"off\" required></label></p><button type=\"submit\">Continue to consent</button></form>",
            html(&cfg.client_id),html(&self.cfg.resource),hidden("request_id",&id),hidden("csrf",&csrf));
        html_reply("Connect OpenMoot",content,vec![cookie(&binding)])
    }
    fn browser_form(&self,req:&mut Request)->Option<(String,Fields)> {
        if single_header(req,"Origin").as_deref()!=Some(self.cfg.issuer.as_str())||!absent_header(req,"Authorization"){return None;}
        let binding=cookie_binding(req)?;let f=body(req)?;Some((binding,f))
    }
    fn take(&self,f:&Fields,binding:&str,identified:bool)->Option<Pending>{
        let id=get(f,"request_id");let csrf=get(f,"csrf");
        if !id_valid(id)||!id_valid(csrf){return None;}
        let mut p=self.pending.lock().ok()?;let now=Instant::now();p.retain(|_,x|x.expires>now);
        let item=p.get(id)?;
        if !ct(&item.binding,binding)||!ct(&item.csrf,csrf)||item.identified.is_some()!=identified{return None;}
        p.remove(id)
    }
    fn identify(&self,e:&Mutex<Engine>,req:&mut Request)->Reply {
        let Some((binding,f))=self.browser_form(req) else{return err(400,"invalid_request");};
        if !allowed(&f,&["request_id","csrf","room_code","owner_key"]){return err(400,"invalid_request");}
        let Some(mut p)=self.take(&f,&binding,false) else{return err(400,"invalid_request");};
        let room_code=get(&f,"room_code");let key=get(&f,"owner_key");
        if !safe_text(room_code,64)||!safe_text(key,256){return err(403,"access_denied");}
        let Ok(e)=e.lock() else{return err(503,"server_error");};
        let Ok(Some((room,owner)))=e.resolve_token(key) else{return err(403,"access_denied");};
        if room.id!=self.cfg.room_id||room.code!=room_code||owner.kind!="owner"{return err(403,"access_denied");}
        let Ok(clients)=self.current_clients(&e) else{return err(503,"server_error")};
        let Some(client)=clients.iter().find(|c|c.client_id==p.cfg.client_id&&c.redirect_uri==p.cfg.redirect_uri)else{return err(403,"access_denied")};
        let Ok(members)=e.list_members(&room.id) else{return err(503,"server_error")};
        let mut agents=Vec::new();for a in members{
            if match self.client_eligible(&e,client.provider.as_deref(),&a.id){Ok(v)=>v,Err(_)=>return err(503,"server_error")}{agents.push(AgentChoice{id:a.id.clone(),name:a.name.clone(),stamp:stamp(&room,&owner,&a)});}
        }
        if agents.is_empty(){
            // The exact room owner and registered client have been verified.
            // Explain this expected workflow blocker without revealing whether
            // another room, contact or key exists to an unauthenticated caller.
            let mut reply=html_reply("No eligible agent to connect",
                "<p>This authorized room has no registered agent eligible for the selected OAuth client.</p><p>If its approved route is ready, complete the intended agent’s original private invitation once, then return to the client and start connection again. If it already joined, keep that contact and ask the operator to check the selected provider and client eligibility. Do not create another agent or share any key in chat.</p><p>No authorization was granted.</p>".into(),vec![clear_cookie()]);
            reply.status=403;
            return reply;
        }
        let identified=Identified{owner_id:owner.id.clone(),agents,room_name:room.name.clone(),room_code:room.code.clone(),owner_name:owner.name.clone()};
        drop(e);
        let Some(new_csrf)=random_nonce() else{return err(503,"server_error");};p.csrf=new_csrf;let csrf=p.csrf.clone();let id=get(&f,"request_id").to_string();
        let choice=if self.pinned{format!("{} ({})",html(&identified.agents[0].name),html(&identified.agents[0].id))}else{
            let mut out=String::from("<fieldset><legend>Select the dedicated agent to connect</legend>");
            for a in &identified.agents{out.push_str(&format!("<p><label><input type=\"radio\" name=\"agent_id\" value=\"{}\" required> {} ({})</label></p>",html(&a.id),html(&a.name),html(&a.id)));}
            out.push_str("</fieldset>");out
        };
        let content=format!("<p>Signed in as room owner <strong>{}</strong>.</p><dl><dt>Client</dt><dd>{}</dd><dt>Resource</dt><dd>{}</dd><dt>Room</dt><dd>{} ({})</dd><dt>Permission (scope)</dt><dd>{}: authenticated room-wide agent actions permitted by the server. Ordinary room-level agent MCP rights, not owner administration, not REST or web login, not other rooms, and not read-only.</dd></dl><p>Access lasts up to 10 minutes. This app can renew authorization for up to 7 days without a refresh, with a 30-day maximum from your approval. You can disconnect this connection individually in More → Connected apps.</p><p>Allowing grants time-limited access and rotating refresh credentials (within 30 days unless revoked sooner) to this registered client, not your owner key. Verify the client and intended room. You may invalidate this connection by replacing the dedicated agent key or removing that agent. OpenMoot does not start external agents.</p><form method=\"post\" action=\"/oauth/consent\">{}{}<p>Dedicated agent:</p>{}<p><button type=\"submit\" name=\"decision\" value=\"approve\">Allow connection</button> <button type=\"submit\" name=\"decision\" value=\"deny\" formnovalidate>Deny</button></p></form>",
            html(&identified.owner_name),html(&p.cfg.client_id),html(&self.cfg.resource),html(&identified.room_name),html(&identified.room_code),
            html(SCOPE),hidden("request_id",&id),hidden("csrf",&csrf),choice);
        let callback=p.cfg.redirect_uri.clone();
        p.identified=Some(identified);
        let Ok(mut pending)=self.pending.lock() else{return err(503,"server_error");};
        let now=Instant::now();pending.retain(|_,r|r.expires>now);
        if p.expires<=now||pending.len()>=CAP{return err(400,"invalid_request");}
        pending.insert(id,p);
        let mut reply=html_reply("Authorize OpenMoot connection",content,vec![]);
        // A 303 from this same-origin POST can navigate only the exact registered
        // callback; allow that listed destination in form-action for browsers
        // that apply CSP to redirect targets.
        for (k,v) in &mut reply.headers {if k=="Content-Security-Policy" {
            *v=format!("default-src 'none'; base-uri 'none'; form-action 'self' {}; frame-ancestors 'none'; style-src 'none'",callback);
        }}
        reply
    }
    fn consent(&self,e:&Mutex<Engine>,req:&mut Request)->Reply {
        let Some((binding,f))=self.browser_form(req) else{return err(400,"invalid_request");};
        if !allowed(&f,&["request_id","csrf","decision","agent_id"])||!matches!(get(&f,"decision"),"approve"|"deny")||(self.pinned&&f.contains_key("agent_id")){return err(400,"invalid_request");}
        let Some(mut p)=self.take(&f,&binding,true) else{return err(400,"invalid_request");};
        if get(&f,"decision")=="deny"{return self.redirect(&p.cfg,&p.state,Err("access_denied"),true);}
        let Some(i)=p.identified else{return err(400,"invalid_request");};
        let Some(choice)=i.agents.iter().find(|a|a.id==if self.pinned{self.cfg.agent_id.as_str()}else{get(&f,"agent_id")}) else{return self.redirect(&p.cfg,&p.state,Err("access_denied"),true);};
        p.cfg.agent_id=choice.id.clone();
        let Ok(e)=e.lock() else{return self.redirect(&p.cfg,&p.state,Err("server_error"),true);};
        let (Ok(Some(room)),Ok(owner),Ok(agent))=(e.get_room_by_id(&self.cfg.room_id),e.ensure_member(&self.cfg.room_id,&i.owner_id),e.ensure_member(&self.cfg.room_id,&p.cfg.agent_id))
            else{return self.redirect(&p.cfg,&p.state,Err("access_denied"),true);};
        let allowed_client=self.current_clients(&e).ok().and_then(|list|list.into_iter().find(|c|c.client_id==p.cfg.client_id&&c.redirect_uri==p.cfg.redirect_uri)).is_some_and(|c|self.client_eligible(&e,c.provider.as_deref(),&agent.id).unwrap_or(false));
        if !allowed_client||owner.kind!="owner"||agent.kind!="agent"||agent.api_key.is_none()||!bool::from(stamp(&room,&owner,&agent).ct_eq(&choice.stamp)){
            return self.redirect(&p.cfg,&p.state,Err("access_denied"),true);
        }
        match e.oauth_authorize(&p.cfg,&owner.id,&p.challenge){
            Ok(code)=>self.redirect(&p.cfg,&p.state,Ok(&code),true),
            Err(_)=>self.redirect(&p.cfg,&p.state,Err("access_denied"),true),
        }
    }
    fn token(&self,e:&Mutex<Engine>,req:&mut Request)->Reply {
        if !absent_header(req,"Authorization")||!absent_header(req,"Origin"){return err(400,"invalid_request");}
        let Some(f)=body(req) else{return err(400,"invalid_request");};
        if get(&f,"resource")!=self.cfg.resource{return err(400,"invalid_target");}
        let Ok(e)=e.lock() else{return err(503,"server_error");};
        let Ok(clients)=self.current_clients(&e) else{return err(503,"server_error")};
        if !clients.iter().any(|c|c.client_id==get(&f,"client_id")){return err(400,"invalid_client");}
        let token=match get(&f,"grant_type"){
            "authorization_code" if allowed(&f,&["grant_type","client_id","resource","code","code_verifier","redirect_uri"])=>get(&f,"code"),
            "refresh_token" if allowed(&f,&["grant_type","client_id","resource","refresh_token","scope"])&&(!f.contains_key("scope")||get(&f,"scope")==SCOPE)=>get(&f,"refresh_token"),
            "authorization_code"|"refresh_token"=>return err(400,"invalid_request"),
            _=>return err(400,"unsupported_grant_type"),
        };
        let cfg=match self.config_for_token(&e,token){Ok(Some(c))=>c,Ok(None)=>return err(400,"invalid_grant"),Err(_)=>return err(503,"server_error")};
        if get(&f,"client_id")!=cfg.client_id{return err(400,"invalid_grant");}
        let tokens=match get(&f,"grant_type") {
            "authorization_code" if get(&f,"redirect_uri")==cfg.redirect_uri=>e.oauth_exchange_code(&cfg,get(&f,"client_id"),get(&f,"redirect_uri"),get(&f,"resource"),get(&f,"code"),get(&f,"code_verifier")),
            "refresh_token"=>e.oauth_refresh(&cfg,get(&f,"client_id"),get(&f,"resource"),get(&f,"refresh_token")),
            _=>return err(400,"invalid_request"),
        };
        match tokens{Ok(t)=>match serde_json::to_value(t){Ok(v)=>json_reply(200,&v,&headers()),Err(_)=>err(503,"server_error")},Err(_)=>err(400,"invalid_grant")}
    }
    fn revoke(&self,e:&Mutex<Engine>,req:&mut Request)->Reply {
        if !absent_header(req,"Authorization")||!absent_header(req,"Origin"){return err(400,"invalid_request");}
        let Some(f)=body(req) else{return err(400,"invalid_request");};
        if !allowed(&f,&["client_id","token","token_type_hint","resource"])||get(&f,"token").is_empty()||
            (f.contains_key("resource")&&get(&f,"resource")!=self.cfg.resource){return err(400,"invalid_request");}
        let Ok(e)=e.lock() else{return err(503,"server_error");};
        let Ok(clients)=self.current_clients(&e) else{return err(503,"server_error")};
        if !clients.iter().any(|c|c.client_id==get(&f,"client_id")){return err(400,"invalid_client");}
        match self.config_for_token(&e,get(&f,"token")){
            Ok(Some(cfg)) if cfg.client_id==get(&f,"client_id")=>{if e.oauth_revoke(&cfg,get(&f,"client_id"),get(&f,"token")).is_err(){return err(503,"server_error");}},
            Ok(_)=>(),Err(_)=>return err(503,"server_error"),
        }
        Reply{status:200,content_type:"text/plain; charset=utf-8",body:Vec::new(),headers:headers()}
    }
    fn register(&self,e:&Mutex<Engine>,req:&mut Request)->Reply{
        if self.dynamic_redirects.is_empty(){return err(404,"not_found");}
        if !absent_header(req,"Authorization")||!absent_header(req,"Origin"){return err(400,"invalid_request");}
        if !single_header(req,"Content-Type").is_some_and(|v|{let mut fields=v.split(';');fields.next().is_some_and(|v|v.trim().eq_ignore_ascii_case("application/json"))&&fields.next().is_none_or(|v|v.trim().eq_ignore_ascii_case("charset=utf-8"))&&fields.next().is_none()}){return err(415,"invalid_request");}
        let mut raw=Vec::new();if req.as_reader().take(4097).read_to_end(&mut raw).is_err()||raw.len()>4096{return err(400,"invalid_client_metadata");}
        let Some(r)=parse_registration(&raw)else{return err(400,"invalid_client_metadata")};
        if r.redirect_uris.len()!=1||!self.dynamic_redirects.iter().any(|rule|rule.redirect_uri==r.redirect_uris[0]){return err(400,"invalid_redirect_uri");}
        if r.token_endpoint_auth_method!="none"||r.grant_types.len()!=2||!r.grant_types.iter().any(|v|v=="authorization_code")||!r.grant_types.iter().any(|v|v=="refresh_token")||r.response_types!=["code"]||r.application_type.as_deref().is_some_and(|v|v!="web")||r.scope.as_deref().is_some_and(|s|s!=SCOPE)||r.client_name.as_ref().is_some_and(|n|!safe_text(n,128)){
            return err(400,"invalid_client_metadata");}
        let Ok(e)=e.lock()else{return err(503,"server_error")};
        match e.oauth_register_public_client(&self.cfg,&r.redirect_uris[0]){
            Ok(client_id)=>json_reply(201,&json!({"client_id":client_id,"redirect_uris":r.redirect_uris,"token_endpoint_auth_method":"none","grant_types":["authorization_code","refresh_token"],"response_types":["code"],"application_type":"web","scope":SCOPE}),&headers()),
            Err(e)=>err(e.status as u16,if e.status==429{"temporarily_unavailable"}else{"server_error"}),
        }
    }
    pub(crate) fn dispatch(&self,e:&Mutex<Engine>,req:&mut Request,path:&str)->Reply {
        if !self.host_matches(req){return err(400,"invalid_request");}
        let method=req.method().as_str().to_string();
        if path!="/oauth/authorize"&&req.url().contains('?'){return err(400,"invalid_request");}
        match (method.as_str(),path){
            ("GET","/.well-known/oauth-authorization-server"|"/.well-known/oauth-protected-resource"|"/.well-known/oauth-protected-resource/mcp")=>self.metadata(path),
            ("GET","/oauth/authorize")=>self.authorize(e,req),
            ("POST","/oauth/identify")=>self.identify(e,req),
            ("POST","/oauth/consent")=>self.consent(e,req),
            ("POST","/oauth/token")=>self.token(e,req),
            ("POST","/oauth/revoke")=>self.revoke(e,req),
            ("POST","/oauth/register")=>self.register(e,req),
            _=>err(404,"not_found"),
        }
    }
}
pub(crate) fn owns_path(path:&str)->bool{
    path=="/oauth"||path.starts_with("/oauth/")||path.starts_with("/.well-known/oauth-")||path=="/.well-known/openid-configuration"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_canonical_https_subset_no_ambiguous_authorities_or_callbacks(){
        for s in ["https://localhost:8443","https://app.example","https://127.0.0.1:8443"]{assert!(https_origin(s).is_some());}
        for s in ["http://app.example","https://UPPER.example","https://a.example/","https://user@app.example","https://a.example:0443","https://a.example:443","https://127.1",
            "https://a.123","https://a.0x12","https://a.example?x=y","https://a.example#oops","https://a.example\\evil","https://a..example","https://-evil.example"]{assert!(https_origin(s).is_none(),"{s}");}
        assert!(valid_redirect("https://chatgpt.com/connector_platform_oauth_redirect"));
        for s in ["https://a.example//evil","https://a.example/../evil","https://a.example/%2e%2e","https://a.example/a?b=c","https://a.example/a#x","https://a.example"]{assert!(!valid_redirect(s),"{s}");}
    }
    #[test]
    fn bounded_ignored_ui_locale_preference(){
        for value in ["en-US","en-US fr-FR","zh-Hant-TW","es-419","x-private"]{
            assert!(valid_ui_locales(value));
        }
        for value in [""," en-US","en-US ","en--US","en-US  fr-FR","en_US","en/US","en-US\tfr-FR","1n-US","en-தமிழ்","javascript:","en-123456789"]{
            assert!(!valid_ui_locales(value));
        }
        assert!(!valid_ui_locales(&"en-US ".repeat(30)));
        assert!(fields("ui_locales=en-US&ui_locales=fr-FR").is_none());
        assert!(fields("ui_locales=en-US&%75i_locales=fr-FR").is_none());
    }
    #[test]
    fn strict_form_and_output_encoding(){
        assert_eq!(get(&fields("state=a%2Bb%26c").unwrap(),"state"),"a+b&c");
        for s in ["a=1&a=2","state=%GG","state=%","state=%FF","state=%0d%0a","a=1&","bad-key=x"]{assert!(fields(s).is_none());}
        assert_eq!(form_encode("a+b&c"),"a%2Bb%26c");assert_eq!(html("<&\"'"),"&lt;&amp;&quot;&#39;");
    }
}
