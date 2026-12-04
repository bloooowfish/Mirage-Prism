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
