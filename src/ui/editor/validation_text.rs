use crate::catalog::HousingCatalog;
use crate::editor::document::PresetDocument;
use crate::editor::validation::{
    SpecialCapKind, ValidationIssue, ValidationIssueKind, ValidationReport, ValidationSeverity,
};
use crate::i18n::UiLanguage;
use crate::scene::ids::ZoneScope;

use super::resolve_object_name;

pub const fn issue_prefix(severity: ValidationSeverity) -> &'static str {
    match severity {
        ValidationSeverity::Error => "✕",
        ValidationSeverity::Warning => "△",
        ValidationSeverity::Ok => "✓",
    }
}

pub const fn special_cap_label(kind: SpecialCapKind, lang: UiLanguage) -> &'static str {
    match kind {
        SpecialCapKind::Aquarium => lang.pick("어항", "Aquarium", "アクアリウム"),
        SpecialCapKind::Mannequin => lang.pick("마네킹", "Mannequin", "マネキン"),
        SpecialCapKind::Flowerpot => lang.pick("화분", "Flowerpot", "植木鉢"),
        SpecialCapKind::NpcPermit => lang.pick("고용 NPC", "NPC Permit", "雇用NPC"),
        SpecialCapKind::Orchestrion => lang.pick("오케스트리온", "Orchestrion", "オーケストリオン"),
        SpecialCapKind::MessageBook => lang.pick("교류장", "Message Book", "交流帳"),
        SpecialCapKind::AetherialWheel => {
            lang.pick("에테르 휠", "Aetherial Wheel", "エーテルホイール")
        }
        SpecialCapKind::TripleTriad => {
            lang.pick("트리플 트라이어드", "Triple Triad", "トリプルトライアド")
        }
        SpecialCapKind::ChocoboStable => lang.pick("초코보 축사", "Chocobo Stable", "チョコボ厩舎"),
        SpecialCapKind::GardenPatch => lang.pick("밭", "Garden Patch", "畑"),
    }
}

pub fn format_validation_issue(
    issue: &ValidationIssue,
    lang: UiLanguage,
    catalog: Option<&HousingCatalog>,
    scope: ZoneScope,
    document: &PresetDocument,
) -> String {
    match &issue.kind {
        ValidationIssueKind::InvalidTransform => lang
            .pick("잘못된 좌표 값", "Invalid coordinates", "無効な座標")
            .to_owned(),
        ValidationIssueKind::ItemIdMismatch {
            catalog_id,
            stored,
            expected,
        } => match lang {
            UiLanguage::Ko => format!(
                "가구 #{catalog_id}의 아이템 ID는 {expected}이지만 문서에 {stored}가 저장돼 있습니다."
            ),
            UiLanguage::En => format!(
                "Furniture #{catalog_id} uses item {expected}. The document specifies {stored}."
            ),
            UiLanguage::Ja => format!(
                "家具 #{catalog_id} のアイテムIDは {expected} ですが、保存値は {stored} です。"
            ),
        },
        ValidationIssueKind::WrongScope { .. } => lang
            .pick(
                "실내/실외 영역 불일치",
                "Wrong zone (Interior/Exterior)",
                "室内/庭具の領域不一致",
            )
            .to_owned(),
        ValidationIssueKind::OutOfBounds { .. } => lang
            .pick(
                "배치 가능 범위 이탈",
                "Outside placeable bounds",
                "配置可能範囲外",
            )
            .to_owned(),
        ValidationIssueKind::PileLimitOverlap {
            other_id,
            other_catalog_id,
        } => {
            let partner_name = document
                .scope_objects(scope)
                .iter()
                .find(|o| o.id == *other_id)
                .map(|obj| resolve_object_name(obj, scope, catalog, lang))
                .or_else(|| {
                    catalog
                        .and_then(|c| c.furniture_by_catalog(scope, *other_catalog_id))
                        .filter(|e| !e.name.is_empty())
                        .map(|e| e.name.clone())
                })
                .unwrap_or_else(|| {
                    format!("{} #{other_catalog_id}", lang.pick("가구", "Item", "家具"))
                });
            match lang {
                UiLanguage::Ko => format!("겹침 금지 가구 충돌: {partner_name}"),
                UiLanguage::En => format!("Overlaps incompatible item: {partner_name}"),
                UiLanguage::Ja => format!("重複禁止家具と干渉: {partner_name}"),
            }
        }
        ValidationIssueKind::TotalSlotLimitExceeded { used, limit } => match lang {
            UiLanguage::Ko => format!("배치 상한 초과 ({used}/{limit})"),
            UiLanguage::En => format!("Slot limit exceeded ({used}/{limit})"),
            UiLanguage::Ja => format!("設置上限超過 ({used}/{limit})"),
        },
        ValidationIssueKind::SpecialCategoryCapExceeded { kind, used, limit } => {
            let kind_lbl = special_cap_label(*kind, lang);
            match lang {
                UiLanguage::Ko => format!("{kind_lbl} 상한 초과 ({used}/{limit})"),
                UiLanguage::En => format!("{kind_lbl} limit exceeded ({used}/{limit})"),
                UiLanguage::Ja => format!("{kind_lbl}上限超過 ({used}/{limit})"),
            }
        }
        ValidationIssueKind::LowFloatSnapRisk {
            clearance_m,
            min_safe_m,
        } => match lang {
            UiLanguage::Ko => {
                format!("재접속 시 바닥 스냅 위험 (높이 {clearance_m:.2}m < 권장 {min_safe_m:.2}m)")
            }
            UiLanguage::En => {
                format!("Low-float snap risk on reload ({clearance_m:.2}m < safe {min_safe_m:.2}m)")
            }
            UiLanguage::Ja => {
                format!("再入室時の床スナップ注意 (高さ {clearance_m:.2}m < 推奨 {min_safe_m:.2}m)")
            }
        },
        ValidationIssueKind::ParentAttachmentOverload { count, limit } => match lang {
            UiLanguage::Ko => format!("밀집 부착 주의 ({count}개 > 권장 {limit}개)"),
            UiLanguage::En => format!("Dense attachment cluster ({count} > recommended {limit})"),
            UiLanguage::Ja => format!("密集配置注意 ({count}個 > 推奨 {limit}個)"),
        },
        ValidationIssueKind::VanillaSurfaceMissing => lang
            .pick(
                "바닐라 배치 면 없음 (일반 배치 불가)",
                "No vanilla placement surface (requires glitch)",
                "バニラ配置面なし (通常配置不可)",
            )
            .to_owned(),
        ValidationIssueKind::VanillaWallClearanceBlocked => lang
            .pick(
                "바닐라 벽 간섭 감지",
                "Vanilla wall clearance blocked",
                "バニラ壁干渉を検知",
            )
            .to_owned(),
    }
}

