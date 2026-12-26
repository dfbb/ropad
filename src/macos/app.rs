use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType, NSControl,
    NSControlTextEditingDelegate, NSEventModifierFlags, NSMenu, NSMenuItem, NSScreen,
    NSSearchField, NSSearchFieldDelegate, NSTextFieldDelegate, NSTextView, NSWindow,
    NSWindowDelegate,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString,
};

use crate::core::backup::BackupWorker;
use crate::core::db::RopadDb;
use crate::core::feed::Feed;
use crate::core::preferences::Preferences;
use crate::core::window_frame::{WindowRect, clamp_window_frame_to_screens};
use crate::macos::chrome::{
    MIN_WINDOW_H, MIN_WINDOW_W, MainWindowChrome, TOP_BAR_HEIGHT, main_window_style_mask,
};
use crate::macos::feed_view::FeedController;
use crate::macos::settings_panel::{SettingsChange, SettingsPanel};
use crate::macos::style::{
    apply_window_appearance, build_app_icon_ns_image, ensure_embedded_fonts_registered,
};

const INITIAL_WINDOW_W: f64 = 760.0;
const INITIAL_WINDOW_H: f64 = 820.0;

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
// Window Frame Persistence & Nearest-Screen Clamping
// ---------------------------------------------------------------------------

pub fn ns_rect_to_window_rect(rect: NSRect) -> WindowRect {
    WindowRect::new(
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    )
}

pub fn window_rect_to_ns_rect(rect: WindowRect) -> NSRect {
    NSRect::new(
        NSPoint::new(rect.x, rect.y),
        NSSize::new(rect.width, rect.height),
    )
}

pub fn collect_screen_visible_frames(mtm: MainThreadMarker) -> Vec<WindowRect> {
    let screens = NSScreen::screens(mtm);
    let count = screens.count();
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let vf = screens.objectAtIndex(i).visibleFrame();
        let rect = ns_rect_to_window_rect(vf);
        if rect.is_valid() {
            out.push(rect);
        }
    }
    out
}

pub fn restore_or_center_window_frame(
    mtm: MainThreadMarker,
    window: &NSWindow,
    saved_frame: Option<WindowRect>,
) {
    let screens = collect_screen_visible_frames(mtm);
    if let Some(saved_rect) = saved_frame {
        let clamped =
            clamp_window_frame_to_screens(saved_rect, &screens, MIN_WINDOW_W, MIN_WINDOW_H);
        window.setFrame_display(window_rect_to_ns_rect(clamped), false);
    } else {
        window.center();
        if !screens.is_empty() {
            let centered = ns_rect_to_window_rect(window.frame());
            let clamped =
                clamp_window_frame_to_screens(centered, &screens, MIN_WINDOW_W, MIN_WINDOW_H);
            if clamped != centered {
                window.setFrame_display(window_rect_to_ns_rect(clamped), false);
            }
        }
    }
}

pub struct WindowFrameTracker {
    window: Retained<NSWindow>,
    preferences: Rc<Preferences>,
    last_normal_frame: Cell<WindowRect>,
    last_persisted: RefCell<Option<String>>,
}

impl WindowFrameTracker {
    pub fn new(
        window: Retained<NSWindow>,
        preferences: Rc<Preferences>,
        initial_persisted: Option<String>,
    ) -> Rc<Self> {
        let initial_rect = ns_rect_to_window_rect(window.frame());
        Rc::new(Self {
            window,
            preferences,
            last_normal_frame: Cell::new(initial_rect),
            last_persisted: RefCell::new(initial_persisted),
        })
    }

    pub fn record_and_persist(&self) {
        if !self.window.isMiniaturized() {
            let current = ns_rect_to_window_rect(self.window.frame());
            if current.is_valid() {
                self.last_normal_frame.set(current);
            }
        }
        let frame = self.last_normal_frame.get();
        if !frame.is_valid() {
            return;
        }
        let formatted = frame.format_setting();
        if self.last_persisted.borrow().as_deref() == Some(formatted.as_str()) {
            return;
        }
        self.preferences.save_window_frame(frame);
        *self.last_persisted.borrow_mut() = Some(formatted);
    }
}

// ---------------------------------------------------------------------------
// WindowDelegate (window notifications & responder-chain fallbacks)
// ---------------------------------------------------------------------------

