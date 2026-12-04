use crate::catalog::HousingCatalog;
use crate::catalog::types::{FurnitureEntry, SgbSwitchSpec, SpecialBehavior, SwitchPolarity};
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::{UiLanguage, placement_filter_label};
use crate::model::EmploymentNpcVariant;
use mirage_housing::editor::document::PlacedObject;
use mirage_housing::editor::selection::SelectionGroupSummary;

use super::super::theme;
use super::super::{AppearanceCmd, EditorUiCommand, EditorUiContext, matches_folded_query};

pub(super) fn is_object_effectively_locked(
    obj: &PlacedObject,
    data: &EditorUiContext<'_>,
    scope: ZoneScope,
) -> bool {
    if obj.locked {
        return true;
    }
    let Some(gid) = obj.group_id else {
        return false;
    };
    data.session
        .document
        .scope_groups(scope)
        .iter()
        .any(|g| g.id == gid && g.locked)
}

pub(super) fn format_single_header_caption(
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    lang: UiLanguage,
) -> (String, Option<String>) {
    let resolved_item_id = if obj.item_id != 0 {
        obj.item_id
    } else {
        entry.map_or(0, |e| e.item_id)
    };
    let id_text = if resolved_item_id != 0 {
        format!("#{resolved_item_id}")
    } else {
        format!("#{}", obj.catalog_id)
    };
    let caption = if let Some(e) = entry {
        let cat = placement_filter_label(lang, Some(e.category));
        format!("{id_text} · {cat}")
    } else {
        id_text
    };
    let detail_tip = (resolved_item_id != 0 && obj.catalog_id != 0).then(|| {
        lang.tf(
            "inspector.id_detail_tip",
            &[
                ("item_id", &resolved_item_id.to_string()),
                ("catalog_id", &obj.catalog_id.to_string()),
            ],
        )
    });
    (caption, detail_tip)
}

/// Computes the next `sgb_state` for a quick interactive switch toggle (`0 <-> alt_state`).
#[must_use]
pub(crate) const fn next_binary_switch_state(current_state: u8, spec: SgbSwitchSpec) -> u8 {
    let alt = if spec.alt_count > 0 {
        spec.alt_states[0]
    } else {
        2
    };
    if current_state == alt { 0 } else { alt }
}

/// Resolves the localized label key and active pill highlight for a binary switch button.
#[must_use]
pub(crate) const fn binary_switch_button_state(
    sgb_state: u8,
    spec: SgbSwitchSpec,
    special: SpecialBehavior,
) -> (&'static str, bool) {
    let alt = if spec.alt_count > 0 {
        spec.alt_states[0]
    } else {
        2
    };
    let is_alt = sgb_state == alt;
    if matches!(special, SpecialBehavior::Food) {
        if is_alt {
            ("inspector.switch_state_empty", true)
        } else {
            ("inspector.switch_state_default", false)
        }
    } else {
        match spec.polarity {
            SwitchPolarity::ClosedToOpen => {
                if is_alt {
                    ("inspector.switch_state_open", true)
                } else {
                    ("inspector.switch_state_closed", false)
                }
            }
            SwitchPolarity::OffToOn => {
                if is_alt {
                    ("inspector.switch_state_on", true)
                } else {
                    ("inspector.switch_state_off", false)
                }
            }
            SwitchPolarity::OnToOff => {
                if is_alt {
                    ("inspector.switch_state_off", false)
                } else {
                    ("inspector.switch_state_on", true)
                }
            }
            SwitchPolarity::Toggle => {
                if is_alt {
                    ("inspector.switch_state_alt", true)
                } else {
                    ("inspector.switch_state_default", false)
                }
            }
        }
    }
}

/// Builds a `SetObjectCustomData` command updating `npc_variant` when the requested `(race_id, gender)`
/// resolves to a concrete employment NPC entry different from the current selection.
pub(crate) fn build_npc_permit_custom_data_cmd(
    obj: &PlacedObject,
    catalog: &HousingCatalog,
    npc_list_id: u32,
    target_race_id: u8,
    target_gender: u8,
) -> Option<EditorUiCommand> {
    let resolved = catalog.resolve_permit_variant(
        npc_list_id,
        Some(EmploymentNpcVariant {
            race_id: target_race_id,
            gender: target_gender,
            enpc_base_id: 0,
        }),
    )?;
    let next_variant = EmploymentNpcVariant {
        race_id: resolved.race_id,
        gender: resolved.gender,
        enpc_base_id: resolved.enpc_base_id,
    };
    if obj.object_data.npc_variant == Some(next_variant) {
        return None;
    }
    let mut next_data = obj.object_data.clone();
    next_data.npc_variant = Some(next_variant);
    Some(
        AppearanceCmd::SetObjectCustomData {
            id: obj.id,
            material_item_key: obj.material_item_key,
            sgb_state: obj.sgb_state,
            object_data: Box::new(next_data),
        }
        .into(),
    )
}

/// Visibility and tooltip keys for Inspector group/ungroup buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GroupActionButtons {
    pub group_tip_key: Option<&'static str>,
    pub ungroup_tip_key: Option<&'static str>,
}

/// Computes which group/ungroup action buttons should be shown for the active selection.
#[must_use]
pub(crate) fn group_action_buttons(
    summary: &SelectionGroupSummary,
    is_multi_select: bool,
) -> GroupActionButtons {
    let group_tip_key = if is_multi_select && summary.can_group() {
        Some(if summary.selected_groups.is_empty() {
            "inspector.group_selection_tip"
        } else {
            "inspector.merge_group_selection_tip"
        })
    } else {
        None
    };
    let ungroup_tip_key = summary
        .can_ungroup()
        .then_some(if summary.is_partial_group_selection {
            "inspector.detach_from_group_tip"
        } else {
            "inspector.ungroup_selection_tip"
        });
    GroupActionButtons {
        group_tip_key,
        ungroup_tip_key,
    }
}

pub(super) struct MultiHeaderMeta {
    pub(super) count: usize,
    pub(super) locked_count: usize,
    pub(super) editable_count: usize,
    pub(super) next_group_id: u64,
    pub(super) group_btns: GroupActionButtons,
}

pub(super) fn matches_item_id_query(
    name_folded: &str,
    alias_folded: &str,
    chosung: &str,
    id: u32,
    q: &str,
) -> bool {
    if q.is_empty() {
        return true;
    }
    let mut buf = [0u8; 10];
    let id_str = theme::format_u32_ascii(id, &mut buf);
    matches_folded_query(name_folded, alias_folded, chosung, id_str, q)
}
