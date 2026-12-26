use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBezierPath, NSCursor, NSEvent, NSImage, NSSearchField, NSTextAlignment, NSTextField,
    NSTitlebarSeparatorStyle, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow,
    NSWindowButton, NSWindowOrderingMode, NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{
    MainThreadMarker, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer,
};

use crate::core::feed::{ChromeState, FeedMode};
use crate::core::icons::PixelIcon;
use crate::core::theme::ThemePalette;
use crate::macos::style::{
    build_pixel_ns_image, default_bold_font, default_regular_font, draw_pixel_sprite,
    make_static_label, ns_color,
};

pub const TOP_BAR_HEIGHT: f64 = 44.0;
pub const MIN_WINDOW_W: f64 = 420.0;
pub const MIN_WINDOW_H: f64 = 480.0;

// ---------------------------------------------------------------------------
// Titlebarless Main Window Invariants
// ---------------------------------------------------------------------------

pub fn main_window_style_mask() -> NSWindowStyleMask {
    NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView
}

fn hide_system_titlebar_views(window: &NSWindow) {
    let content_view = window.contentView();
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(btn) = window.standardWindowButton(kind) {
            btn.setHidden(true);
            let mut cur = unsafe { btn.superview() };
            while let Some(v) = cur {
                let parent = unsafe { v.superview() };
                let owns_content = content_view
                    .as_ref()
                    .is_some_and(|cv| cv.isDescendantOf(&v));
                if parent.is_none() || owns_content {
                    break;
                }
                v.setHidden(true);
                cur = parent;
            }
        }
    }
}

pub fn configure_titlebarless_main_window(window: &NSWindow) {
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
    window.setMovableByWindowBackground(false);
    hide_system_titlebar_views(window);
}

// ---------------------------------------------------------------------------
// PixelSpriteView (static 16x16 nearest-neighbor full-color pixel sprite)
// ---------------------------------------------------------------------------

pub struct PixelSpriteIvars {
    image: Retained<NSImage>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadPixelSpriteView"]
    #[ivars = PixelSpriteIvars]
    pub struct PixelSpriteView;

    unsafe impl NSObjectProtocol for PixelSpriteView {}

    impl PixelSpriteView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let b = self.bounds();
            let x = ((b.size.width - 16.0) * 0.5).floor();
            let y = ((b.size.height - 16.0) * 0.5).floor();
            let dst = NSRect::new(NSPoint::new(x, y), NSSize::new(16.0, 16.0));
            draw_pixel_sprite(&self.ivars().image, dst);
        }
    }
);