pub struct WindowDelegateIvars {
    feed: Rc<FeedController>,
    frame_tracker: Rc<WindowFrameTracker>,
    window: Retained<NSWindow>,
    chrome: Rc<MainWindowChrome>,
    settings_panel: Retained<SettingsPanel>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadWindowDelegate"]
    #[ivars = WindowDelegateIvars]
    pub struct RopadWindowDelegate;

    unsafe impl NSObjectProtocol for RopadWindowDelegate {}

    unsafe impl NSWindowDelegate for RopadWindowDelegate {
        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, _notification: &NSNotification) {
            self.ivars().frame_tracker.record_and_persist();
        }

        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            let iv = self.ivars();
            iv.chrome.layout();
            if !iv.window.inLiveResize() {
                iv.frame_tracker.record_and_persist();
            }
        }

        #[unsafe(method(windowDidEndLiveResize:))]
        fn window_did_end_live_resize(&self, _notification: &NSNotification) {
            self.ivars().frame_tracker.record_and_persist();
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            let iv = self.ivars();
            iv.frame_tracker.record_and_persist();
            iv.chrome.cancel_timers();
            iv.settings_panel.close();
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
            self.ivars().feed.handle_escape();
        }

        #[unsafe(method(ropadSaveVersion:))]
        fn ropad_save_version(&self, _sender: Option<&AnyObject>) {
            self.ivars().feed.save_active_edit_version();
        }

        #[unsafe(method(ropadFocusSearch:))]
        fn ropad_focus_search(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            let _ = iv.window.makeFirstResponder(Some(iv.chrome.search_field()));
        }

        #[unsafe(method(ropadOpenSettings:))]
        fn ropad_open_settings(&self, _sender: Option<&AnyObject>) {
            let iv = self.ivars();
            iv.settings_panel.open(&iv.window);
        }
    }
);

impl RopadWindowDelegate {
    pub fn new(
        mtm: MainThreadMarker,
        feed: Rc<FeedController>,
        frame_tracker: Rc<WindowFrameTracker>,
        window: Retained<NSWindow>,
        chrome: Rc<MainWindowChrome>,
        settings_panel: Retained<SettingsPanel>,
    ) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(WindowDelegateIvars {
            feed,
            frame_tracker,
            window,
            chrome,
            settings_panel,
        });
        unsafe { msg_send![super(this), init] }
    }
}

// ---------------------------------------------------------------------------
// AppDelegate
// ---------------------------------------------------------------------------

struct AppDelegateIvars {
    feed: Rc<FeedController>,
    frame_tracker: Rc<WindowFrameTracker>,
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
            let iv = self.ivars();
            iv.frame_tracker.record_and_persist();
            iv.feed.shutdown();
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
    fn new(
        mtm: MainThreadMarker,
        feed: Rc<FeedController>,
        frame_tracker: Rc<WindowFrameTracker>,
    ) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(AppDelegateIvars {
            feed,
            frame_tracker,
        });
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

// ---------------------------------------------------------------------------
// Application Entry Point
// ---------------------------------------------------------------------------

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
    let db = Rc::new(RefCell::new(
        RopadDb::open(&db_path).expect("failed to open ~/.ropad/ropad.sqlite"),
    ));
    let preferences = Rc::new(Preferences::new(Rc::clone(&db)));
    let loaded_prefs = preferences.load(system_is_dark);
    let palette = loaded_prefs.theme;
    let saved_window_frame = loaded_prefs.window_frame;
    let backup_worker = BackupWorker::spawn(db_path, backup_path);

    let main_menu = build_main_menu(mtm);
    app.setMainMenu(Some(&main_menu));

