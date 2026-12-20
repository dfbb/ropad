use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSBezierPath, NSButton, NSCompositingOperation, NSControl, NSControlTextEditingDelegate,
    NSCursor, NSEvent, NSEventModifierFlags, NSGraphicsContext, NSImage, NSImageInterpolation,
    NSMenu, NSMenuItem, NSPopUpButton, NSSearchField, NSSearchFieldDelegate, NSTextAlignment,
    NSTextField, NSTextFieldDelegate, NSTextView, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString, NSTimer,
};

use crate::core::backup::BackupWorker;
use crate::core::db::RopadDb;
use crate::core::fonts::{
    DEFAULT_FONT_SIZE, EMBEDDED_FONT_DISPLAY_LABEL, FONT_SIZE_STEP, MAX_FONT_SIZE, MIN_FONT_SIZE,
    clamp_font_size, parse_saved_font_family,
};
use crate::core::icons::PixelIcon;
use crate::core::theme::{ThemePalette, resolve_theme, theme_names};
use crate::macos::feed_view::FeedController;
use crate::macos::style::{
    build_app_icon_ns_image, build_pixel_ns_image, default_bold_font, default_regular_font,
    ensure_embedded_fonts_registered, list_local_font_families, ns_color,
};

const TOP_BAR_HEIGHT: f64 = 44.0;
const INITIAL_WINDOW_W: f64 = 760.0;
const INITIAL_WINDOW_H: f64 = 820.0;
const MIN_WINDOW_W: f64 = 420.0;
const MIN_WINDOW_H: f64 = 480.0;
const SETTINGS_WINDOW_W: f64 = 368.0;
const SETTINGS_WINDOW_H: f64 = 196.0;

// ---------------------------------------------------------------------------
// PixelSpriteView (static 16x16 nearest-neighbor full-color JRPG pixel sprite)
// ---------------------------------------------------------------------------

struct PixelSpriteIvars {
    image: Retained<NSImage>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadPixelSpriteView"]
    #[ivars = PixelSpriteIvars]
    struct PixelSpriteView;

    unsafe impl NSObjectProtocol for PixelSpriteView {}

    impl PixelSpriteView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let img = &self.ivars().image;
            let b = self.bounds();
            let x = ((b.size.width - 16.0) * 0.5).floor();
            let y = ((b.size.height - 16.0) * 0.5).floor();
            let dst = NSRect::new(NSPoint::new(x, y), NSSize::new(16.0, 16.0));
            let src = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(16.0, 16.0));
            if let Some(ctx) = NSGraphicsContext::currentContext() {
                let prev = ctx.imageInterpolation();
                ctx.setImageInterpolation(NSImageInterpolation::None);
                unsafe {
                    img.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                        dst,
                        src,
                        NSCompositingOperation::SourceOver,
                        1.0,
                        true,
                        None,
                    );
                }
                ctx.setImageInterpolation(prev);
            }
        }
    }
);

impl PixelSpriteView {
    fn new(mtm: MainThreadMarker, icon: PixelIcon) -> Retained<Self> {
        let img = build_pixel_ns_image(icon, false);
        let this = mtm.alloc::<Self>().set_ivars(PixelSpriteIvars { image: img });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(20.0, 20.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

// ---------------------------------------------------------------------------
// SettingsEntryButton (top-right clickable JRPG gear + "配置" pill button)
// ---------------------------------------------------------------------------

struct SettingsEntryState {
    palette: ThemePalette,
    hovered: bool,
    tracking_area: Option<Retained<NSTrackingArea>>,
    on_click: Option<Rc<dyn Fn()>>,
}

struct SettingsEntryIvars {
    normal_img: Retained<NSImage>,
    hover_img: Retained<NSImage>,
    label: Retained<NSTextField>,
    state: RefCell<SettingsEntryState>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadSettingsEntryButton"]
    #[ivars = SettingsEntryIvars]
    struct SettingsEntryButton;

    unsafe impl NSObjectProtocol for SettingsEntryButton {}

    impl SettingsEntryButton {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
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
            self.ivars().state.borrow_mut().hovered = false;
            NSCursor::arrowCursor().set();
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let loc = self.convertPoint_fromView(event.locationInWindow(), None);
            let b = self.bounds();
            if loc.x >= 0.0 && loc.y >= 0.0 && loc.x <= b.size.width && loc.y <= b.size.height {
                let cb = self.ivars().state.borrow().on_click.clone();
                if let Some(cb) = cb {
                    cb();
                }
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let iv = self.ivars();
            let st = iv.state.borrow();
            let b = self.bounds();

            let bg = if st.hovered {
                st.palette.hover_bg
            } else {
                st.palette.card_bg
            };
            let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, 6.0, 6.0);
            ns_color(bg, 1.0).setFill();
            pill.fill();

            let stroke_rect = NSRect::new(
                NSPoint::new(0.5, 0.5),
                NSSize::new((b.size.width - 1.0).max(1.0), (b.size.height - 1.0).max(1.0)),
            );
            let stroke =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(stroke_rect, 6.0, 6.0);
            stroke.setLineWidth(1.0);
            if st.hovered {
                ns_color(st.palette.accent, 0.75).setStroke();
            } else {
                ns_color(st.palette.border, 1.0).setStroke();
            }
            stroke.stroke();

            let img = if st.hovered {
                &iv.hover_img
            } else {
                &iv.normal_img
            };
            let dst = NSRect::new(NSPoint::new(9.0, 6.0), NSSize::new(16.0, 16.0));
            let src = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(16.0, 16.0));
            if let Some(ctx) = NSGraphicsContext::currentContext() {
                let prev = ctx.imageInterpolation();
                ctx.setImageInterpolation(NSImageInterpolation::None);
                unsafe {
                    img.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                        dst,
                        src,
                        NSCompositingOperation::SourceOver,
                        1.0,
                        true,
                        None,
                    );
                }
                ctx.setImageInterpolation(prev);
            }
        }
    }
);

