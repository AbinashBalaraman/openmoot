//! Internal conservative change signal. Never returns app data, credentials,
//! message cursors or authorization decisions.
use std::sync::{Condvar, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    Dirty,
    RecheckDue,
    DeadlineReached,
    Shutdown,
    WrongSource,
}

#[derive(Default)]
struct State {
    epoch: u64,
    closed: bool,
}

#[derive(Default)]
pub struct DirtyEpoch {
    state: Mutex<State>,
    changed: Condvar,
}

/// A generation observation tied to one notifier instance, not an app cursor.
/// Take BEFORE doing the authoritative read; keep it while evaluating the
/// request predicates. Never use it to authorize or cache a response.
#[derive(Clone, Copy)]
pub struct Ticket<'a> {
    owner: &'a DirtyEpoch,
    epoch: u64,
}

impl DirtyEpoch {
    pub fn ticket(&self) -> Result<Ticket<'_>, Closed> {
        let state = self.state.lock().map_err(|_| Closed)?;
        if state.closed {
            return Err(Closed);
        }
        Ok(Ticket { owner: self, epoch: state.epoch })
    }

    /// Call only after relevant authoritative mutation completed. The owner of
    /// integration must prove coverage and post-commit ordering. Wake-all is
    /// deliberately coarse here: signal only, no message delivery.
    pub fn notify_dirty(&self) -> Result<(), Closed> {
        // A poisoned notifier is unusable; wake blocked callers so they observe
        // failure rather than waiting until a distant time boundary.
        let mut state = match self.state.lock() {
            Ok(s) => s,
            Err(_) => { self.changed.notify_all(); return Err(Closed) }
        };
        if state.closed {
            return Err(Closed);
        }
        match state.epoch.checked_add(1) {
            Some(next) => state.epoch = next,
            None => {
                state.closed = true;
                self.changed.notify_all();
                return Err(Closed);
            }
        }
        self.changed.notify_all();
        Ok(())
    }

    pub fn shutdown(&self) {
        // A poisoned lock still needs to notify current waiters, who fail closed.
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
        }
        self.changed.notify_all();
    }

    /// Recheck due means the caller must perform a fresh authoritative read.
    /// It does NOT mean that the request may complete, nor does DeadlineReached
    /// mean any previously computed response may be returned. The caller must
    /// make a final current authorization/predicate read even on a deadline.
    pub fn park_until(
        &self,
        ticket: Ticket<'_>,
        deadline: Instant,
        recheck_at: Instant,
    ) -> Wake {
        self.park_until_inner(ticket, deadline, recheck_at, || {})
    }

    // Hook enables deterministic test handshake while holding notifier lock
    // directly before parking. Production path provides an empty closure.
    fn park_until_inner<F: FnMut()>(
        &self,
        ticket: Ticket<'_>,
        deadline: Instant,
        recheck_at: Instant,
        mut before_park: F,
    ) -> Wake {
        if !std::ptr::eq(self, ticket.owner) {
            return Wake::WrongSource;
        }
        let mut state = match self.state.lock() {
            Ok(s) => s,
            Err(_) => return Wake::Shutdown,
        };
        loop {
            if state.closed {
                return Wake::Shutdown;
            }
            if state.epoch != ticket.epoch {
                return Wake::Dirty;
            }
            let now = Instant::now();
            if now >= deadline {
                return Wake::DeadlineReached;
            }
            if now >= recheck_at {
                return Wake::RecheckDue;
            }
            before_park();
            // Recompute the remaining duration after any scheduling delay.
            // wait_timeout atomically releases the same mutex used by notify.
            let remaining = deadline.min(recheck_at).saturating_duration_since(Instant::now());
            state = match self.changed.wait_timeout(state, remaining) {
                Ok((s, _)) => s,
                Err(_) => return Wake::Shutdown,
            };
            // Never trust the wake or timeout flag alone: spurious notifications
            // may occur. Recheck all predicates under the same mutex.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc, Barrier};
    use std::thread;
    use std::time::Duration;
    const HANDSHAKE: Duration = Duration::from_secs(2);
    fn future() -> Instant { Instant::now() + Duration::from_secs(5) }

    #[test]
    fn initial_deadline_is_nonblocking() {
        let e = DirtyEpoch::default();
        let ticket = e.ticket().unwrap();
        assert_eq!(e.park_until_inner(ticket, Instant::now(), future(), || panic!("parked on immediate deadline")), Wake::DeadlineReached);
    }

    #[test]
    fn notify_between_ticket_and_park_is_not_lost() {
        let e = Arc::new(DirtyEpoch::default());
        let read_done = Arc::new(Barrier::new(2));
        let notify_done = Arc::new(Barrier::new(2));
        let child = e.clone(); let b1=read_done.clone(); let b2=notify_done.clone();
        let h = thread::spawn(move || {
            let ticket=child.ticket().unwrap();
            // Stand-in for completed authoritative read with no relevant change.
            b1.wait(); b2.wait();
            child.park_until_inner(ticket, future(), future(), || panic!("dirty notification was lost"))
        });
        read_done.wait();
        e.notify_dirty().unwrap();
        notify_done.wait();
        assert_eq!(h.join().unwrap(), Wake::Dirty);
    }

    #[test]
    fn wake_all_waiters_no_lost_registration_race() {
        let e=Arc::new(DirtyEpoch::default());
        let (entered_tx, entered_rx)=mpsc::channel();
        let (wake_tx,wake_rx)=mpsc::channel();
        let mut handles=vec![];
        for i in 0..4 {
            let c=e.clone(); let tx=entered_tx.clone(); let result=wake_tx.clone();
            handles.push(thread::spawn(move || {
                let ticket=c.ticket().unwrap();
                let mut first=true;
                let wake=c.park_until_inner(ticket,future(),future(),||{
                    if first { first=false;tx.send(i).unwrap(); }
                });
                result.send((i,wake)).unwrap();
            }));
        }
        let mut entered=(0..4).map(|_| entered_rx.recv_timeout(HANDSHAKE).unwrap()).collect::<Vec<_>>();
        entered.sort(); assert_eq!(entered, vec![0,1,2,3]);
        e.notify_dirty().unwrap();
        let mut awake=(0..4).map(|_| wake_rx.recv_timeout(HANDSHAKE).unwrap()).collect::<Vec<_>>();
        awake.sort_by_key(|x|x.0);
        assert_eq!(awake, vec![(0,Wake::Dirty),(1,Wake::Dirty),(2,Wake::Dirty),(3,Wake::Dirty)]);
        for h in handles { h.join().unwrap(); }
    }

    #[test]
    fn spurious_notifications_do_not_complete_wait() {
        let e=Arc::new(DirtyEpoch::default());
        let c=e.clone();
        let (entered_tx,entered_rx)=mpsc::channel();
        let (wake_tx,wake_rx)=mpsc::channel();
        let h=thread::spawn(move || {
            let ticket=c.ticket().unwrap();
            let wake=c.park_until_inner(ticket,future(),future(),||entered_tx.send(()).unwrap());
            wake_tx.send(wake).unwrap();
        });
        entered_rx.recv_timeout(HANDSHAKE).unwrap();
        // Hold the mutex while issuing a notification without state change.
        // The next handshake must come from a loop re-evaluation and re-park.
        { let _guard=e.state.lock().unwrap(); e.changed.notify_all(); }
        entered_rx.recv_timeout(HANDSHAKE).unwrap();
        assert!(matches!(wake_rx.try_recv(),Err(mpsc::TryRecvError::Empty)));
        e.notify_dirty().unwrap();
        assert_eq!(wake_rx.recv_timeout(HANDSHAKE).unwrap(),Wake::Dirty);
        h.join().unwrap();
    }

    #[test]
    fn timeout_without_notification() {
        let e=DirtyEpoch::default();
        let ticket=e.ticket().unwrap();
        let deadline=Instant::now()+Duration::from_millis(25);
        assert_eq!(e.park_until(ticket,deadline,future()),Wake::DeadlineReached);
        assert!(Instant::now()>=deadline);
    }

    #[test]
    fn timer_recheck_without_notification_or_generation_change() {
        let e=DirtyEpoch::default(); let ticket=e.ticket().unwrap();
        let due=Instant::now()+Duration::from_millis(20);
        assert_eq!(e.park_until(ticket,future(),due),Wake::RecheckDue);
        assert!(Instant::now()>=due);
        assert_eq!(e.ticket().unwrap().epoch,ticket.epoch);
    }

    #[test]
    fn deadline_has_precedence_when_due_together() {
        let e=DirtyEpoch::default(); let ticket=e.ticket().unwrap();
        let now=Instant::now();
        assert_eq!(e.park_until_inner(ticket,now,now,||panic!("parked at deadline")),Wake::DeadlineReached);
    }

    #[test]
    fn notification_at_deadline_still_requests_authoritative_read() {
        let e=DirtyEpoch::default(); let ticket=e.ticket().unwrap();
        e.notify_dirty().unwrap();
        assert_eq!(e.park_until(ticket,Instant::now(),Instant::now()),Wake::Dirty);
        // Caller must recheck actual app predicates, even though deadline is due.
    }

    #[test]
    fn shutdown_wakes_existing_waiter_and_rejects_new_ticket() {
        let e=Arc::new(DirtyEpoch::default()); let c=e.clone();
        let (tx,rx)=mpsc::channel();
        let (wake_tx,wake_rx)=mpsc::channel();
        let ticket=e.ticket().unwrap();
        let h=thread::spawn(move || {
            let t=c.ticket().unwrap();
            let w=c.park_until_inner(t,future(),future(),||tx.send(()).unwrap());
            wake_tx.send(w).unwrap();
        });
        rx.recv_timeout(HANDSHAKE).unwrap(); e.shutdown(); e.shutdown();
        assert_eq!(wake_rx.recv_timeout(HANDSHAKE).unwrap(),Wake::Shutdown);
        assert_eq!(e.park_until(ticket,future(),future()),Wake::Shutdown);
        assert!(e.ticket().is_err()); assert_eq!(e.notify_dirty(),Err(Closed));
        h.join().unwrap();
    }

    #[test]
    fn wrong_notifier_ticket_is_not_accepted() {
        let x=DirtyEpoch::default(); let y=DirtyEpoch::default();
        assert_eq!(x.park_until(y.ticket().unwrap(),future(),future()),Wake::WrongSource);
    }

    #[test]
    fn burst_notifications_coalesce_signal_not_application_cursor() {
        let e=DirtyEpoch::default(); let ticket=e.ticket().unwrap();
        for _ in 0..3 { e.notify_dirty().unwrap(); }
        assert_eq!(e.park_until_inner(ticket,future(),future(),||panic!("parked after dirty")),Wake::Dirty);
        assert_eq!(e.ticket().unwrap().epoch,3);
        // No API for retrieving data, offset or count from the signal.
    }

    #[test]
    fn separate_authoritative_receipts_after_shared_signal_synthetic_only() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Auth { Allowed, Revoked }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        struct View { auth: Auth, cursor: u64 }
        let views=Arc::new(Mutex::new([
            View{auth:Auth::Allowed,cursor:3},
            View{auth:Auth::Allowed,cursor:7},
        ]));
        let e=Arc::new(DirtyEpoch::default());
        let (registered_tx,registered_rx)=mpsc::channel();
        let (result_tx,result_rx)=mpsc::channel();
        let mut handles=vec![];
        for i in 0..2 {
            let c=e.clone(); let db=views.clone(); let tx=registered_tx.clone(); let result=result_tx.clone();
            handles.push(thread::spawn(move || {
                let ticket=c.ticket().unwrap();
                let initial=db.lock().unwrap()[i];
                assert_eq!(initial.auth,Auth::Allowed);
                let mut first=true;
                let wake=c.park_until_inner(ticket,future(),future(),||{
                    if first {first=false;tx.send(i).unwrap();}
                });
                assert_eq!(wake,Wake::Dirty);
                // Explicitly independent authoritative read, not notifier state.
                let current=db.lock().unwrap()[i];
                result.send((i,current)).unwrap();
            }));
        }
        registered_rx.recv_timeout(HANDSHAKE).unwrap();
        registered_rx.recv_timeout(HANDSHAKE).unwrap();
        { let mut db=views.lock().unwrap(); db[0]=View{auth:Auth::Revoked,cursor:3}; db[1]=View{auth:Auth::Allowed,cursor:8}; }
        e.notify_dirty().unwrap();
        let mut out=vec![result_rx.recv_timeout(HANDSHAKE).unwrap(),result_rx.recv_timeout(HANDSHAKE).unwrap()];
        out.sort_by_key(|x|x.0);
        assert_eq!(out,vec![(0,View{auth:Auth::Revoked,cursor:3}),(1,View{auth:Auth::Allowed,cursor:8})]);
        for h in handles {h.join().unwrap();}
        // This is a synthetic use of the component; no product auth proof.
    }

    #[test]
    fn generation_overflow_fails_closed_not_wrap() {
        let e=DirtyEpoch::default();
        e.state.lock().unwrap().epoch=u64::MAX;
        let t=e.ticket().unwrap();
        assert_eq!(e.notify_dirty(),Err(Closed));
        assert_eq!(e.park_until(t,future(),future()),Wake::Shutdown);
        assert!(e.ticket().is_err());
    }
}
