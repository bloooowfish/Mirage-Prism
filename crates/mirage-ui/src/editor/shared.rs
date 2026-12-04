use egui::{Color32, CornerRadius, Pos2, Rect, Stroke, TextureId, Vec2};

use crate::catalog::HousingCatalog;
use crate::housing_scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};
use crate::i18n::UiLanguage;
use crate::scene::render_types::OutputLutMode;
use crate::ui::icon_atlas::IconAtlasCache;
use mirage_housing::editor::document::PlacedObject;

use super::theme::{self, GLASS_DANGER, GLASS_PLACEHOLDER};

pub fn color_filter_label(mode: OutputLutMode, lang: UiLanguage) -> &'static str {
    let key = match mode {
        OutputLutMode::Off => "panels.color_filter.off",
        OutputLutMode::Protanopia => "panels.color_filter.protanopia",
        OutputLutMode::Deuteranopia => "panels.color_filter.deuteranopia",
        OutputLutMode::Tritanopia => "panels.color_filter.tritanopia",
    };
    lang.t(key)
}

pub(crate) fn draw_icon_tile(
    ui: &mut egui::Ui,
    atlas: &mut IconAtlasCache,
    tex_id: TextureId,
    frame_index: u64,
    icon_id: u32,
    size: Vec2,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    paint_icon_tile(ui.painter(), atlas, tex_id, frame_index, icon_id, rect);
    rect
}

/// Paint-only variant of [`draw_icon_tile`] for icons inside another widget's rect.
pub(crate) fn paint_icon_tile(
    painter: &egui::Painter,
    atlas: &mut IconAtlasCache,
    tex_id: TextureId,
    frame_index: u64,
    icon_id: u32,
    rect: Rect,
) {
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::radius::CTRL),
        GLASS_PLACEHOLDER,
    );
    if icon_id != 0
        && let Some(uv) = atlas.request_uv(icon_id, frame_index)
    {
        painter.image(tex_id, rect, uv, Color32::WHITE);
    } else {
        let dot_r = (rect.width().min(rect.height()) * 0.14).max(2.0);
        painter.circle_filled(
            rect.center(),
            dot_r,
            Color32::from_rgba_unmultiplied(120, 134, 158, 90),
        );
    }
}

/// "Nothing selected" tile: same footprint as an icon tile, with the red diagonal slash the dye
/// picker uses for "no dye", so an empty choice reads as a real option rather than a header.
pub(crate) fn paint_none_tile(painter: &egui::Painter, rect: Rect) {
    let cr = CornerRadius::same(theme::radius::CTRL);
    painter.rect_filled(rect, cr, GLASS_PLACEHOLDER);
    painter.rect_stroke(
        rect,
        cr,
        Stroke::new(1.0, theme::GLASS_HAIRLINE),
        egui::StrokeKind::Inside,
    );
    let inset = (rect.width().min(rect.height()) * 0.18).max(2.0);
    painter.line_segment(
        [
            Pos2::new(rect.left() + inset, rect.bottom() - inset),
            Pos2::new(rect.right() - inset, rect.top() + inset),
        ],
        Stroke::new(1.5, GLASS_DANGER.gamma_multiply(0.85)),
    );
}

pub(crate) fn resolve_object_name(
    obj: &PlacedObject,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    lang: UiLanguage,
) -> String {
    if let Some(c) = catalog {
        if let Some(entry) = c.furniture_by_catalog(scope, obj.catalog_id) {
            if !obj.label.trim().is_empty() {
                return obj.label.clone();
            }
            if !entry.name.is_empty() {
                return entry.name.clone();
            }
        } else {
            let tag = lang.t("editor_ui.missing_tag");
            let trimmed = obj.label.trim();
            if !trimmed.is_empty() {
                return format!("{tag} {trimmed}");
            }
            if obj.item_id != 0 {
                return format!("{tag} #{}", obj.item_id);
            }
            return format!("{tag} #{}", obj.catalog_id);
        }
    }
    if !obj.label.trim().is_empty() {
        return obj.label.clone();
    }
    format!("{} #{}", lang.t("editor_ui.item_fallback"), obj.catalog_id)
}

/// Human "how long ago" text for an elapsed number of seconds
/// ("just now", "5 min ago", "3 h ago", "2 d ago").
pub(crate) fn relative_age_text(lang: UiLanguage, age_secs: u64) -> String {
    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;
    const DAY: u64 = 24 * HOUR;
    let (key, n) = match age_secs {
        s if s < MIN => return lang.t("common.age_just_now").to_owned(),
        s if s < HOUR => ("common.age_minutes", s / MIN),
        s if s < DAY => ("common.age_hours", s / HOUR),
        s => ("common.age_days", s / DAY),
    };
    lang.tf(key, &[("n", &n.to_string())])
}