impl SettingsEntryButton {
    fn new(mtm: MainThreadMarker, palette: ThemePalette) -> Retained<Self> {
        let label = NSTextField::labelWithString(&NSString::from_str("配置"), mtm);
        label.setFont(Some(&default_bold_font(12.0)));
        label.setTextColor(Some(&ns_color(palette.fg, 1.0)));
        label.setDrawsBackground(false);
        label.setBezeled(false);
        label.setEditable(false);
        label.setSelectable(false);
        label.setFrame(NSRect::new(NSPoint::new(29.0, 6.0), NSSize::new(36.0, 16.0)));

        let this = mtm.alloc::<Self>().set_ivars(SettingsEntryIvars {
            normal_img: build_pixel_ns_image(PixelIcon::Settings, false),
            hover_img: build_pixel_ns_image(PixelIcon::Settings, true),
            label: label.clone(),
            state: RefCell::new(SettingsEntryState {
                palette,
                hovered: false,
                tracking_area: None,
                on_click: None,
            }),
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(70.0, 28.0));
        let btn: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        btn.addSubview(&label);
        btn
    }

    fn set_on_click(&self, cb: Rc<dyn Fn()>) {
        self.ivars().state.borrow_mut().on_click = Some(cb);
    }

    fn apply_theme(&self, palette: ThemePalette) {
        self.ivars().state.borrow_mut().palette = palette;
        self.ivars()
            .label
            .setTextColor(Some(&ns_color(palette.fg, 1.0)));
        self.setNeedsDisplay(true);
    }
}

// ---------------------------------------------------------------------------
// CopyTipToastView (bottom-right floating JRPG toast showing copied char count)
// ---------------------------------------------------------------------------

pub struct CopyTipToastIvars {
    palette: RefCell<ThemePalette>,
    icon_img: Retained<NSImage>,
    label: Retained<NSTextField>,
    hide_timer: RefCell<Option<Retained<NSTimer>>>,
    width_cell: Cell<f64>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadCopyTipToastView"]
    #[ivars = CopyTipToastIvars]
    pub struct CopyTipToastView;

    unsafe impl NSObjectProtocol for CopyTipToastView {}

    impl CopyTipToastView {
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

            let dst = NSRect::new(NSPoint::new(10.0, 7.0), NSSize::new(16.0, 16.0));
            let src = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(16.0, 16.0));
            if let Some(ctx) = NSGraphicsContext::currentContext() {
                let prev = ctx.imageInterpolation();
                ctx.setImageInterpolation(NSImageInterpolation::None);
                unsafe {
                    iv.icon_img
                        .drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                            dst,
                            src,
                            NSCompositingOperation::SourceOver,
                            1.0,
                            true,
                            None,
                        );
                }
                ctx.setImageInterpolation(prev);
            }
        }

        #[unsafe(method(onToastTimerFired:))]
        fn on_toast_timer_fired(&self, _timer: &NSTimer) {
            self.ivars().hide_timer.borrow_mut().take();
            self.setHidden(true);
        }
    }
);

