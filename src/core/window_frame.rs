pub const WINDOW_FRAME_SETTING_KEY: &str = "window_frame";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    pub fn contains_rect(self, inner: Self) -> bool {
        const EPS: f64 = 1e-3;
        self.is_valid()
            && inner.is_valid()
            && inner.x + EPS >= self.x
            && inner.y + EPS >= self.y
            && inner.x + inner.width <= self.x + self.width + EPS
            && inner.y + inner.height <= self.y + self.height + EPS
    }

    pub fn format_setting(self) -> String {
        format!(
            "{:.2},{:.2},{:.2},{:.2}",
            self.x, self.y, self.width, self.height
        )
    }
}

pub fn parse_saved_window_frame(raw: Option<&str>) -> Option<WindowRect> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts = text.split(',');
    let x = parts.next()?.trim().parse::<f64>().ok()?;
    let y = parts.next()?.trim().parse::<f64>().ok()?;
    let width = parts.next()?.trim().parse::<f64>().ok()?;
    let height = parts.next()?.trim().parse::<f64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let rect = WindowRect::new(x, y, width, height);
    rect.is_valid().then_some(rect)
}

fn clamp_into_single_screen(
    saved: WindowRect,
    screen: WindowRect,
    min_w: f64,
    min_h: f64,
) -> WindowRect {
    let eff_min_w = min_w.min(screen.width);
    let eff_min_h = min_h.min(screen.height);
    let width = saved.width.clamp(eff_min_w, screen.width);
    let height = saved.height.clamp(eff_min_h, screen.height);
    let max_x = screen.x + (screen.width - width).max(0.0);
    let max_y = screen.y + (screen.height - height).max(0.0);
    let x = saved.x.clamp(screen.x, max_x);
    let y = saved.y.clamp(screen.y, max_y);
    WindowRect::new(x, y, width, height)
}

fn edge_distance_sq(a: WindowRect, b: WindowRect) -> f64 {
    let dx_min = b.x - a.x;
    let dy_min = b.y - a.y;
    let dx_max = (b.x + b.width) - (a.x + a.width);
    let dy_max = (b.y + b.height) - (a.y + a.height);
    dx_min * dx_min + dy_min * dy_min + dx_max * dx_max + dy_max * dy_max
}

