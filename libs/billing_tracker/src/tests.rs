//! Phase 2 acceptance harness (spec §2.8 "done when"): synthetic timelines → exact event streams.
use super::*;

fn c1() -> Tab {
    Tab::Customer {
        customer_id: "cust1".into(),
        session_id: "s1".into(),
    }
}
fn c2() -> Tab {
    Tab::Customer {
        customer_id: "cust2".into(),
        session_id: "s2".into(),
    }
}

fn no_hb(evs: &[Event]) -> Vec<EventKind> {
    evs.iter()
        .map(|e| e.kind)
        .filter(|k| *k != EventKind::Heartbeat)
        .collect()
}
fn heartbeat_ats(evs: &[Event]) -> Vec<Millis> {
    evs.iter()
        .filter(|e| e.kind == EventKind::Heartbeat)
        .map(|e| e.at)
        .collect()
}

/// The one-tab-at-a-time overlap invariant (spec §1.6): never two meters at once.
fn assert_no_overlap(evs: &[Event]) {
    let mut metered: Option<(String, String)> = None;
    for e in evs {
        match e.kind {
            EventKind::FocusGained => {
                assert!(metered.is_none(), "two customers billable at once: {:?}", e);
                metered = Some((
                    e.customer_id.clone().unwrap(),
                    e.session_id.clone().unwrap(),
                ));
            }
            EventKind::FocusLost(_) | EventKind::IdleConfirmed { .. } => {
                assert!(metered.is_some(), "meter closed while none open: {:?}", e);
                metered = None;
            }
            _ => {}
        }
    }
}

/// Tick every 1s over [from+step, to], collecting events in time order.
fn run_ticks(t: &mut BillingTracker, from: Millis, to: Millis, out: &mut Vec<Event>) {
    let mut now = from + 1000;
    while now <= to {
        out.extend(t.tick(now));
        now += 1000;
    }
}

#[test]
fn scenario_1_clean_switch_between_two_tabs() {
    let mut t = BillingTracker::new(Config::default());
    let mut ev = Vec::new();
    ev.extend(t.open_session(0, "cust1", "s1"));
    ev.extend(t.open_session(0, "cust2", "s2"));
    ev.extend(t.set_active_tab(0, c1())); // start metering C1
    let switch = t.set_active_tab(5_000, c2()); // switch to C2
    ev.extend(switch.clone());

    // Handoff (not a pause): C1 lost with reason Tab, then C2 gained — no Paused/Resumed.
    assert_eq!(
        no_hb(&switch),
        vec![EventKind::FocusLost(Reason::Tab), EventKind::FocusGained]
    );
    // C1 lost before C2 gained; correct customers.
    assert_eq!(switch[0].customer_id.as_deref(), Some("cust1"));
    assert_eq!(switch[1].customer_id.as_deref(), Some("cust2"));
    assert_no_overlap(&ev);
}

#[test]
fn scenario_2_idle_timeout_60s_void() {
    let mut t = BillingTracker::new(Config::default());
    let mut ev = Vec::new();
    ev.extend(t.open_session(0, "cust1", "s1"));
    ev.extend(t.set_active_tab(0, c1()));
    run_ticks(&mut t, 0, 60_000, &mut ev);

    assert_eq!(
        no_hb(&ev),
        vec![
            EventKind::SessionOpened,
            EventKind::FocusGained,
            EventKind::IdleWarned,
            EventKind::IdleConfirmed { void_seconds: 60 }
        ]
    );
    assert_eq!(heartbeat_ats(&ev), vec![15_000, 30_000, 45_000, 60_000]);
    // IdleWarned lands exactly at 40s, confirm at 60s (§2.3 timing interpretation).
    let warned = ev.iter().find(|e| e.kind == EventKind::IdleWarned).unwrap();
    assert_eq!(warned.at, 40_000);
    let conf = ev
        .iter()
        .find(|e| matches!(e.kind, EventKind::IdleConfirmed { .. }))
        .unwrap();
    assert_eq!(conf.at, 60_000);
    assert_no_overlap(&ev);
}

#[test]
fn scenario_3_dashboard_switch() {
    let mut t = BillingTracker::new(Config::default());
    t.open_session(0, "cust1", "s1");
    t.set_active_tab(0, c1());
    let out = t.set_active_tab(3_000, Tab::Dashboard);
    assert_eq!(
        no_hb(&out),
        vec![
            EventKind::FocusLost(Reason::Dashboard),
            EventKind::Paused(Reason::Dashboard)
        ]
    );
}

#[test]
fn scenario_4_alt_tab_focus_lost_then_regained() {
    let mut t = BillingTracker::new(Config::default());
    t.open_session(0, "cust1", "s1");
    t.set_active_tab(0, c1());
    let lost = t.set_focused(2_000, false);
    let back = t.set_focused(3_000, true);
    assert_eq!(
        no_hb(&lost),
        vec![
            EventKind::FocusLost(Reason::Window),
            EventKind::Paused(Reason::Window)
        ]
    );
    assert_eq!(
        no_hb(&back),
        vec![EventKind::FocusGained, EventKind::Resumed]
    );
}

#[test]
fn scenario_5_cinnamon_workspace_switch() {
    let mut t = BillingTracker::new(Config::default());
    t.open_session(0, "cust1", "s1");
    t.set_active_tab(0, c1());
    let out = t.set_on_workspace(2_000, false);
    assert_eq!(
        no_hb(&out),
        vec![
            EventKind::FocusLost(Reason::Workspace),
            EventKind::Paused(Reason::Workspace)
        ]
    );
}

#[test]
fn scenario_6_subthreshold_jitter_does_not_reset_idle() {
    let mut t = BillingTracker::new(Config::default());
    let mut ev = Vec::new();
    ev.extend(t.set_active_tab(0, c1()));
    // cumulative < 5px over the quiet window → must NOT reset idle (§2.4).
    assert!(t
        .activity(10_000, Activity::MouseMove { dx: 1.0, dy: 1.0 })
        .is_empty()); // ~1.41
    assert!(t
        .activity(20_000, Activity::MouseMove { dx: 2.0, dy: 2.0 })
        .is_empty()); // +2.83 = ~4.24
    run_ticks(&mut t, 20_000, 60_000, &mut ev);

    // idle still fires on the ORIGINAL timeline (warn 40s, confirm 60s); no dismiss.
    assert!(ev
        .iter()
        .any(|e| e.kind == EventKind::IdleWarned && e.at == 40_000));
    assert!(ev.iter().any(
        |e| matches!(e.kind, EventKind::IdleConfirmed { void_seconds: 60 }) && e.at == 60_000
    ));
    assert!(!ev.iter().any(|e| e.kind == EventKind::IdleDismissed));
}

#[test]
fn scenario_7_warning_then_dismiss() {
    let mut t = BillingTracker::new(Config::default());
    let mut ev = Vec::new();
    ev.extend(t.set_active_tab(0, c1()));
    run_ticks(&mut t, 0, 40_000, &mut ev); // reach the warning at 40s
    assert!(ev.iter().any(|e| e.kind == EventKind::IdleWarned));
    ev.extend(t.activity(45_000, Activity::Key)); // qualifying input dismisses
    run_ticks(&mut t, 45_000, 60_000, &mut ev); // continue to original 60s

    assert!(ev.iter().any(|e| e.kind == EventKind::IdleDismissed));
    // must NOT confirm at 60s — the reset pushed confirm to 45s+60s=105s.
    assert!(!ev
        .iter()
        .any(|e| matches!(e.kind, EventKind::IdleConfirmed { .. })));
}