impl CopyTipToastView {
    pub fn new(mtm: MainThreadMarker, palette: ThemePalette) -> Retained<Self> {
        let label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        label.setFont(Some(&default_bold_font(12.0)));
        label.setTextColor(Some(&ns_color(palette.fg, 1.0)));
        label.setDrawsBackground(false);
        label.setBezeled(false);
        label.setEditable(false);
        label.setSelectable(false);

        let this = mtm.alloc::<Self>().set_ivars(CopyTipToastIvars {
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

    pub fn show_tip(&self, text: &str, root_bounds: NSRect) {
        self.cancel_timer();
        let iv = self.ivars();
        iv.label.setStringValue(&NSString::from_str(text));
        iv.label.sizeToFit();
        let label_w = iv.label.frame().size.width.ceil();
        let max_w = (root_bounds.size.width - 36.0).clamp(280.0, 460.0);
        let toast_w = (32.0 + label_w + 14.0).clamp(148.0, max_w);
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

    pub fn visible_tip_text(&self) -> Option<String> {
        if self.isHidden() {
            None
        } else {
            Some(self.ivars().label.stringValue().to_string())
        }
    }
}

// ---------------------------------------------------------------------------
// SettingsPanelView (themed card surface for the Settings dialog)
// ---------------------------------------------------------------------------

struct SettingsPanelIvars {
    palette: RefCell<ThemePalette>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadSettingsPanelView"]
    #[ivars = SettingsPanelIvars]
    struct SettingsPanelView;

    unsafe impl NSObjectProtocol for SettingsPanelView {}

    impl SettingsPanelView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            if let Some(win) = self.window() {
                win.orderOut(None);
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let p = *self.ivars().palette.borrow();
            let b = self.bounds();
            ns_color(p.window_bg, 1.0).setFill();
            NSBezierPath::fillRect(b);

            let card_rect = NSRect::new(
                NSPoint::new(12.0, 12.0),
                NSSize::new((b.size.width - 24.0).max(40.0), (b.size.height - 24.0).max(40.0)),
            );
            let card_path =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(card_rect, 8.0, 8.0);
            ns_color(p.card_bg, 1.0).setFill();
            card_path.fill();

            let stroke_rect = NSRect::new(
                NSPoint::new(12.5, 12.5),
                NSSize::new((b.size.width - 25.0).max(39.0), (b.size.height - 25.0).max(39.0)),
            );
            let stroke_path =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(stroke_rect, 8.0, 8.0);
            stroke_path.setLineWidth(1.0);
            ns_color(p.border, 1.0).setStroke();
            stroke_path.stroke();
        }
    }
);

impl SettingsPanelView {
    fn new(mtm: MainThreadMarker, frame: NSRect, palette: ThemePalette) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(SettingsPanelIvars {
            palette: RefCell::new(palette),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn apply_theme(&self, palette: ThemePalette) {
        *self.ivars().palette.borrow_mut() = palette;
        self.setNeedsDisplay(true);
    }
}

// ---------------------------------------------------------------------------
// TopBarView (flipped chrome bar with 1px bottom border)
// ---------------------------------------------------------------------------

struct TopBarIvars {
    palette: RefCell<ThemePalette>,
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
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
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
// SearchFieldDelegate
// ---------------------------------------------------------------------------

struct SearchDelegateIvars {
    feed: Rc<FeedController>,
    search_field: Retained<NSSearchField>,
    window: Retained<NSWindow>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadSearchFieldDelegate"]
    #[ivars = SearchDelegateIvars]
    struct SearchFieldDelegate;

    unsafe impl NSObjectProtocol for SearchFieldDelegate {}

    unsafe impl NSControlTextEditingDelegate for SearchFieldDelegate {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, _obj: &NSNotification) {
            let query = self.ivars().search_field.stringValue().to_string();
            self.ivars().feed.apply_search_query(query);
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        unsafe fn control_text_view_do_command_by_selector(
            &self,
            _control: &NSControl,
            _text_view: &NSTextView,
            command_selector: Sel,
        ) -> bool {
            if command_selector == sel!(cancelOperation:) {
                let iv = self.ivars();
                iv.search_field.setStringValue(&NSString::from_str(""));
                iv.feed.apply_search_query(String::new());
                let _ = iv
                    .window
                    .makeFirstResponder(Some(iv.feed.document_view()));
                true
            } else {
                false
            }
        }
    }

    unsafe impl NSTextFieldDelegate for SearchFieldDelegate {}

    unsafe impl NSSearchFieldDelegate for SearchFieldDelegate {}
);

impl SearchFieldDelegate {
    fn new(
        mtm: MainThreadMarker,
        feed: Rc<FeedController>,
        search_field: Retained<NSSearchField>,
        window: Retained<NSWindow>,
    ) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(SearchDelegateIvars {
            feed,
            search_field,
            window,
        });
        unsafe { msg_send![super(this), init] }
    }
}

// ---------------------------------------------------------------------------
// SettingsControls (owned by WindowDelegate)
// ---------------------------------------------------------------------------

struct SettingsControls {
    window: Retained<NSWindow>,
    panel_view: Retained<SettingsPanelView>,
    header_title: Retained<NSTextField>,
    theme_label: Retained<NSTextField>,
    theme_popup: Retained<NSPopUpButton>,
    size_label: Retained<NSTextField>,
    size_minus_btn: Retained<NSButton>,
    size_value_label: Retained<NSTextField>,
    size_plus_btn: Retained<NSButton>,
    size_reset_btn: Retained<NSButton>,
    font_label: Retained<NSTextField>,
    font_popup: Retained<NSPopUpButton>,
}

impl SettingsControls {
    fn apply_theme(&self, palette: &ThemePalette) {
        apply_window_appearance(&self.window, palette);
        self.panel_view.apply_theme(*palette);
        self.header_title
            .setTextColor(Some(&ns_color(palette.fg, 1.0)));
        for muted in [&self.theme_label, &self.size_label, &self.font_label] {
            muted.setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
        }
        self.size_value_label
            .setTextColor(Some(&ns_color(palette.accent, 1.0)));
    }

    fn sync_font_size(&self, size: f64) {
        let clamped = clamp_font_size(size);
        self.size_value_label
            .setStringValue(&NSString::from_str(&format!("{} pt", clamped as u32)));
        self.size_minus_btn.setEnabled(clamped > MIN_FONT_SIZE);
        self.size_plus_btn.setEnabled(clamped < MAX_FONT_SIZE);
        self.size_reset_btn
            .setEnabled((clamped - DEFAULT_FONT_SIZE).abs() >= 0.5);
    }

    fn refresh_font_popup(&self, mtm: MainThreadMarker, current_family: &str) {
        self.font_popup.removeAllItems();
        let Some(menu) = self.font_popup.menu() else {
            return;
        };

        let default_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(EMBEDDED_FONT_DISPLAY_LABEL),
                None,
                &NSString::from_str(""),
            )
        };
        menu.addItem(&default_item);

        let local_families = list_local_font_families(mtm);
        if !local_families.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            for fam in &local_families {
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        mtm.alloc(),
                        &NSString::from_str(fam),
                        None,
                        &NSString::from_str(""),
                    )
                };
                menu.addItem(&item);
            }
        }

        let wanted = parse_saved_font_family(Some(current_family));
        let mut selected_index: isize = 0;
        if !wanted.is_empty() {
            let count = self.font_popup.numberOfItems();
            for idx in 2..count {
                if self
                    .font_popup
                    .itemTitleAtIndex(idx)
                    .to_string()
                    .eq_ignore_ascii_case(&wanted)
                {
                    selected_index = idx;
                    break;
                }
            }
        }
        self.font_popup.selectItemAtIndex(selected_index);
        self.font_popup.synchronizeTitleAndSelectedItem();
    }
}