/// Restores `saved` inside the connected `screens` (usable `visibleFrame`s).
///
/// - When `saved` already lies completely inside a screen (and meets `min_width × min_height`),
///   it is returned unchanged (`distance == 0`).
/// - When `saved` is partially or completely outside all screens (e.g., dragged off an edge or
///   saved on an external display that was later disconnected), resets it to the in-screen
///   rectangle closest to `saved` across all connected screens.
pub fn clamp_window_frame_to_screens(
    saved: WindowRect,
    screens: &[WindowRect],
    min_width: f64,
    min_height: f64,
) -> WindowRect {
    let min_w = if min_width.is_finite() && min_width > 0.0 {
        min_width
    } else {
        1.0
    };
    let min_h = if min_height.is_finite() && min_height > 0.0 {
        min_height
    } else {
        1.0
    };

    let base = WindowRect::new(
        if saved.x.is_finite() { saved.x } else { 0.0 },
        if saved.y.is_finite() { saved.y } else { 0.0 },
        if saved.width.is_finite() && saved.width > 0.0 {
            saved.width
        } else {
            min_w
        },
        if saved.height.is_finite() && saved.height > 0.0 {
            saved.height
        } else {
            min_h
        },
    );

    let mut best: Option<(WindowRect, f64)> = None;
    for &screen in screens {
        if !screen.is_valid() {
            continue;
        }
        let candidate = clamp_into_single_screen(base, screen, min_w, min_h);
        let dist = edge_distance_sq(base, candidate);
        match best {
            None => best = Some((candidate, dist)),
            Some((_, best_dist)) if dist < best_dist => best = Some((candidate, dist)),
            _ => {}
        }
    }

    best.map(|(rect, _)| rect).unwrap_or_else(|| {
        WindowRect::new(
            base.x,
            base.y,
            base.width.max(min_w),
            base.height.max(min_h),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_and_format_window_frame_roundtrip_and_invalid_inputs() {
        let rect = WindowRect::new(-1420.5, 84.25, 860.0, 790.0);
        let encoded = rect.format_setting();
        assert_eq!(encoded, "-1420.50,84.25,860.00,790.00");
        assert_eq!(parse_saved_window_frame(Some(&encoded)), Some(rect));

        assert_eq!(parse_saved_window_frame(None), None);
        assert_eq!(parse_saved_window_frame(Some("")), None);
        assert_eq!(parse_saved_window_frame(Some("10,20,30")), None);
        assert_eq!(parse_saved_window_frame(Some("10,20,30,40,50")), None);
        assert_eq!(parse_saved_window_frame(Some("10,20,0,480")), None);
        assert_eq!(parse_saved_window_frame(Some("10,20,760,-10")), None);
        assert_eq!(parse_saved_window_frame(Some("NaN,20,760,820")), None);
        assert_eq!(parse_saved_window_frame(Some("10,inf,760,820")), None);
    }

    #[test]
    fn test_in_screen_window_restores_unchanged() {
        let screen = WindowRect::new(0.0, 52.0, 1512.0, 898.0);
        let saved = WindowRect::new(240.0, 110.0, 820.0, 760.0);
        let restored = clamp_window_frame_to_screens(saved, &[screen], 420.0, 480.0);
        assert_eq!(restored, saved);
        assert!(screen.contains_rect(restored));
    }

    #[test]
    fn test_off_screen_window_clamps_to_nearest_position_inside_single_screen() {
        let screen = WindowRect::new(0.0, 50.0, 1512.0, 900.0);

        // Unplugged left monitor -> snaps to left edge (x = 0) keeping y & size intact
        let off_left = WindowRect::new(-1600.0, 180.0, 760.0, 700.0);
        assert_eq!(
            clamp_window_frame_to_screens(off_left, &[screen], 420.0, 480.0),
            WindowRect::new(0.0, 180.0, 760.0, 700.0)
        );

        // Partially overflowing right edge -> slides purely left to x = 1512 - 760 = 752
        let off_right = WindowRect::new(1100.0, 200.0, 760.0, 700.0);
        assert_eq!(
            clamp_window_frame_to_screens(off_right, &[screen], 420.0, 480.0),
            WindowRect::new(752.0, 200.0, 760.0, 700.0)
        );

        // Above top menu bar -> snaps top edge to screen.y + screen.height (y = 50 + 900 - 700 = 250)
        let off_top = WindowRect::new(320.0, 1400.0, 760.0, 700.0);
        assert_eq!(
            clamp_window_frame_to_screens(off_top, &[screen], 420.0, 480.0),
            WindowRect::new(320.0, 250.0, 760.0, 700.0)
        );

        // Below Dock -> snaps bottom edge to screen.y = 50
        let off_bottom = WindowRect::new(320.0, -500.0, 760.0, 700.0);
        assert_eq!(
            clamp_window_frame_to_screens(off_bottom, &[screen], 420.0, 480.0),
            WindowRect::new(320.0, 50.0, 760.0, 700.0)
        );
    }

    #[test]
    fn test_multi_screen_off_screen_resets_into_closest_screen_at_nearest_edge() {
        let laptop = WindowRect::new(0.0, 50.0, 1512.0, 900.0);
        let ext_right = WindowRect::new(1512.0, 0.0, 2560.0, 1415.0);
        let screens = [laptop, ext_right];

        // Window already inside external monitor stays on external monitor untouched
        let on_ext = WindowRect::new(1900.0, 300.0, 900.0, 850.0);
        assert_eq!(
            clamp_window_frame_to_screens(on_ext, &screens, 420.0, 480.0),
            on_ext
        );

        // Window was on a 3rd far-right monitor (x = 4400) that got unplugged ->
        // resets to the right edge of ext_right (closest screen), NOT back to laptop!
        let unplugged_far_right = WindowRect::new(4400.0, 260.0, 800.0, 780.0);
        assert_eq!(
            clamp_window_frame_to_screens(unplugged_far_right, &screens, 420.0, 480.0),
            WindowRect::new(1512.0 + 2560.0 - 800.0, 260.0, 800.0, 780.0)
        );

        // Window was on an unplugged left monitor (x = -1100) -> resets to left edge of laptop
        let unplugged_left = WindowRect::new(-1100.0, 120.0, 760.0, 700.0);
        assert_eq!(
            clamp_window_frame_to_screens(unplugged_left, &screens, 420.0, 480.0),
            WindowRect::new(0.0, 120.0, 760.0, 700.0)
        );
    }

    #[test]
    fn test_oversized_or_undersized_window_clamps_dimensions() {
        let small_screen = WindowRect::new(0.0, 40.0, 1280.0, 760.0);
        let huge_saved = WindowRect::new(200.0, 100.0, 1800.0, 1100.0);
        assert_eq!(
            clamp_window_frame_to_screens(huge_saved, &[small_screen], 420.0, 480.0),
            WindowRect::new(0.0, 40.0, 1280.0, 760.0)
        );

        let tiny_saved = WindowRect::new(100.0, 100.0, 200.0, 220.0);
        assert_eq!(
            clamp_window_frame_to_screens(tiny_saved, &[small_screen], 420.0, 480.0),
            WindowRect::new(100.0, 100.0, 420.0, 480.0)
        );
    }
}
