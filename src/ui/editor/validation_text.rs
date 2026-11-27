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
    let header = if report.error_object_count == 0 && report.global_issues.is_empty() {
        lang.pick(
            "리테일 배치 규칙 통과 (위반 없음)",
            "Retail placement rules passed (no violations)",
            "リテール配置ルールOK (違反なし)",
        )
        .to_owned()
    } else {
        let count = if report.error_object_count > 0 {
            report.error_object_count
        } else {
            report.total_errors
        };
        match lang {
            UiLanguage::Ko => format!("리테일 배치 규칙 위반: {count}개 가구"),
            UiLanguage::En => format!("Retail placement rules: {count} violating item(s)"),
            UiLanguage::Ja => format!("リテール配置ルール違反: {count}件"),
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