// ---------------------------------------------------------------------------
// WindowDelegate (handles Cmd+S, Cmd+F, Cmd+,, Settings dialog & resize)
// ---------------------------------------------------------------------------

struct WindowDelegateIvars {
    feed: Rc<FeedController>,
    window: Retained<NSWindow>,
    root_view: Retained<FlippedRootView>,
    top_bar: Retained<TopBarView>,
    search_icon: Retained<PixelSpriteView>,
    search_field: Retained<NSSearchField>,
    count_label: Retained<NSTextField>,
    settings_btn: Retained<SettingsEntryButton>,
    copy_toast: Retained<CopyTipToastView>,
    settings: SettingsControls,
    system_is_dark: bool,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadWindowDelegate"]
    #[ivars = WindowDelegateIvars]
    struct RopadWindowDelegate;

    unsafe impl NSObjectProtocol for RopadWindowDelegate {}

    unsafe impl NSWindowDelegate for RopadWindowDelegate {
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            self.layout_subviews();
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            let iv = self.ivars();
            iv.copy_toast.cancel_timer();
            iv.settings.window.close();
            iv.feed.shutdown();
        }
    }

    impl RopadWindowDelegate {
        #[unsafe(method(paste:))]
        fn paste_fallback(&self, _sender: Option<&AnyObject>) {
            self.ivars().feed.paste_new_card_from_clipboard();
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation_fallback(&self, _sender: Option<&AnyObject>) {
            self.ivars().feed.collapse_active_card(true);
        }

        #[unsafe(method(ropadSaveVersion:))]
        fn ropad_save_version(&self, _sender: Option<&AnyObject>) {
            self.ivars().feed.save_active_edit_version();
        }

        #[unsafe(method(ropadFocusSearch:))]
        fn ropad_focus_search(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let _ = iv.window.makeFirstResponder(Some(&iv.search_field));
        }

        #[unsafe(method(ropadOpenSettings:))]
        fn ropad_open_settings(&self, _sender: Option<&AnyObject>) {
            self.toggle_settings_window(false);
        }

        #[unsafe(method(onThemeSelected:))]
        fn on_theme_selected(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let Some(title) = iv.settings.theme_popup.titleOfSelectedItem() else {
                return;
            };
            let name = title.to_string();
            let palette = resolve_theme(Some(&name), iv.system_is_dark);
            iv.feed.set_setting("theme", palette.name);
            apply_window_appearance(&iv.window, &palette);
            iv.top_bar.apply_theme(palette);
            iv.settings_btn.apply_theme(palette);
            iv.copy_toast.apply_theme(palette);
            iv.settings.apply_theme(&palette);
            iv.count_label
                .setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
            iv.feed.apply_theme(palette);
        }

        #[unsafe(method(onFontSmaller:))]
        fn on_font_smaller(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let next = clamp_font_size(iv.feed.font_size() - FONT_SIZE_STEP);
            iv.feed.apply_font_size(next);
            iv.settings.sync_font_size(iv.feed.font_size());
        }

        #[unsafe(method(onFontLarger:))]
        fn on_font_larger(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let next = clamp_font_size(iv.feed.font_size() + FONT_SIZE_STEP);
            iv.feed.apply_font_size(next);
            iv.settings.sync_font_size(iv.feed.font_size());
        }

        #[unsafe(method(onFontReset:))]
        fn on_font_reset(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            iv.feed.apply_font_size(DEFAULT_FONT_SIZE);
            iv.settings.sync_font_size(iv.feed.font_size());
        }

        #[unsafe(method(onFontFamilySelected:))]
        fn on_font_family_selected(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let idx = iv.settings.font_popup.indexOfSelectedItem();
            if idx <= 0 {
                iv.feed.apply_font_family("");
            } else if let Some(title) = iv.settings.font_popup.titleOfSelectedItem() {
                iv.feed.apply_font_family(&title.to_string());
            }
        }
    }
);

