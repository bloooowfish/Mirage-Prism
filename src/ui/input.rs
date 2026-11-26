use egui::{
    Context, Event, ImeEvent, Modifiers, Order, PointerButton, Pos2, RawInput, Rect, ViewportId,
};

/// Win32 reports messages between egui passes. Track the buttons actually forwarded to
/// widgets so losing capture can cancel an unfinished press without inventing a click.
pub(crate) struct UiInput {
    pub(super) events: Vec<Event>,
    pub(super) modifiers: Modifiers,
    pub(super) focused: bool,
    buttons: u8,
    first_press: Option<Pos2>,
    last_pos: Option<Pos2>,
    composing: bool,
    has_preedit: bool,
    cancel_boundary: Option<usize>,
}

impl Default for UiInput {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            modifiers: Modifiers::NONE,
            focused: true,
            buttons: 0,
            first_press: None,
            last_pos: None,
            composing: false,
            has_preedit: false,
            cancel_boundary: None,
        }
    }
}

fn logical(px: [f32; 2], scale: f32) -> Pos2 {
    Pos2::new(px[0], px[1]) / scale.max(0.5)
}

impl UiInput {
    pub(crate) fn hit_at(&self, ctx: &Context, px: [f32; 2], scale: f32) -> bool {
        ctx.layer_id_at(logical(px, scale))
            .is_some_and(|layer| layer.order != Order::Background)
    }

    pub(crate) fn move_to(&mut self, px: [f32; 2], scale: f32) {
        let pos = logical(px, scale);
        self.last_pos = Some(pos);
        self.events.push(Event::PointerMoved(pos));
    }

    pub(crate) fn button(
        &mut self,
        px: [f32; 2],
        scale: f32,
        button: PointerButton,
        pressed: bool,
    ) {
        let bit = 1 << button as u8;
        if (self.buttons & bit != 0) == pressed {
            return;
        }
        let pos = logical(px, scale);
        if self.last_pos != Some(pos) {
            self.move_to(px, scale);
        }
        let previous_press = self.first_press;
        if self.buttons == 0 {
            self.first_press = Some(pos);
        }
        self.buttons ^= bit;
        self.events.push(Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: self.modifiers,
        });
        if pressed
            && let Some(origin) = previous_press
            && origin != pos
        {
            // egui 0.31 shares one click origin across buttons. A second Down resets
            // its drag distance. Replay the actual chord endpoints so releasing a drag
            // over the viewport cannot click the widget where the first button went down.
            self.events
                .extend([Event::PointerMoved(origin), Event::PointerMoved(pos)]);
        }
        if self.buttons == 0 {
            self.first_press = None;
        }
    }

    pub(crate) fn set_modifiers(&mut self, shift: bool, ctrl: bool, alt: bool) {
        self.modifiers = Modifiers {
            alt,
            ctrl,
            shift,
            mac_cmd: false,
            command: ctrl,
        };
    }

    pub(crate) fn ime(&mut self, event: ImeEvent) {
        match &event {
            ImeEvent::Enabled if self.focused && !self.composing => self.composing = true,
            ImeEvent::Disabled if self.composing => {
                if self.has_preedit {
                    self.events
                        .push(Event::Ime(ImeEvent::Preedit(String::new())));
                    self.has_preedit = false;
                }
                self.composing = false;
            }
            ImeEvent::Preedit(text) if self.focused && self.composing => {
                if text.is_empty() && !self.has_preedit {
                    return;
                }
                self.has_preedit = !text.is_empty();
            }
            ImeEvent::Commit(_) if self.focused && self.composing => self.has_preedit = false,
            _ => return,
        }
        self.events.push(Event::Ime(event));
    }

    pub(crate) fn gain_focus(&mut self, [shift, ctrl, alt]: [bool; 3]) {
        self.set_modifiers(shift, ctrl, alt);
        if !self.focused {
            self.focused = true;
            self.events.push(Event::WindowFocused(true));
        }
    }

    fn cancel_pointer(&mut self, ctx: &Context) -> bool {
        let held = std::mem::take(&mut self.buttons);
        self.first_press = None;
        self.last_pos = None;
        let mut delivered = held;
        for button in [
            PointerButton::Primary,
            PointerButton::Secondary,
            PointerButton::Middle,
            PointerButton::Extra1,
            PointerButton::Extra2,
        ] {
            let bit = 1 << button as u8;
            if held & bit == 0 {
                continue;
            }
            let press = self.events.iter().rposition(|e| {
                matches!(e, Event::PointerButton { button: queued, pressed: true, .. } if *queued == button)
            });
            if let Some(index) = press {
                self.events.remove(index);
                delivered &= !bit;
            }
        }
        if delivered != 0 {
            // PointerGone alone leaves egui's buttons held, and a fabricated release can click.
            ctx.input_mut(|input| input.pointer = Default::default());
            ctx.stop_dragging();
            self.events.push(Event::PointerGone);
            // Let egui forget the old potential click target before a rapid new press.
            self.cancel_boundary = Some(self.events.len());
        }
        held != 0
    }

    fn reset_keys(&mut self, ctx: &Context) {
        self.modifiers = Modifiers::NONE;
        ctx.input_mut(|input| input.keys_down.clear());
        let mut released = std::collections::BTreeSet::new();
        for index in (0..self.events.len()).rev() {
            let Event::Key { key, pressed, .. } = self.events[index] else {
                continue;
            };
            if !pressed {
                released.insert(key);
            } else if !released.remove(&key) {
                self.events.remove(index);
                if let Some(end) = &mut self.cancel_boundary
                    && index < *end
                {
                    *end -= 1;
                }
            }
        }
    }

    pub(crate) fn cancel(&mut self, ctx: &Context, focus_lost: bool) -> bool {
        let held = self.cancel_pointer(ctx);
        if focus_lost && self.focused {
            self.focused = false;
            self.reset_keys(ctx);
            self.ime(ImeEvent::Disabled);
            self.events.push(Event::WindowFocused(false));
        }
        held
    }

    pub(crate) fn take_raw(&mut self, rect: Rect, dt: f32, scale: f32) -> RawInput {
        let end = self
            .cancel_boundary
            .take()
            .and_then(|boundary| {
                self.events
                    .iter()
                    .enumerate()
                    .skip(boundary)
                    .find_map(|(index, event)| {
                        matches!(event, Event::PointerButton { pressed: true, .. }).then_some(index)
                    })
            })
            .unwrap_or(self.events.len());
        let mut raw = RawInput {
            screen_rect: Some(rect),
            predicted_dt: dt.clamp(0.001, 0.25),
            modifiers: self.modifiers,
            focused: self.focused,
            events: self.events.drain(..end).collect(),
            ..Default::default()
        };
        if let Some(viewport) = raw.viewports.get_mut(&ViewportId::ROOT) {
            viewport.native_pixels_per_point = Some(scale);
            viewport.focused = Some(self.focused);
        }
        raw
    }
}
