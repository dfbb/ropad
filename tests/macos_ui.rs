#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ProtocolObject, Sel};
    use objc2::{msg_send, sel};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSPasteboard, NSPasteboardTypeString, NSWindow,
        NSWindowButton, NSWindowTitleVisibility,
    };
    use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

    use ropad::core::db::{CardMeta, RopadDb};
    use ropad::core::feed::{CardUiState, Feed, FeedMode};
    use ropad::core::fonts::{
        DEFAULT_FONT_SIZE, EMBEDDED_FONT_BOLD_PS, EMBEDDED_FONT_FAMILY, EMBEDDED_FONT_REGULAR_PS,
    };
    use ropad::core::markdown::render_markdown;
    use ropad::core::preferences::Preferences;
    use ropad::core::theme::resolve_theme;
    use ropad::core::window_frame::{WindowRect, clamp_window_frame_to_screens};
    use ropad::macos::app::{
        RopadWindowDelegate, WindowFrameTracker, build_main_menu, collect_screen_visible_frames,
        ns_rect_to_window_rect, restore_or_center_window_frame,
    };
    use ropad::macos::card_view::{
        CardActionCallbacks, CardCellView, FOOTER_ACTION_GAP, MarkdownBodyView,
        measure_attributed_text,
    };
    use ropad::macos::chrome::{
        MIN_WINDOW_H, MIN_WINDOW_W, MainWindowChrome, NEW_CARD_PILL_CONFIG, PixelPillButton,
        RECYCLE_BIN_PILL_CONFIG, SETTINGS_PILL_CONFIG, StatusToastView, main_window_style_mask,
    };
    use ropad::macos::feed_view::FeedController;
    use ropad::macos::settings_panel::SettingsPanel;
    use ropad::macos::style::{
        apply_window_appearance, bold_font_for_family, build_markdown_attributed_string,
        default_bold_font, default_regular_font, list_local_font_families, regular_font_for_family,
    };

    let mtm = MainThreadMarker::new().expect("macos_ui must run on OS main thread");
    let _app = NSApplication::sharedApplication(mtm);

    // 1. Embedded JetBrains Mono Regular & Bold fonts + local macOS font family discovery
    {
        assert_eq!(
            default_regular_font(14.0).fontName().to_string(),
            EMBEDDED_FONT_REGULAR_PS
        );
        assert_eq!(
            default_bold_font(14.0).fontName().to_string(),
            EMBEDDED_FONT_BOLD_PS
        );

        let local_families = list_local_font_families(mtm);
        assert!(
            !local_families.is_empty(),
            "macOS must expose at least one local font family"
        );
        assert!(
            local_families.iter().all(|f| !f.starts_with('.')
                && !f.eq_ignore_ascii_case(EMBEDDED_FONT_FAMILY)),
            "local font picker list must omit hidden dot-fonts and duplicate embedded default"
        );
        assert!(
            local_families.iter().any(|f| f == "Menlo"),
            "expected standard macOS Menlo family in local font list"
        );
        assert_eq!(
            regular_font_for_family("Menlo", 14.0)
                .familyName()
                .map(|s| s.to_string())
                .as_deref(),
            Some("Menlo")
        );
        assert_eq!(
            bold_font_for_family("Menlo", 14.0)
                .familyName()
                .map(|s| s.to_string())
                .as_deref(),
            Some("Menlo")
        );
    }

    // 2. TextKit 10-line width reflow parity (shared routine vs MarkdownBodyView)
    let palette = resolve_theme(Some("Catppuccin Mocha"), true);
    let long_para = "Rust macOS 原生无限记事本动态折行测试 ".repeat(22);
    let long_md = render_markdown(&long_para);
    let long_attr =
        build_markdown_attributed_string(&long_md, "", &palette, DEFAULT_FONT_SIZE, "");
    {
        let body = MarkdownBodyView::new(mtm, Rc::new(Cell::new(1)), Rc::new(|_| {}));
        body.set_card_content(&long_attr);
        for width in [240.0, 420.0, 900.0] {
            for max_lines in [10usize, 0usize] {
                let measured = measure_attributed_text(&long_attr, width, max_lines);
                let relaid = body.relayout(width, max_lines);
                assert_eq!(
                    relaid, measured,
                    "MarkdownBodyView::relayout must match measure_attributed_text at width={width}, max_lines={max_lines}"
                );
                assert_eq!(body.overflowed_10_lines(), measured.overflowed_10_lines);
            }
        }
        let narrow_collapsed = measure_attributed_text(&long_attr, 240.0, 10);
        let narrow_full = measure_attributed_text(&long_attr, 240.0, 0);
        assert!(narrow_collapsed.overflowed_10_lines);
        assert!(narrow_full.text_height > narrow_collapsed.text_height);
        assert!(!measure_attributed_text(&long_attr, 900.0, 10).overflowed_10_lines);
    }

    // 3. Direct CardCellView footer spacing & dual history button visibility
    {
        let cell = CardCellView::new(
            mtm,
            palette,
            CardActionCallbacks {
                on_body_click: Rc::new(|_| {}),
                on_toggle_expand: Rc::new(|_| {}),
                on_copy: Rc::new(|_| {}),
                on_delete: Rc::new(|_| {}),
                on_restore_deleted: Rc::new(|_| {}),
                on_request_versions: Rc::new(|_| Vec::new()),
                on_restore_version: Rc::new(|_, _| {}),
            },
        );
        let short_md = render_markdown("short card");
        let short_attr =
            build_markdown_attributed_string(&short_md, "", &palette, DEFAULT_FONT_SIZE, "");
        let make_meta = |id: i64, current_version: i64, deleted_at_ms: Option<i64>| CardMeta {
            id,
            created_at_ms: 1_734_600_000_000,
            updated_at_ms: 1_734_600_000_000,
            current_version,
            char_count: 10,
            newline_count: 0,
            copy_count: 0,
            deleted_at_ms,
        };
        let assert_uniform_gaps = |frames: &[NSRect], expected_len: usize, label: &str| {
            assert_eq!(frames.len(), expected_len, "{label}: unexpected icon count");
            for pair in frames.windows(2) {
                let gap = pair[1].origin.x - (pair[0].origin.x + pair[0].size.width);
                assert!(
                    (gap - FOOTER_ACTION_GAP).abs() < 1e-4,
                    "{label}: expected gap {FOOTER_ACTION_GAP}pt, got {gap}pt in {:?}",
                    frames
                );
            }
        };

        cell.bind(
            &make_meta(1, 1, None),
            CardUiState::CollapsedView,
            false,
            Some(&long_attr),
            palette,
        );
        let (_, overflow_v1) = cell.layout_for_width(300.0, None);
        assert!(overflow_v1);
        assert_eq!(cell.history_buttons_visible(), (false, false));
        assert!(cell.restore_button_frame().is_none());
        assert_uniform_gaps(&cell.visible_footer_button_frames(), 3, "normal v1 overflow");

        cell.bind(
            &make_meta(1, 2, None),
            CardUiState::CollapsedView,
            false,
            Some(&long_attr),
            palette,
        );
        let (_, overflow_v2) = cell.layout_for_width(300.0, None);
        assert!(overflow_v2);
        assert_eq!(cell.history_buttons_visible(), (true, true));
        assert!(cell.restore_button_frame().is_none());
        assert_uniform_gaps(&cell.visible_footer_button_frames(), 4, "normal v2 overflow");

        cell.bind(
            &make_meta(1, 2, Some(1_734_600_001_000)),
            CardUiState::CollapsedView,
            true,
            Some(&long_attr),
            palette,
        );
        let (_, overflow_bin) = cell.layout_for_width(300.0, None);
        assert!(overflow_bin);
        assert_eq!(cell.history_buttons_visible(), (false, false));
        assert!(cell.restore_button_frame().is_some());
        assert_uniform_gaps(&cell.visible_footer_button_frames(), 3, "bin v2 overflow");

        cell.bind(
            &make_meta(1, 2, Some(1_734_600_001_000)),
            CardUiState::CollapsedView,
            true,
            Some(&short_attr),
            palette,
        );
        let (_, overflow_short) = cell.layout_for_width(300.0, None);
        assert!(!overflow_short);
        assert_eq!(cell.history_buttons_visible(), (false, false));
        assert!(cell.restore_button_frame().is_some());
        assert_uniform_gaps(&cell.visible_footer_button_frames(), 2, "bin v2 short");
    }

    // 4. Unified PixelPillButton (3 configs) & StatusToastView AppKit checks
    {
        let root_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(760.0, 820.0));
        let toast = StatusToastView::new(mtm, palette);
        toast.show("测试提示", root_bounds);
        assert_eq!(toast.visible_text().as_deref(), Some("测试提示"));
        toast.cancel_timer();

        let ax_label = |btn: &PixelPillButton| -> Option<String> {
            let s: Option<Retained<NSString>> = unsafe { msg_send![btn, accessibilityLabel] };
            s.map(|v| v.to_string())
        };

        for (name, cfg) in [
            ("settings", SETTINGS_PILL_CONFIG),
            ("new_card", NEW_CARD_PILL_CONFIG),
            ("recycle_bin", RECYCLE_BIN_PILL_CONFIG),
        ] {
            let btn = PixelPillButton::new(mtm, cfg, palette);
            assert!(
                btn.acceptsFirstMouse(None),
                "{name} pill must return true from acceptsFirstMouse:"
            );
            assert!(btn.wantsLayer(), "{name} pill must be layer-backed");
            assert!(
                btn.preferred_width() >= cfg.min_width,
                "{name} pill width {} must be >= min_width {}",
                btn.preferred_width(),
                cfg.min_width
            );
            let clicked = Rc::new(Cell::new(false));
            let clicked_cb = Rc::clone(&clicked);
            btn.set_on_click(Rc::new(move || clicked_cb.set(true)));
            let pressed: bool = unsafe { msg_send![&btn, accessibilityPerformPress] };
            assert!(pressed, "{name} pill accessibilityPerformPress must return true");
            assert!(
                clicked.get(),
                "{name} pill accessibilityPerformPress must fire click callback"
            );

            if let Some(active_variant) = cfg.active_variant {
                let inactive_w = btn.preferred_width();
                assert_eq!(ax_label(&btn).as_deref(), Some(cfg.label));
                btn.set_active(true);
                assert!(btn.is_active(), "{name} pill must become active");
                let active_w = btn.preferred_width();
                assert_eq!(ax_label(&btn).as_deref(), Some(active_variant.label));
                assert!(
                    active_w > inactive_w,
                    "recycle bin active variant must widen button: inactive={inactive_w}, active={active_w}"
                );
                btn.set_active(false);
                assert!(!btn.is_active(), "{name} pill must deactivate");
                assert_eq!(ax_label(&btn).as_deref(), Some(cfg.label));
                assert!(
                    (btn.preferred_width() - inactive_w).abs() < 1e-4,
                    "recycle bin inactive width must restore: expected {inactive_w}, got {}",
                    btn.preferred_width()
                );
            } else if cfg.style == ropad::macos::chrome::PillStyle::Floating {
                let w_before = btn.preferred_width();
                btn.set_active(true);
                assert!(
                    btn.is_active(),
                    "Floating pill without active_variant must still toggle active state"
                );
                assert!((btn.preferred_width() - w_before).abs() < 1e-4);
                btn.set_active(false);
                assert!(!btn.is_active());
            }
        }
    }

    // 5. FeedController adapter smoke test: bounded cells, editor attach/detach, pasteboard copy
    {
        let mut core_feed = Feed::in_memory();
        let mut target_id = 0i64;
        let target_text = "card #199\n虚拟化与适配器冒烟测试";
        for i in 0..200i64 {
            let id = core_feed
                .paste_text(&format!("card #{i}\n虚拟化与适配器冒烟测试"))
                .expect("paste card")
                .expect("non-empty card id");
            if i == 199 {
                target_id = id;
            }
        }

        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(720.0, 640.0));
        let feed = FeedController::new(mtm, core_feed, palette, DEFAULT_FONT_SIZE, "", frame);
        feed.sync_viewport();

        let mounted = feed.mounted_cell_count();
        assert!(
            mounted > 0 && mounted <= 28,
            "expected bounded mounted cells (1..=28), got {mounted}"
        );

        feed.click_card_body(target_id);
        assert_eq!(
            feed.active_card(),
            Some((target_id, CardUiState::ExpandedEdit))
        );
        assert!(
            feed.is_editor_attached_to(target_id),
            "SharedCardEditor must attach to the active card's cell"
        );

        // Programmatic NSTextView mutation without textDidChange: must still be copied live (C1)
        let cell = feed
            .mounted_cell_for_card(target_id)
            .expect("active card cell must be mounted");
        let editor_view = cell
            .subviews()
            .lastObject()
            .expect("attached editor subview must exist");
        let live_text = "live unsent edit buffer 拷贝测试";
        let live_ns = NSString::from_str(live_text);
        let _: () = unsafe { msg_send![&editor_view, setString: &*live_ns] };
        let live_copied = feed
            .copy_card(target_id)
            .expect("copy_card during edit must succeed");
        assert_eq!(
            live_copied.text, live_text,
            "copy_card while editing must flush live NSTextView text"
        );
        let orig_ns = NSString::from_str(target_text);
        let _: () = unsafe { msg_send![&editor_view, setString: &*orig_ns] };

        feed.collapse_active_card();
        assert_eq!(feed.active_card(), None);
        assert!(
            !feed.is_editor_attached(),
            "SharedCardEditor must detach after collapsing the active card"
        );

        let copied = feed.copy_card(target_id).expect("copy_card must succeed");
        let pb_text = NSPasteboard::generalPasteboard()
            .stringForType(unsafe { NSPasteboardTypeString })
            .map(|s| s.to_string());
        assert_eq!(pb_text.as_deref(), Some(copied.text.as_str()));
        assert_eq!(copied.text, target_text);

        feed.shutdown();
    }

    let make_window = |rect: NSRect| {
        let win = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                rect,
                main_window_style_mask(),
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe {
            win.setReleasedWhenClosed(false);
        }
        win.setMinSize(NSSize::new(MIN_WINDOW_W, MIN_WINDOW_H));
        win
    };

    // 6. Titlebarless geometry surviving theme change + window frame restore/nearest-screen clamp
    {
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(760.0, 820.0));
        let assert_titlebarless = |win: &NSWindow, label: &str| {
            assert_eq!(
                win.titleVisibility(),
                NSWindowTitleVisibility::Hidden,
                "{label}: main window title visibility must be hidden"
            );
            let cv = win.contentView().expect("contentView must exist");
            assert!(!cv.isHidden(), "{label}: contentView must remain visible");
            assert!(
                (cv.frame().size.width - win.frame().size.width).abs() < 1e-3
                    && (cv.frame().size.height - win.frame().size.height).abs() < 1e-3,
                "{label}: FullSizeContentView must fill 100% of window height: content={:?}, win={:?}",
                cv.frame().size,
                win.frame().size
            );
            for kind in [
                NSWindowButton::CloseButton,
                NSWindowButton::MiniaturizeButton,
                NSWindowButton::ZoomButton,
            ] {
                if let Some(btn) = win.standardWindowButton(kind) {
                    assert!(
                        btn.isHidden(),
                        "{label}: traffic light {:?} must be hidden",
                        kind
                    );
                }
            }
        };

        let probe_win = make_window(rect);
        let chrome = MainWindowChrome::new(mtm, probe_win.clone(), rect, palette);
        assert_titlebarless(&probe_win, "initial");

        let light = resolve_theme(Some("Catppuccin Latte"), false);
        apply_window_appearance(&probe_win, &light);
        chrome.apply_theme(light);
        assert_titlebarless(&probe_win, "after apply_theme");

        chrome.layout();
        assert_titlebarless(&probe_win, "after layout");
        chrome.cancel_timers();

        let screens = collect_screen_visible_frames(mtm);
        if let Some(&primary) = screens.first() {
            let target_w = 640.0_f64.min(primary.width);
            let target_h = 560.0_f64.min(primary.height);
            let in_screen = WindowRect::new(
                primary.x + ((primary.width - target_w) * 0.25).floor(),
                primary.y + ((primary.height - target_h) * 0.30).floor(),
                target_w,
                target_h,
            );
            let win1 = make_window(rect);
            restore_or_center_window_frame(mtm, &win1, Some(in_screen));
            let got1 = ns_rect_to_window_rect(win1.frame());
            assert!(
                (got1.x - in_screen.x).abs() < 1.0
                    && (got1.y - in_screen.y).abs() < 1.0
                    && (got1.width - in_screen.width).abs() < 1.0
                    && (got1.height - in_screen.height).abs() < 1.0,
                "in-screen window frame must restore verbatim: expected {:?}, got {:?}",
                in_screen,
                got1
            );

            let min_x = screens.iter().map(|s| s.x).fold(primary.x, f64::min);
            let min_y = screens.iter().map(|s| s.y).fold(primary.y, f64::min);
            let off_screen = WindowRect::new(min_x - 3600.0, min_y - 2400.0, target_w, target_h);
            let expected_clamped =
                clamp_window_frame_to_screens(off_screen, &screens, MIN_WINDOW_W, MIN_WINDOW_H);
            let win2 = make_window(rect);
            restore_or_center_window_frame(mtm, &win2, Some(off_screen));
            let got2 = ns_rect_to_window_rect(win2.frame());
            assert!(
                (got2.x - expected_clamped.x).abs() < 1.0
                    && (got2.y - expected_clamped.y).abs() < 1.0
                    && (got2.width - expected_clamped.width).abs() < 1.0
                    && (got2.height - expected_clamped.height).abs() < 1.0,
                "off-screen window frame must reset to closest in-screen rect: expected {:?}, got {:?}",
                expected_clamped,
                got2
            );
            assert!(
                screens.iter().any(|s| s.contains_rect(got2)),
                "restored off-screen window must lie completely inside a connected screen: got {:?}, screens {:?}",
                got2,
                screens
            );
        }
    }

    // 7. Menu & live AppKit responder-chain resolution
    {
        let main_menu = build_main_menu(mtm);
        let app_submenu = main_menu
            .itemAtIndex(0)
            .and_then(|item| item.submenu())
            .expect("Ropad submenu must exist at index 0");
        let settings_idx = unsafe {
            app_submenu.indexOfItemWithTarget_andAction(None, Some(sel!(ropadOpenSettings:)))
        };
        assert!(
            settings_idx >= 0,
            "App menu missing Settings… (⌘,) responder-chain item"
        );

        let edit_submenu = main_menu
            .itemAtIndex(1)
            .and_then(|item| item.submenu())
            .expect("Edit submenu must exist at index 1");
        for (label, selector) in [
            ("paste:", sel!(paste:)),
            ("undo:", sel!(undo:)),
            ("redo:", sel!(redo:)),
            ("cut:", sel!(cut:)),
            ("copy:", sel!(copy:)),
            ("selectAll:", sel!(selectAll:)),
            ("ropadSaveVersion:", sel!(ropadSaveVersion:)),
            ("ropadFocusSearch:", sel!(ropadFocusSearch:)),
        ] {
            let idx = unsafe { edit_submenu.indexOfItemWithTarget_andAction(None, Some(selector)) };
            assert!(
                idx >= 0,
                "Edit menu missing responder-chain item for {label} (target=None)"
            );
        }

        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(760.0, 820.0));
        let win = make_window(rect);
        let chrome = Rc::new(MainWindowChrome::new(mtm, win.clone(), rect, palette));
        let db = Rc::new(RefCell::new(
            RopadDb::open_in_memory().expect("open in-memory db"),
        ));
        let preferences = Rc::new(Preferences::new(Rc::clone(&db)));
        let feed_core = Feed::new(Rc::clone(&db)).expect("init feed");
        let feed = FeedController::new(
            mtm,
            feed_core,
            palette,
            DEFAULT_FONT_SIZE,
            "",
            NSRect::new(NSPoint::new(0.0, 44.0), NSSize::new(760.0, 776.0)),
        );
        chrome.attach_feed_view(feed.scroll_view());
        let settings_panel = SettingsPanel::new(
            mtm,
            Rc::clone(&preferences),
            palette,
            palette.is_dark,
            Rc::new(|_| {}),
        );
        let frame_tracker = WindowFrameTracker::new(win.clone(), Rc::clone(&preferences), None);
        let delegate = RopadWindowDelegate::new(
            mtm,
            Rc::clone(&feed),
            frame_tracker,
            win.clone(),
            Rc::clone(&chrome),
            settings_panel.clone(),
        );
        win.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

        let resolve_responder = |window: &NSWindow, action: Sel| -> Option<String> {
            let mut cur = window.firstResponder();
            while let Some(resp) = cur {
                if resp.respondsToSelector(action) {
                    let obj: &AnyObject = &resp;
                    return obj.class().name().to_str().ok().map(str::to_owned);
                }
                cur = unsafe { resp.nextResponder() };
            }
            if let Some(del) = window.delegate()
                && del.respondsToSelector(action)
            {
                let obj: &AnyObject = del.as_ref();
                return obj.class().name().to_str().ok().map(str::to_owned);
            }
            None
        };

        assert!(win.makeFirstResponder(Some(feed.document_view())));
        for (label, selector, expected) in [
            ("paste:", sel!(paste:), "RopadFeedDocumentView"),
            (
                "cancelOperation:",
                sel!(cancelOperation:),
                "RopadFeedDocumentView",
            ),
            (
                "ropadSaveVersion:",
                sel!(ropadSaveVersion:),
                "RopadWindowDelegate",
            ),
            (
                "ropadFocusSearch:",
                sel!(ropadFocusSearch:),
                "RopadWindowDelegate",
            ),
            (
                "ropadOpenSettings:",
                sel!(ropadOpenSettings:),
                "RopadWindowDelegate",
            ),
        ] {
            assert_eq!(
                resolve_responder(&win, selector).as_deref(),
                Some(expected),
                "with FeedDocumentView focused, {label} must resolve to {expected}"
            );
        }

        let last_mode = Rc::new(Cell::new(FeedMode::Normal));
        let last_mode_cb = Rc::clone(&last_mode);
        feed.set_chrome_callback(Box::new(move |state| {
            last_mode_cb.set(state.mode);
        }));
        assert_eq!(feed.toggle_recycle_bin(), FeedMode::RecycleBin);
        assert_eq!(last_mode.get(), FeedMode::RecycleBin);
        assert!(feed.active_card().is_none());
        assert_eq!(
            resolve_responder(&win, sel!(cancelOperation:)).as_deref(),
            Some("RopadFeedDocumentView")
        );
        let _: () = unsafe { msg_send![feed.document_view(), cancelOperation: None::<&AnyObject>] };
        assert_eq!(
            last_mode.get(),
            FeedMode::Normal,
            "cancelOperation: on FeedDocumentView must exit Recycle Bin when no card is active"
        );

        assert!(win.makeFirstResponder(Some(&win)));
        for (label, selector) in [
            ("paste:", sel!(paste:)),
            ("ropadSaveVersion:", sel!(ropadSaveVersion:)),
            ("ropadFocusSearch:", sel!(ropadFocusSearch:)),
            ("ropadOpenSettings:", sel!(ropadOpenSettings:)),
        ] {
            assert_eq!(
                resolve_responder(&win, selector).as_deref(),
                Some("RopadWindowDelegate"),
                "with window focused, {label} must fall back to RopadWindowDelegate"
            );
        }
        assert!(
            delegate.respondsToSelector(sel!(cancelOperation:)),
            "RopadWindowDelegate must respond to cancelOperation: fallback"
        );

        for (label, selector) in [
            ("onThemeSelected:", sel!(onThemeSelected:)),
            ("onFontSmaller:", sel!(onFontSmaller:)),
            ("onFontLarger:", sel!(onFontLarger:)),
            ("onFontReset:", sel!(onFontReset:)),
            ("onFontFamilySelected:", sel!(onFontFamilySelected:)),
        ] {
            assert!(
                !delegate.respondsToSelector(selector),
                "RopadWindowDelegate must no longer handle {label}"
            );
            assert!(
                settings_panel.respondsToSelector(selector),
                "SettingsPanel must handle {label}"
            );
        }

        chrome.cancel_timers();
        settings_panel.close();
        feed.shutdown();
    }

    println!("macos_ui: all AppKit integration assertions passed.");
}
