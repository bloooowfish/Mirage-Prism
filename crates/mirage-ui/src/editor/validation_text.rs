use crate::catalog::HousingCatalog;
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::PresetDocument;
use mirage_housing::editor::validation::{
    SpecialCapKind, ValidationIssue, ValidationIssueKind, ValidationReport, ValidationSeverity,
};

use super::resolve_object_name;

pub const fn issue_prefix(severity: ValidationSeverity) -> &'static str {
    match severity {
        ValidationSeverity::Error => "✕",
        ValidationSeverity::Ok => "✓",
    }
}

pub fn special_cap_label(kind: SpecialCapKind, lang: UiLanguage) -> &'static str {
    let key = match kind {
        SpecialCapKind::Aquarium => "validation.special_cap.aquarium",
        SpecialCapKind::Mannequin => "validation.special_cap.mannequin",
        SpecialCapKind::Flowerpot => "validation.special_cap.flowerpot",
        SpecialCapKind::NpcPermit => "validation.special_cap.npc_permit",
        SpecialCapKind::Orchestrion => "validation.special_cap.orchestrion",
        SpecialCapKind::MessageBook => "validation.special_cap.message_book",
        SpecialCapKind::AetherialWheel => "validation.special_cap.aetherial_wheel",
        SpecialCapKind::TripleTriad => "validation.special_cap.triple_triad",
        SpecialCapKind::ChocoboStable => "validation.special_cap.chocobo_stable",
        SpecialCapKind::GardenPatch => "validation.special_cap.garden_patch",
    };
    lang.t(key)
}

pub fn format_validation_issue(
    issue: &ValidationIssue,
    lang: UiLanguage,
    catalog: Option<&HousingCatalog>,
    scope: ZoneScope,
    document: &PresetDocument,
) -> String {
    match &issue.kind {
        ValidationIssueKind::InvalidTransform => {
            lang.t("validation.issue.invalid_transform").to_owned()
        }
        ValidationIssueKind::ItemIdMismatch {
            catalog_id,
            stored,
            expected,
        } => {
            let catalog_id_str = catalog_id.to_string();
            let expected_str = expected.to_string();
            let stored_str = stored.to_string();
            lang.tf(
                "validation.issue.item_id_mismatch",
                &[
                    ("catalog_id", &catalog_id_str),
                    ("expected", &expected_str),
                    ("stored", &stored_str),
                ],
            )
        }
        ValidationIssueKind::WrongScope { .. } => lang.t("validation.issue.wrong_scope").to_owned(),
        ValidationIssueKind::OutOfBounds { .. } => {
            lang.t("validation.issue.out_of_bounds").to_owned()
        }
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
                    let id_str = other_catalog_id.to_string();
                    lang.tf("validation.fallback_item_id", &[("id", &id_str)])
                });
            lang.tf(
                "validation.issue.pile_limit_overlap",
                &[("partner", &partner_name)],
            )
        }
        ValidationIssueKind::TotalSlotLimitExceeded { used, limit } => {
            let used_str = used.to_string();
            let limit_str = limit.to_string();
            lang.tf(
                "validation.issue.total_slot_limit_exceeded",
                &[("used", &used_str), ("limit", &limit_str)],
            )
        }
        ValidationIssueKind::SpecialCategoryCapExceeded { kind, used, limit } => {
            let kind_lbl = special_cap_label(*kind, lang);
            let used_str = used.to_string();
            let limit_str = limit.to_string();
            lang.tf(
                "validation.issue.special_cap_exceeded",
                &[
                    ("kind", kind_lbl),
                    ("used", &used_str),
                    ("limit", &limit_str),
                ],
            )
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
        lang.t("validation.summary.passed").to_owned()
    } else {
        let count = if report.error_object_count > 0 {
            report.error_object_count
        } else {
            report.total_errors
        };
        let count_str = count.to_string();
        lang.tf("validation.summary.violations", &[("count", &count_str)])
    };
    lines.push(header);
    for issue in &report.global_issues {
        let prefix = issue_prefix(issue.severity);
        let msg = format_validation_issue(issue, lang, catalog, scope, document);
        lines.push(format!("{prefix} {msg}"));
    }
    let toggle_hint = if highlights_on {
        lang.t("validation.summary.hide_highlights_hint")
    } else {
        lang.t("validation.summary.show_highlights_hint")
    };
    lines.push(toggle_hint.to_owned());
    lines.join("\n")
}