impl RopadWindowDelegate {
    #[allow(clippy::too_many_arguments)]
    fn new(
        mtm: MainThreadMarker,
        feed: Rc<FeedController>,
        window: Retained<NSWindow>,
        root_view: Retained<FlippedRootView>,
        top_bar: Retained<TopBarView>,
        search_icon: Retained<PixelSpriteView>,
        search_field: Retained<NSSearchField>,
        count_label: Retained<NSTextField>,
        settings_btn: Retained<SettingsEntryButton>,
        copy_toast: Retained<CopyTipToastView>,
        settings: SettingsControls,
        system_is_dark: bool,
    ) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(WindowDelegateIvars {
            feed,
            window,
            root_view,
            top_bar,
            search_icon,
            search_field,
            count_label,
            settings_btn,
            copy_toast,
            settings,
            system_is_dark,
        });
        unsafe { msg_send![super(this), init] }
    }

    fn toggle_settings_window(&self, toggle_close_if_visible: bool) {
        let iv = self.ivars();
        if iv.settings.window.isVisible() {
            if toggle_close_if_visible {
                iv.settings.window.orderOut(None);
            } else {
                iv.settings.window.makeKeyAndOrderFront(None);
            }
            return;
        }

        iv.settings.sync_font_size(iv.feed.font_size());
        if let Some(mtm) = MainThreadMarker::new() {
            iv.settings.refresh_font_popup(mtm, &iv.feed.font_family());
        }
        let main_frame = iv.window.frame();
        let set_frame = iv.settings.window.frame();
        let target_x = (main_frame.origin.x + main_frame.size.width - set_frame.size.width - 14.0)
            .max(24.0);
        let target_y =
            (main_frame.origin.y + main_frame.size.height - TOP_BAR_HEIGHT - set_frame.size.height - 34.0)
                .max(40.0);
        iv.settings
            .window
            .setFrameOrigin(NSPoint::new(target_x, target_y));
        iv.settings.window.makeKeyAndOrderFront(None);
    }

    fn layout_subviews(&self) {
        let iv = self.ivars();
        let bounds = iv.root_view.bounds();
        let w = bounds.size.width.max(MIN_WINDOW_W);
        let h = bounds.size.height.max(120.0);

        iv.top_bar.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(w, TOP_BAR_HEIGHT),
        ));

        let pad_x = 14.0;
        let settings_btn_w = 70.0;
        let count_w = 96.0;

        let settings_x = w - pad_x - settings_btn_w;
        let count_x = settings_x - 12.0 - count_w;

        let search_icon_x = pad_x;
        let search_field_x = search_icon_x + 24.0;
        let search_field_w = (count_x - 12.0 - search_field_x).max(120.0);

        iv.search_icon.setFrame(NSRect::new(
            NSPoint::new(search_icon_x, 12.0),
            NSSize::new(20.0, 20.0),
        ));
        iv.search_field.setFrame(NSRect::new(
            NSPoint::new(search_field_x, 9.0),
            NSSize::new(search_field_w, 26.0),
        ));
        iv.count_label.setFrame(NSRect::new(
            NSPoint::new(count_x, 14.0),
            NSSize::new(count_w, 17.0),
        ));
        iv.settings_btn.setFrame(NSRect::new(
            NSPoint::new(settings_x, 8.0),
            NSSize::new(settings_btn_w, 28.0),
        ));

        iv.feed.scroll_view().setFrame(NSRect::new(
            NSPoint::new(0.0, TOP_BAR_HEIGHT),
            NSSize::new(w, (h - TOP_BAR_HEIGHT).max(60.0)),
        ));
        iv.copy_toast.reposition_in_root(bounds);
    }
}

// ---------------------------------------------------------------------------
// AppDelegate
// ---------------------------------------------------------------------------

struct AppDelegateIvars {
    feed: Rc<FeedController>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadAppDelegate"]
    #[ivars = AppDelegateIvars]
    struct RopadAppDelegate;

    unsafe impl NSObjectProtocol for RopadAppDelegate {}

