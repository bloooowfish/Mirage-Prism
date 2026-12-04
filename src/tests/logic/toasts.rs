use std::time::{Duration, Instant};

use crate::window::toasts::{TOAST_TTL, TOAST_WARNING_TTL, ToastQueue};

fn secs(n: f32) -> Duration {
    Duration::from_secs_f32(n)
}

#[test]
fn info_replaces_info_but_never_a_showing_warning() {
    let t0 = Instant::now();
    let mut q = ToastQueue::default();
    q.push("saved".into(), false, t0);
    q.push("time changed".into(), false, t0 + secs(1.0));
    assert_eq!(q.active(t0 + secs(1.5)), Some(("time changed", false)));

    // A warning takes over an info toast immediately...
    q.push("autosave failed".into(), true, t0 + secs(2.0));
    assert_eq!(q.active(t0 + secs(2.0)), Some(("autosave failed", true)));
    // ...and the info that follows waits until the warning has had its time.
    q.push("exported".into(), false, t0 + secs(2.5));
    assert_eq!(q.active(t0 + secs(8.9)), Some(("autosave failed", true)));
    let handover = t0 + secs(2.0) + TOAST_WARNING_TTL;
    assert_eq!(q.active(handover), Some(("exported", false)));
    // The waiting toast gets its full display time once it is on screen,
    // even if the queue is pruned in between.
    q.push("exported".into(), false, handover + secs(0.1));
    assert_eq!(
        q.active(handover + TOAST_TTL - secs(0.2)),
        Some(("exported", false))
    );
    assert_eq!(q.active(handover + secs(0.1) + TOAST_TTL), None);
}

#[test]
fn warnings_queue_deduplicate_and_dismiss_advances() {
    let t0 = Instant::now();
    let mut q = ToastQueue::default();
    q.push("first".into(), true, t0);
    q.push("second".into(), true, t0 + secs(0.5));
    q.push("second".into(), true, t0 + secs(0.6));
    assert_eq!(q.active(t0 + secs(1.0)), Some(("first", true)));
    assert!(
        q.remaining(t0 + secs(1.0))
            .is_some_and(|d| d <= TOAST_WARNING_TTL)
    );

    q.dismiss(t0 + secs(1.0));
    assert_eq!(q.active(t0 + secs(1.0)), Some(("second", true)));
    // Dismissing restarts the next toast's clock from the dismissal.
    assert_eq!(
        q.active(t0 + secs(1.0) + TOAST_WARNING_TTL - secs(0.1)),
        Some(("second", true))
    );
    q.dismiss(t0 + secs(2.0));
    assert_eq!(q.active(t0 + secs(2.0)), None);

    // The waiting line is capped; the toast on screen is never dropped.
    for i in 0..10 {
        q.push(format!("w{i}"), true, t0 + secs(3.0));
    }
    assert_eq!(q.active(t0 + secs(3.0)), Some(("w0", true)));
    q.clear();
    assert_eq!(q.active(t0 + secs(3.0)), None);
}

#[test]
fn info_behind_warning_coalesces_and_never_evicts_queued_warnings() {
    let t0 = Instant::now();
    let mut q = ToastQueue::default();
    q.push("w0".into(), true, t0);
    q.push("w1".into(), true, t0 + secs(0.1));
    // Many rapid routine info updates coalesce into one latest info toast
    // and never evict the queued warning w1.
    for i in 0..10 {
        q.push(format!("info {i}"), false, t0 + secs(0.2));
    }
    let id_w0 = q.active_id(t0 + secs(0.2)).unwrap();
    q.dismiss(t0 + secs(0.3));
    assert_eq!(q.active(t0 + secs(0.3)), Some(("w1", true)));
    let id_w1 = q.active_id(t0 + secs(0.3)).unwrap();
    assert_ne!(id_w0, id_w1);
    q.dismiss(t0 + secs(0.4));
    assert_eq!(q.active(t0 + secs(0.4)), Some(("info 9", false)));
    let id_info = q.active_id(t0 + secs(0.4)).unwrap();
    assert_ne!(id_w1, id_info);
    assert_eq!(q.active(t0 + secs(0.4) + TOAST_TTL), None);
    assert_eq!(q.active_id(t0 + secs(0.4) + TOAST_TTL), None);

    // When the waiting line is full of warnings, an incoming info toast is dropped.
    let mut full = ToastQueue::default();
    for i in 0..4 {
        full.push(format!("w{i}"), true, t0);
    }
    full.push("ignored info".into(), false, t0 + secs(0.1));
    for expected in ["w0", "w1", "w2", "w3"] {
        assert_eq!(full.active(t0 + secs(0.2)), Some((expected, true)));
        full.dismiss(t0 + secs(0.2));
    }
    assert_eq!(full.active(t0 + secs(0.2)), None);
}

#[test]
fn new_warning_evicts_waiting_info_and_displays_ahead_of_info() {
    let t0 = Instant::now();
    let mut q = ToastQueue::default();
    q.push("w0".into(), true, t0);
    q.push("info".into(), false, t0 + secs(0.1));
    q.push("w1".into(), true, t0 + secs(0.2));
    q.push("w2".into(), true, t0 + secs(0.3));
    // Queue is at capacity (w0 + 3 waiters: w1, w2, info). Pushing w3 evicts info.
    q.push("w3".into(), true, t0 + secs(0.4));

    for expected in ["w0", "w1", "w2", "w3"] {
        assert_eq!(q.active(t0 + secs(0.5)), Some((expected, true)));
        q.dismiss(t0 + secs(0.5));
    }
    assert_eq!(q.active(t0 + secs(0.5)), None);
}
