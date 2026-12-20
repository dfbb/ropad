#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use objc2::sel;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

    use ropad::core::db::RopadDb;
    use ropad::core::fonts::{
        DEFAULT_FONT_SIZE, EMBEDDED_FONT_BOLD_PS, EMBEDDED_FONT_FAMILY, EMBEDDED_FONT_REGULAR_PS,
    };
    use ropad::core::theme::resolve_theme;
    use ropad::macos::app::{CopyTipToastView, build_main_menu};
    use ropad::macos::card_view::{CardUiState, FOOTER_ACTION_GAP};
    use ropad::macos::feed_view::FeedController;
    use ropad::macos::style::{
        bold_font_for_family, default_bold_font, default_regular_font, list_local_font_families,
        regular_font_for_family,
    };

    let mtm = MainThreadMarker::new().expect("macos_ui must run on OS main thread");
    // Ensure NSApplication singleton is initialized for AppKit views/menus in headless tests
    let _app = NSApplication::sharedApplication(mtm);

    // 0. Embedded JetBrains Mono Regular & Bold fonts + local macOS font family discovery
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

    // 1. Virtualized feed bounds, active-card pinning, search, and soft-delete
    {
        let dir = std::env::temp_dir().join(format!("ropad_macos_ui_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");

        let mut db = RopadDb::open(&db_path).expect("open temp RopadDb");
        let mut card5_id = 0i64;
        for i in 0..200i64 {
            let out = db
                .insert_card(
                    &format!("card #{i}\n虚拟化与动态行高测试内容"),
                    1_734_600_000_000 + i * 1000,
                )
                .expect("insert card");
            if i == 5 {
                card5_id = out.meta.id;
            }
        }

        let palette = resolve_theme(Some("Catppuccin Mocha"), true);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(720.0, 640.0));
        let feed = FeedController::new(mtm, db, None, palette, frame);
        feed.reload_from_db(true);

        assert_eq!(feed.visible_card_count(), 200);
        let mounted_initial = feed.mounted_cell_count();
        assert!(
            mounted_initial > 0 && mounted_initial <= 28,
            "expected bounded mounted cells (1..=28), got {mounted_initial}"
        );

        // Pin card #5 in ExpandedEdit and scroll all the way to the bottom
        feed.enter_edit_for_card(card5_id);
        feed.scroll_to_bottom();
        assert_eq!(feed.active_card(), Some((card5_id, CardUiState::ExpandedEdit)));
        let mounted_with_pin = feed.mounted_cell_count();
        assert!(
            mounted_with_pin <= 29,
            "expected bounded mounted cells with pinned active card (<=29), got {mounted_with_pin}"
        );

        // Search filtering + empty state safety + clear search
        feed.apply_search_query("card #42".to_string());
        assert_eq!(feed.visible_card_count(), 1);
        assert_eq!(feed.active_card(), None);

        feed.apply_search_query("__non_existent_query_xyz__".to_string());
        assert_eq!(feed.visible_card_count(), 0);
        assert_eq!(feed.mounted_cell_count(), 0);

        feed.apply_search_query(String::new());
        assert_eq!(feed.visible_card_count(), 200);

        // Verify scroll_to_bottom converges cleanly even after pasting tall multi-heading CJK cards
        let tall_text =
            "# 超长中文标题与动态折行测试\n".to_string() + &"这是一段在窄窗口中会折成多行的中文长段落内容。".repeat(25);
        feed.insert_pasted_text(&tall_text);
        let vis_rect = feed.scroll_view().contentView().documentVisibleRect();
        let doc_h = feed.document_view().frame().size.height;
        let expected_bottom_y = (doc_h - vis_rect.size.height).max(0.0);
        assert!(
            (vis_rect.origin.y - expected_bottom_y).abs() <= 1.0,
            "scroll_to_bottom must converge to true measured bottom: got y={}, expected={}",
            vis_rect.origin.y,
            expected_bottom_y
        );

        // Verify uniform spacing across all visible bottom-right footer icons (Delete / Expand / Copy)
        let newest_id = 201i64;
        let newest_cell = feed
            .mounted_cell_for_card(newest_id)
            .expect("newest tall card must be mounted at bottom");
        let btn_frames = newest_cell.visible_footer_button_frames();
        assert_eq!(
            btn_frames.len(),
            3,
            "overflowing v1 card must display 3 bottom-right icons (Delete, Expand, Copy)"
        );
        let gap_01 = btn_frames[1].origin.x - (btn_frames[0].origin.x + btn_frames[0].size.width);
        let gap_12 = btn_frames[2].origin.x - (btn_frames[1].origin.x + btn_frames[1].size.width);
        assert!(
            (gap_01 - FOOTER_ACTION_GAP).abs() < 1e-4 && (gap_12 - FOOTER_ACTION_GAP).abs() < 1e-4,
            "bottom-right 3 action icons must have identical spacing ({FOOTER_ACTION_GAP}pt), got {gap_01} and {gap_12}"
        );

        // Verify dynamic font-size configuration persists to SQLite and grows measured card height
        assert_eq!(feed.font_size(), DEFAULT_FONT_SIZE);
        let doc_h_at_14 = feed.document_view().frame().size.height;
        feed.apply_font_size(20.0);
        assert_eq!(feed.font_size(), 20.0);
        assert_eq!(feed.get_setting("font_size").as_deref(), Some("20"));
        let doc_h_at_20 = feed.document_view().frame().size.height;
        assert!(
            doc_h_at_20 > doc_h_at_14,
            "increasing font size from 14pt to 20pt must increase measured feed height ({doc_h_at_20} vs {doc_h_at_14})"
        );
        feed.apply_font_size(DEFAULT_FONT_SIZE);

        // Verify selecting a local macOS font persists to SQLite and switching back restores default
        assert_eq!(feed.font_family(), "");
        feed.apply_font_family("Menlo");
        assert_eq!(feed.font_family(), "Menlo");
        assert_eq!(feed.get_setting("font_family").as_deref(), Some("Menlo"));
        feed.apply_font_family("");
        assert_eq!(feed.font_family(), "");
        assert_eq!(feed.get_setting("font_family").as_deref(), Some(""));

        // Verify clicking Copy fires bottom-right char-count tip toast with exact character count
        let toast = CopyTipToastView::new(mtm, palette);
        let captured_tip: Rc<RefCell<Option<(usize, String)>>> = Rc::new(RefCell::new(None));
        let captured_cb = Rc::clone(&captured_tip);
        let toast_cb = toast.clone();
        feed.set_copy_tip_callback(Box::new(move |cnt, msg| {
            toast_cb.show_tip(
                &msg,
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(760.0, 820.0)),
            );
            *captured_cb.borrow_mut() = Some((cnt, msg));
        }));
        let initial_ids = feed.visible_card_ids();
        let card_a_id = initial_ids[10];
        let card_b_id = initial_ids[20];
        assert_ne!(card_a_id, card5_id);
        assert_ne!(card_b_id, card5_id);

        let expected_chars = tall_text.chars().count();
        let copied_chars = feed.copy_card(newest_id);
        assert_eq!(copied_chars, expected_chars);
        let expected_tip_1 = format!("第1次拷贝，拷贝{expected_chars}字");
        assert_eq!(
            *captured_tip.borrow(),
            Some((expected_chars, expected_tip_1.clone()))
        );
        assert_eq!(toast.visible_tip_text(), Some(expected_tip_1));
        assert_eq!(
            feed.visible_card_ids(),
            initial_ids,
            "1st copy (<= 2) must keep chronological order"
        );

        let copied_chars_2 = feed.copy_card(newest_id);
        assert_eq!(copied_chars_2, expected_chars);
        let expected_tip_2 = format!("第2次拷贝，拷贝{expected_chars}字");
        assert_eq!(
            *captured_tip.borrow(),
            Some((expected_chars, expected_tip_2.clone()))
        );
        assert_eq!(toast.visible_tip_text(), Some(expected_tip_2));
        assert_eq!(
            feed.visible_card_ids(),
            initial_ids,
            "2nd copy (<= 2) must still keep chronological order"
        );

        // Copy two earlier cards > 2 times: card_a (4x) and card_b (3x)
        // Cards with copy_count > 2 move below newest_id sorted low-to-high (3 then 4)
        for _ in 0..4 {
            feed.copy_card(card_a_id);
        }
        for _ in 0..3 {
            feed.copy_card(card_b_id);
        }
        let reordered_ids = feed.visible_card_ids();
        assert_eq!(reordered_ids.len(), initial_ids.len());
        assert_eq!(
            &reordered_ids[reordered_ids.len() - 3..],
            &[newest_id, card_b_id, card_a_id],
            "cards with copy_count > 2 must move below newest_id sorted ascending (3 then 4)"
        );

        // Freshly pasted card (copy_count == 0) must land right above copy_count > 2 cards
        feed.insert_pasted_text("freshly pasted after pinned");
        let after_paste_ids = feed.visible_card_ids();
        assert_eq!(after_paste_ids.len(), initial_ids.len() + 1);
        let pasted_id = after_paste_ids[after_paste_ids.len() - 3];
        assert!(pasted_id > newest_id);
        assert_eq!(
            &after_paste_ids[after_paste_ids.len() - 4..],
            &[newest_id, pasted_id, card_b_id, card_a_id],
            "newly pasted card (copy_count=0) must insert right above pinned (>2) cards"
        );
        toast.cancel_timer();

        // Soft-delete decrements visible cards cleanly
        feed.soft_delete_card_without_prompt(card5_id);
        assert_eq!(feed.visible_card_count(), 201);

        feed.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 2. Responder-chain App & Edit menu verification (target = None)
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
    }

    println!("macos_ui: all AppKit integration assertions passed.");
}