    unsafe impl NSApplicationDelegate for RopadAppDelegate {
        #[unsafe(method(applicationWillTerminate:))]
        fn application_will_terminate(&self, _notification: &NSNotification) {
            self.ivars().feed.shutdown();
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn application_should_terminate_after_last_window_closed(
            &self,
            _sender: &NSApplication,
        ) -> bool {
            true
        }
    }
);

impl RopadAppDelegate {
    fn new(mtm: MainThreadMarker, feed: Rc<FeedController>) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(AppDelegateIvars { feed });
        unsafe { msg_send![super(this), init] }
    }
}

// ---------------------------------------------------------------------------
// Responder-Chain Main Menu Builder
// ---------------------------------------------------------------------------

fn add_menu_item(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    title: &str,
    action: Sel,
    key_equiv: &str,
    modifiers: Option<NSEventModifierFlags>,
) {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key_equiv),
        )
    };
    unsafe {
        item.setTarget(None);
    }
    if let Some(mods) = modifiers {
        item.setKeyEquivalentModifierMask(mods);
    }
    menu.addItem(&item);
}

pub fn build_main_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let main_menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("MainMenu"));

    // Application Menu
    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("Ropad"));
    add_menu_item(
        mtm,
        &app_menu,
        "Settings…",
        sel!(ropadOpenSettings:),
        ",",
        Some(NSEventModifierFlags::Command),
    );
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(
        mtm,
        &app_menu,
        "Quit Ropad",
        sel!(terminate:),
        "q",
        Some(NSEventModifierFlags::Command),
    );
    app_item.setSubmenu(Some(&app_menu));
    main_menu.addItem(&app_item);

    // Edit Menu (target = None -> AppKit First Responder chain)
    let edit_item = NSMenuItem::new(mtm);
    let edit_menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("Edit"));
    add_menu_item(
        mtm,
        &edit_menu,
        "Undo",
        sel!(undo:),
        "z",
        Some(NSEventModifierFlags::Command),
    );
    add_menu_item(
        mtm,
        &edit_menu,
        "Redo",
        sel!(redo:),
        "z",
        Some(NSEventModifierFlags::Command | NSEventModifierFlags::Shift),
    );
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(
        mtm,
        &edit_menu,
        "Cut",
        sel!(cut:),
        "x",
        Some(NSEventModifierFlags::Command),
    );
    add_menu_item(
        mtm,
        &edit_menu,
        "Copy",
        sel!(copy:),
        "c",
        Some(NSEventModifierFlags::Command),
    );
    add_menu_item(
        mtm,
        &edit_menu,
        "Paste",
        sel!(paste:),
        "v",
        Some(NSEventModifierFlags::Command),
    );
    add_menu_item(
        mtm,
        &edit_menu,
        "Select All",
        sel!(selectAll:),
        "a",
        Some(NSEventModifierFlags::Command),
    );
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(
        mtm,
        &edit_menu,
        "Save Version",
        sel!(ropadSaveVersion:),
        "s",
        Some(NSEventModifierFlags::Command),
    );
    add_menu_item(
        mtm,
        &edit_menu,
        "Find…",
        sel!(ropadFocusSearch:),
        "f",
        Some(NSEventModifierFlags::Command),
    );
    edit_item.setSubmenu(Some(&edit_menu));
    main_menu.addItem(&edit_item);

    main_menu
}

fn detect_system_dark_mode(app: &NSApplication) -> bool {
    let names = NSArray::from_slice(&[unsafe { NSAppearanceNameDarkAqua }, unsafe {
        NSAppearanceNameAqua
    }]);
    let matched = app
        .effectiveAppearance()
        .bestMatchFromAppearancesWithNames(&names);
    matched
        .map(|n| n.to_string() == unsafe { NSAppearanceNameDarkAqua }.to_string())
        .unwrap_or(true)
}

fn apply_window_appearance(window: &NSWindow, palette: &ThemePalette) {
    let appearance_name = if palette.is_dark {
        unsafe { NSAppearanceNameDarkAqua }
    } else {
        unsafe { NSAppearanceNameAqua }
    };
    if let Some(app_appearance) = NSAppearance::appearanceNamed(appearance_name) {
        window.setAppearance(Some(&app_appearance));
    }
    window.setBackgroundColor(Some(&ns_color(palette.window_bg, 1.0)));
}

fn make_static_label(
    mtm: MainThreadMarker,
    text: &str,
    font_size: f64,
    bold: bool,
    frame: NSRect,
) -> Retained<NSTextField> {
    let lbl = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    let font = if bold {
        default_bold_font(font_size)
    } else {
        default_regular_font(font_size)
    };
    lbl.setFont(Some(&font));
    lbl.setDrawsBackground(false);
    lbl.setBezeled(false);
    lbl.setEditable(false);
    lbl.setSelectable(false);
    lbl.setFrame(frame);
    lbl
}

