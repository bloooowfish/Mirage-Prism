pub mod app_modals;
pub mod catalog_drawer;
pub mod coach_card;
pub mod command;
pub mod controls_sheet;
pub mod designs_drawer;
pub mod dye_picker;
pub mod exterior_fixtures;
pub mod ffxiv_cfg_import;
pub mod fixtures_drawer;
mod fixtures_shared;
pub(crate) mod floating_hud;
mod gizmo_overlay;
pub mod icons;
pub mod inspector_panel;
pub mod options_modal;
pub mod outliner_drawer;
mod overlays;
mod picker_flyout;
pub mod presets_drawer;
mod shared;
mod state;
mod style;
pub mod theme;
pub mod top_bar;
pub use mirage_housing::ui_prefs;
pub mod validation_text;

pub use self::command::{
    AppearanceCmd, CatalogCmd, DesignCmd, EditorUiCommand, PresetCmd, SelectionCmd, SettingsCmd,
    TransformCmd, WorkspaceCmd,
};
pub use self::gizmo_overlay::GizmoOverlayState;
pub use self::overlays::{PlacementHint, StatusToast};
pub use self::shared::{color_filter_label, matches_folded_query};
pub use self::state::*;
pub use self::style::*;

pub(crate) use self::shared::{
    ALL_DISTRICTS, district_label, draw_icon_tile, exterior_entrance_label,
    exterior_entrance_ward_hint, house_size_label, house_size_short, paint_icon_tile,
    paint_none_tile, relative_age_text, resolve_object_name,
};
pub(crate) use self::theme::{
    GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER, GLASS_DANGER, GLASS_MUTED, GLASS_OK, GLASS_TEXT,
};

use egui::{Rect, TextureId};

use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::ui::icon_atlas::IconAtlasCache;
use mirage_housing::editor::EditorSession;
use mirage_housing::editor::designs::DesignSummary;
use mirage_housing::editor::modes::{EditTool, GhostState, WorkspaceMode};
use mirage_housing::editor::repo::PresetRepository;
use mirage_housing::editor::transforms::{CoordSpace, SnapSettings};
use mirage_housing::editor::validation::ValidationReport;

pub struct EditorUiContext<'a> {
    pub session: &'a EditorSession,
    pub repo: &'a PresetRepository,
    pub designs: &'a [DesignSummary],
    pub placement_hint: Option<PlacementHint<'a>>,
    pub catalog: Option<&'a HousingCatalog>,
    pub catalog_state: &'a CatalogLoadState,
    pub icon_atlas: &'a mut IconAtlasCache,
    pub icon_atlas_texture_id: TextureId,
    pub frame_index: u64,
    pub mode: WorkspaceMode,
    pub tool: EditTool,
    pub coord_space: CoordSpace,
    pub snap: SnapSettings,
    pub active_ghost: Option<GhostState>,
    pub show_light_helpers: bool,
    pub show_snap_grid: bool,
    pub validation: Option<&'a ValidationReport>,
    pub show_validation_highlights: bool,
    pub auto_attach_wall_mounted: bool,
    pub dpi_scale: f32,
    pub status_toast: Option<StatusToast<'a>>,
    pub gizmo_overlay: Option<GizmoOverlayState>,
}

pub type DebugTabDrawer<'a> = Box<dyn FnOnce(&mut egui::Ui) + 'a>;

#[derive(Clone, Debug)]
pub struct EditorUiOutput {
    pub commands: Vec<EditorUiCommand>,
    pub viewport_rect: Rect,
}

pub fn draw_editor_workspace(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    draw_render_tab: impl FnOnce(&mut egui::Ui),
    draw_debug_tab: Option<DebugTabDrawer<'_>>,
) -> EditorUiOutput {
    let viewport_rect = ctx.screen_rect();
    if data.mode == WorkspaceMode::View {
        let mut commands = Vec::new();
        overlays::draw_view_mode_overlay(ctx, viewport_rect, state, data, &mut commands);
        controls_sheet::draw_controls_sheet(ctx, state);
        return EditorUiOutput {
            commands,
            viewport_rect,
        };
    }

    crate::ui::ensure_editor_visuals(ctx);
    state.prefs.font_size_px = clamp_font_size(state.prefs.font_size_px);
    apply_font_size_to_context(ctx, state.prefs.font_size_px);

    let mut commands = Vec::new();
    if let Some(gizmo) = &data.gizmo_overlay {
        gizmo_overlay::draw_gizmo_overlay(ctx, viewport_rect, gizmo);
    }
    let hud = floating_hud::draw_floating_hud_measured(
        ctx,
        state,
        data,
        &mut commands,
        draw_render_tab,
        draw_debug_tab,
    );

    overlays::draw_viewport_overlays(ctx, viewport_rect, &hud, state, data, &mut commands);
    app_modals::draw_modals(ctx, state, data, &mut commands);
    controls_sheet::draw_controls_sheet(ctx, state);

    EditorUiOutput {
        commands,
        viewport_rect,
    }
}
