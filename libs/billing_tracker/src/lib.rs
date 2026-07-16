//! Billing tracking state machine (spec §2). Pure, deterministic, simulatable — the host feeds
//! abstract inputs (tab/focus/workspace/activity/tick with an explicit `now` in epoch-ms) and the
//! tracker emits the event vocabulary (§2.7). No clocks, no I/O, no RustDesk types.
//!
//! ── Interpretation choices (flagged for the developer to confirm; easy to change) ──
//!  A. Gate close reason precedence: Dashboard > Window > Workspace > Tab(direct customer→customer).
//!     Spec §2.7 lists dashboard|window|workspace; a *direct* customer→customer switch isn't a
//!     "pause", so it gets its own `Reason::Tab` (billing simply moves to the new customer).
//!  B. `Paused`/`Resumed` fire ONLY on a genuine pause — the gate closing to no billable customer
//!     (dashboard/window/workspace/idle). A direct customer→customer *handoff* is NOT a pause: it
//!     emits `FocusLost(Tab)` then `FocusGained` only. `Resumed` accompanies the `FocusGained` that
//!     resumes billing after a pause. This keeps the dashboard's "paused" state and the §9 decision
//!     log truthful. `FocusGained`/`FocusLost{reason}` remain the authoritative interval boundaries.
//!  C. `IdleConfirmed{void_seconds}` is terminal for the meter: it stops the meter and forces the
//!     active tab to Dashboard (§2.3), leaving billing paused (so re-selecting the tab emits Resumed).