fn build_settings_controls(
    mtm: MainThreadMarker,
    palette: ThemePalette,
    initial_font_size: f64,
    initial_font_family: &str,
) -> SettingsControls {
    let rect = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(SETTINGS_WINDOW_W, SETTINGS_WINDOW_H),
    );
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
    let settings_win = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            rect,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe {
        settings_win.setReleasedWhenClosed(false);
    }
    settings_win.setTitle(&NSString::from_str("Ropad 配置"));
    apply_window_appearance(&settings_win, &palette);

    let panel_view = SettingsPanelView::new(mtm, rect, palette);

    let gear_sprite = PixelSpriteView::new(mtm, PixelIcon::Settings);
    gear_sprite.setFrame(NSRect::new(
        NSPoint::new(24.0, 22.0),
        NSSize::new(20.0, 20.0),
    ));
    let header_title = make_static_label(
        mtm,
        "偏好配置",
        13.5,
        true,
        NSRect::new(NSPoint::new(48.0, 23.0), NSSize::new(160.0, 19.0)),
    );

    let theme_label = make_static_label(
        mtm,
        "主题",
        12.5,
        false,
        NSRect::new(NSPoint::new(26.0, 62.0), NSSize::new(72.0, 18.0)),
    );
    let theme_popup = NSPopUpButton::initWithFrame_pullsDown(
        mtm.alloc(),
        NSRect::new(NSPoint::new(108.0, 57.0), NSSize::new(234.0, 26.0)),
        false,
    );
    for name in theme_names() {
        theme_popup.addItemWithTitle(&NSString::from_str(name));
    }
    theme_popup.selectItemWithTitle(&NSString::from_str(palette.name));

    let size_label = make_static_label(
        mtm,
        "字体大小",
        12.5,
        false,
        NSRect::new(NSPoint::new(26.0, 104.0), NSSize::new(72.0, 18.0)),
    );
    let size_minus_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("−"),
            None,
            Some(sel!(onFontSmaller:)),
            mtm,
        )
    };
    size_minus_btn.setFrame(NSRect::new(
        NSPoint::new(108.0, 99.0),
        NSSize::new(38.0, 26.0),
    ));

    let size_value_label = make_static_label(
        mtm,
        &format!("{} pt", clamp_font_size(initial_font_size) as u32),
        13.0,
        true,
        NSRect::new(NSPoint::new(150.0, 104.0), NSSize::new(62.0, 18.0)),
    );
    size_value_label.setAlignment(NSTextAlignment::Center);

    let size_plus_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("+"),
            None,
            Some(sel!(onFontLarger:)),
            mtm,
        )
    };
    size_plus_btn.setFrame(NSRect::new(
        NSPoint::new(216.0, 99.0),
        NSSize::new(38.0, 26.0),
    ));

    let size_reset_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("重置"),
            None,
            Some(sel!(onFontReset:)),
            mtm,
        )
    };
    size_reset_btn.setFrame(NSRect::new(
        NSPoint::new(264.0, 99.0),
        NSSize::new(78.0, 26.0),
    ));

    let font_label = make_static_label(
        mtm,
        "字体",
        12.5,
        false,
        NSRect::new(NSPoint::new(26.0, 146.0), NSSize::new(72.0, 18.0)),
    );
    let font_popup = NSPopUpButton::initWithFrame_pullsDown(
        mtm.alloc(),
        NSRect::new(NSPoint::new(108.0, 141.0), NSSize::new(234.0, 26.0)),
        false,
    );

    panel_view.addSubview(&gear_sprite);
    panel_view.addSubview(&header_title);
    panel_view.addSubview(&theme_label);
    panel_view.addSubview(&theme_popup);
    panel_view.addSubview(&size_label);
    panel_view.addSubview(&size_minus_btn);
    panel_view.addSubview(&size_value_label);
    panel_view.addSubview(&size_plus_btn);
    panel_view.addSubview(&size_reset_btn);
    panel_view.addSubview(&font_label);
    panel_view.addSubview(&font_popup);
    settings_win.setContentView(Some(&panel_view));

    let controls = SettingsControls {
        window: settings_win,
        panel_view,
        header_title,
        theme_label,
        theme_popup,
        size_label,
        size_minus_btn,
        size_value_label,
        size_plus_btn,
        size_reset_btn,
        font_label,
        font_popup,
    };
    controls.apply_theme(&palette);
    controls.sync_font_size(initial_font_size);
    controls.refresh_font_popup(mtm, initial_font_family);
    controls
}

