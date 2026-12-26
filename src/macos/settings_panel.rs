use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSButton, NSMenuItem, NSPopUpButton, NSTextAlignment,
    NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use crate::core::fonts::{
    DEFAULT_FONT_SIZE, EMBEDDED_FONT_DISPLAY_LABEL, FONT_SIZE_STEP, MAX_FONT_SIZE, MIN_FONT_SIZE,
    clamp_font_size, parse_saved_font_family,
};
use crate::core::icons::PixelIcon;
use crate::core::preferences::Preferences;
use crate::core::theme::{ThemePalette, resolve_theme, theme_names};
use crate::core::window_frame::{WindowRect, clamp_window_frame_to_screens};
use crate::macos::app::collect_screen_visible_frames;
use crate::macos::chrome::{PixelSpriteView, TOP_BAR_HEIGHT};
use crate::macos::style::{
    apply_window_appearance, default_bold_font, default_regular_font, list_local_font_families,
    make_static_label as make_base_static_label, ns_color,
};

const SETTINGS_WINDOW_W: f64 = 368.0;
const SETTINGS_WINDOW_H: f64 = 196.0;

#[derive(Clone, Debug)]
pub enum SettingsChange {
    Theme(ThemePalette),
    FontSize(f64),
    FontFamily(String),
}

// ---------------------------------------------------------------------------
// SettingsPanelView (themed card surface for the Settings dialog)
// ---------------------------------------------------------------------------

