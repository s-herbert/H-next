//! Transient presentation only. Never publish arguments, tool results,
//! plugin payloads or a private plan. Only dispatch creates an entry.
use super::{Arc, Instant, Snapshot};
use h_call::lane::Action;

#[derive(Clone)]
pub(crate) struct Activity {
    action: Action,
    pub label: String,
    pub ok: Option<bool>,
    pub at: Instant,
}
impl Snapshot {
    pub(super) fn dispatched(&mut self, action: Action, name: &str) {
        let list = Arc::make_mut(&mut self.activity);
        if list.iter().any(|entry| entry.action == action) {
            return;
        }
        if list.len() == 3 {
            list.remove(0);
        }
        list.push(Activity {
            action,
            label: name.chars().take(64).collect(),
            ok: None,
            at: Instant::now(),
        });
    }
    pub(super) fn reported(&mut self, action: Action, ok: bool) {
        let list = Arc::make_mut(&mut self.activity);
        if let Some(entry) = list
            .iter_mut()
            .find(|a| a.action == action && a.ok.is_none())
        {
            entry.ok = Some(ok);
            entry.at = Instant::now();
        }
    }
}

#[test]
fn activity_tracks_dispatch_not_history_and_ignores_late_receipts() {
    let action = |id| Action {
        batch: h_call::lane::Batch {
            session: 1,
            turn: 1,
            sequence: 1,
        },
        id,
        activation: 2,
        scene: None,
    };
    let mut snapshot = Snapshot::default();
    for id in 1..=4 {
        snapshot.dispatched(action(id), "set_lights");
    }
    let prior = snapshot.clone();
    snapshot.reported(action(1), true);
    snapshot.reported(action(4), false);
    snapshot.dispatched(action(4), "duplicate");
    snapshot.reported(action(4), true);
    assert_eq!(snapshot.activity.len(), 3);
    assert_eq!(snapshot.activity[2].ok, Some(false));
    assert_eq!(snapshot.activity[2].label, "set_lights");
    assert!(prior.activity.iter().all(|a| a.ok.is_none()));
    let mut fresh = Snapshot::default();
    fresh.reported(action(4), true);
    assert!(fresh.activity.is_empty());
}
