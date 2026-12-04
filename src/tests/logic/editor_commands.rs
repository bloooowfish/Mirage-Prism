use crate::editor::EditorSession;
use crate::editor::command::EditOp;
use crate::editor::delta::SceneDelta;
use crate::editor::document::{PresetDocument, PresetId, Transform3D};
use crate::editor::group_ops::{
    build_flag_patches, build_toggle_group_hidden_ops, build_unhide_all_ops,
    delete_unlocked_objects, sync_group_hidden_ops,
};
use crate::editor::selection::SelectionMode;
use crate::housing_scene::ids::{GroupId, HouseSize, HousingDistrict, ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use crate::ui::editor::{EditorUiCommand, SettingsCmd, ShoppingListFormat};
use crate::window::{
    build_teamcraft_redirect_html, design_zone_mismatch_toast, format_delete_toast,
    furniture_zone_changed_toast, shopping_dialog_meta, shopping_fallback_item_name,
    shopping_fallback_raw_item_name, shopping_fallback_stain_name, trash_emptied_toast,
};

#[test]
fn batch_flag_patches_and_delete_skip_locked_with_localized_toast() {
    let doc = PresetDocument::new_blank(
        PresetId::new("cmd_test").expect("valid id"),
        "Cmd Test".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Mist,
        0,
    );
    let mut session = EditorSession::new(doc);
    let (id1, _) = session
        .spawn_object(1, 101, Transform3D::default(), 1)
        .unwrap();
    let (id2, _) = session
        .spawn_object(2, 102, Transform3D::default(), 2)
        .unwrap();
    let (id3, _) = session
        .spawn_object(3, 103, Transform3D::default(), 3)
        .unwrap();
    let scope = session.active_scope();

    // Batch hide in 1 Undo op
    let patches = build_flag_patches(
        &session.document,
        scope,
        &[id1, id2, id2],
        Some(true),
        None,
        None,
    );
    assert_eq!(patches.len(), 2);
    session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Hide items",
            None,
            10,
            vec![EditOp::SetEditorFlags {
                scope,
                entries: patches,
            }],
        )
        .unwrap();
    assert!(session.document.interior.furniture[0].hidden);
    assert!(session.document.interior.furniture[1].hidden);
    assert!(!session.document.interior.furniture[2].hidden);
    session
        .history
        .undo(&mut session.document, &mut session.selection)
        .unwrap();
    assert!(!session.document.interior.furniture[0].hidden);
    assert!(!session.document.interior.furniture[1].hidden);

    // Lock id2, then delete [id1, id2, id3] -> deletes 2, skips 1, 1 undo restores both
    let lock_patches = build_flag_patches(&session.document, scope, &[id2], None, Some(true), None);
    session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Lock items",
            None,
            15,
            vec![EditOp::SetEditorFlags {
                scope,
                entries: lock_patches,
            }],
        )
        .unwrap();
    let (deleted, skipped, _) = delete_unlocked_objects(&mut session, &[id1, id2, id3], 20);
    assert_eq!((deleted, skipped), (2, 1));
    assert_eq!(session.document.interior.furniture.len(), 1);
    assert_eq!(session.document.interior.furniture[0].id, id2);

    let (msg_ko, warn_ko) =
        format_delete_toast(UiLanguage::Ko, "Ctrl+Z", deleted, skipped).unwrap();
    assert!(!warn_ko);
    assert_eq!(msg_ko, "2개 삭제됨 · Ctrl+Z 되돌리기 (잠긴 1개 제외)");
    let (msg_en, warn_en) =
        format_delete_toast(UiLanguage::En, "Ctrl+Z", deleted, skipped).unwrap();
    assert!(!warn_en);
    assert_eq!(
        msg_en,
        "Deleted 2 item(s) · Ctrl+Z to undo (1 locked skipped)"
    );
    let (msg_ja, warn_ja) =
        format_delete_toast(UiLanguage::Ja, "Ctrl+Z", deleted, skipped).unwrap();
    assert!(!warn_ja);
    assert_eq!(msg_ja, "2個削除 · Ctrl+Zで元に戻す (固定1個除外)");
    let (msg_unbound, _) = format_delete_toast(UiLanguage::Ko, "", deleted, 0).unwrap();
    assert_eq!(msg_unbound, "2개 삭제됨");

    // Deleting only locked id2 skips 1 and emits warning toast
    let (d2, s2, _) = delete_unlocked_objects(&mut session, &[id2], 25);
    assert_eq!((d2, s2), (0, 1));
    let (w_ko, is_w) = format_delete_toast(UiLanguage::Ko, "Ctrl+Z", d2, s2).unwrap();
    assert!(is_w);
    assert_eq!(w_ko, "잠긴 항목 1개는 삭제되지 않았습니다.");
    let (w_en, is_w_en) = format_delete_toast(UiLanguage::En, "Ctrl+Z", d2, s2).unwrap();
    assert!(is_w_en);
    assert_eq!(w_en, "1 locked item(s) were not deleted.");
    let (w_ja, is_w_ja) = format_delete_toast(UiLanguage::Ja, "Ctrl+Z", d2, s2).unwrap();
    assert!(is_w_ja);
    assert_eq!(w_ja, "固定中の1件は削除されませんでした。");
}