struct SettingsPanelViewIvars {
    palette: RefCell<ThemePalette>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadSettingsPanelView"]
    #[ivars = SettingsPanelViewIvars]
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
        let this = mtm.alloc::<Self>().set_ivars(SettingsPanelViewIvars {
            palette: RefCell::new(palette),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn apply_theme(&self, palette: ThemePalette) {
        *self.ivars().palette.borrow_mut() = palette;
        self.setNeedsDisplay(true);
    }
}

fn make_static_label(
    mtm: MainThreadMarker,
    text: &str,
    font_size: f64,
    bold: bool,
    frame: NSRect,
) -> Retained<NSTextField> {
    let font = if bold {
        default_bold_font(font_size)
    } else {
        default_regular_font(font_size)
    };
    let lbl = make_base_static_label(mtm, text, &font, &objc2_app_kit::NSColor::labelColor());
    lbl.setFrame(frame);
    lbl
}

// ---------------------------------------------------------------------------
// SettingsPanel (owns settings window, 11 private controls & target/actions)
// ---------------------------------------------------------------------------

pub struct SettingsPanelIvars {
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
    preferences: Rc<Preferences>,
    system_is_dark: bool,
    current_font_size: Cell<f64>,
    on_change: Rc<dyn Fn(SettingsChange)>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadSettingsPanel"]
    #[ivars = SettingsPanelIvars]
    pub struct SettingsPanel;

    unsafe impl NSObjectProtocol for SettingsPanel {}

    impl SettingsPanel {
        #[unsafe(method(onThemeSelected:))]
        fn on_theme_selected(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let Some(title) = iv.theme_popup.titleOfSelectedItem() else {
                return;
            };
            let name = title.to_string();
            let palette = resolve_theme(Some(&name), iv.system_is_dark);
            iv.preferences.save_theme(&palette);
            self.apply_theme(palette);
            (iv.on_change)(SettingsChange::Theme(palette));
        }

        #[unsafe(method(onFontSmaller:))]
        fn on_font_smaller(&self, _sender: Option<&AnyObject>) {
            self.update_font_size(self.ivars().current_font_size.get() - FONT_SIZE_STEP);
        }

        #[unsafe(method(onFontLarger:))]
        fn on_font_larger(&self, _sender: Option<&AnyObject>) {
            self.update_font_size(self.ivars().current_font_size.get() + FONT_SIZE_STEP);
        }

        #[unsafe(method(onFontReset:))]
        fn on_font_reset(&self, _sender: Option<&AnyObject>) {
            self.update_font_size(DEFAULT_FONT_SIZE);
        }

        #[unsafe(method(onFontFamilySelected:))]
        fn on_font_family_selected(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let idx = iv.font_popup.indexOfSelectedItem();
            let requested = if idx <= 0 {
                String::new()
            } else {
                iv.font_popup
                    .titleOfSelectedItem()
                    .map(|t| t.to_string())
                    .unwrap_or_default()
            };
            let normalized = iv.preferences.save_font_family(&requested);
            (iv.on_change)(SettingsChange::FontFamily(normalized));
        }
    }
);

impl SettingsPanel {
    pub fn new(
        mtm: MainThreadMarker,
        preferences: Rc<Preferences>,
        palette: ThemePalette,
        system_is_dark: bool,
        on_change: Rc<dyn Fn(SettingsChange)>,
    ) -> Retained<Self> {
        let loaded = preferences.load(system_is_dark);
        let initial_font_size = loaded.font_size;
        let initial_font_family = loaded.font_family;

        let rect = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(SETTINGS_WINDOW_W, SETTINGS_WINDOW_H),
        );
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                rect,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe {
            window.setReleasedWhenClosed(false);
        }
        window.setTitle(&NSString::from_str("Ropad 配置"));
        apply_window_appearance(&window, &palette);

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
        window.setContentView(Some(&panel_view));

        let this = mtm.alloc::<Self>().set_ivars(SettingsPanelIvars {
            window,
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
            preferences,
            system_is_dark,
            current_font_size: Cell::new(initial_font_size),
            on_change,
        });
        let panel: Retained<Self> = unsafe { msg_send![super(this), init] };

        let target: &AnyObject = &panel;
        unsafe {
            let iv = panel.ivars();
            iv.theme_popup.setTarget(Some(target));
            iv.theme_popup.setAction(Some(sel!(onThemeSelected:)));
            iv.font_popup.setTarget(Some(target));
            iv.font_popup.setAction(Some(sel!(onFontFamilySelected:)));
            iv.size_minus_btn.setTarget(Some(target));
            iv.size_plus_btn.setTarget(Some(target));
            iv.size_reset_btn.setTarget(Some(target));
        }

        panel.apply_theme(palette);
        panel.sync_font_size(initial_font_size);
        panel.refresh_font_popup(mtm, &initial_font_family);
        panel
    }

    pub fn open(&self, parent: &NSWindow) {
        let iv = self.ivars();
        if iv.window.isVisible() {
            iv.window.makeKeyAndOrderFront(None);
            return;
        }

        let loaded = iv.preferences.load(iv.system_is_dark);
        self.sync_font_size(loaded.font_size);
        if let Some(mtm) = MainThreadMarker::new() {
            self.refresh_font_popup(mtm, &loaded.font_family);
        }

        let main_frame = parent.frame();
        let set_frame = iv.window.frame();
        let raw_target = WindowRect::new(
            main_frame.origin.x + main_frame.size.width - set_frame.size.width - 14.0,
            main_frame.origin.y + main_frame.size.height
                - TOP_BAR_HEIGHT
                - set_frame.size.height
                - 6.0,
            set_frame.size.width,
            set_frame.size.height,
        );
        let placed = if let Some(mtm) = MainThreadMarker::new() {
            let screens = collect_screen_visible_frames(mtm);
            clamp_window_frame_to_screens(
                raw_target,
                &screens,
                set_frame.size.width,
                set_frame.size.height,
            )
        } else {
            raw_target
        };
        iv.window.setFrameOrigin(NSPoint::new(placed.x, placed.y));
        iv.window.makeKeyAndOrderFront(None);
    }

    pub fn toggle(&self, parent: &NSWindow) {
        if self.ivars().window.isVisible() {
            self.ivars().window.orderOut(None);
        } else {
            self.open(parent);
        }
    }

    pub fn close(&self) {
        self.ivars().window.close();
    }

    pub fn apply_theme(&self, palette: ThemePalette) {
        let iv = self.ivars();
        apply_window_appearance(&iv.window, &palette);
        iv.panel_view.apply_theme(palette);
        iv.header_title
            .setTextColor(Some(&ns_color(palette.fg, 1.0)));
        for muted in [&iv.theme_label, &iv.size_label, &iv.font_label] {
            muted.setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
        }
        iv.size_value_label
            .setTextColor(Some(&ns_color(palette.accent, 1.0)));
    }

    fn update_font_size(&self, requested: f64) {
        let next = self.ivars().preferences.save_font_size(requested);
        self.sync_font_size(next);
        (self.ivars().on_change)(SettingsChange::FontSize(next));
    }

    fn sync_font_size(&self, size: f64) {
        let iv = self.ivars();
        let clamped = clamp_font_size(size);
        iv.current_font_size.set(clamped);
        iv.size_value_label
            .setStringValue(&NSString::from_str(&format!("{} pt", clamped as u32)));
        iv.size_minus_btn.setEnabled(clamped > MIN_FONT_SIZE);
        iv.size_plus_btn.setEnabled(clamped < MAX_FONT_SIZE);
        iv.size_reset_btn
            .setEnabled((clamped - DEFAULT_FONT_SIZE).abs() >= 0.5);
    }

    fn refresh_font_popup(&self, mtm: MainThreadMarker, current_family: &str) {
        let iv = self.ivars();
        iv.font_popup.removeAllItems();
        let Some(menu) = iv.font_popup.menu() else {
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
            let count = iv.font_popup.numberOfItems();
            for idx in 2..count {
                if iv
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
        iv.font_popup.selectItemAtIndex(selected_index);
        iv.font_popup.synchronizeTitleAndSelectedItem();
    }
}
