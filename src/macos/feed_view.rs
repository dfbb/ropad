use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSAutoresizingMaskOptions, NSBorderType,
    NSEvent, NSPasteboard, NSPasteboardTypeString, NSScrollView, NSTextAlignment, NSTextField,
    NSView, NSViewBoundsDidChangeNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString,
};

use crate::core::db::CardVersion;
use crate::core::feed::{
    CardMeasurement, CardUiState, ChromeState, CopiedCard, Feed, FeedMode, FocusTarget, Viewport,
    ViewportPlan, card_content_width,
};
use crate::core::fonts::{clamp_font_size, parse_saved_font_family};
use crate::core::theme::ThemePalette;
use crate::macos::card_view::{
    CardActionCallbacks, CardCellView, EditorCallbacks, SharedCardEditor,
};
use crate::macos::style::{
    build_markdown_attributed_string, make_static_label, ns_color, regular_font_for_family,
};

struct LayoutGuard<'a>(&'a Cell<bool>);

impl<'a> LayoutGuard<'a> {
    fn try_enter(flag: &'a Cell<bool>) -> Option<Self> {
        if flag.get() {
            None
        } else {
            flag.set(true);
            Some(Self(flag))
        }
    }
}

impl Drop for LayoutGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

// ---------------------------------------------------------------------------
// FeedDocumentView (flipped NSView inside NSScrollView)
// ---------------------------------------------------------------------------

pub struct FeedDocIvars {
    controller: RefCell<Weak<FeedController>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadFeedDocumentView"]
    #[ivars = FeedDocIvars]
    pub struct FeedDocumentView;

    unsafe impl NSObjectProtocol for FeedDocumentView {}

    impl FeedDocumentView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let ctrl = self.ivars().controller.borrow().upgrade();
            let should_focus_feed = ctrl
                .map(|c| !matches!(c.active_card(), Some((_, CardUiState::ExpandedEdit))))
                .unwrap_or(true);
            if should_focus_feed
                && let Some(win) = self.window()
            {
                let _ = win.makeFirstResponder(Some(self));
            }
            unsafe {
                let _: () = msg_send![super(self), mouseDown: event];
            }
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, new_size: NSSize) {
            unsafe {
                let _: () = msg_send![super(self), setFrameSize: new_size];
            }
            let ctrl = self.ivars().controller.borrow().upgrade();
            if let Some(ctrl) = ctrl {
                ctrl.on_document_width_changed(new_size.width);
            }
        }

        #[unsafe(method(paste:))]
        fn paste_action(&self, _sender: Option<&AnyObject>) {
            let ctrl = self.ivars().controller.borrow().upgrade();
            if let Some(ctrl) = ctrl {
                ctrl.paste_new_card_from_clipboard();
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            let ctrl = self.ivars().controller.borrow().upgrade();
            if let Some(ctrl) = ctrl {
                ctrl.handle_escape();
            }
        }
    }
);

