use egui::{
    Color32, CornerRadius, FontId, PopupCloseBehavior, Pos2, Rect, RichText, Stroke, TextStyle,
    Vec2,
};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::StainEntry;

use super::icons::{IconKind, frameless_icon_button, icon_text_full_width_button, paint_icon};
use super::{GLASS_ACCENT, GLASS_BORDER, GLASS_MUTED, matches_folded_query};

const SHADE_ORDER: [u8; 8] = [2, 4, 5, 6, 7, 8, 9, 10];
const SWATCH_COLS: usize = 8;

pub fn shade_group_label(shade: u8) -> &'static str {
    match shade {
        2 => "백 · 회 · 흑",
        4 => "빨강",
        5 => "갈색",
        6 => "노랑",
        7 => "초록",
        8 => "파랑",
        9 => "보라",
        10 => "특수 · 메탈릭",
        _ => "기타",
    }
}

pub fn stain_color32(stain_id: u8, catalog: Option<&HousingCatalog>) -> Color32 {
    if stain_id == 0 {
        return Color32::from_rgb(72, 78, 92);
    }
    if let Some(entry) = catalog.and_then(|c| c.stain_by_id(stain_id)) {
        return Color32::from_rgb(entry.srgb[0], entry.srgb[1], entry.srgb[2]);
    }
    Color32::from_rgb(180, 180, 180)
}

pub fn stain_display_name(stain_id: u8, catalog: Option<&HousingCatalog>) -> String {
    if stain_id == 0 {
        return catalog
            .and_then(|c| c.stain_by_id(0))
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "염색 없음".to_owned());
    }
    catalog
        .and_then(|c| c.stain_by_id(stain_id))
        .map(|s| s.name.clone())
        .unwrap_or_else(|| format!("Stain #{stain_id}"))
}

/// Renders a compact swatch button + popover palette for selecting a housing `Stain` (`0`..=`255`).
pub fn draw_stain_swatch_popover(
    ui: &mut egui::Ui,
    id_salt: &str,
    current_stain: u8,
    catalog: Option<&HousingCatalog>,
    search: &mut String,
) -> Option<u8> {
    let popup_id = ui.make_persistent_id(id_salt);
    let btn_resp = draw_stain_trigger_button(ui, current_stain, catalog);
    if btn_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let body_sz = active_body_font_size(ui);
    let swatch_size = (body_sz * 1.55).round().clamp(20.0, 28.0);
    let popup_w = (SWATCH_COLS as f32 * (swatch_size + 4.0) + 28.0).max(236.0);
    let mut picked = None;
    egui::popup_below_widget(
        ui,
        popup_id,
        &btn_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(popup_w);
            ui.set_max_width(popup_w + 16.0);
            if let Some(new_stain) = draw_dye_palette_contents(ui, current_stain, catalog, search) {
                picked = Some(new_stain);
                ui.memory_mut(|m| m.close_popup());
            }
        },
    );
    picked
}

fn active_body_font_size(ui: &egui::Ui) -> f32 {
    ui.style()
        .text_styles
        .get(&TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(14.0)
}

fn draw_stain_trigger_button(
    ui: &mut egui::Ui,
    stain_id: u8,
    catalog: Option<&HousingCatalog>,
) -> egui::Response {
    let name = stain_display_name(stain_id, catalog);
    let font_sz = active_body_font_size(ui);
    let btn_h = (font_sz + 10.0).round().max(24.0);
    let desired = Vec2::new(ui.available_width().clamp(110.0, 240.0), btn_h);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let painter = ui.painter();

    let bg = if resp.hovered() {
        Color32::from_rgba_premultiplied(40, 48, 64, 230)
    } else {
        Color32::from_rgba_premultiplied(28, 34, 46, 220)
    };
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, GLASS_BORDER),
        egui::StrokeKind::Inside,
    );

    let swatch_side = (btn_h - 8.0).clamp(14.0, 24.0);
    let swatch_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 5.0 + swatch_side * 0.5, rect.center().y),
        Vec2::splat(swatch_side),
    );
    paint_swatch_box(painter, swatch_rect, stain_id, catalog, false);

    let chevron_side = (font_sz * 0.72).clamp(9.0, 15.0);
    let chevron_center = Pos2::new(rect.right() - 7.0 - chevron_side * 0.5, rect.center().y);
    let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(chevron_side));
    paint_icon(painter, chevron_rect, IconKind::ChevronDown, GLASS_MUTED);

    let text_left = swatch_rect.right() + 7.0;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top() + 1.0),
        Pos2::new(
            (chevron_rect.left() - 4.0).max(text_left),
            rect.bottom() - 1.0,
        ),
    );
    let text_pos = Pos2::new(text_left, rect.center().y);
    painter.with_clip_rect(text_clip).text(
        text_pos,
        egui::Align2::LEFT_CENTER,
        &name,
        FontId::proportional(font_sz),
        if stain_id == 0 {
            GLASS_MUTED
        } else {
            Color32::WHITE
        },
    );
    resp.on_hover_text(format!("{name} (#{stain_id}) — 클릭하여 염색 선택"))
}