#[test]
fn localized_command_toasts_and_shopping_helpers_cover_all_languages() {
    for lang in UiLanguage::ALL {
        assert!(!furniture_zone_changed_toast(lang).is_empty());
        assert!(!design_zone_mismatch_toast(lang).is_empty());
        let emptied = trash_emptied_toast(lang, 3);
        assert!(emptied.contains('3'));
        let item = shopping_fallback_item_name(lang, 12, 345);
        assert!(item.contains("12") && item.contains("345"));
        let raw_item = shopping_fallback_raw_item_name(lang, 999);
        assert!(raw_item.contains("999"));
        let stain = shopping_fallback_stain_name(lang, 7);
        assert!(stain.contains('7'));
        let (tc_ext, tc_filter, tc_pat, tc_title) =
            shopping_dialog_meta(lang, ShoppingListFormat::Teamcraft);
        assert_eq!((tc_ext, tc_pat), ("txt", "*.txt"));
        assert!(!tc_filter.is_empty() && !tc_title.is_empty());
        let (html_ext, html_filter, html_pat, html_title) =
            shopping_dialog_meta(lang, ShoppingListFormat::HtmlChecklist);
        assert_eq!((html_ext, html_pat), ("html", "*.html"));
        assert!(!html_filter.is_empty() && !html_title.is_empty());
        let (txt_ext, txt_filter, txt_pat, txt_title) =
            shopping_dialog_meta(lang, ShoppingListFormat::TextChecklist);
        assert_eq!((txt_ext, txt_pat), ("txt", "*.txt"));
        assert!(!txt_filter.is_empty() && !txt_title.is_empty());
    }

    let long_url = format!("https://ffxivteamcraft.com/import/{}", "A".repeat(4200));
    let html = build_teamcraft_redirect_html(&long_url).expect("valid long Teamcraft URL");
    assert!(html.contains(&long_url));
    assert!(html.contains("window.location.replace"));
    assert!(build_teamcraft_redirect_html("https://example.com/bad").is_none());
    assert!(
        build_teamcraft_redirect_html("https://ffxivteamcraft.com/import/abc\"><script>").is_none()
    );
    assert_eq!(
        trash_emptied_toast(UiLanguage::Ko, 2),
        "휴지통 비움 (2개 삭제)"
    );
    assert_eq!(
        trash_emptied_toast(UiLanguage::En, 2),
        "Emptied Trash (2 deleted)"
    );
    assert_eq!(
        trash_emptied_toast(UiLanguage::Ja, 2),
        "ゴミ箱を空にしました (2件削除)"
    );
}

fn setup_group_hidden_test_session() -> (EditorSession, ObjectId, ObjectId, GroupId, ZoneScope) {
    let doc = PresetDocument::new_blank(
        PresetId::new("grp_hide_test").expect("valid id"),
        "Group Hide Test".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Mist,
        0,
    );
    let mut session = EditorSession::new(doc);
    let (a1, _) = session
        .spawn_object(1, 101, Transform3D::default(), 1)
        .unwrap();
    let (a2, _) = session
        .spawn_object(2, 102, Transform3D::default(), 2)
        .unwrap();
    session.select(&[a1, a2], SelectionMode::Replace, true);
    let gid = session
        .group_selected("Group A".into(), 3)
        .unwrap()
        .unwrap();
    let scope = session.active_scope();
    (session, a1, a2, gid, scope)
}