impl FeedDocumentView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(FeedDocIvars {
            controller: RefCell::new(Weak::new()),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn attach_controller(&self, ctrl: &Rc<FeedController>) {
        *self.ivars().controller.borrow_mut() = Rc::downgrade(ctrl);
    }
}

// ---------------------------------------------------------------------------
// FeedBoundsObserver (NSViewBoundsDidChangeNotification observer)
// ---------------------------------------------------------------------------

struct BoundsObserverIvars {
    controller: RefCell<Weak<FeedController>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadFeedBoundsObserver"]
    #[ivars = BoundsObserverIvars]
    struct FeedBoundsObserver;

    unsafe impl NSObjectProtocol for FeedBoundsObserver {}

    impl FeedBoundsObserver {
        #[unsafe(method(onBoundsChanged:))]
        fn on_bounds_changed(&self, _notification: &NSNotification) {
            let ctrl = self.ivars().controller.borrow().upgrade();
            if let Some(ctrl) = ctrl {
                ctrl.sync_viewport();
            }
        }
    }
);

impl FeedBoundsObserver {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(BoundsObserverIvars {
            controller: RefCell::new(Weak::new()),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn attach_controller(&self, ctrl: &Rc<FeedController>) {
        *self.ivars().controller.borrow_mut() = Rc::downgrade(ctrl);
    }
}

// ---------------------------------------------------------------------------
// FeedController (thin AppKit adapter over core::feed::Feed)
// ---------------------------------------------------------------------------

struct FeedCallbacks {
    chrome: Option<Rc<dyn Fn(ChromeState)>>,
    status_toast: Option<Rc<dyn Fn(String)>>,
}

pub struct FeedController {
    mtm: MainThreadMarker,
    feed: RefCell<Feed>,
    scroll_view: Retained<NSScrollView>,
    doc_view: Retained<FeedDocumentView>,
    empty_label: Retained<NSTextField>,
    bounds_observer: Retained<FeedBoundsObserver>,
    editor: RefCell<Option<Rc<SharedCardEditor>>>,
    mounted_cells: RefCell<HashMap<i64, Retained<CardCellView>>>,
    recycle_pool: RefCell<Vec<Retained<CardCellView>>>,
    callbacks: RefCell<FeedCallbacks>,
    self_weak: RefCell<Weak<FeedController>>,
    palette: Cell<ThemePalette>,
    font_size: Cell<f64>,
    font_family: RefCell<String>,
    last_layout_width: Cell<f64>,
    last_editor_generation: Cell<Option<u64>>,
    last_editor_height: Cell<f64>,
    editor_height_dirty: Cell<bool>,
    in_layout: Cell<bool>,
}

impl Drop for FeedController {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        let observer: &AnyObject = &self.bounds_observer;
        unsafe {
            center.removeObserver(observer);
        }
    }
}

impl FeedController {
    pub fn new(
        mtm: MainThreadMarker,
        mut feed: Feed,
        palette: ThemePalette,
        initial_font_size: f64,
        initial_font_family: &str,
        frame: NSRect,
    ) -> Rc<Self> {
        let initial_font_size = clamp_font_size(initial_font_size);
        let initial_font_family = parse_saved_font_family(Some(initial_font_family));

        let scroll_view = NSScrollView::initWithFrame(mtm.alloc(), frame);
        scroll_view.setHasVerticalScroller(true);
        scroll_view.setHasHorizontalScroller(false);
        scroll_view.setAutohidesScrollers(true);
        scroll_view.setBorderType(NSBorderType::NoBorder);
        scroll_view.setDrawsBackground(true);
        scroll_view.setBackgroundColor(&ns_color(palette.window_bg, 1.0));
        scroll_view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );

        let initial_w = frame.size.width.max(320.0);
        let initial_h = frame.size.height.max(200.0);
        let doc_view = FeedDocumentView::new(
            mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(initial_w, initial_h)),
        );
        doc_view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);

        let empty_label = make_static_label(
            mtm,
            "",
            &regular_font_for_family(&initial_font_family, initial_font_size),
            &ns_color(palette.fg_muted, 1.0),
        );
        empty_label.setAlignment(NSTextAlignment::Center);
        empty_label.setHidden(true);
        doc_view.addSubview(&empty_label);

        scroll_view.setDocumentView(Some(&doc_view));
        let clip = scroll_view.contentView();
        clip.setPostsBoundsChangedNotifications(true);

        let bounds_observer = FeedBoundsObserver::new(mtm);

        feed.set_typography(initial_font_size, &initial_font_family);
        feed.set_viewport(Viewport {
            width: initial_w,
            top_y: 0.0,
            height: initial_h,
        });

        let ctrl = Rc::new(Self {
            mtm,
            feed: RefCell::new(feed),
            scroll_view: scroll_view.clone(),
            doc_view: doc_view.clone(),
            empty_label,
            bounds_observer: bounds_observer.clone(),
            editor: RefCell::new(None),
            mounted_cells: RefCell::new(HashMap::new()),
            recycle_pool: RefCell::new(Vec::new()),
            callbacks: RefCell::new(FeedCallbacks {
                chrome: None,
                status_toast: None,
            }),
            self_weak: RefCell::new(Weak::new()),
            palette: Cell::new(palette),
            font_size: Cell::new(initial_font_size),
            font_family: RefCell::new(initial_font_family.clone()),
            last_layout_width: Cell::new(initial_w),
            last_editor_generation: Cell::new(None),
            last_editor_height: Cell::new(24.0),
            editor_height_dirty: Cell::new(false),
            in_layout: Cell::new(false),
        });

        *ctrl.self_weak.borrow_mut() = Rc::downgrade(&ctrl);
        doc_view.attach_controller(&ctrl);
        bounds_observer.attach_controller(&ctrl);

        let w_change = Rc::downgrade(&ctrl);
        let w_draft = Rc::downgrade(&ctrl);
        let w_cancel = Rc::downgrade(&ctrl);
        let editor = Rc::new(SharedCardEditor::new(
            mtm,
            EditorCallbacks {
                on_text_changed: Rc::new(move |card_id, text, editor_h| {
                    if let Some(c) = w_change.upgrade() {
                        c.on_editor_text_changed(card_id, &text, editor_h);
                    }
                }),
                on_draft_timer: Rc::new(move |card_id, text| {
                    if let Some(c) = w_draft.upgrade() {
                        c.on_editor_draft_save(card_id, &text);
                    }
                }),
                on_cancel_escape: Rc::new(move || {
                    if let Some(c) = w_cancel.upgrade() {
                        c.collapse_active_card();
                    }
                }),
            },
            initial_font_size,
            &initial_font_family,
        ));
        *ctrl.editor.borrow_mut() = Some(editor);

        let center = NSNotificationCenter::defaultCenter();
        let obs_obj: &AnyObject = &bounds_observer;
        let clip_obj: &AnyObject = &clip;
        unsafe {
            center.addObserver_selector_name_object(
                obs_obj,
                sel!(onBoundsChanged:),
                Some(NSViewBoundsDidChangeNotification),
                Some(clip_obj),
            );
        }

        ctrl
    }

    pub fn scroll_view(&self) -> &NSScrollView {
        &self.scroll_view
    }

    pub fn document_view(&self) -> &FeedDocumentView {
        &self.doc_view
    }

    pub fn set_chrome_callback(&self, cb: Box<dyn Fn(ChromeState)>) {
        self.callbacks.borrow_mut().chrome = Some(Rc::from(cb));
    }

    pub fn set_status_toast_callback(&self, cb: Box<dyn Fn(String)>) {
        self.callbacks.borrow_mut().status_toast = Some(Rc::from(cb));
    }

    pub fn active_card(&self) -> Option<(i64, CardUiState)> {
        self.feed.borrow().active_card()
    }

    pub fn mounted_cell_count(&self) -> usize {
        self.mounted_cells.borrow().len()
    }

    pub fn mounted_cell_for_card(&self, card_id: i64) -> Option<Retained<CardCellView>> {
        self.mounted_cells.borrow().get(&card_id).cloned()
    }

    pub fn is_editor_attached(&self) -> bool {
        unsafe { self.editor().view().superview() }.is_some()
    }

    pub fn is_editor_attached_to(&self, card_id: i64) -> bool {
        let Some(cell) = self.mounted_cell_for_card(card_id) else {
            return false;
        };
        let cell_view: &NSView = &cell;
        let editor = self.editor();
        unsafe { editor.view().superview() }
            .is_some_and(|sv| std::ptr::eq(&*sv as *const NSView, cell_view as *const NSView))
    }

    fn editor(&self) -> Rc<SharedCardEditor> {
        Rc::clone(
            self.editor
                .borrow()
                .as_ref()
                .expect("SharedCardEditor initialized"),
        )
    }

    fn read_viewport(&self) -> Viewport {
        let clip = self.scroll_view.contentView();
        let vis = clip.documentVisibleRect();
        let clip_w = clip.bounds().size.width;
        let width = if clip_w >= 64.0 {
            clip_w.max(320.0)
        } else {
            self.doc_view.frame().size.width.max(320.0)
        };
        Viewport {
            width,
            top_y: vis.origin.y.max(0.0),
            height: vis.size.height.max(0.0),
        }
    }

    fn scroll_to_y(&self, target_y: f64) {
        let clip = self.scroll_view.contentView();
        let vis_h = clip.documentVisibleRect().size.height;
        let doc_h = self.doc_view.frame().size.height;
        let max_y = (doc_h - vis_h).max(0.0);
        clip.scrollToPoint(NSPoint::new(0.0, target_y.clamp(0.0, max_y)));
        self.scroll_view.reflectScrolledClipView(&clip);
    }

    fn on_document_width_changed(&self, new_width: f64) {
        if new_width < 64.0 {
            return;
        }
        self.sync_viewport();
    }

    pub fn sync_viewport(&self) {
        let Some(_guard) = LayoutGuard::try_enter(&self.in_layout) else {
            return;
        };
        let vp = self.read_viewport();
        self.feed.borrow_mut().set_viewport(vp);
        let mut cycle_pass = 0u8;
        for _ in 0..16 {
            let plan = self.feed.borrow_mut().pull_viewport_plan();
            let measured = self.apply_plan(&plan, vp.width);
            if self.feed.borrow_mut().report_measurements(&measured) {
                cycle_pass += 1;
                continue;
            }
            if cycle_pass == 2 && !measured.is_empty() {
                cycle_pass = 0;
                continue;
            }
            break;
        }
    }

    fn apply_plan(&self, plan: &ViewportPlan, feed_width: f64) -> Vec<CardMeasurement> {
        let detached: Vec<Retained<CardCellView>> = {
            let mut mounted = self.mounted_cells.borrow_mut();
            let mut pool = self.recycle_pool.borrow_mut();
            let mut out = Vec::new();
            for id in &plan.unmount_ids {
                if let Some(cell) = mounted.remove(id) {
                    pool.push(cell.clone());
                    out.push(cell);
                }
            }
            out
        };
        for cell in detached {
            cell.cancel_timers();
            cell.removeFromSuperview();
        }

        let vis_h = self
            .scroll_view
            .contentView()
            .documentVisibleRect()
            .size
            .height;
        if let Some(msg) = plan.empty_message {
            let h = vis_h.max(200.0);
            self.doc_view.setFrameSize(NSSize::new(feed_width, h));
            self.empty_label.setStringValue(&NSString::from_str(msg));
            self.empty_label.setFrame(NSRect::new(
                NSPoint::new(24.0, ((h - 24.0) * 0.5).max(20.0)),
                NSSize::new((feed_width - 48.0).max(100.0), 24.0),
            ));
            self.empty_label.setHidden(false);
        } else {
            self.empty_label.setHidden(true);
            self.doc_view
                .setFrameSize(NSSize::new(feed_width, plan.document_height.max(vis_h)));
        }

        if let Some(target_y) = plan.scroll_to_y {
            self.scroll_to_y(target_y);
        }

        let width_changed = (feed_width - self.last_layout_width.get()).abs() >= 1.0;
        let editor_height_dirty = self.editor_height_dirty.replace(false);
        let palette = self.palette.get();
        let font_size = self.font_size.get();
        let font_family = self.font_family.borrow().clone();
        let editor = self.editor();
        let mut editor_h = self.last_editor_height.get();

        if plan.editor_session.is_none() {
            if self.last_editor_generation.replace(None).is_some() {
                editor.detach();
                self.last_editor_height.set(24.0);
                editor_h = 24.0;
            }
        } else if let Some(session) = &plan.editor_session
            && self.last_editor_generation.get() == Some(session.generation)
            && (width_changed || editor_height_dirty)
        {
            let h = editor.layout_for_width(card_content_width(feed_width));
            self.last_editor_height.set(h);
            editor_h = h;
        }

        let search_query = if plan
            .cards
            .iter()
            .any(|c| c.content.as_ref().is_some_and(|ct| ct.body.is_some()))
        {
            self.feed.borrow().search_query().to_string()
        } else {
            String::new()
        };

        let mut measured = Vec::new();
        for card_plan in &plan.cards {
            let (cell, is_new) = self.acquire_cell(card_plan.card_id);
            if card_plan.rebind
                && let Some(content) = &card_plan.content
            {
                if let Some(rendered) = &content.body {
                    let attr = build_markdown_attributed_string(
                        rendered,
                        &search_query,
                        &palette,
                        font_size,
                        &font_family,
                    );
                    cell.bind(
                        &content.meta,
                        content.ui_state,
                        content.is_deleted_mode,
                        Some(&attr),
                        palette,
                    );
                } else {
                    cell.bind(
                        &content.meta,
                        content.ui_state,
                        content.is_deleted_mode,
                        None,
                        palette,
                    );
                }
            }

            let is_editor_card = plan
                .editor_session
                .as_ref()
                .is_some_and(|s| s.card_id == card_plan.card_id);
            let mut attached_now = false;
            if let Some(session) = &plan.editor_session
                && session.card_id == card_plan.card_id
                && self.last_editor_generation.get() != Some(session.generation)
            {
                let h = editor.bind(
                    session.card_id,
                    &session.text,
                    card_content_width(feed_width),
                    &palette,
                    font_size,
                    &font_family,
                );
                cell.attach_editor(&editor);
                self.last_editor_generation.set(Some(session.generation));
                self.last_editor_height.set(h);
                editor_h = h;
                attached_now = true;
            }

            let needs_layout = is_new
                || card_plan.rebind
                || width_changed
                || (is_editor_card && (editor_height_dirty || attached_now));
            if needs_layout {
                let ed_h_arg = if is_editor_card {
                    Some(editor_h)
                } else {
                    None
                };
                let (measured_h, overflowed) = cell.layout_for_width(feed_width, ed_h_arg);
                cell.setFrame(NSRect::new(
                    NSPoint::new(0.0, card_plan.y),
                    NSSize::new(feed_width, measured_h),
                ));
                measured.push(CardMeasurement {
                    card_id: card_plan.card_id,
                    height: measured_h,
                    overflowed_10_lines: overflowed,
                });
            } else {
                cell.setFrame(NSRect::new(
                    NSPoint::new(0.0, card_plan.y),
                    NSSize::new(feed_width, card_plan.height),
                ));
            }
        }
        self.last_layout_width.set(feed_width);

        if let Some(focus) = plan.focus
            && let Some(win) = self.doc_view.window()
        {
            match focus {
                FocusTarget::Feed => {
                    let _ = win.makeFirstResponder(Some(&self.doc_view));
                }
                FocusTarget::Editor => {
                    let _ = win.makeFirstResponder(Some(editor.view()));
                }
            }
        }

        if let Some(chrome) = plan.chrome {
            let cb = self.callbacks.borrow().chrome.clone();
            if let Some(cb) = cb {
                cb(chrome);
            }
        }

        measured
    }

    fn create_card_cell(&self, palette: ThemePalette) -> Retained<CardCellView> {
        let w_body = self.self_weak.borrow().clone();
        let w_toggle = self.self_weak.borrow().clone();
        let w_copy = self.self_weak.borrow().clone();
        let w_delete = self.self_weak.borrow().clone();
        let w_restore_deleted = self.self_weak.borrow().clone();
        let w_vers = self.self_weak.borrow().clone();
        let w_restore = self.self_weak.borrow().clone();

        CardCellView::new(
            self.mtm,
            palette,
            CardActionCallbacks {
                on_body_click: Rc::new(move |card_id| {
                    if let Some(c) = w_body.upgrade() {
                        c.click_card_body(card_id);
                    }
                }),
                on_toggle_expand: Rc::new(move |card_id| {
                    if let Some(c) = w_toggle.upgrade() {
                        c.toggle_card_expand(card_id);
                    }
                }),
                on_copy: Rc::new(move |card_id| {
                    if let Some(c) = w_copy.upgrade() {
                        let _ = c.copy_card(card_id);
                    }
                }),
                on_delete: Rc::new(move |card_id| {
                    if let Some(c) = w_delete.upgrade() {
                        c.confirm_and_soft_delete(card_id);
                    }
                }),
                on_restore_deleted: Rc::new(move |card_id| {
                    if let Some(c) = w_restore_deleted.upgrade() {
                        c.restore_deleted_card(card_id);
                    }
                }),
                on_request_versions: Rc::new(move |card_id| {
                    w_vers
                        .upgrade()
                        .map(|c| c.list_versions_for_card(card_id))
                        .unwrap_or_default()
                }),
                on_restore_version: Rc::new(move |card_id, version_num| {
                    if let Some(c) = w_restore.upgrade() {
                        c.restore_card_version(card_id, version_num);
                    }
                }),
            },
        )
    }

    fn acquire_cell(&self, card_id: i64) -> (Retained<CardCellView>, bool) {
        if let Some(existing) = self.mounted_cells.borrow().get(&card_id).cloned() {
            return (existing, false);
        }
        let recycled = self.recycle_pool.borrow_mut().pop();
        let cell = recycled.unwrap_or_else(|| self.create_card_cell(self.palette.get()));
        self.mounted_cells
            .borrow_mut()
            .insert(card_id, cell.clone());
        self.doc_view.addSubview(&cell);
        (cell, true)
    }

    fn flush_editor_buffer_if_editing(&self) {
        if matches!(
            self.feed.borrow().active_card(),
            Some((_, CardUiState::ExpandedEdit))
        ) {
            let text = self.editor().current_text();
            self.feed.borrow_mut().update_edit_buffer(&text);
        }
    }

    fn on_editor_text_changed(&self, card_id: i64, text: &str, editor_h: f64) {
        if self.feed.borrow().active_card() != Some((card_id, CardUiState::ExpandedEdit)) {
            return;
        }
        self.feed.borrow_mut().update_edit_buffer(text);
        if (editor_h - self.last_editor_height.get()).abs() > 0.5 {
            self.last_editor_height.set(editor_h);
            self.editor_height_dirty.set(true);
            self.sync_viewport();
        }
    }

    fn on_editor_draft_save(&self, card_id: i64, text: &str) {
        if self.feed.borrow().active_card() != Some((card_id, CardUiState::ExpandedEdit)) {
            return;
        }
        self.feed.borrow_mut().update_edit_buffer(text);
        if let Err(e) = self.feed.borrow_mut().save_draft() {
            eprintln!("ropad: failed to save draft for card {card_id}: {e}");
        }
    }

    pub fn reload_from_db(&self, scroll_to_bottom: bool) {
        if let Err(e) = self.feed.borrow_mut().reload() {
            eprintln!("ropad: failed to reload feed: {e}");
            return;
        }
        if scroll_to_bottom {
            self.feed.borrow_mut().scroll_to_bottom();
        }
        self.sync_viewport();
    }

    pub fn toggle_recycle_bin(&self) -> FeedMode {
        self.flush_editor_buffer_if_editing();
        let res = self.feed.borrow_mut().toggle_recycle_bin();
        match res {
            Ok(mode) => {
                self.sync_viewport();
                mode
            }
            Err(e) => {
                eprintln!("ropad: failed to toggle recycle bin: {e}");
                self.feed.borrow().mode()
            }
        }
    }

    pub fn click_card_body(&self, card_id: i64) {
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self.feed.borrow_mut().click_card_body(card_id) {
            eprintln!("ropad: failed to handle card body click for {card_id}: {e}");
            return;
        }
        self.sync_viewport();
    }

    fn toggle_card_expand(&self, card_id: i64) {
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self.feed.borrow_mut().toggle_card_expand(card_id) {
            eprintln!("ropad: failed to toggle expand for card {card_id}: {e}");
            return;
        }
        self.sync_viewport();
    }

    pub fn save_active_edit_version(&self) {
        if !matches!(
            self.feed.borrow().active_card(),
            Some((_, CardUiState::ExpandedEdit))
        ) {
            return;
        }
        let editor = self.editor();
        editor.cancel_draft_timer();
        let text = editor.current_text();
        self.feed.borrow_mut().update_edit_buffer(&text);
        if let Err(e) = self.feed.borrow_mut().save_version() {
            eprintln!("ropad: failed to save card version: {e}");
            return;
        }
        self.sync_viewport();
    }

    pub fn collapse_active_card(&self) {
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self.feed.borrow_mut().collapse_active_card() {
            eprintln!("ropad: failed to collapse active card: {e}");
            return;
        }
        self.sync_viewport();
    }

    pub fn handle_escape(&self) {
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self.feed.borrow_mut().escape() {
            eprintln!("ropad: failed to handle escape: {e}");
            return;
        }
        self.sync_viewport();
    }

    pub fn copy_card(&self, card_id: i64) -> Option<CopiedCard> {
        self.flush_editor_buffer_if_editing();
        let res = self.feed.borrow_mut().copy_card(card_id);
        match res {
            Ok(copied) => {
                let pb = NSPasteboard::generalPasteboard();
                pb.clearContents();
                let ns = NSString::from_str(&copied.text);
                let _ = pb.setString_forType(&ns, unsafe { NSPasteboardTypeString });
                self.sync_viewport();
                if let Some(cell) = self.mounted_cell_for_card(card_id) {
                    cell.flash_copied_icon();
                }
                let cb = self.callbacks.borrow().status_toast.clone();
                if let Some(cb) = cb {
                    cb(copied.toast.text.clone());
                }
                Some(copied)
            }
            Err(e) => {
                eprintln!("ropad: failed to copy card {card_id}: {e}");
                None
            }
        }
    }

    fn list_versions_for_card(&self, card_id: i64) -> Vec<CardVersion> {
        match self.feed.borrow().list_versions(card_id) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("ropad: failed to list versions for card {card_id}: {e}");
                Vec::new()
            }
        }
    }

    fn restore_card_version(&self, card_id: i64, version_num: i64) {
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self
            .feed
            .borrow_mut()
            .restore_version(card_id, version_num)
        {
            eprintln!("ropad: failed to restore version {version_num} for card {card_id}: {e}");
            return;
        }
        self.sync_viewport();
    }

    fn confirm_and_soft_delete(&self, card_id: i64) {
        self.collapse_active_card();

        let alert = NSAlert::new(self.mtm);
        alert.setAlertStyle(NSAlertStyle::Warning);
        alert.setMessageText(&NSString::from_str("确认删除这张卡片吗？"));
        alert.setInformativeText(&NSString::from_str(
            "卡片将不再显示，但原始数据与所有历史版本仍永久保留在数据库中。",
        ));
        // Cancel first so Return defaults to safe cancel; Confirm Delete is second button
        let _ = alert.addButtonWithTitle(&NSString::from_str("取消"));
        let _ = alert.addButtonWithTitle(&NSString::from_str("确认删除"));

        if alert.runModal() == NSAlertSecondButtonReturn {
            self.flush_editor_buffer_if_editing();
            if let Err(e) = self.feed.borrow_mut().soft_delete_card(card_id) {
                eprintln!("ropad: failed to soft-delete card {card_id}: {e}");
                return;
            }
            self.sync_viewport();
        }
    }

    fn restore_deleted_card(&self, card_id: i64) {
        let res = self.feed.borrow_mut().restore_deleted_card(card_id);
        match res {
            Ok(toast_opt) => {
                self.sync_viewport();
                if let Some(toast) = toast_opt {
                    let cb = self.callbacks.borrow().status_toast.clone();
                    if let Some(cb) = cb {
                        cb(toast.text);
                    }
                }
            }
            Err(e) => eprintln!("ropad: failed to restore card {card_id}: {e}"),
        }
    }

    pub fn paste_new_card_from_clipboard(&self) {
        let pb = NSPasteboard::generalPasteboard();
        let Some(ns_str) = pb.stringForType(unsafe { NSPasteboardTypeString }) else {
            return;
        };
        let text = ns_str.to_string();
        if text.is_empty() {
            return;
        }
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self.feed.borrow_mut().paste_text(&text) {
            eprintln!("ropad: failed to paste card: {e}");
            return;
        }
        self.sync_viewport();
    }

    pub fn create_blank_card_and_edit(&self) {
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self.feed.borrow_mut().create_blank_card() {
            eprintln!("ropad: failed to create blank card: {e}");
            return;
        }
        self.sync_viewport();
    }

    pub fn apply_search_query(&self, query: String) {
        self.flush_editor_buffer_if_editing();
        if let Err(e) = self.feed.borrow_mut().set_search_query(&query) {
            eprintln!("ropad: failed to apply search query: {e}");
            return;
        }
        self.sync_viewport();
    }

    pub fn apply_theme(&self, palette: ThemePalette) {
        self.palette.set(palette);
        self.scroll_view
            .setBackgroundColor(&ns_color(palette.window_bg, 1.0));
        self.empty_label
            .setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
        let font_family = self.font_family.borrow().clone();
        self.editor()
            .apply_style(&palette, self.font_size.get(), &font_family);
        self.feed.borrow_mut().invalidate_appearance();
        self.sync_viewport();
    }

    pub fn apply_font_size(&self, requested_size: f64) {
        let new_size = clamp_font_size(requested_size);
        if (new_size - self.font_size.get()).abs() < 0.1 {
            return;
        }
        self.font_size.set(new_size);
        self.apply_typography_change();
    }

    pub fn apply_font_family(&self, requested_family: &str) {
        let normalized = parse_saved_font_family(Some(requested_family));
        if *self.font_family.borrow() == normalized {
            return;
        }
        *self.font_family.borrow_mut() = normalized;
        self.apply_typography_change();
    }

    fn apply_typography_change(&self) {
        let palette = self.palette.get();
        let font_size = self.font_size.get();
        let font_family = self.font_family.borrow().clone();
        self.empty_label
            .setFont(Some(&regular_font_for_family(&font_family, font_size)));
        let editor = self.editor();
        editor.apply_style(&palette, font_size, &font_family);
        if matches!(
            self.feed.borrow().active_card(),
            Some((_, CardUiState::ExpandedEdit))
        ) {
            let h = editor.layout_for_width(card_content_width(self.read_viewport().width));
            self.last_editor_height.set(h);
            self.editor_height_dirty.set(true);
        }
        self.feed.borrow_mut().set_typography(font_size, &font_family);
        self.sync_viewport();
    }

    pub fn shutdown(&self) {
        self.flush_editor_buffer_if_editing();
        self.editor().cancel_draft_timer();
        if let Err(e) = self.feed.borrow_mut().shutdown() {
            eprintln!("ropad: failed to shut down feed cleanly: {e}");
        }
    }
}
