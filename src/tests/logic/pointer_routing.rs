use crate::ui::input::UiInput;
use crate::window::arbitration::{
    ArbitrationEffect, ArbitrationEvent, InputArbitrator, InteractionState, KeyMods, MouseBtn,
};
use egui::{Context, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};

struct WidgetHarness {
    ctx: Context,
    input: UiInput,
    slider: Rect,
    button: Rect,
    value: f32,
    clicks: usize,
    scale: f32,
    ime_disabled: usize,
}

impl WidgetHarness {
    fn new(scale: f32) -> Self {
        let mut h = Self {
            ctx: Context::default(),
            input: UiInput::default(),
            slider: Rect::NOTHING,
            button: Rect::NOTHING,
            value: 50.0,
            clicks: 0,
            scale,
            ime_disabled: 0,
        };
        h.draw();
        h.draw();
        h
    }

    fn draw(&mut self) {
        let raw = self.input.take_raw(
            Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)),
            0.016,
            self.scale,
        );
        self.ime_disabled += raw
            .events
            .iter()
            .filter(|e| matches!(e, egui::Event::Ime(egui::ImeEvent::Disabled)))
            .count();
        let _ = self.ctx.run(raw, |ctx| {
            egui::Window::new("Tools")
                .fixed_pos(pos2(80., 80.))
                .fixed_size(vec2(210., 100.))
                .show(ctx, |ui| {
                    self.slider = ui
                        .add(egui::Slider::new(&mut self.value, 0.0..=100.0).show_value(false))
                        .rect;
                    let button = ui.button("Place");
                    self.button = button.rect;
                    self.clicks += usize::from(button.clicked());
                });
        });
    }

    fn pixels(&self, pos: Pos2) -> [f32; 2] {
        [pos.x * self.scale, pos.y * self.scale]
    }

    fn owns(&self, pos: Pos2) -> bool {
        self.input.hit_at(&self.ctx, self.pixels(pos), self.scale)
    }

    fn point(&mut self, pos: Pos2) {
        self.input.move_to(self.pixels(pos), self.scale);
    }

    fn route(
        &mut self,
        arb: &mut InputArbitrator,
        pos: Pos2,
        btn: MouseBtn,
        pressed: bool,
    ) -> Vec<ArbitrationEffect> {
        let px = self.pixels(pos);
        let event = if pressed {
            ArbitrationEvent::MouseDown {
                btn,
                px,
                mods: KeyMods::default(),
                ui_wants_pointer: self.owns(pos),
                gizmo_hit: None,
                object_hit: None,
                orbit_pivot: [0.; 3],
                orbit_distance: 1.,
            }
        } else {
            ArbitrationEvent::MouseUp {
                btn,
                px,
                mods: KeyMods::default(),
            }
        };
        let effects = arb.handle(event);
        if effects.contains(&ArbitrationEffect::ForwardToUi) {
            let button = match btn {
                MouseBtn::Left => PointerButton::Primary,
                MouseBtn::Right => PointerButton::Secondary,
                MouseBtn::Middle => PointerButton::Middle,
            };
            self.input.button(px, self.scale, button, pressed);
        }
        effects
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.input.button(
            self.pixels(pos),
            self.scale,
            PointerButton::Primary,
            pressed,
        );
    }
}

#[test]
fn stage2_current_coordinates_route_real_widget_and_background_on_each_dpi() {
    for scale in [1.0, 1.5, 2.0] {
        let mut h = WidgetHarness::new(scale);
        let button = h.button.center();
        let world = pos2(630., 520.);
        h.point(world);
        h.draw();
        assert!(!h.owns(world));
        h.point(button);
        assert!(
            h.owns(button),
            "unconsumed move must hit the panel at {scale}x"
        );
        h.button(button, true);
        h.draw();
        h.button(button, false);
        h.draw();
        assert_eq!(h.clicks, 1);
        h.point(world);
        assert!(!h.owns(world), "background belongs to viewport at {scale}x");
    }
}

#[test]
fn stage2_duplicate_cancel_clears_pointer_and_focus_state_without_click_or_slider_commit() {
    for focus_first in [true, false] {
        let mut h = WidgetHarness::new(1.5);
        let button = h.button.center();
        let slider = h.slider.center();
        h.point(button);
        h.draw();
        h.button(button, true);
        h.draw();
        h.input.set_modifiers(true, true, true);
        h.input.ime(egui::ImeEvent::Enabled);
        h.input.ime(egui::ImeEvent::Preedit("가".into()));
        h.draw();
        h.input.cancel(&h.ctx, focus_first);
        h.input.cancel(&h.ctx, !focus_first);
        h.draw();
        assert!(!h.ctx.input(|i| i.pointer.any_down()));
        assert!(!h.ctx.input(|i| i.focused));
        assert_eq!(h.ctx.input(|i| i.modifiers), Modifiers::NONE);
        assert_eq!(h.clicks, 0);
        assert_eq!(
            h.ime_disabled, 1,
            "cancel composition exactly once on focus loss"
        );
        h.input.gain_focus([false; 3]);
        h.point(slider);
        h.draw();
        h.button(slider, true);
        h.draw();
        let before = h.value;
        h.input.cancel(&h.ctx, false);
        h.draw();
        assert!(
            h.ctx.input(|i| i.focused),
            "capture transfer alone does not imply deactivation"
        );
        h.point(h.slider.right_center() - Vec2::new(2., 0.));
        h.draw();
        assert_eq!(h.value, before, "outside release must end the slider drag");
        h.point(button);
        h.draw();
        h.button(button, true);
        h.draw();
        h.button(button, false);
        h.draw();
        assert_eq!(h.clicks, 1);
    }
}

