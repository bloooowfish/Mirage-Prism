use super::*;
use crate::housing_scene::ids::{ExteriorSurroundings, WardPlotMeta};
use mirage_housing::editor::document::ExteriorSection;

#[test]
fn stage2_ward_drawer_commits_only_the_clicked_plot_across_undo_and_redo() {
    let (_tmp, repo, mut session) = setup_test_session("ward_plot_commit");
    let district = HousingDistrict::Mist;
    let saved = ExteriorSurroundings::Ward {
        district,
        plot_number: 1,
    };
    let proposed = ExteriorSurroundings::Ward {
        district,
        plot_number: 7,
    };
    session.document.shell.active_scope = ZoneScope::Exterior;
    session.document.shell.size = HouseSize::Small;
    session.document.exterior = Some(ExteriorSection {
        surroundings: saved,
        ..Default::default()
    });
    let catalog = mock_united_catalog();
    let mut harness = FixturesHarness::new(&repo, &catalog);
    harness.ctx.style_mut(|s| s.animation_time = 0.0);
    let mut state = EditorUiState::new();
    state.prefs.ui_lang = UiLanguage::En;
    let (_, commands) = harness.run(&session, vec![], &mut state);
    assert!(commands.is_empty(), "empty cache");
    state.ward_plots_cache.insert(
        district,
        vec![
            WardPlotMeta {
                plot_number: 1,
                size: HouseSize::Large,
            },
            WardPlotMeta {
                plot_number: 7,
                size: HouseSize::Small,
            },
            WardPlotMeta {
                plot_number: 9,
                size: HouseSize::Small,
            },
        ],
    );
    let suggested_label = |shapes: &[_]| {
        collect_rendered_texts(shapes)
            .into_iter()
            .filter(|(text, _, _)| text.starts_with("Plot #7"))
            .map(|(_, rect, _)| rect.center())
            .collect::<Vec<_>>()
    };
    let mut combo = Pos2::ZERO;
    for _ in 0..3 {
        let (shapes, commands) = harness.run(&session, vec![], &mut state);
        assert!(
            commands.is_empty(),
            "drawing an uncommitted suggestion emitted {commands:?}"
        );
        combo = suggested_label(&shapes)[0];
    }
    let (_, opening) = harness.run(&session, click_events_at(combo), &mut state);
    assert!(opening.is_empty(), "opening the plot selector");
    let (popup, pending) = harness.run(&session, vec![], &mut state);
    assert!(pending.is_empty());
    let labels = suggested_label(&popup);
    assert_eq!(
        labels.len(),
        2,
        "button and popup row for the suggested plot"
    );
    let (_, selection) = harness.run(&session, click_events_at(labels[1]), &mut state);
    assert_eq!(
        selection,
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::SetExteriorSurroundings(proposed)
        )]
    );
    session.set_exterior_surroundings(proposed, 1).unwrap();
    for expected in [proposed, saved, proposed] {
        if session.document.exterior.as_ref().unwrap().surroundings != expected {
            if expected == saved {
                session.undo().unwrap();
            } else {
                session.redo().unwrap();
            }
        }
        let (_, commands) = harness.run(&session, vec![], &mut state);
        assert!(
            commands.is_empty(),
            "drawing the restored plot emitted {commands:?}"
        );
        assert_eq!(
            session.document.exterior.as_ref().unwrap().surroundings,
            expected
        );
    }
}