pub type Millis = i64;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Tab {
    Dashboard,
    Customer {
        customer_id: String,
        session_id: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    Dashboard,
    Window,
    Workspace,
    Tab,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Activity {
    Key,
    Click,
    Scroll,
    MouseMove { dx: f64, dy: f64 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventKind {
    SessionOpened,
    SessionClosed,
    FocusGained,
    FocusLost(Reason),
    Paused(Reason),
    Resumed,
    IdleWarned,
    IdleDismissed,
    IdleConfirmed { void_seconds: i64 },
    Heartbeat,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Event {
    pub at: Millis,
    pub kind: EventKind,
    pub customer_id: Option<String>,
    pub session_id: Option<String>,
    pub interval_id: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub idle_warn_after: Millis, // quiet time before the warning popup (§2.3 step 2)
    pub idle_warning_len: Millis, // warning countdown length (§2.5); confirm at warn_after+len
    pub idle_void_seconds: i64,  // trailing seconds voided on confirm (§2.3)
    pub jitter_threshold_px: f64, // cumulative mouse move under this does NOT reset idle (§2.4)
    pub heartbeat_interval: Millis, // heartbeat cadence while metering (§2.7)
}

impl Default for Config {
    /// Confirmed defaults (§2.3 timing: 40s quiet, 20s warning, stop at 60s; §2.4 5px; §2.7 15s).
    fn default() -> Self {
        Config {
            idle_warn_after: 40_000,
            idle_warning_len: 20_000,
            idle_void_seconds: 60,
            jitter_threshold_px: 5.0,
            heartbeat_interval: 15_000,
        }
    }
}

struct Meter {
    customer_id: String,
    session_id: String,
    interval_id: u64,
    last_activity: Millis, // start of current quiet period
    warned: bool,
    cum_move: f64, // cumulative mouse displacement since last qualifying reset
    next_heartbeat: Millis,
}

pub struct BillingTracker {
    cfg: Config,
    active_tab: Tab,
    focused: bool,
    on_workspace: bool,
    meter: Option<Meter>,
    interval_counter: u64,
    paused: bool, // true when the gate closed to NO billable customer (real pause, not a handoff)
}

impl BillingTracker {
    pub fn new(cfg: Config) -> Self {
        BillingTracker {
            cfg,
            active_tab: Tab::Dashboard,
            focused: true,
            on_workspace: true,
            meter: None,
            interval_counter: 0,
            paused: false,
        }
    }

    // ── Inputs ──────────────────────────────────────────────────────────────
    pub fn open_session(&mut self, now: Millis, customer_id: &str, session_id: &str) -> Vec<Event> {
        vec![Event {
            at: now,
            kind: EventKind::SessionOpened,
            customer_id: Some(customer_id.into()),
            session_id: Some(session_id.into()),
            interval_id: None,
        }]
    }

    pub fn close_session(&mut self, now: Millis, session_id: &str) -> Vec<Event> {
        let mut out = Vec::new();
        if let Some(m) = &self.meter {
            if m.session_id == session_id {
                self.close_meter(now, &mut out); // meter stops because its session ended
            }
        }
        out.push(Event {
            at: now,
            kind: EventKind::SessionClosed,
            customer_id: None,
            session_id: Some(session_id.into()),
            interval_id: None,
        });
        out
    }

    pub fn set_active_tab(&mut self, now: Millis, tab: Tab) -> Vec<Event> {
        self.active_tab = tab;
        self.reconcile(now)
    }
    pub fn set_focused(&mut self, now: Millis, focused: bool) -> Vec<Event> {
        self.focused = focused;
        self.reconcile(now)
    }
    pub fn set_on_workspace(&mut self, now: Millis, on: bool) -> Vec<Event> {
        self.on_workspace = on;
        self.reconcile(now)
    }

    pub fn activity(&mut self, now: Millis, a: Activity) -> Vec<Event> {
        let mut out = Vec::new();
        let jitter = self.cfg.jitter_threshold_px;
        if let Some(m) = &mut self.meter {
            let qualifies = match a {
                Activity::Key | Activity::Click | Activity::Scroll => true,
                Activity::MouseMove { dx, dy } => {
                    m.cum_move += (dx * dx + dy * dy).sqrt();
                    if m.cum_move >= jitter {
                        m.cum_move = 0.0;
                        true
                    } else {
                        false // sub-threshold jitter is treated as no input (§2.4)
                    }
                }
            };
            if qualifies {
                if m.warned {
                    m.warned = false;
                    out.push(mk(now, EventKind::IdleDismissed, m)); // §2.5 dismiss on qualifying input
                }
                m.last_activity = now;
            }
        }
        out
    }

    /// Host calls this periodically (e.g. every ~250ms). Drives idle + heartbeat by wall time.
    pub fn tick(&mut self, now: Millis) -> Vec<Event> {
        let mut out = Vec::new();
        let (warn_after, warn_len, void_s, hb) = (
            self.cfg.idle_warn_after,
            self.cfg.idle_warning_len,
            self.cfg.idle_void_seconds,
            self.cfg.heartbeat_interval,
        );
        let mut confirm = false;
        if let Some(m) = &mut self.meter {
            // heartbeats (emit any that are due, in order)
            while now >= m.next_heartbeat {
                let at = m.next_heartbeat;
                out.push(mk(at, EventKind::Heartbeat, m));
                m.next_heartbeat += hb;
            }
            let quiet = now - m.last_activity;
            if !m.warned && quiet >= warn_after {
                m.warned = true;
                out.push(mk(m.last_activity + warn_after, EventKind::IdleWarned, m));
            }
            if quiet >= warn_after + warn_len {
                confirm = true;
                let at = m.last_activity + warn_after + warn_len;
                out.push(mk(
                    at,
                    EventKind::IdleConfirmed {
                        void_seconds: void_s,
                    },
                    m,
                ));
            }
        }
        if confirm {
            // §2.3: meter stops and the client is parked on the dashboard. Terminal — no Paused,
            // but billing is now paused, so re-selecting the tab later emits Resumed.
            self.meter = None;
            self.active_tab = Tab::Dashboard;
            self.paused = true;
        }
        out
    }

    // ── Internals ───────────────────────────────────────────────────────────
    /// Recompute the gate after a state change and emit close/open transitions.
    fn reconcile(&mut self, now: Millis) -> Vec<Event> {
        let mut out = Vec::new();
        let desired = self.billable_customer();

        // Close the current meter if it no longer matches the desired billable customer.
        if let Some(m) = &self.meter {
            let still =
                matches!(&desired, Some((c, s)) if *c == m.customer_id && *s == m.session_id);
            if !still {
                self.close_meter(now, &mut out);
            }
        }
        // Open a meter if a customer is billable and none is running.
        if self.meter.is_none() {
            if let Some((customer_id, session_id)) = desired {
                self.interval_counter += 1;
                let m = Meter {
                    customer_id: customer_id.clone(),
                    session_id: session_id.clone(),
                    interval_id: self.interval_counter,
                    last_activity: now,
                    warned: false,
                    cum_move: 0.0,
                    next_heartbeat: now + self.cfg.heartbeat_interval,
                };
                out.push(mk(now, EventKind::FocusGained, &m));
                if self.paused {
                    out.push(mk(now, EventKind::Resumed, &m)); // resuming after a real pause
                    self.paused = false;
                }
                self.meter = Some(m);
            }
        }
        out
    }

    /// The customer that SHOULD be metered right now, if the gate is open (§2.1).
    fn billable_customer(&self) -> Option<(String, String)> {
        match &self.active_tab {
            Tab::Customer {
                customer_id,
                session_id,
            } if self.focused && self.on_workspace => {
                Some((customer_id.clone(), session_id.clone()))
            }
            _ => None,
        }
    }

    /// Why the gate closed, computed from the (already-updated) gate state. `Tab` means a direct
    /// customer→customer handoff (billing did not pause); the others are real pauses.
    fn close_reason(&self) -> Reason {
        if matches!(self.active_tab, Tab::Dashboard) {
            Reason::Dashboard
        } else if !self.focused {
            Reason::Window
        } else if !self.on_workspace {
            Reason::Workspace
        } else {
            Reason::Tab
        }
    }

    fn close_meter(&mut self, now: Millis, out: &mut Vec<Event>) {
        if let Some(m) = self.meter.take() {
            let reason = self.close_reason();
            out.push(mk(now, EventKind::FocusLost(reason), &m));
            if reason != Reason::Tab {
                // real pause (dashboard/window/workspace) → coarse Paused signal + latch paused
                out.push(mk(now, EventKind::Paused(reason), &m));
                self.paused = true;
            }
        }
    }
}

fn mk(at: Millis, kind: EventKind, m: &Meter) -> Event {
    Event {
        at,
        kind,
        customer_id: Some(m.customer_id.clone()),
        session_id: Some(m.session_id.clone()),
        interval_id: Some(m.interval_id),
    }
}

#[cfg(test)]
mod tests;
