//! Pure-data workspace, tool, gizmo and placement-ghost enums shared across the housing
//! editor domain, UI views and Win32 window arbitration.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkspaceMode {
    View,
    #[default]
    Edit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditTool {
    Select,
    #[default]
    Move,
    Rotate,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostState {
    pub yaw_rad: f32,
    pub elev_y: f32,
    pub surface_snap: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoHandle {
    AxisX,
    AxisY,
    AxisZ,
    PlaneXY,
    PlaneXZ,
    PlaneYZ,
    RotateYaw,
}