#[test]
fn stage2_cancel_preserves_completed_click_and_discards_only_unfinished_press_in_same_pump() {
    let mut h = WidgetHarness::new(1.);
    let button = h.button.center();
    h.point(button);
    h.draw();
    h.button(button, true);
    h.button(button, false);
    h.button(button, true);
    h.input.cancel(&h.ctx, true);
    h.input.gain_focus([false; 3]);
    h.draw();
    assert_eq!(
        h.clicks, 1,
        "earlier completed click survives while the cancelled down cannot click"
    );
    assert!(!h.ctx.input(|i| i.pointer.primary_down()));
}

#[test]
fn stage2_modal_blocks_viewport_and_decorative_area_does_not_claim_background() {
    let mut h = WidgetHarness::new(2.);
    let world = pos2(630., 520.);
    for _ in 0..2 {
        let raw = h
            .input
            .take_raw(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)), 0.016, 2.);
        let _ = h.ctx.run(raw, |ctx| {
            egui::Area::new(egui::Id::new("passive overlay"))
                .fixed_pos(world - vec2(10., 10.))
                .interactable(false)
                .show(ctx, |ui| {
                    ui.label("ghost hint");
                });
        });
    }
    assert!(!h.owns(world));
    for _ in 0..2 {
        let raw = h
            .input
            .take_raw(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)), 0.016, 2.);
        let _ = h.ctx.run(raw, |ctx| {
            egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
                ui.label("Choose");
            });
        });
    }
    assert!(h.owns(world), "modal consumes a click outside its panel");
}

#[test]
fn stage2_focus_loss_removes_marked_ime_text_and_accepts_next_composition() {
    let ctx = Context::default();
    let text_id = egui::Id::new("input-under-test");
    let mut input = UiInput::default();
    let mut text = String::from("A");
    let draw = |input: &mut UiInput, text: &mut String| {
        let raw = input.take_raw(Rect::from_min_size(Pos2::ZERO, vec2(500., 250.)), 0.016, 1.);
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(text).id(text_id));
            });
        });
    };
    draw(&mut input, &mut text);
    ctx.memory_mut(|mem| mem.request_focus(text_id));
    input.ime(egui::ImeEvent::Enabled);
    input.ime(egui::ImeEvent::Preedit("한".into()));
    draw(&mut input, &mut text);
    assert!(text.contains('한'));
    input.cancel(&ctx, true);
    input.ime(egui::ImeEvent::Commit("stale".into()));
    draw(&mut input, &mut text);
    assert_eq!(text, "A");
    input.gain_focus([false, true, false]);
    assert_eq!(
        input.take_raw(Rect::EVERYTHING, 0.016, 1.).modifiers,
        Modifiers::CTRL | Modifiers::COMMAND
    );
    input.gain_focus([false; 3]);
    ctx.memory_mut(|mem| mem.request_focus(text_id));
    input.ime(egui::ImeEvent::Enabled);
    input.ime(egui::ImeEvent::Preedit("남".into()));
    input.ime(egui::ImeEvent::Commit("끝".into()));
    input.ime(egui::ImeEvent::Disabled);
    draw(&mut input, &mut text);
    assert!(text.contains('끝'));
    assert_eq!(text.chars().count(), 2);
}

#[test]
fn stage2_cancelled_target_cannot_receive_rapid_new_click_on_another_widget() {
    let mut h = WidgetHarness::new(1.);
    let button = h.button.center();
    let slider = h.slider.center();
    h.point(button);
    h.draw();
    h.button(button, true);
    h.draw();
    h.input.cancel(&h.ctx, false);
    h.point(slider);
    h.button(slider, true);
    h.button(slider, false);
    h.draw();
    h.draw();
    assert_eq!(h.clicks, 0);
    assert!(!h.ctx.input(|i| i.pointer.any_down()));
}

#[test]
fn stage2_egui_and_viewport_keep_the_first_owner_across_crossings_and_button_chords() {
    for scale in [1., 1.5, 2.] {
        let mut h = WidgetHarness::new(scale);
        let mut arb = InputArbitrator::default();
        let button = h.button.center();
        let world = pos2(640., 490.);
        h.point(world);
        h.draw();
        h.point(button);
        assert!(
            h.route(&mut arb, button, MouseBtn::Left, true)
                .contains(&ArbitrationEffect::ForwardToUi)
        );
        h.draw();
        h.point(world);
        assert!(
            h.route(&mut arb, world, MouseBtn::Right, true)
                .contains(&ArbitrationEffect::ForwardToUi)
        );
        assert!(
            h.route(&mut arb, world, MouseBtn::Left, false)
                .contains(&ArbitrationEffect::ForwardToUi)
        );
        assert_eq!(arb.state(), InteractionState::UiPointerActive);
        assert!(
            h.route(&mut arb, world, MouseBtn::Right, false)
                .contains(&ArbitrationEffect::ForwardToUi)
        );
        h.draw();
        assert_eq!(arb.state(), InteractionState::Idle);
        assert_eq!(h.clicks, 0);
        assert!(!h.ctx.input(|i| i.pointer.any_down()));

        h.point(button);
        h.draw();
        h.point(world);
        assert!(
            !h.route(&mut arb, world, MouseBtn::Left, true)
                .contains(&ArbitrationEffect::ForwardToUi)
        );
        let release = h.route(&mut arb, world, MouseBtn::Left, false);
        assert!(
            release
                .iter()
                .any(|e| matches!(e, ArbitrationEffect::PickClick { .. }))
        );
        assert_eq!(arb.state(), InteractionState::Idle);

        h.point(button);
        h.route(&mut arb, button, MouseBtn::Left, true);
        h.draw();
        h.route(&mut arb, button, MouseBtn::Left, false);
        h.draw();
        assert_eq!(h.clicks, 1);
    }
}