#[test]
fn group_hidden_toggle_and_unhide_all_round_trip() {
    let (mut session, a1, a2, gid, scope) = setup_group_hidden_test_session();

    // 1. Toggle group hidden ON -> group + members hidden + 2 SetHidden deltas; Undo restores.
    let hide_ops = build_toggle_group_hidden_ops(&session.document, scope, gid, true);
    let deltas = session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Toggle group visibility",
            None,
            10,
            hide_ops,
        )
        .unwrap();
    session.selection.prune(&session.document, scope);
    assert!(session.document.interior.groups[0].hidden);
    assert!(session.document.interior.furniture.iter().all(|o| o.hidden));
    assert!(session.selection.is_empty());
    assert_eq!(
        deltas,
        vec![
            SceneDelta::SetHidden {
                scope,
                id: a1,
                hidden: true,
            },
            SceneDelta::SetHidden {
                scope,
                id: a2,
                hidden: true,
            },
        ]
    );
    session.undo().unwrap();
    assert!(!session.document.interior.groups[0].hidden);
    assert!(
        session
            .document
            .interior
            .furniture
            .iter()
            .all(|o| !o.hidden)
    );

    // 2. Toggle group hidden ON again, then UnhideAll resets both members and group.hidden.
    let hide_ops = build_toggle_group_hidden_ops(&session.document, scope, gid, true);
    session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Toggle group visibility",
            None,
            11,
            hide_ops,
        )
        .unwrap();
    let unhide_ops = build_unhide_all_ops(&session.document, scope);
    session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Unhide all",
            None,
            12,
            unhide_ops,
        )
        .unwrap();
    assert!(!session.document.interior.groups[0].hidden);
    assert!(
        session
            .document
            .interior
            .furniture
            .iter()
            .all(|o| !o.hidden)
    );
}

#[test]
fn group_hidden_syncs_with_object_visibility_toggles() {
    let (mut session, a1, a2, _gid, scope) = setup_group_hidden_test_session();

    // Hiding all members via SetObjectsHidden sets group.hidden = true; showing one clears it.
    let hide_all_patches =
        build_flag_patches(&session.document, scope, &[a1, a2], Some(true), None, None);
    let mut ops = sync_group_hidden_ops(&session.document, scope, &hide_all_patches);
    ops.insert(
        0,
        EditOp::SetEditorFlags {
            scope,
            entries: hide_all_patches,
        },
    );
    session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Hide items",
            None,
            13,
            ops,
        )
        .unwrap();
    assert!(session.document.interior.groups[0].hidden);

    let show_one_patches =
        build_flag_patches(&session.document, scope, &[a1], Some(false), None, None);
    let mut ops = sync_group_hidden_ops(&session.document, scope, &show_one_patches);
    ops.insert(
        0,
        EditOp::SetEditorFlags {
            scope,
            entries: show_one_patches,
        },
    );
    session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Toggle visibility",
            None,
            14,
            ops,
        )
        .unwrap();
    assert!(!session.document.interior.groups[0].hidden);
}

#[test]
fn quick_no_assets_ffxiv_cfg_commands_route_to_settings_handler() {
    let cmds = [
        SettingsCmd::PreviewFfxivCfgPath(std::path::PathBuf::from("FFXIV.cfg")),
        SettingsCmd::PickFfxivCfgFile,
        SettingsCmd::ApplyFfxivCfgImport {
            include_display: true,
        },
        SettingsCmd::CancelFfxivCfgImport,
    ];
    for cmd in cmds {
        let ui_cmd = EditorUiCommand::from(cmd);
        assert!(matches!(ui_cmd, EditorUiCommand::Settings(_)));
        assert!(!ui_cmd.allowed_before_scene_ready());
    }
}

#[test]
fn quick_no_assets_shader_cache_commands_allowed_before_scene_ready() {
    for cmd in [
        SettingsCmd::OpenShaderCacheFolder,
        SettingsCmd::OpenFeedbackPage,
        SettingsCmd::ClearShaderCache,
    ] {
        let ui_cmd = EditorUiCommand::from(cmd);
        assert!(matches!(ui_cmd, EditorUiCommand::Settings(_)));
        assert!(ui_cmd.allowed_before_scene_ready());
    }
}