pub fn draw_dye_palette_contents(
    ui: &mut egui::Ui,
    current_stain: u8,
    catalog: Option<&HousingCatalog>,
    search: &mut String,
) -> Option<u8> {
    let mut picked = None;
    let body_sz = active_body_font_size(ui);
    let clear_side = (body_sz + 6.0).round().clamp(18.0, 26.0);
    ui.horizontal(|ui| {
        let search_w = (ui.available_width()
            - if search.is_empty() {
                0.0
            } else {
                clear_side + 6.0
            })
        .max(120.0);
        ui.add(
            egui::TextEdit::singleline(search)
                .hint_text("염료 검색 (한글/영문/초성)")
                .desired_width(search_w),
        );
        if !search.is_empty()
            && frameless_icon_button(
                ui,
                IconKind::Close,
                Vec2::splat(clear_side),
                GLASS_MUTED,
                true,
                "검색어 지우기",
            )
            .clicked()
        {
            search.clear();
        }
    });
    ui.add_space(4.0);

    let no_color_name = stain_display_name(0, catalog);
    if icon_text_full_width_button(
        ui,
        current_stain == 0,
        IconKind::NoDye,
        &format!("{no_color_name} (0)"),
        GLASS_MUTED,
        "염색 없음으로 초기화",
    )
    .clicked()
    {
        return Some(0);
    }

    let Some(cat) = catalog else {
        ui.add_space(4.0);
        ui.colored_label(GLASS_MUTED, "카탈로그 로딩 중...");
        return None;
    };

    ui.separator();
    let query_folded = fold_text(search);
    egui::ScrollArea::vertical()
        .id_salt("mp_dye_palette_scroll")
        .max_height(300.0)
        .show(ui, |ui| {
            let mut any_shown = false;
            for shade in SHADE_ORDER {
                let entries = collect_shade_entries(&cat.stains, shade, &query_folded);
                if entries.is_empty() {
                    continue;
                }
                any_shown = true;
                if let Some(id) =
                    draw_shade_group(ui, shade_group_label(shade), &entries, current_stain)
                {
                    picked = Some(id);
                }
            }
            let others = collect_other_shade_entries(&cat.stains, &query_folded);
            if !others.is_empty() {
                any_shown = true;
                if let Some(id) = draw_shade_group(ui, "기타", &others, current_stain) {
                    picked = Some(id);
                }
            }
            if !any_shown {
                ui.colored_label(GLASS_MUTED, "일치하는 염료가 없습니다.");
            }
        });
    picked
}

fn collect_shade_entries<'a>(
    stains: &'a [StainEntry],
    shade: u8,
    query_folded: &str,
) -> Vec<&'a StainEntry> {
    stains
        .iter()
        .filter(|s| s.id != 0 && s.is_housing_applicable && s.shade == shade)
        .filter(|s| {
            let id_str = s.id.to_string();
            matches_folded_query(
                &s.name_folded,
                &s.alias_folded,
                &s.chosung,
                &id_str,
                query_folded,
            )
        })
        .collect()
}

fn collect_other_shade_entries<'a>(
    stains: &'a [StainEntry],
    query_folded: &str,
) -> Vec<&'a StainEntry> {
    stains
        .iter()
        .filter(|s| s.id != 0 && s.is_housing_applicable && !SHADE_ORDER.contains(&s.shade))
        .filter(|s| {
            let id_str = s.id.to_string();
            matches_folded_query(
                &s.name_folded,
                &s.alias_folded,
                &s.chosung,
                &id_str,
                query_folded,
            )
        })
        .collect()
}

fn draw_shade_group(
    ui: &mut egui::Ui,
    title: &str,
    entries: &[&StainEntry],
    current_stain: u8,
) -> Option<u8> {
    let mut picked = None;
    let swatch_size = (active_body_font_size(ui) * 1.55).round().clamp(20.0, 28.0);
    ui.label(RichText::new(title).small().color(GLASS_MUTED));
    ui.add_space(2.0);
    for chunk in entries.chunks(SWATCH_COLS) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(4.0);
            for stain in chunk {
                let selected = stain.id == current_stain;
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::splat(swatch_size), egui::Sense::click());
                paint_entry_swatch(ui.painter(), rect, stain, selected || resp.hovered());
                let tip = if stain.alias_name.is_empty() {
                    format!("{} (#{})", stain.name, stain.id)
                } else {
                    format!("{} / {} (#{})", stain.name, stain.alias_name, stain.id)
                };
                if resp.on_hover_text(tip).clicked() {
                    picked = Some(stain.id);
                }
            }
        });
        ui.add_space(3.0);
    }
    ui.add_space(4.0);
    picked
}

fn paint_swatch_box(
    painter: &egui::Painter,
    rect: Rect,
    stain_id: u8,
    catalog: Option<&HousingCatalog>,
    highlighted: bool,
) {
    let color = stain_color32(stain_id, catalog);
    painter.rect_filled(rect, CornerRadius::same(3), color);
    if stain_id == 0 {
        painter.line_segment(
            [rect.left_bottom(), rect.right_top()],
            Stroke::new(1.5, Color32::from_rgb(200, 90, 90)),
        );
    }
    let stroke = if highlighted {
        Stroke::new(1.8, GLASS_ACCENT)
    } else {
        Stroke::new(1.0, Color32::from_rgba_premultiplied(255, 255, 255, 55))
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(3),
        stroke,
        egui::StrokeKind::Inside,
    );
}

fn paint_entry_swatch(painter: &egui::Painter, rect: Rect, stain: &StainEntry, highlighted: bool) {
    let color = Color32::from_rgb(stain.srgb[0], stain.srgb[1], stain.srgb[2]);
    painter.rect_filled(rect, CornerRadius::same(4), color);
    if stain.is_metallic {
        let sheen_a = Pos2::new(rect.left() + 3.0, rect.top() + 3.0);
        let sheen_b = Pos2::new(rect.center().x + 2.0, rect.top() + 3.0);
        painter.line_segment(
            [sheen_a, sheen_b],
            Stroke::new(2.0, Color32::from_rgba_premultiplied(255, 255, 255, 140)),
        );
    }
    let stroke = if highlighted {
        Stroke::new(2.0, GLASS_ACCENT)
    } else {
        Stroke::new(1.0, Color32::from_rgba_premultiplied(255, 255, 255, 50))
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        stroke,
        egui::StrokeKind::Inside,
    );
}