    let content_rect = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(INITIAL_WINDOW_W, INITIAL_WINDOW_H),
    );
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            content_rect,
            main_window_style_mask(),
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

    let chrome = Rc::new(MainWindowChrome::new(
        mtm,
        window.clone(),
        content_rect,
        palette,
    ));
    restore_or_center_window_frame(mtm, &window, saved_window_frame);

    let init_size = window
        .contentView()
        .map(|cv| cv.bounds().size)
        .unwrap_or(content_rect.size);
    let feed_frame = NSRect::new(
        NSPoint::new(0.0, TOP_BAR_HEIGHT),
        NSSize::new(
            init_size.width.max(MIN_WINDOW_W),
            (init_size.height.max(120.0) - TOP_BAR_HEIGHT).max(60.0),
        ),
    );
    let feed_core = Feed::new(Rc::clone(&db))
        .expect("failed to initialize feed")
        .with_backup(backup_worker);
    let feed = FeedController::new(
        mtm,
        feed_core,
        palette,
        loaded_prefs.font_size,
        &loaded_prefs.font_family,
        feed_frame,
    );
    chrome.attach_feed_view(feed.scroll_view());

    let chrome_cb = Rc::downgrade(&chrome);
    feed.set_chrome_callback(Box::new(move |state| {
        if let Some(chrome) = chrome_cb.upgrade() {
            chrome.apply_chrome_state(state);
        }
    }));
    let chrome_toast_cb = Rc::downgrade(&chrome);
    feed.set_status_toast_callback(Box::new(move |text| {
        if let Some(chrome) = chrome_toast_cb.upgrade() {
            chrome.show_toast(&text);
        }
    }));

    let feed_for_settings = Rc::downgrade(&feed);
    let chrome_for_settings = Rc::downgrade(&chrome);
    let window_for_settings = Weak::from_retained(&window);
    let settings_panel = SettingsPanel::new(
        mtm,
        Rc::clone(&preferences),
        palette,
        system_is_dark,
        Rc::new(move |change| match change {
            SettingsChange::Theme(next_palette) => {
                if let Some(window) = window_for_settings.load() {
                    apply_window_appearance(&window, &next_palette);
                }
                if let Some(chrome) = chrome_for_settings.upgrade() {
                    chrome.apply_theme(next_palette);
                }
                if let Some(feed) = feed_for_settings.upgrade() {
                    feed.apply_theme(next_palette);
                }
            }
            SettingsChange::FontSize(size) => {
                if let Some(feed) = feed_for_settings.upgrade() {
                    feed.apply_font_size(size);
                }
            }
            SettingsChange::FontFamily(family) => {
                if let Some(feed) = feed_for_settings.upgrade() {
                    feed.apply_font_family(&family);
                }
            }
        }),
    );

    let settings_panel_for_btn = settings_panel.clone();
    let window_for_btn = Weak::from_retained(&window);
    chrome.set_on_settings_click(Rc::new(move || {
        if let Some(window) = window_for_btn.load() {
            settings_panel_for_btn.toggle(&window);
        }
    }));
    let feed_for_new_card = Rc::downgrade(&feed);
    chrome.set_on_new_card_click(Rc::new(move || {
        if let Some(feed) = feed_for_new_card.upgrade() {
            feed.create_blank_card_and_edit();
        }
    }));
    let feed_for_recycle_bin = Rc::downgrade(&feed);
    chrome.set_on_recycle_bin_click(Rc::new(move || {
        if let Some(feed) = feed_for_recycle_bin.upgrade() {
            let _ = feed.toggle_recycle_bin();
        }
    }));

    let search_delegate = SearchFieldDelegate::new(
        mtm,
        Rc::clone(&feed),
        Retained::from(chrome.search_field()),
        window.clone(),
    );
    unsafe {
        chrome
            .search_field()
            .setDelegate(Some(ProtocolObject::from_ref(&*search_delegate)));
    }

    let had_saved_frame = saved_window_frame.is_some();
    let frame_tracker = WindowFrameTracker::new(
        window.clone(),
        Rc::clone(&preferences),
        saved_window_frame.map(|r| r.format_setting()),
    );
    if had_saved_frame {
        frame_tracker.record_and_persist();
    }

    let window_delegate = RopadWindowDelegate::new(
        mtm,
        Rc::clone(&feed),
        Rc::clone(&frame_tracker),
        window.clone(),
        Rc::clone(&chrome),
        settings_panel,
    );
    window.setDelegate(Some(ProtocolObject::from_ref(&*window_delegate)));
    chrome.layout();

    let app_delegate = RopadAppDelegate::new(mtm, Rc::clone(&feed), Rc::clone(&frame_tracker));
    app.setDelegate(Some(ProtocolObject::from_ref(&*app_delegate)));

    feed.reload_from_db(true);
    window.makeKeyAndOrderFront(None);
    let _ = window.makeFirstResponder(Some(feed.document_view()));

    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);

    app.run();
    drop((app_delegate, window_delegate, search_delegate));
    std::process::exit(0);
}