pub fn format_object_issues_tooltip(
    issues: &[ValidationIssue],
    lang: UiLanguage,
    catalog: Option<&HousingCatalog>,
    scope: ZoneScope,
    document: &PresetDocument,
) -> String {
    issues
        .iter()
        .map(|issue| {
            let prefix = issue_prefix(issue.severity);
            let msg = format_validation_issue(issue, lang, catalog, scope, document);
            format!("{prefix} {msg}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_report_summary_tooltip(
    report: &ValidationReport,
    highlights_on: bool,
    lang: UiLanguage,
    catalog: Option<&HousingCatalog>,
    scope: ZoneScope,
    document: &PresetDocument,
) -> String {
    let mut lines = Vec::new();
    let header = if report.error_object_count == 0
        && report.warning_object_count == 0
        && report.global_issues.is_empty()
    {
        lang.pick(
            "배치 규칙 검증 통과 (이슈 없음)",
            "Placement validation passed (no issues)",
            "配置ルール検証OK (問題なし)",
        )
        .to_owned()
    } else {
        match lang {
            UiLanguage::Ko => format!(
                "배치 규칙 검증: 오류 {}개 가구 · 주의 {}개 가구",
                report.error_object_count, report.warning_object_count
            ),
            UiLanguage::En => format!(
                "Placement rules: {} error item(s) · {} warning item(s)",
                report.error_object_count, report.warning_object_count
            ),
            UiLanguage::Ja => format!(
                "配置ルール検証: エラー {}件・注意 {}件",
                report.error_object_count, report.warning_object_count
            ),
        }
    };
    lines.push(header);
    for issue in &report.global_issues {
        let prefix = issue_prefix(issue.severity);
        let msg = format_validation_issue(issue, lang, catalog, scope, document);
        lines.push(format!("{prefix} {msg}"));
    }
    let toggle_hint = if highlights_on {
        lang.pick(
            "클릭: 뷰포트 배치 위반 강조 끄기",
            "Click: hide viewport violation highlights",
            "クリック: ビューポートの違反強調をオフ",
        )
    } else {
        lang.pick(
            "클릭: 뷰포트 배치 위반 강조 켜기",
            "Click: show viewport violation highlights",
            "クリック: ビューポートの違反強調をオン",
        )
    };
    lines.push(toggle_hint.to_owned());
    lines.join("\n")
}
