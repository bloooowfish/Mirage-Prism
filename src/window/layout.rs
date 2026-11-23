#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum WindowDisplayMode {
    #[default]
    Windowed,
    BorderlessFullscreen,
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    BorderlessAspectFit(f32),
}

fn sanitize_aspect(target_aspect: f32) -> f32 {
    if target_aspect.is_finite() && target_aspect > 0.0 {
        target_aspect.clamp(0.25, 4.0)
    } else {
        16.0 / 9.0
    }
}

/// Computes the largest centered rectangle inside `bounds` matching `target_aspect`.
pub fn fit_centered_aspect_rect(bounds: ScreenRect, target_aspect: f32) -> ScreenRect {
    let aspect = sanitize_aspect(target_aspect);
    let bw = bounds.width().max(1);
    let bh = bounds.height().max(1);
    let min_w = 64.min(bw);
    let min_h = 64.min(bh);

    let (w, h) = if (bw as f32 / bh as f32) > aspect {
        let h = bh;
        let w = ((bh as f32 * aspect).round() as i32).clamp(min_w, bw);
        (w, h)
    } else {
        let w = bw;
        let h = ((bw as f32 / aspect).round() as i32).clamp(min_h, bh);
        (w, h)
    };

    let left = bounds.left + (bw - w) / 2;
    let top = bounds.top + (bh - h) / 2;
    ScreenRect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// Computes the largest centered outer window rectangle inside `work_area` whose client area
/// matches `target_aspect`, accounting for non-client chrome `(frame_w, frame_h)`.
pub fn fit_windowed_client_rect(
    work_area: ScreenRect,
    frame_w: i32,
    frame_h: i32,
    target_aspect: f32,
) -> ScreenRect {
    let work_w = work_area.width().max(1);
    let work_h = work_area.height().max(1);
    let chrome_w = frame_w.max(0).min(work_w - 1);
    let chrome_h = frame_h.max(0).min(work_h - 1);

    let client_bounds = ScreenRect {
        left: 0,
        top: 0,
        right: (work_w - chrome_w).max(64.min(work_w - chrome_w)),
        bottom: (work_h - chrome_h).max(64.min(work_h - chrome_h)),
    };
    let client_fit = fit_centered_aspect_rect(client_bounds, target_aspect);

    let outer_w = (client_fit.width() + chrome_w).min(work_w);
    let outer_h = (client_fit.height() + chrome_h).min(work_h);
    let left = work_area.left + (work_w - outer_w) / 2;
    let top = work_area.top + (work_h - outer_h) / 2;
    ScreenRect {
        left,
        top,
        right: left + outer_w,
        bottom: top + outer_h,
    }
}