/// Compact size badge. S/M/L are the game's own plot size codes in every
/// client language; the apartment badge is translated.
pub(crate) fn house_size_short(lang: UiLanguage, size: HouseSize) -> &'static str {
    match size {
        HouseSize::Small => "S",
        HouseSize::Medium => "M",
        HouseSize::Large => "L",
        HouseSize::Apartment | HouseSize::FcRoom => lang.t("house_size.short_apartment"),
    }
}

pub(crate) fn house_size_label(lang: UiLanguage, size: HouseSize) -> &'static str {
    crate::i18n::house_size_label(lang, size)
}

pub(crate) fn district_label(lang: UiLanguage, district: HousingDistrict) -> &'static str {
    crate::i18n::district_label(lang, district)
}

pub(crate) fn exterior_entrance_label(
    lang: UiLanguage,
    entrance: ExteriorEntrance,
) -> &'static str {
    let key = match entrance {
        ExteriorEntrance::FrontCenter => "editor_ui.entrance.front_center",
        ExteriorEntrance::FrontLeft => "editor_ui.entrance.front_left",
        ExteriorEntrance::FrontRight => "editor_ui.entrance.front_right",
        ExteriorEntrance::FrontFarRight => "editor_ui.entrance.front_far_right",
        ExteriorEntrance::RightSideFront => "editor_ui.entrance.right_side_front",
        ExteriorEntrance::RightSideCenter => "editor_ui.entrance.right_side_center",
        ExteriorEntrance::LeftSideCenter => "editor_ui.entrance.left_side_center",
        ExteriorEntrance::LeftSideFront => "editor_ui.entrance.left_side_front",
    };
    lang.t(key)
}

pub(crate) fn exterior_entrance_ward_hint(
    lang: UiLanguage,
    size: HouseSize,
    entrance: ExteriorEntrance,
) -> &'static str {
    let key = match (size, entrance.clamp_for_size(size)) {
        (HouseSize::Small, ExteriorEntrance::FrontCenter) => "editor_ui.ward_hint.all_districts",
        (HouseSize::Small, ExteriorEntrance::FrontLeft | ExteriorEntrance::FrontRight)
        | (HouseSize::Medium, ExteriorEntrance::FrontRight) => "editor_ui.ward_hint.mist_goblet",
        (
            HouseSize::Small,
            ExteriorEntrance::RightSideFront | ExteriorEntrance::RightSideCenter,
        )
        | (HouseSize::Medium, ExteriorEntrance::FrontFarRight) => "editor_ui.ward_hint.mist",
        (HouseSize::Medium, ExteriorEntrance::FrontCenter) => {
            "editor_ui.ward_hint.medium_all_districts"
        }
        (HouseSize::Medium, ExteriorEntrance::FrontLeft)
        | (HouseSize::Large, ExteriorEntrance::RightSideCenter | ExteriorEntrance::LeftSideFront) => {
            "editor_ui.ward_hint.goblet"
        }
        (HouseSize::Large, ExteriorEntrance::FrontCenter) => {
            "editor_ui.ward_hint.mist_shirogane_empyreum"
        }
        (HouseSize::Large, ExteriorEntrance::RightSideFront) => {
            "editor_ui.ward_hint.lavender_goblet"
        }
        (HouseSize::Large, ExteriorEntrance::LeftSideCenter) => "editor_ui.ward_hint.lavender_beds",
        _ => return "",
    };
    lang.t(key)
}

pub(crate) const ALL_DISTRICTS: [HousingDistrict; 5] = [
    HousingDistrict::Mist,
    HousingDistrict::LavenderBeds,
    HousingDistrict::Goblet,
    HousingDistrict::Shirogane,
    HousingDistrict::Empyreum,
];

pub fn matches_folded_query(
    name_folded: &str,
    alias_folded: &str,
    chosung: &str,
    id_text: &str,
    query_folded: &str,
) -> bool {
    if query_folded.is_empty() {
        return true;
    }
    query_folded.split_whitespace().all(|tok| {
        name_folded.contains(tok)
            || alias_folded.contains(tok)
            || (!chosung.is_empty() && chosung.contains(tok))
            || (!id_text.is_empty() && id_text == tok)
    })
}