pub fn run_app(db_path: PathBuf, backup_path: PathBuf) -> ! {
    let mtm = MainThreadMarker::new().expect("Ropad GUI must start on the macOS main thread");
    ensure_embedded_fonts_registered();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let dock_icon = build_app_icon_ns_image();
    unsafe {
        app.setApplicationIconImage(Some(&dock_icon));
    }

    let system_is_dark = detect_system_dark_mode(&app);
    let db = RopadDb::open(&db_path).expect("failed to open ~/.ropad/ropad.sqlite");
    let saved_theme = db.get_setting("theme").ok().flatten();
    let palette = resolve_theme(saved_theme.as_deref(), system_is_dark);
    let backup_worker = BackupWorker::spawn(db_path, backup_path);

    let main_menu = build_main_menu(mtm);
    app.setMainMenu(Some(&main_menu));

    let content_rect = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(INITIAL_WINDOW_W, INITIAL_WINDOW_H),
    );
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            content_rect,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe {
        window.setReleasedWhenClosed(false);
    }
    window.setTitle(&NSString::from_str("Ropad"));
    window.setMinSize(NSSize::new(MIN_WINDOW_W, MIN_WINDOW_H));
    apply_window_appearance(&window, &palette);

    let root_view = FlippedRootView::new(mtm, content_rect);
    let top_bar = TopBarView::new(
        mtm,
        NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(INITIAL_WINDOW_W, TOP_BAR_HEIGHT),
        ),
        palette,
    );

    let search_icon = PixelSpriteView::new(mtm, PixelIcon::Search);
    let search_field = NSSearchField::initWithFrame(
        mtm.alloc(),
        NSRect::new(NSPoint::new(38.0, 9.0), NSSize::new(380.0, 26.0)),
    );
    search_field.setPlaceholderString(Some(&NSString::from_str("搜索全部卡片... (⌘F)")));
    search_field.setSendsSearchStringImmediately(true);

    let count_label = NSTextField::labelWithString(&NSString::from_str("共 0 张"), mtm);
    count_label.setFont(Some(&default_regular_font(12.0)));
    count_label.setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
    count_label.setAlignment(NSTextAlignment::Right);
    count_label.setDrawsBackground(false);
    count_label.setBezeled(false);
    count_label.setEditable(false);
    count_label.setSelectable(false);

    let settings_btn = SettingsEntryButton::new(mtm, palette);

    top_bar.addSubview(&search_icon);
    top_bar.addSubview(&search_field);
    top_bar.addSubview(&count_label);
    top_bar.addSubview(&settings_btn);

    let feed_frame = NSRect::new(
        NSPoint::new(0.0, TOP_BAR_HEIGHT),
        NSSize::new(INITIAL_WINDOW_W, INITIAL_WINDOW_H - TOP_BAR_HEIGHT),
    );
    let feed = FeedController::new(mtm, db, Some(backup_worker), palette, feed_frame);
    let copy_toast = CopyTipToastView::new(mtm, palette);

    root_view.addSubview(&top_bar);
    root_view.addSubview(feed.scroll_view());
    root_view.addSubview(&copy_toast);
    window.setContentView(Some(&root_view));

    let count_label_cb = count_label.clone();
    let search_field_cb = search_field.clone();
    feed.set_chrome_callback(Box::new(move |count, clear_search| {
        count_label_cb.setStringValue(&NSString::from_str(&format!("共 {count} 张")));
        if clear_search {
            search_field_cb.setStringValue(&NSString::from_str(""));
        }
    }));

    let toast_cb = copy_toast.clone();
    let root_cb = root_view.clone();
    feed.set_copy_tip_callback(Box::new(move |_char_count, tip_text| {
        toast_cb.show_tip(&tip_text, root_cb.bounds());
    }));

    let settings_controls =
        build_settings_controls(mtm, palette, feed.font_size(), &feed.font_family());

    let search_delegate =
        SearchFieldDelegate::new(mtm, Rc::clone(&feed), search_field.clone(), window.clone());
    unsafe {
        search_field.setDelegate(Some(ProtocolObject::from_ref(&*search_delegate)));
    }

    let window_delegate = RopadWindowDelegate::new(
        mtm,
        Rc::clone(&feed),
        window.clone(),
        root_view.clone(),
        top_bar.clone(),
        search_icon.clone(),
        search_field.clone(),
        count_label.clone(),
        settings_btn.clone(),
        copy_toast.clone(),
        settings_controls,
        system_is_dark,
    );
    let win_del_obj: &AnyObject = &window_delegate;
    unsafe {
        let iv = window_delegate.ivars();
        iv.settings.theme_popup.setTarget(Some(win_del_obj));
        iv.settings
            .theme_popup
            .setAction(Some(sel!(onThemeSelected:)));
        iv.settings.font_popup.setTarget(Some(win_del_obj));
        iv.settings
            .font_popup
            .setAction(Some(sel!(onFontFamilySelected:)));
        iv.settings.size_minus_btn.setTarget(Some(win_del_obj));
        iv.settings.size_plus_btn.setTarget(Some(win_del_obj));
        iv.settings.size_reset_btn.setTarget(Some(win_del_obj));
    }
    let win_del_for_btn = window_delegate.clone();
    settings_btn.set_on_click(Rc::new(move || {
        win_del_for_btn.toggle_settings_window(true);
    }));

    window.setDelegate(Some(ProtocolObject::from_ref(&*window_delegate)));
    window_delegate.layout_subviews();

    let app_delegate = RopadAppDelegate::new(mtm, Rc::clone(&feed));
    app.setDelegate(Some(ProtocolObject::from_ref(&*app_delegate)));

    feed.reload_from_db(true);
    window.center();
    window.makeKeyAndOrderFront(None);
    let _ = window.makeFirstResponder(Some(feed.document_view()));

    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);

    app.run();
    drop((app_delegate, window_delegate, search_delegate));
    std::process::exit(0);
}
