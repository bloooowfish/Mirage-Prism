use crate::editor::document::normalize_yaw;
pub use crate::editor::modes::{EditTool, GhostState, GizmoHandle, WorkspaceMode};
use crate::housing_scene::ids::ObjectId;
use crate::settings::WheelMode;

/// Pointer movement threshold distinguishing clicks/cancels from drags/marquees.
pub const DRAG_THRESHOLD_PX: f32 = 4.0;
/// Radius within which repeated bare clicks cycle overlapping pick hits.
pub const CLICK_CYCLE_RADIUS_PX: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureMode {
    #[default]
    None,
    ClientVisible,
    LockedLook,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseBtn {
    Left,
    Right,
    Middle,
}

impl MouseBtn {
    const fn bit(self) -> u8 {
        match self {
            Self::Left => 1 << 0,
            Self::Right => 1 << 1,
            Self::Middle => 1 << 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickSelectOp {
    Replace,
    CycleNext,
    Toggle,
    Add,
    Clear,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum InteractionState {
    #[default]
    Idle,
    UiPointerActive,
    PendingClick {
        down_px: [f32; 2],
        mods: KeyMods,
        hit: Option<ObjectId>,
    },
    MarqueeSelect {
        start_px: [f32; 2],
        cur_px: [f32; 2],
        mods: KeyMods,
    },
    GizmoDrag {
        handle: GizmoHandle,
        start_px: [f32; 2],
        tx_id: u64,
    },
    PlacementGhost(GhostState),
    CameraFreeLook {
        resume_ghost: Option<GhostState>,
        moved_px: f32,
    },
    CameraPan {
        last_px: [f32; 2],
        resume_ghost: Option<GhostState>,
    },
    CameraOrbit {
        pivot: [f32; 3],
        distance: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ArbitrationEvent {
    MouseDown {
        btn: MouseBtn,
        px: [f32; 2],
        mods: KeyMods,
        ui_wants_pointer: bool,
        gizmo_hit: Option<GizmoHandle>,
        object_hit: Option<ObjectId>,
        orbit_pivot: [f32; 3],
        orbit_distance: f32,
    },
    MouseMove {
        px: [f32; 2],
    },
    MouseUp {
        btn: MouseBtn,
        px: [f32; 2],
        mods: KeyMods,
    },
    RawMouseDelta {
        dx: f32,
        dy: f32,
    },
    Wheel {
        delta: f32,
        mods: KeyMods,
        ui_wants_pointer: bool,
    },
    Escape {
        ui_wants_keyboard: bool,
        has_selection: bool,
    },
    ArmGhost(GhostState),
    RotateGhost {
        delta_rad: f32,
    },
    ToggleGhostSnap,
    FocusLost,
    CaptureLost,
    SetMode(WorkspaceMode),
    SetTool(EditTool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ArbitrationEffect {
    SetCapture(CaptureMode),
    ForwardToUi,
    BeginGizmoTx {
        handle: GizmoHandle,
        start_px: [f32; 2],
        tx_id: u64,
    },
    UpdateGizmoDrag {
        handle: GizmoHandle,
        cur_px: [f32; 2],
        tx_id: u64,
    },
    CommitGizmoTx(u64),
    CancelGizmoTx(u64),
    PickClick {
        px: [f32; 2],
        hit: Option<ObjectId>,
        op: PickSelectOp,
        cycle_index: usize,
    },
    UpdateMarquee {
        start_px: [f32; 2],
        cur_px: [f32; 2],
    },
    CommitMarquee {
        start_px: [f32; 2],
        end_px: [f32; 2],
        mods: KeyMods,
    },
    UpdateGhostHover {
        px: [f32; 2],
        ghost: GhostState,
    },
    PlaceGhost {
        px: [f32; 2],
        ghost: GhostState,
        keep_placing: bool,
    },
    GhostResume(GhostState),
    CancelGhost,
    ClearSelection,
    CameraRotate {
        dx: f32,
        dy: f32,
    },
    CameraPan {
        dx: f32,
        dy: f32,
    },
    CameraOrbit {
        pivot: [f32; 3],
        distance: f32,
        dx: f32,
        dy: f32,
    },
    CameraDolly(f32),
    AdjustFlySpeed(f32),
    AdjustGhostElevation(f32),
    RestoreHud,
}

impl ArbitrationEffect {
    fn moves_camera(&self) -> bool {
        matches!(
            self,
            Self::CameraRotate { .. }
                | Self::CameraPan { .. }
                | Self::CameraOrbit { .. }
                | Self::CameraDolly(_)
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct GhostPress {
    px: [f32; 2],
    keep_placing: bool,
}

#[derive(Clone, Debug)]
pub struct InputArbitrator {
    mode: WorkspaceMode,
    tool: EditTool,
    state: InteractionState,
    wheel_mode: WheelMode,
    next_tx_id: u64,
    ui_buttons_down: u8,
    ui_resume_ghost: Option<GhostState>,
    ghost_press: Option<GhostPress>,
    camera_button: Option<MouseBtn>,
    last_click_px: Option<[f32; 2]>,
    click_cycle_index: usize,
}

impl Default for InputArbitrator {
    fn default() -> Self {
        Self::new(WorkspaceMode::Edit)
    }
}

impl InputArbitrator {
    pub fn new(mode: WorkspaceMode) -> Self {
        Self {
            mode,
            tool: EditTool::default(),
            state: InteractionState::Idle,
            wheel_mode: WheelMode::FlySpeed,
            next_tx_id: 1,
            ui_buttons_down: 0,
            ui_resume_ghost: None,
            ghost_press: None,
            camera_button: None,
            last_click_px: None,
            click_cycle_index: 0,
        }
    }

    pub const fn mode(&self) -> WorkspaceMode {
        self.mode
    }

    pub const fn tool(&self) -> EditTool {
        self.tool
    }

    pub const fn state(&self) -> InteractionState {
        self.state
    }

    pub const fn wheel_mode(&self) -> WheelMode {
        self.wheel_mode
    }

    /// Preserve the UI pointer owner until its release, while dropping every old scene target.
    pub fn scene_changed(&mut self) {
        self.ghost_press = None;
        self.ui_resume_ghost = None;
        self.camera_button = None;
        self.reset_click_cycle();
        if self.state != InteractionState::UiPointerActive {
            self.state = InteractionState::Idle;
        }
    }

    pub fn set_wheel_mode(&mut self, mode: WheelMode) {
        self.wheel_mode = mode;
    }

    /// Camera WASD/QE/Space/C flight is always available (whether HUD is visible or hidden)
    /// unless typing in UI, holding Ctrl/Alt, or actively dragging a transform gizmo.
    pub fn allows_camera_wasd(&self, ui_wants_keyboard: bool, mods: KeyMods) -> bool {
        !ui_wants_keyboard
            && !mods.ctrl
            && !mods.alt
            && !matches!(self.state, InteractionState::GizmoDrag { .. })
    }

    /// Edit tool hotkeys (`1/2/3/X/G/V/R/F`) are blocked while typing, holding Ctrl/Alt,
    /// looking around with RMB, or dragging a gizmo.
    pub fn allows_edit_tool_hotkeys(&self, ui_wants_keyboard: bool, mods: KeyMods) -> bool {
        self.mode == WorkspaceMode::Edit
            && !ui_wants_keyboard
            && !mods.ctrl
            && !mods.alt
            && !matches!(
                self.state,
                InteractionState::CameraFreeLook { .. } | InteractionState::GizmoDrag { .. }
            )
    }

    pub fn handle(&mut self, event: ArbitrationEvent) -> Vec<ArbitrationEffect> {
        let mut out = Vec::new();
        match event {
            ArbitrationEvent::MouseDown {
                btn,
                px,
                mods,
                ui_wants_pointer,
                gizmo_hit,
                object_hit,
                orbit_pivot,
                orbit_distance,
            } => {
                let down = MouseDownInput {
                    btn,
                    px,
                    mods,
                    ui_wants_pointer,
                    gizmo_hit,
                    object_hit,
                    orbit_pivot,
                    orbit_distance,
                };
                self.handle_mouse_down(down, &mut out);
            }
            ArbitrationEvent::MouseMove { px } => self.handle_mouse_move(px, &mut out),
            ArbitrationEvent::MouseUp { btn, px, mods } => {
                self.handle_mouse_up(btn, px, mods, &mut out);
            }
            ArbitrationEvent::RawMouseDelta { dx, dy } => {
                self.handle_raw_delta(dx, dy, &mut out);
            }
            ArbitrationEvent::Wheel {
                delta,
                mods,
                ui_wants_pointer,
            } => self.handle_wheel(delta, mods, ui_wants_pointer, &mut out),
            ArbitrationEvent::Escape {
                ui_wants_keyboard,
                has_selection,
            } => self.handle_escape(ui_wants_keyboard, has_selection, &mut out),
            ArbitrationEvent::ArmGhost(ghost) => self.handle_arm_ghost(ghost, &mut out),
            ArbitrationEvent::RotateGhost { delta_rad } => {
                if let InteractionState::PlacementGhost(mut ghost) = self.state {
                    ghost.yaw_rad = normalize_yaw(ghost.yaw_rad + delta_rad);
                    self.state = InteractionState::PlacementGhost(ghost);
                    out.push(ArbitrationEffect::GhostResume(ghost));
                }
            }
            ArbitrationEvent::ToggleGhostSnap => {
                if let InteractionState::PlacementGhost(mut ghost) = self.state {
                    ghost.surface_snap = !ghost.surface_snap;
                    self.state = InteractionState::PlacementGhost(ghost);
                    out.push(ArbitrationEffect::GhostResume(ghost));
                }
            }
            ArbitrationEvent::FocusLost | ArbitrationEvent::CaptureLost => {
                self.handle_focus_or_capture_lost(&mut out);
            }
            ArbitrationEvent::SetMode(new_mode) => self.handle_set_mode(new_mode, &mut out),
            ArbitrationEvent::SetTool(tool) => {
                self.tool = tool;
            }
        }
        if out.iter().any(ArbitrationEffect::moves_camera) {
            // The same screen pixel now shows a different scene, so a click
            // there is a fresh pick, not "the next object under the cursor".
            self.reset_click_cycle();
        }
        out
    }

    /// Called when the camera moved outside the arbitrator (keyboard fly,
    /// focus-on-selection) so the next click starts a fresh pick cycle.
    pub fn note_camera_moved(&mut self) {
        self.reset_click_cycle();
    }

    fn alloc_tx_id(&mut self) -> u64 {
        let id = self.next_tx_id;
        self.next_tx_id = self.next_tx_id.wrapping_add(1).max(1);
        id
    }

    fn reset_click_cycle(&mut self) {
        self.last_click_px = None;
        self.click_cycle_index = 0;
    }

    fn handle_mouse_down(&mut self, down: MouseDownInput, out: &mut Vec<ArbitrationEffect>) {
        match self.state {
            InteractionState::UiPointerActive => {
                self.ui_buttons_down |= down.btn.bit();
                out.push(ArbitrationEffect::ForwardToUi);
            }
            InteractionState::GizmoDrag { tx_id, .. } => {
                if down.btn == MouseBtn::Right {
                    self.state = InteractionState::Idle;
                    out.push(ArbitrationEffect::CancelGizmoTx(tx_id));
                    out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
                }
            }
            InteractionState::MarqueeSelect { .. } => {
                if down.btn == MouseBtn::Right {
                    self.state = InteractionState::Idle;
                    out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
                }
            }
            InteractionState::PlacementGhost(ghost) => {
                self.handle_ghost_mouse_down(ghost, down, out);
            }
            InteractionState::Idle => {
                if down.ui_wants_pointer {
                    self.ui_buttons_down = down.btn.bit();
                    self.ui_resume_ghost = None;
                    self.state = InteractionState::UiPointerActive;
                    out.push(ArbitrationEffect::ForwardToUi);
                    return;
                }
                self.handle_idle_viewport_mouse_down(down, out);
            }
            InteractionState::PendingClick { .. }
            | InteractionState::CameraFreeLook { .. }
            | InteractionState::CameraPan { .. }
            | InteractionState::CameraOrbit { .. } => {}
        }
    }

    fn handle_ghost_mouse_down(
        &mut self,
        ghost: GhostState,
        down: MouseDownInput,
        out: &mut Vec<ArbitrationEffect>,
    ) {
        if self.ghost_press.is_some() {
            return;
        }
        if down.ui_wants_pointer {
            self.ui_buttons_down = down.btn.bit();
            self.ui_resume_ghost = Some(ghost);
            self.state = InteractionState::UiPointerActive;
            out.push(ArbitrationEffect::ForwardToUi);
            return;
        }
        match down.btn {
            MouseBtn::Left => {
                self.reset_click_cycle();
                self.ghost_press = Some(GhostPress {
                    px: down.px,
                    keep_placing: down.mods.shift,
                });
            }
            MouseBtn::Right => {
                self.camera_button = Some(MouseBtn::Right);
                self.state = InteractionState::CameraFreeLook {
                    resume_ghost: Some(ghost),
                    moved_px: 0.0,
                };
                out.push(ArbitrationEffect::SetCapture(CaptureMode::LockedLook));
            }
            MouseBtn::Middle => {
                self.camera_button = Some(MouseBtn::Middle);
                self.state = InteractionState::CameraPan {
                    last_px: down.px,
                    resume_ghost: Some(ghost),
                };
                out.push(ArbitrationEffect::SetCapture(CaptureMode::ClientVisible));
            }
        }
    }

    fn handle_idle_viewport_mouse_down(
        &mut self,
        down: MouseDownInput,
        out: &mut Vec<ArbitrationEffect>,
    ) {
        if self.mode == WorkspaceMode::View {
            match down.btn {
                MouseBtn::Left | MouseBtn::Right => {
                    self.camera_button = Some(down.btn);
                    self.state = InteractionState::CameraFreeLook {
                        resume_ghost: None,
                        moved_px: 0.0,
                    };
                    out.push(ArbitrationEffect::SetCapture(CaptureMode::LockedLook));
                }
                MouseBtn::Middle => {
                    self.camera_button = Some(MouseBtn::Middle);
                    self.state = InteractionState::CameraPan {
                        last_px: down.px,
                        resume_ghost: None,
                    };
                    out.push(ArbitrationEffect::SetCapture(CaptureMode::ClientVisible));
                }
            }
            return;
        }

        match down.btn {
            MouseBtn::Left if down.mods.alt => {
                self.camera_button = Some(MouseBtn::Left);
                self.state = InteractionState::CameraOrbit {
                    pivot: down.orbit_pivot,
                    distance: down.orbit_distance,
                };
                out.push(ArbitrationEffect::SetCapture(CaptureMode::LockedLook));
            }
            MouseBtn::Left => {
                if let Some(handle) = down.gizmo_hit {
                    let tx_id = self.alloc_tx_id();
                    self.reset_click_cycle();
                    self.state = InteractionState::GizmoDrag {
                        handle,
                        start_px: down.px,
                        tx_id,
                    };
                    out.push(ArbitrationEffect::SetCapture(CaptureMode::ClientVisible));
                    out.push(ArbitrationEffect::BeginGizmoTx {
                        handle,
                        start_px: down.px,
                        tx_id,
                    });
                } else {
                    self.state = InteractionState::PendingClick {
                        down_px: down.px,
                        mods: down.mods,
                        hit: down.object_hit,
                    };
                    out.push(ArbitrationEffect::SetCapture(CaptureMode::ClientVisible));
                }
            }
            MouseBtn::Right => {
                self.camera_button = Some(MouseBtn::Right);
                self.state = InteractionState::CameraFreeLook {
                    resume_ghost: None,
                    moved_px: 0.0,
                };
                out.push(ArbitrationEffect::SetCapture(CaptureMode::LockedLook));
            }
            MouseBtn::Middle => {
                self.camera_button = Some(MouseBtn::Middle);
                self.state = InteractionState::CameraPan {
                    last_px: down.px,
                    resume_ghost: None,
                };
                out.push(ArbitrationEffect::SetCapture(CaptureMode::ClientVisible));
            }
        }
    }

    fn handle_mouse_move(&mut self, px: [f32; 2], out: &mut Vec<ArbitrationEffect>) {
        match self.state {
            InteractionState::UiPointerActive => {
                out.push(ArbitrationEffect::ForwardToUi);
            }
            InteractionState::PendingClick { down_px, mods, .. } => {
                if distance_px(px, down_px) > DRAG_THRESHOLD_PX {
                    self.reset_click_cycle();
                    self.state = InteractionState::MarqueeSelect {
                        start_px: down_px,
                        cur_px: px,
                        mods,
                    };
                    out.push(ArbitrationEffect::UpdateMarquee {
                        start_px: down_px,
                        cur_px: px,
                    });
                }
            }
            InteractionState::MarqueeSelect { start_px, mods, .. } => {
                self.state = InteractionState::MarqueeSelect {
                    start_px,
                    cur_px: px,
                    mods,
                };
                out.push(ArbitrationEffect::UpdateMarquee {
                    start_px,
                    cur_px: px,
                });
            }
            InteractionState::GizmoDrag { handle, tx_id, .. } => {
                out.push(ArbitrationEffect::UpdateGizmoDrag {
                    handle,
                    cur_px: px,
                    tx_id,
                });
            }
            InteractionState::PlacementGhost(ghost) => {
                out.push(ArbitrationEffect::UpdateGhostHover { px, ghost });
            }
            InteractionState::CameraPan {
                last_px,
                resume_ghost,
            } => {
                let dx = px[0] - last_px[0];
                let dy = px[1] - last_px[1];
                self.state = InteractionState::CameraPan {
                    last_px: px,
                    resume_ghost,
                };
                out.push(ArbitrationEffect::CameraPan { dx, dy });
            }
            InteractionState::Idle
            | InteractionState::CameraFreeLook { .. }
            | InteractionState::CameraOrbit { .. } => {}
        }
    }

    fn handle_mouse_up(
        &mut self,
        btn: MouseBtn,
        px: [f32; 2],
        _up_mods: KeyMods,
        out: &mut Vec<ArbitrationEffect>,
    ) {
        match self.state {
            InteractionState::UiPointerActive => {
                self.ui_buttons_down &= !btn.bit();
                out.push(ArbitrationEffect::ForwardToUi);
                if self.ui_buttons_down == 0 {
                    self.state = match self.ui_resume_ghost.take() {
                        Some(ghost) => InteractionState::PlacementGhost(ghost),
                        None => InteractionState::Idle,
                    };
                }
            }
            InteractionState::PlacementGhost(ghost) if btn == MouseBtn::Left => {
                if let Some(press) = self.ghost_press.take()
                    && distance_px(press.px, px) <= DRAG_THRESHOLD_PX
                {
                    out.push(ArbitrationEffect::PlaceGhost {
                        px: press.px,
                        ghost,
                        keep_placing: press.keep_placing,
                    });
                    if !press.keep_placing {
                        self.state = InteractionState::Idle;
                    }
                }
            }
            InteractionState::PendingClick { mods, hit, .. } if btn == MouseBtn::Left => {
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
                let pick = self.resolve_pick_click(px, mods, hit);
                out.push(pick);
            }
            InteractionState::MarqueeSelect { start_px, mods, .. } if btn == MouseBtn::Left => {
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::CommitMarquee {
                    start_px,
                    end_px: px,
                    mods,
                });
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::GizmoDrag { tx_id, .. } if btn == MouseBtn::Left => {
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::CommitGizmoTx(tx_id));
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::CameraFreeLook {
                resume_ghost,
                moved_px,
            } if self.camera_button == Some(btn) => {
                self.camera_button = None;
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
                if let Some(ghost) = resume_ghost {
                    if moved_px >= DRAG_THRESHOLD_PX {
                        self.state = InteractionState::PlacementGhost(ghost);
                        out.push(ArbitrationEffect::GhostResume(ghost));
                    } else {
                        self.state = InteractionState::Idle;
                        out.push(ArbitrationEffect::CancelGhost);
                    }
                } else {
                    self.state = InteractionState::Idle;
                }
            }
            InteractionState::CameraPan { resume_ghost, .. } if self.camera_button == Some(btn) => {
                self.camera_button = None;
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
                if let Some(ghost) = resume_ghost {
                    self.state = InteractionState::PlacementGhost(ghost);
                    out.push(ArbitrationEffect::GhostResume(ghost));
                } else {
                    self.state = InteractionState::Idle;
                }
            }
            InteractionState::CameraOrbit { .. } if self.camera_button == Some(btn) => {
                self.camera_button = None;
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            _ => {}
        }
    }

    fn resolve_pick_click(
        &mut self,
        px: [f32; 2],
        mods: KeyMods,
        hit: Option<ObjectId>,
    ) -> ArbitrationEffect {
        if mods.ctrl {
            self.reset_click_cycle();
            return ArbitrationEffect::PickClick {
                px,
                hit,
                op: PickSelectOp::Toggle,
                cycle_index: 0,
            };
        }
        if mods.shift {
            self.reset_click_cycle();
            return ArbitrationEffect::PickClick {
                px,
                hit,
                op: PickSelectOp::Add,
                cycle_index: 0,
            };
        }
        if hit.is_none() {
            self.reset_click_cycle();
            return ArbitrationEffect::PickClick {
                px,
                hit: None,
                op: PickSelectOp::Clear,
                cycle_index: 0,
            };
        }
        let is_repeat = self
            .last_click_px
            .is_some_and(|prev| distance_px(px, prev) <= CLICK_CYCLE_RADIUS_PX);
        let op = if is_repeat {
            self.click_cycle_index += 1;
            PickSelectOp::CycleNext
        } else {
            self.click_cycle_index = 0;
            PickSelectOp::Replace
        };
        self.last_click_px = Some(px);
        ArbitrationEffect::PickClick {
            px,
            hit,
            op,
            cycle_index: self.click_cycle_index,
        }
    }

    fn handle_raw_delta(&mut self, dx: f32, dy: f32, out: &mut Vec<ArbitrationEffect>) {
        match self.state {
            InteractionState::CameraFreeLook {
                resume_ghost,
                moved_px,
            } => {
                let next_moved = moved_px + dx.hypot(dy);
                self.state = InteractionState::CameraFreeLook {
                    resume_ghost,
                    moved_px: next_moved,
                };
                if resume_ghost.is_none() || next_moved >= DRAG_THRESHOLD_PX {
                    out.push(ArbitrationEffect::CameraRotate { dx, dy });
                }
            }
            InteractionState::CameraOrbit { pivot, distance } => {
                out.push(ArbitrationEffect::CameraOrbit {
                    pivot,
                    distance,
                    dx,
                    dy,
                });
            }
            _ => {}
        }
    }

    fn handle_wheel(
        &mut self,
        delta: f32,
        mods: KeyMods,
        ui_wants_pointer: bool,
        out: &mut Vec<ArbitrationEffect>,
    ) {
        if self.ui_owns_pointer(ui_wants_pointer) {
            out.push(ArbitrationEffect::ForwardToUi);
            return;
        }
        if matches!(self.state, InteractionState::PlacementGhost(_)) && mods.alt {
            out.push(ArbitrationEffect::AdjustGhostElevation(delta));
            return;
        }
        if matches!(self.state, InteractionState::CameraOrbit { .. }) {
            out.push(ArbitrationEffect::CameraDolly(delta));
            return;
        }
        if matches!(self.state, InteractionState::CameraFreeLook { .. })
            || self.mode == WorkspaceMode::View
        {
            out.push(ArbitrationEffect::AdjustFlySpeed(delta));
            return;
        }
        if mods.alt {
            out.push(ArbitrationEffect::CameraDolly(delta));
            return;
        }
        match self.wheel_mode {
            WheelMode::FlySpeed => out.push(ArbitrationEffect::AdjustFlySpeed(delta)),
            WheelMode::Dolly => out.push(ArbitrationEffect::CameraDolly(delta)),
        }
    }

    fn handle_escape(
        &mut self,
        ui_wants_keyboard: bool,
        has_selection: bool,
        out: &mut Vec<ArbitrationEffect>,
    ) {
        if ui_wants_keyboard {
            return;
        }
        self.ghost_press = None;
        if self.mode == WorkspaceMode::View {
            if self.has_viewport_capture() {
                self.camera_button = None;
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            self.ui_buttons_down = 0;
            self.reset_click_cycle();
            self.mode = WorkspaceMode::Edit;
            out.push(ArbitrationEffect::RestoreHud);
            return;
        }
        match self.state {
            InteractionState::GizmoDrag { tx_id, .. } => {
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::CancelGizmoTx(tx_id));
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::PlacementGhost(_) => {
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::CancelGhost);
            }
            InteractionState::CameraFreeLook { resume_ghost, .. }
            | InteractionState::CameraPan { resume_ghost, .. } => {
                self.camera_button = None;
                self.state = InteractionState::Idle;
                if resume_ghost.is_some() {
                    out.push(ArbitrationEffect::CancelGhost);
                }
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::PendingClick { .. }
            | InteractionState::MarqueeSelect { .. }
            | InteractionState::CameraOrbit { .. } => {
                self.camera_button = None;
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::Idle => {
                // Esc never quits the app: repeated Esc presses to back out of a
                // tool must not land on an exit prompt once nothing is selected.
                if has_selection {
                    self.reset_click_cycle();
                    out.push(ArbitrationEffect::ClearSelection);
                }
            }
            InteractionState::UiPointerActive => {}
        }
    }

    fn handle_arm_ghost(&mut self, ghost: GhostState, out: &mut Vec<ArbitrationEffect>) {
        if self.mode != WorkspaceMode::Edit {
            return;
        }
        self.abort_active_drag(out);
        self.ui_buttons_down = 0;
        self.ui_resume_ghost = None;
        self.reset_click_cycle();
        self.state = InteractionState::PlacementGhost(ghost);
    }

    fn handle_focus_or_capture_lost(&mut self, out: &mut Vec<ArbitrationEffect>) {
        self.ghost_press = None;
        self.camera_button = None;
        self.ui_buttons_down = 0;
        match self.state {
            InteractionState::GizmoDrag { tx_id, .. } => {
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::CancelGizmoTx(tx_id));
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::CameraFreeLook { resume_ghost, .. }
            | InteractionState::CameraPan { resume_ghost, .. } => {
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
                if let Some(ghost) = resume_ghost {
                    self.state = InteractionState::PlacementGhost(ghost);
                    out.push(ArbitrationEffect::GhostResume(ghost));
                } else {
                    self.state = InteractionState::Idle;
                }
            }
            InteractionState::PendingClick { .. }
            | InteractionState::MarqueeSelect { .. }
            | InteractionState::CameraOrbit { .. } => {
                self.state = InteractionState::Idle;
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::UiPointerActive => {
                self.state = match self.ui_resume_ghost.take() {
                    Some(ghost) => InteractionState::PlacementGhost(ghost),
                    None => InteractionState::Idle,
                };
            }
            InteractionState::Idle | InteractionState::PlacementGhost(_) => {}
        }
    }

    fn handle_set_mode(&mut self, new_mode: WorkspaceMode, out: &mut Vec<ArbitrationEffect>) {
        if self.mode == new_mode {
            return;
        }
        self.abort_active_drag(out);
        if matches!(self.state, InteractionState::PlacementGhost(_))
            || self.ui_resume_ghost.take().is_some()
        {
            out.push(ArbitrationEffect::CancelGhost);
        }
        self.ui_buttons_down = 0;
        self.reset_click_cycle();
        self.state = InteractionState::Idle;
        self.mode = new_mode;
    }

    fn abort_active_drag(&mut self, out: &mut Vec<ArbitrationEffect>) {
        self.ghost_press = None;
        self.camera_button = None;
        match self.state {
            InteractionState::GizmoDrag { tx_id, .. } => {
                out.push(ArbitrationEffect::CancelGizmoTx(tx_id));
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::PendingClick { .. }
            | InteractionState::MarqueeSelect { .. }
            | InteractionState::CameraFreeLook { .. }
            | InteractionState::CameraPan { .. }
            | InteractionState::CameraOrbit { .. } => {
                out.push(ArbitrationEffect::SetCapture(CaptureMode::None));
            }
            InteractionState::Idle
            | InteractionState::UiPointerActive
            | InteractionState::PlacementGhost(_) => {}
        }
    }

    pub fn ui_owns_pointer(&self, hit_ui: bool) -> bool {
        self.state == InteractionState::UiPointerActive || (hit_ui && !self.has_viewport_capture())
    }

    const fn has_viewport_capture(&self) -> bool {
        self.ghost_press.is_some()
            || matches!(
                self.state,
                InteractionState::PendingClick { .. }
                    | InteractionState::MarqueeSelect { .. }
                    | InteractionState::GizmoDrag { .. }
                    | InteractionState::CameraFreeLook { .. }
                    | InteractionState::CameraPan { .. }
                    | InteractionState::CameraOrbit { .. }
            )
    }
}

#[derive(Clone, Copy)]
struct MouseDownInput {
    btn: MouseBtn,
    px: [f32; 2],
    mods: KeyMods,
    ui_wants_pointer: bool,
    gizmo_hit: Option<GizmoHandle>,
    object_hit: Option<ObjectId>,
    orbit_pivot: [f32; 3],
    orbit_distance: f32,
}

fn distance_px(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
