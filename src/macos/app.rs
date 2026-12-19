use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSBezierPath, NSCompositingOperation, NSControl, NSControlTextEditingDelegate,
    NSEventModifierFlags, NSFont, NSGraphicsContext, NSImage, NSImageInterpolation, NSMenu,
    NSMenuItem, NSPopUpButton, NSSearchField, NSSearchFieldDelegate, NSTextAlignment, NSTextField,
    NSTextFieldDelegate, NSTextView, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString,
};

use crate::core::backup::BackupWorker;
use crate::core::db::RopadDb;
use crate::core::icons::PixelIcon;
use crate::core::theme::{ThemePalette, resolve_theme, theme_names};
use crate::macos::feed_view::FeedController;
use crate::macos::style::{build_pixel_ns_image, ns_color};

const TOP_BAR_HEIGHT: f64 = 44.0;
const INITIAL_WINDOW_W: f64 = 760.0;
const INITIAL_WINDOW_H: f64 = 820.0;
const MIN_WINDOW_W: f64 = 420.0;
const MIN_WINDOW_H: f64 = 480.0;

// ---------------------------------------------------------------------------
// PixelSpriteView (static 16x16 nearest-neighbor pixel icon for top bar)
// ---------------------------------------------------------------------------

struct PixelSpriteIvars {
    icon: PixelIcon,
    image: RefCell<Retained<NSImage>>,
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
            let img = self.ivars().image.borrow().clone();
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
    fn new(mtm: MainThreadMarker, icon: PixelIcon, palette: &ThemePalette) -> Retained<Self> {
        let img = build_pixel_ns_image(icon, palette.fg_muted, palette.border, palette.accent);
        let this = mtm.alloc::<Self>().set_ivars(PixelSpriteIvars {
            icon,
            image: RefCell::new(img),
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(20.0, 20.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn apply_theme(&self, palette: &ThemePalette) {
        let img = build_pixel_ns_image(
            self.ivars().icon,
            palette.fg_muted,
            palette.border,
            palette.accent,
        );
        *self.ivars().image.borrow_mut() = img;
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
// WindowDelegate (also handles responder-chain Cmd+S, Cmd+F, and Theme picker)
// ---------------------------------------------------------------------------

struct WindowDelegateIvars {
    feed: Rc<FeedController>,
    window: Retained<NSWindow>,
    root_view: Retained<FlippedRootView>,
    top_bar: Retained<TopBarView>,
    search_icon: Retained<PixelSpriteView>,
    search_field: Retained<NSSearchField>,
    count_label: Retained<NSTextField>,
    theme_icon: Retained<PixelSpriteView>,
    theme_popup: Retained<NSPopUpButton>,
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
            self.ivars().feed.shutdown();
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

        #[unsafe(method(onThemeSelected:))]
        fn on_theme_selected(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let Some(title) = iv.theme_popup.titleOfSelectedItem() else {
                return;
            };
            let name = title.to_string();
            let palette = resolve_theme(Some(&name), iv.system_is_dark);
            iv.feed.set_setting("theme", palette.name);
            apply_window_appearance(&iv.window, &palette);
            iv.top_bar.apply_theme(palette);
            iv.search_icon.apply_theme(&palette);
            iv.theme_icon.apply_theme(&palette);
            iv.count_label
                .setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
            iv.feed.apply_theme(palette);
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
        theme_icon: Retained<PixelSpriteView>,
        theme_popup: Retained<NSPopUpButton>,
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
            theme_icon,
            theme_popup,
            system_is_dark,
        });
        unsafe { msg_send![super(this), init] }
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
        let theme_popup_w = 152.0;
        let theme_icon_w = 20.0;
        let count_w = 96.0;

        let popup_x = w - pad_x - theme_popup_w;
        let theme_icon_x = popup_x - 4.0 - theme_icon_w;
        let count_x = theme_icon_x - 10.0 - count_w;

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
        iv.theme_icon.setFrame(NSRect::new(
            NSPoint::new(theme_icon_x, 12.0),
            NSSize::new(theme_icon_w, 20.0),
        ));
        iv.theme_popup.setFrame(NSRect::new(
            NSPoint::new(popup_x, 9.0),
            NSSize::new(theme_popup_w, 26.0),
        ));

        iv.feed.scroll_view().setFrame(NSRect::new(
            NSPoint::new(0.0, TOP_BAR_HEIGHT),
            NSSize::new(w, (h - TOP_BAR_HEIGHT).max(60.0)),
        ));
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

pub fn run_app(db_path: PathBuf, backup_path: PathBuf) -> ! {
    let mtm = MainThreadMarker::new().expect("Ropad GUI must start on the macOS main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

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

    let search_icon = PixelSpriteView::new(mtm, PixelIcon::Search, &palette);
    let search_field = NSSearchField::initWithFrame(
        mtm.alloc(),
        NSRect::new(NSPoint::new(38.0, 9.0), NSSize::new(320.0, 26.0)),
    );
    search_field.setPlaceholderString(Some(&NSString::from_str("搜索全部卡片... (⌘F)")));
    search_field.setSendsSearchStringImmediately(true);

    let count_label = NSTextField::labelWithString(&NSString::from_str("共 0 张"), mtm);
    count_label.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    count_label.setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
    count_label.setAlignment(NSTextAlignment::Right);
    count_label.setDrawsBackground(false);
    count_label.setBezeled(false);
    count_label.setEditable(false);
    count_label.setSelectable(false);

    let theme_icon = PixelSpriteView::new(mtm, PixelIcon::Theme, &palette);
    let theme_popup = NSPopUpButton::initWithFrame_pullsDown(
        mtm.alloc(),
        NSRect::new(NSPoint::new(0.0, 9.0), NSSize::new(152.0, 26.0)),
        false,
    );
    for name in theme_names() {
        theme_popup.addItemWithTitle(&NSString::from_str(name));
    }
    theme_popup.selectItemWithTitle(&NSString::from_str(palette.name));

    top_bar.addSubview(&search_icon);
    top_bar.addSubview(&search_field);
    top_bar.addSubview(&count_label);
    top_bar.addSubview(&theme_icon);
    top_bar.addSubview(&theme_popup);

    let feed_frame = NSRect::new(
        NSPoint::new(0.0, TOP_BAR_HEIGHT),
        NSSize::new(INITIAL_WINDOW_W, INITIAL_WINDOW_H - TOP_BAR_HEIGHT),
    );
    let feed = FeedController::new(mtm, db, Some(backup_worker), palette, feed_frame);

    root_view.addSubview(&top_bar);
    root_view.addSubview(feed.scroll_view());
    window.setContentView(Some(&root_view));

    let count_label_cb = count_label.clone();
    let search_field_cb = search_field.clone();
    feed.set_chrome_callback(Box::new(move |count, clear_search| {
        count_label_cb.setStringValue(&NSString::from_str(&format!("共 {count} 张")));
        if clear_search {
            search_field_cb.setStringValue(&NSString::from_str(""));
        }
    }));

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
        theme_icon.clone(),
        theme_popup.clone(),
        system_is_dark,
    );
    let win_del_obj: &AnyObject = &window_delegate;
    unsafe {
        theme_popup.setTarget(Some(win_del_obj));
        theme_popup.setAction(Some(sel!(onThemeSelected:)));
    }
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
    // Keep delegates alive until run() returns
    drop((app_delegate, window_delegate, search_delegate));
    std::process::exit(0);
}
