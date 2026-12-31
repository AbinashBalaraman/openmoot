//! Keep long lived transports and regular HTTP requests in separate budgets.
//! Permits cover response writes but neither admission nor writes hold the database lock.
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) struct Budget { active: AtomicUsize, limit: usize }
pub(crate) struct Permit<'a>(&'a Budget);
impl Budget {
    const fn new(limit: usize) -> Self { Self {active:AtomicUsize::new(0),limit} }
    pub(crate) fn acquire(&self) -> Option<Permit<'_>> {
        self.active.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            if n < self.limit { Some(n+1) } else { None }
        }).ok().map(|_| Permit(self))
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) { self.0.active.fetch_sub(1,Ordering::Relaxed); }
}
static ORDINARY:Budget=Budget::new(24);
static WAITS:Budget=Budget::new(8);
static STREAMS:Budget=Budget::new(8);
static MCP:Budget=Budget::new(12);
pub(crate) static MCP_WAITS:Budget=Budget::new(6);
/// Long-lived modern event streams do not consume ordinary MCP capacity.
pub(crate) static MCP_STREAMS:Budget=Budget::new(8);
pub(crate) fn for_url(url:&str) -> &'static Budget {
    match url.split('?').next().unwrap_or("") {
        "/api/v1/events" => &STREAMS,
        "/api/v1/wait" => &WAITS,
        "/mcp" => &MCP,
        path if path.starts_with(crate::mcp_links::PREFIX)=>&MCP,
        _ => &ORDINARY,
    }
}
#[cfg(feature="bench-metrics")]
pub(crate) mod bench {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool,Ordering};
    use std::time::{Duration,Instant};
    static ACTIVE:AtomicBool=AtomicBool::new(false);
    thread_local! {static STATEMENTS:Cell<u64>=const {Cell::new(0)};}
    // The driver supplies a statement label; no SQL, parameters, credentials or payload
    // are copied, stored, printed, hashed or added to response metadata by our callback.
    fn on_statement(_:&str,_:Duration){ STATEMENTS.with(|n|n.set(n.get().saturating_add(1))); }
    pub(crate) fn start(ctx:&super::super::Ctx,host:&str) {
        let local=host.trim_matches(&['[',']'][..]).parse::<std::net::IpAddr>()
            .is_ok_and(|ip|ip.is_loopback());
        if local && std::env::var("OPENMOOT_LOCAL_PERF").as_deref()==Ok("1") {
            ctx.engine.lock().unwrap().conn.profile(Some(on_statement));
            ACTIVE.store(true,Ordering::Relaxed);
        }
    }
    pub(crate) fn begin()->Option<(Instant,u64)> {
        ACTIVE.load(Ordering::Relaxed).then(||(Instant::now(),STATEMENTS.with(Cell::get)))
    }
    pub(crate) fn end(start:Option<(Instant,u64)>,reply:&mut super::super::Reply) {
        if let Some((at,prior))=start {
            let us=at.elapsed().as_micros();
            let count=STATEMENTS.with(Cell::get).saturating_sub(prior);
            reply.headers.push(("X-OpenMoot-Bench-Lock-Us".into(),us.to_string()));
            reply.headers.push(("X-OpenMoot-Bench-Statements".into(),count.to_string()));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn budgets_balance_and_reserve_reads() {
        let a=Budget::new(1);
        let p=a.acquire().unwrap();
        assert!(a.acquire().is_none());
        drop(p); assert!(a.acquire().is_some());
        assert!(!std::ptr::eq(for_url("/api/v1/wait?room=fixture"),for_url("/api/v1/messages")));
        assert!(!std::ptr::eq(for_url("/mcp"),for_url("/api/v1/events?after=2")));
        assert!(std::ptr::eq(for_url("/mcp"),for_url("/mcp/connect/synthetic")));
        assert!(MCP_WAITS.limit < MCP.limit);
    }
}