impl PixelSpriteView {
    pub fn new(mtm: MainThreadMarker, icon: PixelIcon) -> Retained<Self> {
        let img = build_pixel_ns_image(icon, false);
        let this = mtm.alloc::<Self>().set_ivars(PixelSpriteIvars { image: img });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(20.0, 20.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

// ---------------------------------------------------------------------------
// PixelPillButton (unified TopBar & Floating pixel pill button)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillStyle {
    TopBar,
    Floating,
}

struct PillSpec {
    height: f64,
    corner_radius: f64,
    stroke_width: f64,
    icon_x: f64,
    icon_y: f64,
    label_x: f64,
    label_y: f64,
    label_h: f64,
    idle_fill_alpha: f64,
    highlight_fill_alpha: f64,
    idle_stroke_alpha: f64,
    highlight_stroke_alpha: f64,
    use_card_active_bg: bool,
    idle_stroke_uses_accent: bool,
}

impl PillStyle {
    const fn spec(self) -> PillSpec {
        match self {
            PillStyle::TopBar => PillSpec {
                height: 28.0,
                corner_radius: 6.0,
                stroke_width: 1.0,
                icon_x: 9.0,
                icon_y: 6.0,
                label_x: 29.0,
                label_y: 6.0,
                label_h: 16.0,
                idle_fill_alpha: 1.0,
                highlight_fill_alpha: 1.0,
                idle_stroke_alpha: 1.0,
                highlight_stroke_alpha: 0.75,
                use_card_active_bg: false,
                idle_stroke_uses_accent: false,
            },
            PillStyle::Floating => PillSpec {
                height: 30.0,
                corner_radius: 7.0,
                stroke_width: 1.5,
                icon_x: 10.0,
                icon_y: 7.0,
                label_x: 31.0,
                label_y: 7.0,
                label_h: 17.0,
                idle_fill_alpha: 0.96,
                highlight_fill_alpha: 0.99,
                idle_stroke_alpha: 0.58,
                highlight_stroke_alpha: 0.95,
                use_card_active_bg: true,
                idle_stroke_uses_accent: true,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PillVariant {
    pub label: &'static str,
    pub tooltip: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct PillConfig {
    pub icon: PixelIcon,
    pub label: &'static str,
    pub tooltip: &'static str,
    pub style: PillStyle,
    pub min_width: f64,
    pub active_variant: Option<PillVariant>,
}

pub const SETTINGS_PILL_CONFIG: PillConfig = PillConfig {
    icon: PixelIcon::Settings,
    label: "配置",
    tooltip: "偏好配置",
    style: PillStyle::TopBar,
    min_width: 70.0,
    active_variant: None,
};

pub const NEW_CARD_PILL_CONFIG: PillConfig = PillConfig {
    icon: PixelIcon::NewCard,
    label: "新建卡片",
    tooltip: "新建卡片",
    style: PillStyle::Floating,
    min_width: 94.0,
    active_variant: None,
};

pub const RECYCLE_BIN_PILL_CONFIG: PillConfig = PillConfig {
    icon: PixelIcon::RecycleBin,
    label: "回收箱",
    tooltip: "查看已删除卡片",
    style: PillStyle::Floating,
    min_width: 82.0,
    active_variant: Some(PillVariant {
        label: "返回卡片",
        tooltip: "退出回收箱，返回正常卡片",
    }),
};

fn compute_pill_width(label_x: f64, label_w: f64, min_width: f64) -> f64 {
    (label_x + label_w + 11.0).max(min_width)
}

struct PixelPillButtonState {
    palette: ThemePalette,
    hovered: bool,
    pressed: bool,
    active: bool,
    tracking_area: Option<Retained<NSTrackingArea>>,
    on_click: Option<Rc<dyn Fn()>>,
}

pub struct PixelPillButtonIvars {
    config: PillConfig,
    normal_img: Retained<NSImage>,
    hover_img: Retained<NSImage>,
    label: Retained<NSTextField>,
    width_cell: Cell<f64>,
    state: RefCell<PixelPillButtonState>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadPixelPillButton"]
    #[ivars = PixelPillButtonIvars]
    pub struct PixelPillButton;

    unsafe impl NSObjectProtocol for PixelPillButton {}

    impl PixelPillButton {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            if self.isHidden() {
                return std::ptr::null_mut();
            }
            let f = self.frame();
            if point.x >= f.origin.x
                && point.y >= f.origin.y
                && point.x <= f.origin.x + f.size.width
                && point.y <= f.origin.y + f.size.height
            {
                self as *const Self as *mut NSView
            } else {
                std::ptr::null_mut()
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            unsafe {
                let _: () = msg_send![super(self), updateTrackingAreas];
            }
            let mut st = self.ivars().state.borrow_mut();
            if let Some(old) = st.tracking_area.take() {
                self.removeTrackingArea(&old);
            }
            let opts = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect;
            let owner: &AnyObject = self;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    opts,
                    Some(owner),
                    None,
                )
            };
            self.addTrackingArea(&area);
            st.tracking_area = Some(area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().state.borrow_mut().hovered = true;
            NSCursor::pointingHandCursor().set();
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            {
                let mut st = self.ivars().state.borrow_mut();
                st.hovered = false;
                st.pressed = false;
            }
            NSCursor::arrowCursor().set();
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.ivars().state.borrow_mut().pressed = true;
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.ivars().state.borrow_mut().pressed = false;
            self.setNeedsDisplay(true);
            let loc = self.convertPoint_fromView(event.locationInWindow(), None);
            let b = self.bounds();
            if loc.x >= 0.0 && loc.y >= 0.0 && loc.x <= b.size.width && loc.y <= b.size.height {
                self.trigger_click();
            }
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            self.trigger_click();
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let iv = self.ivars();
            let st = iv.state.borrow();
            let style = iv.config.style;
            let b = self.bounds();
            let spec = style.spec();
            let radius = spec.corner_radius;
            let line_width = spec.stroke_width;
            let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, radius, radius);

            let active = style == PillStyle::Floating && st.active;
            let highlighted = st.hovered || st.pressed || active;
            let (fill_rgb, fill_alpha) = if highlighted {
                (st.palette.hover_bg, spec.highlight_fill_alpha)
            } else if spec.use_card_active_bg {
                (st.palette.card_active_bg, spec.idle_fill_alpha)
            } else {
                (st.palette.card_bg, spec.idle_fill_alpha)
            };
            ns_color(fill_rgb, fill_alpha).setFill();
            pill.fill();
            if active {
                ns_color(st.palette.accent, 0.16).setFill();
                pill.fill();
            }

            let inset = line_width * 0.5;
            let stroke_rect = NSRect::new(
                NSPoint::new(inset, inset),
                NSSize::new(
                    (b.size.width - line_width).max(1.0),
                    (b.size.height - line_width).max(1.0),
                ),
            );
            let stroke =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(stroke_rect, radius, radius);
            stroke.setLineWidth(line_width);
            let (stroke_rgb, stroke_alpha) = if highlighted {
                (st.palette.accent, spec.highlight_stroke_alpha)
            } else if spec.idle_stroke_uses_accent {
                (st.palette.accent, spec.idle_stroke_alpha)
            } else {
                (st.palette.border, spec.idle_stroke_alpha)
            };
            ns_color(stroke_rgb, stroke_alpha).setStroke();
            stroke.stroke();

            let img = if highlighted {
                &iv.hover_img
            } else {
                &iv.normal_img
            };
            draw_pixel_sprite(
                img,
                NSRect::new(NSPoint::new(spec.icon_x, spec.icon_y), NSSize::new(16.0, 16.0)),
            );
        }
    }
);

impl PixelPillButton {
    fn layout_label_and_width(
        label: &NSTextField,
        config: PillConfig,
        title: &NSString,
    ) -> f64 {
        label.setStringValue(title);
        label.sizeToFit();
        let spec = config.style.spec();
        let label_w = label.frame().size.width.ceil();
        let btn_w = compute_pill_width(spec.label_x, label_w, config.min_width);
        label.setFrame(NSRect::new(
            NSPoint::new(spec.label_x, spec.label_y),
            NSSize::new(label_w + 2.0, spec.label_h),
        ));
        btn_w
    }

    fn apply_tooltip_and_a11y(&self, title: &NSString, tip_str: &str) {
        self.setToolTip(Some(&NSString::from_str(tip_str)));
        unsafe {
            let _: () = msg_send![self, setAccessibilityLabel: &*title];
            let _: () = msg_send![self, setAccessibilityTitle: &*title];
        }
    }

    pub fn new(mtm: MainThreadMarker, config: PillConfig, palette: ThemePalette) -> Retained<Self> {
        let title = NSString::from_str(config.label);
        let label = make_static_label(
            mtm,
            config.label,
            &default_bold_font(12.0),
            &ns_color(palette.fg, 1.0),
        );
        let btn_w = Self::layout_label_and_width(&label, config, &title);
        let btn_h = config.style.spec().height;

        let this = mtm.alloc::<Self>().set_ivars(PixelPillButtonIvars {
            config,
            normal_img: build_pixel_ns_image(config.icon, false),
            hover_img: build_pixel_ns_image(config.icon, true),
            label: label.clone(),
            width_cell: Cell::new(btn_w),
            state: RefCell::new(PixelPillButtonState {
                palette,
                hovered: false,
                pressed: false,
                active: false,
                tracking_area: None,
                on_click: None,
            }),
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(btn_w, btn_h));
        let btn: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        btn.setWantsLayer(true);
        btn.addSubview(&label);
        let ax_role = NSString::from_str("AXButton");
        unsafe {
            let _: () = msg_send![&btn, setAccessibilityElement: true];
            let _: () = msg_send![&btn, setAccessibilityRole: &*ax_role];
        }
        btn.apply_tooltip_and_a11y(&title, config.tooltip);
        btn
    }

    pub fn set_on_click(&self, cb: Rc<dyn Fn()>) {
        self.ivars().state.borrow_mut().on_click = Some(cb);
    }

    pub fn trigger_click(&self) {
        let cb = self.ivars().state.borrow().on_click.clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    pub fn is_active(&self) -> bool {
        self.ivars().state.borrow().active
    }

    pub fn set_active(&self, active: bool) {
        let iv = self.ivars();
        if iv.config.style != PillStyle::Floating {
            return;
        }
        {
            let mut st = iv.state.borrow_mut();
            if st.active == active {
                return;
            }
            st.active = active;
        }

        if let Some(variant) = iv.config.active_variant {
            let (title_str, tip_str) = if active {
                (variant.label, variant.tooltip)
            } else {
                (iv.config.label, iv.config.tooltip)
            };
            let title = NSString::from_str(title_str);
            let btn_w = Self::layout_label_and_width(&iv.label, iv.config, &title);
            iv.width_cell.set(btn_w);
            let mut frame = self.frame();
            frame.size.width = btn_w;
            self.setFrame(frame);
            self.apply_tooltip_and_a11y(&title, tip_str);
        }
        self.setNeedsDisplay(true);
    }

    pub fn apply_theme(&self, palette: ThemePalette) {
        self.ivars().state.borrow_mut().palette = palette;
        self.ivars()
            .label
            .setTextColor(Some(&ns_color(palette.fg, 1.0)));
        self.setNeedsDisplay(true);
    }

    pub fn preferred_width(&self) -> f64 {
        self.ivars().width_cell.get()
    }
}

// ---------------------------------------------------------------------------
// StatusToastView (bottom-right floating transient notification pill)
// ---------------------------------------------------------------------------

pub struct StatusToastIvars {
    palette: RefCell<ThemePalette>,
    icon_img: Retained<NSImage>,
    label: Retained<NSTextField>,
    hide_timer: RefCell<Option<Retained<NSTimer>>>,
    width_cell: Cell<f64>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadStatusToastView"]
    #[ivars = StatusToastIvars]
    pub struct StatusToastView;

    unsafe impl NSObjectProtocol for StatusToastView {}

    impl StatusToastView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let iv = self.ivars();
            let p = *iv.palette.borrow();
            let b = self.bounds();

            let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, 7.0, 7.0);
            ns_color(p.card_active_bg, 0.96).setFill();
            pill.fill();

            let stroke_rect = NSRect::new(
                NSPoint::new(0.75, 0.75),
                NSSize::new((b.size.width - 1.5).max(1.0), (b.size.height - 1.5).max(1.0)),
            );
            let stroke =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(stroke_rect, 7.0, 7.0);
            stroke.setLineWidth(1.5);
            ns_color(p.accent, 0.88).setStroke();
            stroke.stroke();

            draw_pixel_sprite(
                &iv.icon_img,
                NSRect::new(NSPoint::new(10.0, 7.0), NSSize::new(16.0, 16.0)),
            );
        }

        #[unsafe(method(onToastTimerFired:))]
        fn on_toast_timer_fired(&self, _timer: &NSTimer) {
            self.ivars().hide_timer.borrow_mut().take();
            self.setHidden(true);
        }
    }
);

impl StatusToastView {
    pub fn new(mtm: MainThreadMarker, palette: ThemePalette) -> Retained<Self> {
        let label = make_static_label(
            mtm,
            "",
            &default_bold_font(12.0),
            &ns_color(palette.fg, 1.0),
        );

        let this = mtm.alloc::<Self>().set_ivars(StatusToastIvars {
            palette: RefCell::new(palette),
            icon_img: build_pixel_ns_image(PixelIcon::Copied, false),
            label: label.clone(),
            hide_timer: RefCell::new(None),
            width_cell: Cell::new(148.0),
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(148.0, 30.0));
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.addSubview(&label);
        view.setHidden(true);
        view
    }

    pub fn show(&self, text: &str, root_bounds: NSRect) {
        self.cancel_timer();
        let iv = self.ivars();
        iv.label.setStringValue(&NSString::from_str(text));
        iv.label.sizeToFit();
        let label_w = iv.label.frame().size.width.ceil();
        let max_w = (root_bounds.size.width - 240.0).clamp(160.0, 460.0);
        let toast_w = (32.0 + label_w + 14.0).clamp(108.0, max_w);
        iv.width_cell.set(toast_w);
        iv.label.setFrame(NSRect::new(
            NSPoint::new(32.0, 7.0),
            NSSize::new(toast_w - 42.0, 17.0),
        ));
        self.reposition_in_root(root_bounds);
        self.setHidden(false);
        self.setNeedsDisplay(true);

        let target: &AnyObject = self;
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                1.8,
                target,
                sel!(onToastTimerFired:),
                None,
                false,
            )
        };
        *iv.hide_timer.borrow_mut() = Some(timer);
    }

    pub fn reposition_in_root(&self, root_bounds: NSRect) {
        let toast_w = self.ivars().width_cell.get();
        let toast_h = 30.0;
        let x = (root_bounds.size.width - toast_w - 18.0).max(12.0);
        let y = (root_bounds.size.height - toast_h - 12.0).max(TOP_BAR_HEIGHT + 8.0);
        self.setFrame(NSRect::new(
            NSPoint::new(x, y),
            NSSize::new(toast_w, toast_h),
        ));
    }

    pub fn apply_theme(&self, palette: ThemePalette) {
        *self.ivars().palette.borrow_mut() = palette;
        self.ivars()
            .label
            .setTextColor(Some(&ns_color(palette.fg, 1.0)));
        self.setNeedsDisplay(true);
    }

    pub fn cancel_timer(&self) {
        if let Some(t) = self.ivars().hide_timer.borrow_mut().take() {
            t.invalidate();
        }
    }

    pub fn visible_text(&self) -> Option<String> {
        if self.isHidden() {
            None
        } else {
            Some(self.ivars().label.stringValue().to_string())
        }
    }
}

// ---------------------------------------------------------------------------
// TopBarView (flipped draggable chrome bar with 1px bottom border)
// ---------------------------------------------------------------------------

struct TopBarIvars {
    palette: RefCell<ThemePalette>,
    drag_anchor_in_window: Cell<Option<NSPoint>>,
    drag_passthrough_view: Cell<Option<*const NSView>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadTopBarView"]
    #[ivars = TopBarIvars]
    struct TopBarView;

    unsafe impl NSObjectProtocol for TopBarView {}

    impl TopBarView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
            if hit.is_null() {
                return std::ptr::null_mut();
            }
            if self
                .ivars()
                .drag_passthrough_view
                .get()
                .is_some_and(|ptr| ptr == hit as *const NSView)
            {
                self as *const Self as *mut NSView
            } else {
                hit
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(window) = self.window() else {
                return;
            };
            if event.clickCount() == 2 {
                self.ivars().drag_anchor_in_window.set(None);
                window.zoom(None);
                return;
            }
            self.ivars()
                .drag_anchor_in_window
                .set(Some(event.locationInWindow()));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let Some(anchor) = self.ivars().drag_anchor_in_window.get() else {
                return;
            };
            let Some(window) = self.window() else {
                return;
            };
            let cur = event.locationInWindow();
            let origin = window.frame().origin;
            window.setFrameOrigin(NSPoint::new(
                origin.x + (cur.x - anchor.x),
                origin.y + (cur.y - anchor.y),
            ));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            self.ivars().drag_anchor_in_window.set(None);
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let p = *self.ivars().palette.borrow();
            let b = self.bounds();
            ns_color(p.bar_bg, 1.0).setFill();
            NSBezierPath::fillRect(b);

            ns_color(p.border, 1.0).setFill();
            NSBezierPath::fillRect(NSRect::new(
                NSPoint::new(0.0, (b.size.height - 1.0).max(0.0)),
                NSSize::new(b.size.width, 1.0),
            ));
        }
    }
);

impl TopBarView {
    fn new(mtm: MainThreadMarker, frame: NSRect, palette: ThemePalette) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(TopBarIvars {
            palette: RefCell::new(palette),
            drag_anchor_in_window: Cell::new(None),
            drag_passthrough_view: Cell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn set_drag_passthrough_view(&self, view: &NSView) {
        self.ivars()
            .drag_passthrough_view
            .set(Some(view as *const NSView));
    }

    fn apply_theme(&self, palette: ThemePalette) {
        *self.ivars().palette.borrow_mut() = palette;
        self.setNeedsDisplay(true);
    }
}

// ---------------------------------------------------------------------------
// FlippedRootView (main window contentView)
// ---------------------------------------------------------------------------

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadRootView"]
    struct FlippedRootView;

    unsafe impl NSObjectProtocol for FlippedRootView {}

    impl FlippedRootView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl FlippedRootView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

// ---------------------------------------------------------------------------
// MainWindowChrome (owns titlebarless invariant, top bar, pills & toast)
// ---------------------------------------------------------------------------

pub struct MainWindowChrome {
    window: Retained<NSWindow>,
    root_view: Retained<FlippedRootView>,
    top_bar: Retained<TopBarView>,
    search_icon: Retained<PixelSpriteView>,
    search_field: Retained<NSSearchField>,
    count_label: Retained<NSTextField>,
    settings_btn: Retained<PixelPillButton>,
    new_card_btn: Retained<PixelPillButton>,
    recycle_bin_btn: Retained<PixelPillButton>,
    status_toast: Retained<StatusToastView>,
    feed_scroll_view: RefCell<Option<Retained<NSView>>>,
}

impl MainWindowChrome {
    pub fn new(
        mtm: MainThreadMarker,
        window: Retained<NSWindow>,
        content_rect: NSRect,
        palette: ThemePalette,
    ) -> Self {
        let root_view = FlippedRootView::new(mtm, content_rect);
        window.setContentView(Some(&root_view));
        configure_titlebarless_main_window(&window);

        let root_size = root_view.bounds().size;
        let init_w = root_size.width.max(MIN_WINDOW_W);

        let top_bar = TopBarView::new(
            mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(init_w, TOP_BAR_HEIGHT)),
            palette,
        );
        let search_icon = PixelSpriteView::new(mtm, PixelIcon::Search);
        let search_field = NSSearchField::initWithFrame(
            mtm.alloc(),
            NSRect::new(NSPoint::new(38.0, 9.0), NSSize::new(380.0, 26.0)),
        );
        search_field.setPlaceholderString(Some(&NSString::from_str("搜索全部卡片... (⌘F)")));
        search_field.setSendsSearchStringImmediately(true);

        let count_label = make_static_label(
            mtm,
            "共 0 张",
            &default_regular_font(12.0),
            &ns_color(palette.fg_muted, 1.0),
        );
        count_label.setAlignment(NSTextAlignment::Right);

        let settings_btn = PixelPillButton::new(mtm, SETTINGS_PILL_CONFIG, palette);
        top_bar.addSubview(&search_icon);
        top_bar.addSubview(&search_field);
        top_bar.addSubview(&count_label);
        top_bar.addSubview(&settings_btn);
        top_bar.set_drag_passthrough_view(&count_label);

        let new_card_btn = PixelPillButton::new(mtm, NEW_CARD_PILL_CONFIG, palette);
        let recycle_bin_btn = PixelPillButton::new(mtm, RECYCLE_BIN_PILL_CONFIG, palette);
        let status_toast = StatusToastView::new(mtm, palette);

        root_view.addSubview(&top_bar);
        root_view.addSubview(&new_card_btn);
        root_view.addSubview(&recycle_bin_btn);
        root_view.addSubview(&status_toast);

        let chrome = Self {
            window,
            root_view,
            top_bar,
            search_icon,
            search_field,
            count_label,
            settings_btn,
            new_card_btn,
            recycle_bin_btn,
            status_toast,
            feed_scroll_view: RefCell::new(None),
        };
        chrome.layout();
        chrome
    }

    pub fn attach_feed_view(&self, scroll_view: &NSView) {
        self.root_view.addSubview_positioned_relativeTo(
            scroll_view,
            NSWindowOrderingMode::Below,
            Some(&self.new_card_btn),
        );
        *self.feed_scroll_view.borrow_mut() = Some(Retained::from(scroll_view));
        self.layout();
    }

    pub fn layout(&self) {
        hide_system_titlebar_views(&self.window);
        let bounds = self.root_view.bounds();
        let w = bounds.size.width.max(MIN_WINDOW_W);
        let h = bounds.size.height.max(120.0);

        self.top_bar.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(w, TOP_BAR_HEIGHT),
        ));

        let pad_x = 14.0;
        let settings_btn_w = self.settings_btn.preferred_width();
        let count_w = 96.0;
        let settings_x = w - pad_x - settings_btn_w;
        let count_x = settings_x - 12.0 - count_w;

        let search_icon_x = pad_x;
        let search_field_x = search_icon_x + 24.0;
        let search_field_w = (count_x - 12.0 - search_field_x).max(120.0);

        self.search_icon.setFrame(NSRect::new(
            NSPoint::new(search_icon_x, 12.0),
            NSSize::new(20.0, 20.0),
        ));
        self.search_field.setFrame(NSRect::new(
            NSPoint::new(search_field_x, 9.0),
            NSSize::new(search_field_w, 26.0),
        ));
        self.count_label.setFrame(NSRect::new(
            NSPoint::new(count_x, 14.0),
            NSSize::new(count_w, 17.0),
        ));
        self.settings_btn.setFrame(NSRect::new(
            NSPoint::new(settings_x, 8.0),
            NSSize::new(settings_btn_w, PillStyle::TopBar.spec().height),
        ));

        if let Some(sv) = self.feed_scroll_view.borrow().as_ref() {
            sv.setFrame(NSRect::new(
                NSPoint::new(0.0, TOP_BAR_HEIGHT),
                NSSize::new(w, (h - TOP_BAR_HEIGHT).max(60.0)),
            ));
        }
        self.layout_floating(bounds);
    }

    fn layout_floating(&self, bounds: NSRect) {
        let btn_h = PillStyle::Floating.spec().height;
        let bottom_y = (bounds.size.height - btn_h - 12.0).max(TOP_BAR_HEIGHT + 8.0);
        let new_w = self.new_card_btn.preferred_width();
        let new_x = 16.0;
        self.new_card_btn.setFrame(NSRect::new(
            NSPoint::new(new_x, bottom_y),
            NSSize::new(new_w, btn_h),
        ));
        let bin_w = self.recycle_bin_btn.preferred_width();
        let bin_x = new_x + new_w + 8.0;
        self.recycle_bin_btn.setFrame(NSRect::new(
            NSPoint::new(bin_x, bottom_y),
            NSSize::new(bin_w, btn_h),
        ));
        self.status_toast.reposition_in_root(bounds);
    }

    pub fn apply_theme(&self, palette: ThemePalette) {
        hide_system_titlebar_views(&self.window);
        self.top_bar.apply_theme(palette);
        self.count_label
            .setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
        self.settings_btn.apply_theme(palette);
        self.new_card_btn.apply_theme(palette);
        self.recycle_bin_btn.apply_theme(palette);
        self.status_toast.apply_theme(palette);
    }

    pub fn apply_chrome_state(&self, state: ChromeState) {
        let (count_text, placeholder, is_bin) = match state.mode {
            FeedMode::Normal => (
                format!("共 {} 张", state.visible_count),
                "搜索全部卡片... (⌘F)",
                false,
            ),
            FeedMode::RecycleBin => (
                format!("回收箱 {} 张", state.visible_count),
                "搜索已删除卡片... (⌘F)",
                true,
            ),
        };
        self.count_label
            .setStringValue(&NSString::from_str(&count_text));
        self.search_field
            .setPlaceholderString(Some(&NSString::from_str(placeholder)));
        self.recycle_bin_btn.set_active(is_bin);
        self.layout_floating(self.root_view.bounds());
        if state.clear_search {
            self.search_field.setStringValue(&NSString::from_str(""));
        }
    }

    pub fn show_toast(&self, text: &str) {
        self.status_toast.show(text, self.root_view.bounds());
    }

    pub fn cancel_timers(&self) {
        self.status_toast.cancel_timer();
    }

    pub fn search_field(&self) -> &NSSearchField {
        &self.search_field
    }

    pub fn set_on_settings_click(&self, cb: Rc<dyn Fn()>) {
        self.settings_btn.set_on_click(cb);
    }

    pub fn set_on_new_card_click(&self, cb: Rc<dyn Fn()>) {
        self.new_card_btn.set_on_click(cb);
    }

    pub fn set_on_recycle_bin_click(&self, cb: Rc<dyn Fn()>) {
        self.recycle_bin_btn.set_on_click(cb);
    }
}
