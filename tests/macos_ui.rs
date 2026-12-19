#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use objc2::sel;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

    use ropad::core::db::RopadDb;
    use ropad::core::theme::resolve_theme;
    use ropad::macos::app::build_main_menu;
    use ropad::macos::card_view::CardUiState;
    use ropad::macos::feed_view::FeedController;

    let mtm = MainThreadMarker::new().expect("macos_ui must run on OS main thread");
    // Ensure NSApplication singleton is initialized for AppKit views/menus in headless tests
    let _app = NSApplication::sharedApplication(mtm);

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
        feed.insert_pasted_text(&("# 超长中文标题与动态折行测试\n".to_string() + &"这是一段在窄窗口中会折成多行的中文长段落内容。".repeat(25)));
        let vis_rect = feed.scroll_view().contentView().documentVisibleRect();
        let doc_h = feed.document_view().frame().size.height;
        let expected_bottom_y = (doc_h - vis_rect.size.height).max(0.0);
        assert!(
            (vis_rect.origin.y - expected_bottom_y).abs() <= 1.0,
            "scroll_to_bottom must converge to true measured bottom: got y={}, expected={}",
            vis_rect.origin.y,
            expected_bottom_y
        );

        // Soft-delete decrements visible cards cleanly
        feed.soft_delete_card_without_prompt(card5_id);
        assert_eq!(feed.visible_card_count(), 200);

        feed.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 2. Responder-chain Edit menu verification (target = None)
    {
        let main_menu = build_main_menu(mtm);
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
