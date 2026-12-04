use std::fs;
use std::time::{Duration, Instant};

use crate::editor::repo::PresetRepository;
use crate::housing_scene::ids::{HouseSize, HousingDistrict};
use crate::window::autosave::{AutosaveEvent, AutosaveTracker};
use crate::window::recovery_state::{DeviceLoss, SceneRecovery};
use mirage_housing::test_fixtures::TempDir;

#[test]
fn failed_autosave_waits_for_each_deadline_and_recovers_the_current_document() -> anyhow::Result<()>
{
    let tmp = TempDir::new("diagnostic-autosave");
    let mut repo = PresetRepository::open(tmp.path().to_owned())?;
    let doc = repo.create_blank("Tracked".into(), HouseSize::Small, HousingDistrict::Mist, 1)?;
    let dir = tmp.path().join("autosave");
    // A regular file blocks child writes even under an elevated Windows test runner.
    fs::remove_dir(&dir)?;
    fs::write(&dir, "blocked")?;

    let start = Instant::now();
    let mut tracker = AutosaveTracker::default();
    tracker.reset(0);
    let mut attempts = Vec::new();
    let mut events = Vec::new();
    for second in 0..=200 {
        if second == 200 {
            fs::remove_file(&dir)?;
            fs::create_dir(&dir)?;
        }
        let event = tracker.tick(start + Duration::from_secs(second), 1, true, false, || {
            attempts.push(second);
            repo.write_autosave(&doc, second).map(|_| ())
        });
        if let Some(event) = event {
            events.push(event);
        }
    }
    assert_eq!(attempts, [30, 35, 50, 80, 140, 200]);
    assert!(matches!(
        events.as_slice(),
        [
            AutosaveEvent::Failed(_),
            AutosaveEvent::Recovered {
                failures: 5,
                suppressed: 4
            }
        ]
    ));
    assert_eq!(repo.check_recovery(&doc.meta.id).unwrap().document, doc);
    Ok(())
}

#[test]
fn dirty_deadline_survives_new_edits_and_document_reset_clears_the_backoff() {
    let start = Instant::now();
    let mut tracker = AutosaveTracker::default();
    tracker.reset(0);
    for (second, rev) in [(0, 1), (25, 2), (50, 3), (59, 4)] {
        assert_eq!(
            tracker.tick(
                start + Duration::from_secs(second),
                rev,
                true,
                false,
                || panic!("early write")
            ),
            None
        );
    }
    let deadline = start + Duration::from_secs(60);
    assert_eq!(
        tracker.tick(deadline, 4, true, true, || panic!("gesture write")),
        None
    );
    assert!(matches!(
        tracker.tick(deadline, 4, true, false, || anyhow::bail!("injected")),
        Some(AutosaveEvent::Failed(_))
    ));
    tracker.reset(0);
    assert_eq!(
        tracker.tick(deadline, 1, true, false, || panic!(
            "early write after reset"
        )),
        None
    );
    let mut writes = 0;
    assert_eq!(
        tracker.tick(deadline + Duration::from_secs(30), 1, true, false, || {
            writes += 1;
            Ok(())
        }),
        None
    );
    assert_eq!(writes, 1);
}

#[test]
fn sixty_frame_backoff_window_makes_no_additional_autosave_attempt() -> anyhow::Result<()> {
    let tmp = TempDir::new("autosave-wait");
    let mut repo = PresetRepository::open(tmp.path().to_owned())?;
    let doc = repo.create_blank("Waiting".into(), HouseSize::Small, HousingDistrict::Mist, 1)?;
    let dir = tmp.path().join("autosave");
    fs::remove_dir(&dir)?;
    fs::write(dir, "blocks autosave directory")?;
    let mut tracker = AutosaveTracker::default();
    let now = Instant::now();
    let mut writes = 0;
    let mut write = || {
        writes += 1;
        repo.write_autosave(&doc, 31).map(|_| ())
    };
    tracker.tick(now, 1, true, false, &mut write);
    let due = now + Duration::from_secs(30);
    assert!(!tracker.is_failing());
    assert!(matches!(
        tracker.tick(due, 1, true, false, &mut write),
        Some(AutosaveEvent::Failed(_))
    ));
    assert!(tracker.is_failing());
    let begin = Instant::now();
    for frame in 1..=60 {
        assert_eq!(
            tracker.tick(
                due + Duration::from_micros(frame * 16_667),
                1,
                true,
                false,
                &mut write
            ),
            None
        );
    }
    let elapsed = begin.elapsed();
    assert_eq!(writes, 1);
    println!(
        "60 autosave ticks in backoff: {} microseconds total, 0 writes and 0 events",
        elapsed.as_micros()
    );
    Ok(())
}

#[test]
fn device_incidents_keep_the_first_trigger_across_retries_and_renew_after_recovery() {
    let now = Instant::now();
    let mut state = None;
    let mut previous_id = None;
    for source in ["frame", "scene_edit", "gesture", "scene_rebuild"] {
        if source == "scene_rebuild" {
            assert!(SceneRecovery::schedule_rebuild(&mut state, now, now));
            assert!(!SceneRecovery::schedule_rebuild(&mut state, now, now));
        }
        let first =
            SceneRecovery::schedule_device(&mut state, DeviceLoss::during(source), now, now)
                .unwrap();
        assert_ne!(previous_id, Some(first.id));
        assert_eq!(first.source, source);
        assert!(
            SceneRecovery::schedule_device(&mut state, DeviceLoss::during("frame"), now, now)
                .is_none()
        );
        assert!(!SceneRecovery::schedule_rebuild(&mut state, now, now));
        let Some(SceneRecovery::ReplaceDevice(mut incident)) = state else {
            panic!("missing incident")
        };
        assert_eq!(incident.id, first.id);
        for attempt in 1..=20 {
            let due = now + Duration::from_secs(2 * (attempt - 1));
            if attempt > 1 {
                assert!(!incident.attempt(due - Duration::from_millis(1)));
            }
            assert!(incident.attempt(due));
            assert_eq!(u64::from(incident.attempts), attempt);
            assert_eq!(
                incident.log_failed_attempt(),
                matches!(attempt, 1 | 2 | 5 | 10 | 20)
            );
        }
        previous_id = Some(incident.id);
        state = None;
    }
}
