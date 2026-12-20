use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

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

use crate::core::backup::BackupWorker;
use crate::core::db::{CardMeta, CardVersion, PREVIEW_HEAD_CHARS, RopadDb, card_sort_key};
use crate::core::fenwick::{
    FenwickTree, LruCache, estimate_collapsed_height, needs_full_content_for_collapsed_preview,
};
use crate::core::fonts::{
    clamp_font_size, format_copy_tip, parse_saved_font_family, parse_saved_font_size,
};
use crate::core::markdown::{RenderedMarkdown, render_markdown};
use crate::core::theme::ThemePalette;
use crate::macos::card_view::{
    CARD_CHROME_HEIGHT, CardActionCallbacks, CardCellView, CardUiState, EditorCallbacks,
    SharedCardEditor, card_content_width,
};
use crate::macos::style::{build_markdown_attributed_string, ns_color, regular_font_for_family};

const TOP_PADDING: f64 = 12.0;
const BOTTOM_PADDING: f64 = 52.0;
const OVERSCAN_PX: f64 = 320.0;
const CACHE_CAPACITY: usize = 256;

fn estimated_metrics_for_font(font_size: f64) -> (f64, f64) {
    let avg_char_w = (font_size * 0.62).max(5.0);
    let est_line_h = (font_size * 1.45).ceil().max(15.0);
    (avg_char_w, est_line_h)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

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
            let should_focus_feed = self
                .ivars()
                .controller
                .borrow()
                .upgrade()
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
                ctrl.collapse_active_card(true);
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
                ctrl.on_clip_bounds_changed();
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
// FeedController (single owner of RopadDb + BackupWorker + virtualized pool)
// ---------------------------------------------------------------------------

struct FeedState {
    db: RopadDb,
    backup_worker: Option<BackupWorker>,
    palette: ThemePalette,
    font_size: f64,
    font_family: String,
    search_query: String,
    all_metas: Vec<CardMeta>,
    visible_metas: Vec<CardMeta>,
    id_to_index: HashMap<i64, usize>,
    fenwick: FenwickTree,
    preview_cache: LruCache<String>,
    rendered_cache: LruCache<RenderedMarkdown>,
    mounted_cells: HashMap<i64, Retained<CardCellView>>,
    recycle_pool: Vec<Retained<CardCellView>>,
    active_card: Option<(i64, CardUiState)>,
    last_width: f64,
    chrome_callback: Option<Rc<dyn Fn(usize, bool)>>,
    copy_tip_callback: Option<Rc<dyn Fn(usize, String)>>,
}

pub struct FeedController {
    mtm: MainThreadMarker,
    scroll_view: Retained<NSScrollView>,
    doc_view: Retained<FeedDocumentView>,
    empty_label: Retained<NSTextField>,
    bounds_observer: Retained<FeedBoundsObserver>,
    editor: RefCell<Option<Rc<SharedCardEditor>>>,
    self_weak: RefCell<Weak<FeedController>>,
    in_layout: Cell<bool>,
    state: RefCell<FeedState>,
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
        db: RopadDb,
        backup_worker: Option<BackupWorker>,
        palette: ThemePalette,
        frame: NSRect,
    ) -> Rc<Self> {
        let initial_font_size =
            parse_saved_font_size(db.get_setting("font_size").ok().flatten().as_deref());
        let initial_font_family =
            parse_saved_font_family(db.get_setting("font_family").ok().flatten().as_deref());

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

        let empty_label = NSTextField::labelWithString(
            &NSString::from_str("按 ⌘V 粘贴文字，自动新增卡片"),
            mtm,
        );
        empty_label.setFont(Some(&regular_font_for_family(
            &initial_font_family,
            initial_font_size,
        )));
        empty_label.setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
        empty_label.setAlignment(NSTextAlignment::Center);
        empty_label.setDrawsBackground(false);
        empty_label.setBezeled(false);
        empty_label.setEditable(false);
        empty_label.setSelectable(false);
        empty_label.setHidden(true);
        doc_view.addSubview(&empty_label);

        scroll_view.setDocumentView(Some(&doc_view));
        let clip = scroll_view.contentView();
        clip.setPostsBoundsChangedNotifications(true);

        let bounds_observer = FeedBoundsObserver::new(mtm);

        let ctrl = Rc::new(Self {
            mtm,
            scroll_view: scroll_view.clone(),
            doc_view: doc_view.clone(),
            empty_label,
            bounds_observer: bounds_observer.clone(),
            editor: RefCell::new(None),
            self_weak: RefCell::new(Weak::new()),
            in_layout: Cell::new(false),
            state: RefCell::new(FeedState {
                db,
                backup_worker,
                palette,
                font_size: initial_font_size,
                font_family: initial_font_family.clone(),
                search_query: String::new(),
                all_metas: Vec::new(),
                visible_metas: Vec::new(),
                id_to_index: HashMap::new(),
                fenwick: FenwickTree::from_heights(&[]),
                preview_cache: LruCache::new(CACHE_CAPACITY),
                rendered_cache: LruCache::new(CACHE_CAPACITY),
                mounted_cells: HashMap::new(),
                recycle_pool: Vec::new(),
                active_card: None,
                last_width: initial_w,
                chrome_callback: None,
                copy_tip_callback: None,
            }),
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
                on_text_changed: Rc::new(move |card_id, _text, editor_h| {
                    if let Some(c) = w_change.upgrade() {
                        c.on_editor_text_changed(card_id, editor_h);
                    }
                }),
                on_draft_timer: Rc::new(move |card_id, text| {
                    if let Some(c) = w_draft.upgrade() {
                        c.on_editor_draft_save(card_id, &text);
                    }
                }),
                on_cancel_escape: Rc::new(move || {
                    if let Some(c) = w_cancel.upgrade() {
                        c.finish_edit(true);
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

    pub fn set_chrome_callback(&self, cb: Box<dyn Fn(usize, bool)>) {
        self.state.borrow_mut().chrome_callback = Some(Rc::from(cb));
    }

    pub fn set_copy_tip_callback(&self, cb: Box<dyn Fn(usize, String)>) {
        self.state.borrow_mut().copy_tip_callback = Some(Rc::from(cb));
    }

    pub fn font_size(&self) -> f64 {
        self.state.borrow().font_size
    }

    pub fn font_family(&self) -> String {
        self.state.borrow().font_family.clone()
    }

    pub fn mounted_cell_for_card(&self, card_id: i64) -> Option<Retained<CardCellView>> {
        self.state.borrow().mounted_cells.get(&card_id).cloned()
    }

    fn notify_chrome(&self, count: usize, clear_search: bool) {
        let cb = self.state.borrow().chrome_callback.clone();
        if let Some(cb) = cb {
            cb(count, clear_search);
        }
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.state.borrow().db.get_setting(key).ok().flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.state.borrow().db.set_setting(key, value);
    }

    pub fn visible_card_count(&self) -> usize {
        self.state.borrow().visible_metas.len()
    }

    pub fn visible_card_ids(&self) -> Vec<i64> {
        self.state
            .borrow()
            .visible_metas
            .iter()
            .map(|m| m.id)
            .collect()
    }

    pub fn mounted_cell_count(&self) -> usize {
        self.state.borrow().mounted_cells.len()
    }

    pub fn active_card(&self) -> Option<(i64, CardUiState)> {
        self.state.borrow().active_card
    }

    fn editor(&self) -> Rc<SharedCardEditor> {
        Rc::clone(
            self.editor
                .borrow()
                .as_ref()
                .expect("SharedCardEditor initialized"),
        )
    }

    fn current_feed_width(&self) -> f64 {
        let clip_w = self.scroll_view.contentView().bounds().size.width;
        let doc_w = self.doc_view.frame().size.width;
        if clip_w >= 64.0 {
            clip_w.max(320.0)
        } else {
            doc_w.max(320.0)
        }
    }

    fn rebuild_indices_and_fenwick(st: &mut FeedState, feed_width: f64) {
        st.id_to_index.clear();
        let content_w = card_content_width(feed_width);
        let (avg_char_w, est_line_h) = estimated_metrics_for_font(st.font_size);
        let mut heights = Vec::with_capacity(st.visible_metas.len());
        for (i, meta) in st.visible_metas.iter().enumerate() {
            st.id_to_index.insert(meta.id, i);
            heights.push(estimate_collapsed_height(
                meta.char_count,
                meta.newline_count,
                content_w,
                avg_char_w,
                est_line_h,
                CARD_CHROME_HEIGHT,
            ));
        }
        st.fenwick = FenwickTree::from_heights(&heights);
        st.last_width = feed_width;
    }

    fn rebuild_indices_preserving_heights(st: &mut FeedState, heights_by_id: &HashMap<i64, f64>) {
        st.id_to_index.clear();
        let mut heights = Vec::with_capacity(st.visible_metas.len());
        for (i, meta) in st.visible_metas.iter().enumerate() {
            st.id_to_index.insert(meta.id, i);
            heights.push(
                heights_by_id
                    .get(&meta.id)
                    .copied()
                    .unwrap_or(CARD_CHROME_HEIGHT),
            );
        }
        st.fenwick = FenwickTree::from_heights(&heights);
    }

    fn recycle_all_mounted(&self) {
        let detached: Vec<Retained<CardCellView>> = {
            let mut st = self.state.borrow_mut();
            let cells: Vec<_> = st.mounted_cells.drain().map(|(_, c)| c).collect();
            for c in &cells {
                st.recycle_pool.push(c.clone());
            }
            cells
        };
        for cell in detached {
            cell.cancel_timers();
            cell.removeFromSuperview();
        }
    }

    fn create_card_cell(&self, palette: ThemePalette) -> Retained<CardCellView> {
        let w_body = self.self_weak.borrow().clone();
        let w_toggle = self.self_weak.borrow().clone();
        let w_copy = self.self_weak.borrow().clone();
        let w_delete = self.self_weak.borrow().clone();
        let w_vers = self.self_weak.borrow().clone();
        let w_restore = self.self_weak.borrow().clone();

        CardCellView::new(
            self.mtm,
            palette,
            CardActionCallbacks {
                on_body_click: Rc::new(move |card_id| {
                    if let Some(c) = w_body.upgrade() {
                        c.on_card_body_click(card_id);
                    }
                }),
                on_toggle_expand: Rc::new(move |card_id| {
                    if let Some(c) = w_toggle.upgrade() {
                        c.on_card_toggle_expand(card_id);
                    }
                }),
                on_copy: Rc::new(move |card_id| {
                    if let Some(c) = w_copy.upgrade() {
                        c.on_card_copy(card_id);
                    }
                }),
                on_delete: Rc::new(move |card_id| {
                    if let Some(c) = w_delete.upgrade() {
                        c.confirm_and_soft_delete(card_id);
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
        let existing = self.state.borrow().mounted_cells.get(&card_id).cloned();
        if let Some(cell) = existing {
            return (cell, false);
        }
        let (cell, palette) = {
            let mut st = self.state.borrow_mut();
            let recycled = st.recycle_pool.pop();
            (recycled, st.palette)
        };
        let cell = cell.unwrap_or_else(|| self.create_card_cell(palette));
        self.state
            .borrow_mut()
            .mounted_cells
            .insert(card_id, cell.clone());
        self.doc_view.addSubview(&cell);
        (cell, true)
    }

    pub fn reload_from_db(&self, scroll_to_bottom: bool) {
        let feed_width = self.current_feed_width();
        self.recycle_all_mounted();
        let count = {
            let mut st = self.state.borrow_mut();
            st.active_card = None;
            st.search_query.clear();
            st.preview_cache.clear();
            st.rendered_cache.clear();
            let loaded = st.db.load_visible_metas().unwrap_or_default();
            st.all_metas = loaded.clone();
            st.visible_metas = loaded;
            Self::rebuild_indices_and_fenwick(&mut st, feed_width);
            st.visible_metas.len()
        };
        self.editor().detach();
        self.notify_chrome(count, false);
        self.update_visible_cells(true);
        if scroll_to_bottom {
            self.scroll_to_bottom();
        }
    }

    pub fn scroll_to_bottom(&self) {
        let clip = self.scroll_view.contentView();
        let vis_h = clip.documentVisibleRect().size.height;
        let feed_w = self.current_feed_width();
        // Converge in up to 3 passes so TextKit-measured bottom cards are scrolled cleanly to their true bottom
        for _ in 0..3 {
            let total_before = {
                let st = self.state.borrow();
                (TOP_PADDING + st.fenwick.total() + BOTTOM_PADDING).max(vis_h)
            };
            self.doc_view.setFrameSize(NSSize::new(feed_w, total_before));
            let target_y = (total_before - vis_h).max(0.0);
            clip.scrollToPoint(NSPoint::new(0.0, target_y));
            self.scroll_view.reflectScrolledClipView(&clip);
            self.update_visible_cells(false);

            let total_after = {
                let st = self.state.borrow();
                (TOP_PADDING + st.fenwick.total() + BOTTOM_PADDING).max(vis_h)
            };
            if (total_after - total_before).abs() <= 0.5 {
                let final_y = (total_after - vis_h).max(0.0);
                if (clip.documentVisibleRect().origin.y - final_y).abs() > 0.5 {
                    clip.scrollToPoint(NSPoint::new(0.0, final_y));
                    self.scroll_view.reflectScrolledClipView(&clip);
                }
                break;
            }
        }
    }

    fn scroll_to_y(&self, target_y: f64) {
        let clip = self.scroll_view.contentView();
        let vis_h = clip.documentVisibleRect().size.height;
        let doc_h = self.doc_view.frame().size.height;
        let max_y = (doc_h - vis_h).max(0.0);
        let clamped = target_y.clamp(0.0, max_y);
        clip.scrollToPoint(NSPoint::new(0.0, clamped));
        self.scroll_view.reflectScrolledClipView(&clip);
    }

    fn on_clip_bounds_changed(&self) {
        let clip_w = self.scroll_view.contentView().bounds().size.width;
        let last_w = self.state.borrow().last_width;
        if clip_w >= 64.0 && (clip_w - last_w).abs() >= 1.0 {
            self.on_document_width_changed(clip_w);
        } else {
            self.update_visible_cells(false);
        }
    }

    fn on_document_width_changed(&self, new_width: f64) {
        if new_width < 64.0 {
            return;
        }
        let Some(_guard) = LayoutGuard::try_enter(&self.in_layout) else {
            return;
        };

        let last_w = self.state.borrow().last_width;
        if (new_width - last_w).abs() < 1.0 {
            return;
        }

        let vis_rect = self.scroll_view.contentView().documentVisibleRect();
        let anchor = {
            let st = self.state.borrow();
            if st.visible_metas.is_empty() {
                None
            } else {
                let top_y = (vis_rect.origin.y - TOP_PADDING).max(0.0);
                let idx = st.fenwick.index_at_y(top_y);
                let offset = vis_rect.origin.y - (TOP_PADDING + st.fenwick.prefix_sum(idx));
                Some((idx, offset))
            }
        };

        let pinned_active = {
            let mut st = self.state.borrow_mut();
            Self::rebuild_indices_and_fenwick(&mut st, new_width);
            st.active_card.and_then(|(id, ui_state)| {
                let idx = *st.id_to_index.get(&id)?;
                let cell = st.mounted_cells.get(&id)?.clone();
                Some((idx, ui_state, cell))
            })
        };

        // Re-layout pinned active card even if currently off-screen so its Fenwick height stays exact
        if let Some((idx, ui_state, cell)) = pinned_active {
            let editor_ref = if ui_state == CardUiState::ExpandedEdit {
                Some(self.editor())
            } else {
                None
            };
            let (h, _) = cell.layout_for_width(new_width, editor_ref.as_deref());
            self.state.borrow_mut().fenwick.update_to(idx, h);
        }

        let doc_h = {
            let st = self.state.borrow();
            (TOP_PADDING + st.fenwick.total() + BOTTOM_PADDING).max(vis_rect.size.height)
        };
        self.doc_view.setFrameSize(NSSize::new(new_width, doc_h));

        if let Some((anchor_idx, anchor_offset)) = anchor {
            let new_y = {
                let st = self.state.borrow();
                TOP_PADDING + st.fenwick.prefix_sum(anchor_idx) + anchor_offset
            };
            self.scroll_to_y(new_y);
        }

        drop(_guard);
        self.update_visible_cells(true);

        if let Some((anchor_idx, anchor_offset)) = anchor {
            let new_y = {
                let st = self.state.borrow();
                TOP_PADDING + st.fenwick.prefix_sum(anchor_idx) + anchor_offset
            };
            let _g = LayoutGuard::try_enter(&self.in_layout);
            self.scroll_to_y(new_y);
            drop(_g);
            self.update_visible_cells(false);
        }
    }

    pub fn update_visible_cells(&self, force_rebind: bool) {
        let Some(_guard) = LayoutGuard::try_enter(&self.in_layout) else {
            return;
        };

        let vis_rect = self.scroll_view.contentView().documentVisibleRect();
        let feed_width = self.current_feed_width();

        let is_empty = self.state.borrow().visible_metas.is_empty();
        if is_empty {
            let detached: Vec<Retained<CardCellView>> = {
                let mut st = self.state.borrow_mut();
                let cells: Vec<_> = st.mounted_cells.drain().map(|(_, c)| c).collect();
                for c in &cells {
                    st.recycle_pool.push(c.clone());
                }
                cells
            };
            for cell in detached {
                cell.cancel_timers();
                cell.removeFromSuperview();
            }
            let h = vis_rect.size.height.max(200.0);
            self.doc_view.setFrameSize(NSSize::new(feed_width, h));
            self.empty_label.setFrame(NSRect::new(
                NSPoint::new(24.0, ((h - 24.0) * 0.5).max(20.0)),
                NSSize::new((feed_width - 48.0).max(100.0), 24.0),
            ));
            self.empty_label.setHidden(false);
            return;
        }
        self.empty_label.setHidden(true);

        // Capture top-visible card anchor before TextKit height refinement during normal scrolling
        let scroll_anchor_before = if !force_rebind {
            let st = self.state.borrow();
            let top_y = (vis_rect.origin.y - TOP_PADDING).max(0.0);
            let idx = st.fenwick.index_at_y(top_y);
            Some((idx, st.fenwick.prefix_sum(idx)))
        } else {
            None
        };

        // Run up to 2 coverage passes in case TextKit height shrinkage pulls additional cards into viewport
        for pass in 0..2 {
            let pass_force = force_rebind && pass == 0;
            // 1. Compute visible index range [first_idx..=last_idx] + pinned active card
            let (first_idx, last_idx, active_card, to_recycle, missing_preview_ids) = {
                let mut st = self.state.borrow_mut();
                let count = st.visible_metas.len();
                let min_y = (vis_rect.origin.y - TOP_PADDING - OVERSCAN_PX).max(0.0);
                let max_y =
                    (vis_rect.origin.y + vis_rect.size.height - TOP_PADDING + OVERSCAN_PX).max(0.0);
                let first = st.fenwick.index_at_y(min_y);
                let last = st.fenwick.index_at_y(max_y).min(count - 1);

                let active = st.active_card;
                let pinned_id = active.map(|(id, _)| id);

                let mut wanted: HashSet<i64> = HashSet::with_capacity((last - first + 2).min(64));
                for m in &st.visible_metas[first..=last] {
                    wanted.insert(m.id);
                }
                if let Some(pid) = pinned_id
                    && st.id_to_index.contains_key(&pid)
                {
                    wanted.insert(pid);
                }

                let stale_ids: Vec<i64> = st
                    .mounted_cells
                    .keys()
                    .copied()
                    .filter(|id| !wanted.contains(id))
                    .collect();
                let mut recycled = Vec::with_capacity(stale_ids.len());
                for id in stale_ids {
                    if let Some(cell) = st.mounted_cells.remove(&id) {
                        st.recycle_pool.push(cell.clone());
                        recycled.push(cell);
                    }
                }

                let mut missing = Vec::new();
                for idx in first..=last {
                    let card_id = st.visible_metas[idx].id;
                    if Some(card_id) == pinned_id {
                        continue;
                    }
                    if st.preview_cache.get(card_id).is_none() {
                        missing.push(card_id);
                    }
                }

                (first, last, active, recycled, missing)
            };

            for cell in to_recycle {
                cell.cancel_timers();
                cell.removeFromSuperview();
            }

            // 2. Batch-load missing preview_head entries from SQLite
            if !missing_preview_ids.is_empty() {
                let loaded = self
                    .state
                    .borrow()
                    .db
                    .load_preview_heads(&missing_preview_ids)
                    .unwrap_or_default();
                let mut st = self.state.borrow_mut();
                for (id, head) in loaded {
                    st.preview_cache.insert(id, head);
                }
            }

            // 3. Collect cards to mount/layout (visible slice + pinned active card if outside slice)
            let mut indices_to_process: Vec<usize> = (first_idx..=last_idx).collect();
            if pass == 0
                && let Some((pid, _)) = active_card
                && let Some(&pidx) = self.state.borrow().id_to_index.get(&pid)
                && (pidx < first_idx || pidx > last_idx)
            {
                indices_to_process.push(pidx);
            }

            let editor = self.editor();
            for idx in indices_to_process {
                let (meta, ui_state, palette, font_size, font_family, query) = {
                    let st = self.state.borrow();
                    let Some(meta) = st.visible_metas.get(idx).cloned() else {
                        continue;
                    };
                    let ui_state = match st.active_card {
                        Some((aid, s)) if aid == meta.id => s,
                        _ => CardUiState::CollapsedView,
                    };
                    (
                        meta,
                        ui_state,
                        st.palette,
                        st.font_size,
                        st.font_family.clone(),
                        st.search_query.clone(),
                    )
                };

                let (cell, newly_mounted) = self.acquire_cell(meta.id);
                if !newly_mounted && !pass_force {
                    continue;
                }

                match ui_state {
                    CardUiState::CollapsedView => {
                        let preview_arc: Arc<String> = {
                            let mut st = self.state.borrow_mut();
                            if let Some(p) = st.preview_cache.get(meta.id) {
                                p
                            } else {
                                let full = st.db.load_full_content(meta.id).unwrap_or_default();
                                st.preview_cache.insert(meta.id, full)
                            }
                        };
                        let rendered_arc: Arc<RenderedMarkdown> = {
                            let mut st = self.state.borrow_mut();
                            if let Some(r) = st.rendered_cache.get(meta.id) {
                                r
                            } else {
                                let r = render_markdown(&preview_arc);
                                st.rendered_cache.insert(meta.id, r)
                            }
                        };
                        let attr = build_markdown_attributed_string(
                            &rendered_arc,
                            &query,
                            &palette,
                            font_size,
                            &font_family,
                        );
                        cell.bind(&meta, CardUiState::CollapsedView, Some(&attr), palette);
                        let (mut measured_h, overflowed) = cell.layout_for_width(feed_width, None);

                        if needs_full_content_for_collapsed_preview(
                            meta.char_count,
                            &preview_arc,
                            overflowed,
                        ) {
                            let full = self
                                .state
                                .borrow()
                                .db
                                .load_full_content(meta.id)
                                .unwrap_or_default();
                            let rendered_full = render_markdown(&full);
                            let attr_full = build_markdown_attributed_string(
                                &rendered_full,
                                &query,
                                &palette,
                                font_size,
                                &font_family,
                            );
                            {
                                let mut st = self.state.borrow_mut();
                                st.preview_cache.insert(meta.id, full);
                                st.rendered_cache.insert(meta.id, rendered_full);
                            }
                            cell.bind(&meta, CardUiState::CollapsedView, Some(&attr_full), palette);
                            let (h2, _) = cell.layout_for_width(feed_width, None);
                            measured_h = h2;
                        }

                        let mut st = self.state.borrow_mut();
                        if (measured_h - st.fenwick.height_at(idx)).abs() > 0.5 {
                            st.fenwick.update_to(idx, measured_h);
                        }
                    }
                    CardUiState::ExpandedView => {
                        let full = self
                            .state
                            .borrow()
                            .db
                            .load_full_content(meta.id)
                            .unwrap_or_default();
                        let rendered_full = render_markdown(&full);
                        let attr = build_markdown_attributed_string(
                            &rendered_full,
                            &query,
                            &palette,
                            font_size,
                            &font_family,
                        );
                        cell.bind(&meta, CardUiState::ExpandedView, Some(&attr), palette);
                        let (measured_h, _) = cell.layout_for_width(feed_width, None);
                        let mut st = self.state.borrow_mut();
                        if (measured_h - st.fenwick.height_at(idx)).abs() > 0.5 {
                            st.fenwick.update_to(idx, measured_h);
                        }
                    }
                    CardUiState::ExpandedEdit => {
                        cell.bind(&meta, CardUiState::ExpandedEdit, None, palette);
                        let (measured_h, _) = cell.layout_for_width(feed_width, Some(&editor));
                        let mut st = self.state.borrow_mut();
                        if (measured_h - st.fenwick.height_at(idx)).abs() > 0.5 {
                            st.fenwick.update_to(idx, measured_h);
                        }
                    }
                }
            }

            let needs_more_coverage = {
                let st = self.state.borrow();
                let count = st.visible_metas.len();
                let max_y =
                    (vis_rect.origin.y + vis_rect.size.height - TOP_PADDING + OVERSCAN_PX).max(0.0);
                let new_last = st.fenwick.index_at_y(max_y).min(count - 1);
                new_last > last_idx
            };
            if !needs_more_coverage {
                break;
            }
        }

        // 4. Sync document height and position every mounted cell
        let (doc_h, frames_to_apply): (f64, Vec<(Retained<CardCellView>, NSRect)>) = {
            let st = self.state.borrow();
            let total_h = (TOP_PADDING + st.fenwick.total() + BOTTOM_PADDING)
                .max(vis_rect.size.height.max(200.0));
            let mut frames = Vec::with_capacity(st.mounted_cells.len());
            for (&id, cell) in &st.mounted_cells {
                if let Some(&idx) = st.id_to_index.get(&id) {
                    let y = TOP_PADDING + st.fenwick.prefix_sum(idx);
                    let h = st.fenwick.height_at(idx);
                    frames.push((
                        cell.clone(),
                        NSRect::new(NSPoint::new(0.0, y), NSSize::new(feed_width, h)),
                    ));
                }
            }
            (total_h, frames)
        };

        let cur_doc = self.doc_view.frame().size;
        if (cur_doc.width - feed_width).abs() > 0.5 || (cur_doc.height - doc_h).abs() > 0.5 {
            self.doc_view.setFrameSize(NSSize::new(feed_width, doc_h));
        }
        for (cell, rect) in frames_to_apply {
            cell.setFrame(rect);
        }

        // Compensate scroll offset if off-screen cards above the top visible card changed height
        if let Some((anchor_idx, prefix_before)) = scroll_anchor_before {
            let prefix_after = self.state.borrow().fenwick.prefix_sum(anchor_idx);
            let delta = prefix_after - prefix_before;
            if delta.abs() > 0.5 {
                self.scroll_to_y(vis_rect.origin.y + delta);
            }
        }
    }

    // -----------------------------------------------------------------------
    // 3-State Card Machine, Editing, Search, Paste, Restore & Soft-Delete
    // -----------------------------------------------------------------------

    fn on_card_body_click(&self, card_id: i64) {
        let current_active = self.state.borrow().active_card;
        match current_active {
            Some((aid, CardUiState::ExpandedEdit)) if aid == card_id => return,
            Some((aid, CardUiState::ExpandedView)) if aid == card_id => {
                self.enter_edit_for_card(card_id);
                return;
            }
            _ => {}
        }

        let overflowed = self
            .state
            .borrow()
            .mounted_cells
            .get(&card_id)
            .map(|c| c.overflowed_10_lines())
            .unwrap_or(false);

        // Anchor to clicked card's viewport offset before collapsing any other active card
        let vis_top_before = self.scroll_view.contentView().documentVisibleRect().origin.y;
        let rel_y_before = self.card_top_y(card_id).map(|y| y - vis_top_before);

        if current_active.is_some() {
            self.collapse_active_card(false);
            if let (Some(rel_y), Some(new_card_y)) = (rel_y_before, self.card_top_y(card_id)) {
                self.scroll_to_y(new_card_y - rel_y);
            }
        }

        if overflowed {
            self.enter_expanded_view(card_id);
        } else {
            self.enter_edit_for_card(card_id);
        }
    }

    fn on_card_toggle_expand(&self, card_id: i64) {
        let current_active = self.state.borrow().active_card;
        match current_active {
            Some((aid, CardUiState::ExpandedEdit)) if aid == card_id => {
                self.finish_edit(true);
            }
            Some((aid, CardUiState::ExpandedView)) if aid == card_id => {
                self.collapse_active_card(true);
            }
            _ => {
                let vis_top_before = self.scroll_view.contentView().documentVisibleRect().origin.y;
                let rel_y_before = self.card_top_y(card_id).map(|y| y - vis_top_before);

                if current_active.is_some() {
                    self.collapse_active_card(false);
                    if let (Some(rel_y), Some(new_card_y)) = (rel_y_before, self.card_top_y(card_id))
                    {
                        self.scroll_to_y(new_card_y - rel_y);
                    }
                }
                self.enter_expanded_view(card_id);
            }
        }
    }

    fn card_top_y(&self, card_id: i64) -> Option<f64> {
        let st = self.state.borrow();
        let &idx = st.id_to_index.get(&card_id)?;
        Some(TOP_PADDING + st.fenwick.prefix_sum(idx))
    }

    fn enter_expanded_view(&self, card_id: i64) {
        self.state.borrow_mut().active_card = Some((card_id, CardUiState::ExpandedView));
        self.update_visible_cells(true);
        if let Some(win) = self.doc_view.window() {
            let _ = win.makeFirstResponder(Some(&self.doc_view));
        }
    }

    pub fn enter_edit_for_card(&self, card_id: i64) {
        let current_active = self.state.borrow().active_card;
        if let Some((aid, CardUiState::ExpandedEdit)) = current_active {
            if aid == card_id {
                return;
            }
            self.finish_edit(false);
        }

        let (full_text, palette, font_size, font_family) = {
            let st = self.state.borrow();
            let text = st.db.load_full_content(card_id).unwrap_or_default();
            (text, st.palette, st.font_size, st.font_family.clone())
        };

        let feed_width = self.current_feed_width();
        let editor = self.editor();
        let _ = editor.bind(
            card_id,
            &full_text,
            card_content_width(feed_width),
            &palette,
            font_size,
            &font_family,
        );

        self.state.borrow_mut().active_card = Some((card_id, CardUiState::ExpandedEdit));
        self.update_visible_cells(true);
        editor.clear_undo_history();

        if let Some(win) = self.doc_view.window() {
            let _ = win.makeFirstResponder(Some(editor.view()));
        }
    }

    fn on_editor_text_changed(&self, card_id: i64, editor_h: f64) {
        let feed_width = self.current_feed_width();
        let new_card_h = CARD_CHROME_HEIGHT + editor_h;
        let updated = {
            let mut st = self.state.borrow_mut();
            if st.active_card != Some((card_id, CardUiState::ExpandedEdit)) {
                return;
            }
            if let Some(&idx) = st.id_to_index.get(&card_id) {
                st.fenwick.update_to(idx, new_card_h);
                true
            } else {
                false
            }
        };
        if updated {
            let cell_opt = self.state.borrow().mounted_cells.get(&card_id).cloned();
            if let Some(cell) = cell_opt {
                let editor = self.editor();
                let _ = cell.layout_for_width(feed_width, Some(&editor));
            }
            self.update_visible_cells(false);
        }
    }

    fn on_editor_draft_save(&self, card_id: i64, draft: &str) {
        let _ = self.state.borrow().db.save_draft(card_id, draft);
    }

    pub fn save_active_edit_version(&self) {
        let active = self.state.borrow().active_card;
        let Some((card_id, CardUiState::ExpandedEdit)) = active else {
            return;
        };
        let editor = self.editor();
        editor.cancel_draft_timer();
        let live_text = editor.current_text();

        let outcome = {
            let mut st = self.state.borrow_mut();
            match st.db.finish_edit(card_id, &live_text, now_ms()) {
                Ok(fin) => {
                    if let Some(&idx) = st.id_to_index.get(&card_id) {
                        st.visible_metas[idx] = fin.meta.clone();
                    }
                    if let Some(slot) = st.all_metas.iter_mut().find(|m| m.id == card_id) {
                        *slot = fin.meta.clone();
                    }
                    st.preview_cache.remove(card_id);
                    st.rendered_cache.remove(card_id);
                    Some(fin)
                }
                Err(e) => {
                    eprintln!("ropad: failed to save card {card_id}: {e}");
                    None
                }
            }
        };
        if outcome.is_some() {
            self.update_visible_cells(true);
        }
    }

    pub fn finish_edit(&self, restore_feed_focus: bool) {
        let active = self.state.borrow().active_card;
        let Some((card_id, CardUiState::ExpandedEdit)) = active else {
            if restore_feed_focus
                && let Some(win) = self.doc_view.window()
            {
                let _ = win.makeFirstResponder(Some(&self.doc_view));
            }
            return;
        };

        let editor = self.editor();
        let vis_top = self.scroll_view.contentView().documentVisibleRect().origin.y;
        let card_top_before = self.card_top_y(card_id);
        let live_text = editor.current_text();

        // Commit SQLite transaction BEFORE detaching editor so I/O failures never discard live text
        let (version_created, active_query) = {
            let mut st = self.state.borrow_mut();
            let fin = match st.db.finish_edit(card_id, &live_text, now_ms()) {
                Ok(fin) => fin,
                Err(e) => {
                    eprintln!("ropad: failed to save card {card_id}: {e}");
                    return;
                }
            };
            if let Some(&idx) = st.id_to_index.get(&card_id) {
                st.visible_metas[idx] = fin.meta.clone();
            }
            if let Some(slot) = st.all_metas.iter_mut().find(|m| m.id == card_id) {
                *slot = fin.meta;
            }
            st.preview_cache.remove(card_id);
            st.rendered_cache.remove(card_id);
            st.active_card = None;
            (fin.version_created, st.search_query.clone())
        };

        editor.cancel_draft_timer();
        editor.detach();

        if version_created && !active_query.trim().is_empty() {
            self.refresh_active_search_results();
        } else {
            self.update_visible_cells(true);
            // If collapsing a tall card whose top was scrolled above viewport, scroll back to its top
            if let Some(top_y) = card_top_before
                && top_y < vis_top
                && let Some(new_top) = self.card_top_y(card_id)
            {
                self.scroll_to_y((new_top - TOP_PADDING).max(0.0));
                self.update_visible_cells(false);
            }
        }

        if restore_feed_focus
            && let Some(win) = self.doc_view.window()
        {
            let _ = win.makeFirstResponder(Some(&self.doc_view));
        }
    }

    pub fn collapse_active_card(&self, restore_feed_focus: bool) {
        let active = self.state.borrow().active_card;
        match active {
            Some((_, CardUiState::ExpandedEdit)) => {
                self.finish_edit(restore_feed_focus);
            }
            Some((card_id, CardUiState::ExpandedView)) => {
                let vis_top = self.scroll_view.contentView().documentVisibleRect().origin.y;
                let card_top_before = self.card_top_y(card_id);

                self.state.borrow_mut().active_card = None;
                self.update_visible_cells(true);

                if let Some(top_y) = card_top_before
                    && top_y < vis_top
                    && let Some(new_top) = self.card_top_y(card_id)
                {
                    self.scroll_to_y((new_top - TOP_PADDING).max(0.0));
                    self.update_visible_cells(false);
                }

                if restore_feed_focus
                    && let Some(win) = self.doc_view.window()
                {
                    let _ = win.makeFirstResponder(Some(&self.doc_view));
                }
            }
            None | Some((_, CardUiState::CollapsedView)) => {
                if restore_feed_focus
                    && let Some(win) = self.doc_view.window()
                {
                    let _ = win.makeFirstResponder(Some(&self.doc_view));
                }
            }
        }
    }

    pub fn copy_card(&self, card_id: i64) -> usize {
        self.on_card_copy(card_id)
    }

    fn on_card_copy(&self, card_id: i64) -> usize {
        let active = self.state.borrow().active_card;
        let text = if active == Some((card_id, CardUiState::ExpandedEdit)) {
            self.editor().current_text()
        } else {
            let mut st = self.state.borrow_mut();
            let small_enough = st
                .id_to_index
                .get(&card_id)
                .and_then(|&idx| st.visible_metas.get(idx))
                .map(|m| m.char_count <= PREVIEW_HEAD_CHARS)
                .unwrap_or(false);
            if small_enough
                && let Some(cached) = st.preview_cache.get(card_id)
            {
                (*cached).clone()
            } else {
                st.db.load_full_content(card_id).unwrap_or_default()
            }
        };

        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        let ns = NSString::from_str(&text);
        let _ = pb.setString_forType(&ns, unsafe { NSPasteboardTypeString });

        let (copy_count, order_changed) = {
            let mut st = self.state.borrow_mut();
            let copy_count = st.db.increment_copy_count(card_id).unwrap_or(1);
            if let Some(m) = st.all_metas.iter_mut().find(|m| m.id == card_id) {
                m.copy_count = copy_count;
            }
            if let Some(&idx) = st.id_to_index.get(&card_id)
                && let Some(m) = st.visible_metas.get_mut(idx)
            {
                m.copy_count = copy_count;
            }
            st.all_metas.sort_by_key(card_sort_key);

            let order_changed = !st.visible_metas.is_sorted_by_key(card_sort_key);
            if order_changed {
                let heights_by_id: HashMap<i64, f64> = st
                    .visible_metas
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (m.id, st.fenwick.height_at(i)))
                    .collect();
                st.visible_metas.sort_by_key(card_sort_key);
                Self::rebuild_indices_preserving_heights(&mut st, &heights_by_id);
            }
            (copy_count, order_changed)
        };

        if order_changed {
            self.update_visible_cells(true);
        }

        if let Some(cell) = self.state.borrow().mounted_cells.get(&card_id).cloned() {
            cell.flash_copied_icon();
        }

        let (char_count, tip_text) = format_copy_tip(&text, copy_count);
        let tip_cb = self.state.borrow().copy_tip_callback.clone();
        if let Some(cb) = tip_cb {
            cb(char_count, tip_text);
        }
        char_count
    }

    fn list_versions_for_card(&self, card_id: i64) -> Vec<CardVersion> {
        self.state
            .borrow()
            .db
            .list_versions(card_id)
            .unwrap_or_default()
    }

    fn restore_card_version(&self, card_id: i64, version_num: i64) {
        self.collapse_active_card(true);
        let (restored_ok, active_query) = {
            let mut st = self.state.borrow_mut();
            let res = st.db.restore_version(card_id, version_num, now_ms()).ok();
            if let Some(ref meta) = res {
                if let Some(&idx) = st.id_to_index.get(&card_id) {
                    st.visible_metas[idx] = meta.clone();
                }
                if let Some(slot) = st.all_metas.iter_mut().find(|m| m.id == card_id) {
                    *slot = meta.clone();
                }
                st.preview_cache.remove(card_id);
                st.rendered_cache.remove(card_id);
            }
            (res.is_some(), st.search_query.clone())
        };

        if restored_ok {
            if !active_query.trim().is_empty() {
                self.refresh_active_search_results();
            } else {
                self.update_visible_cells(true);
            }
        }
    }

    pub fn confirm_and_soft_delete(&self, card_id: i64) {
        self.collapse_active_card(true);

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
            self.soft_delete_card_without_prompt(card_id);
        }
    }

    pub fn soft_delete_card_without_prompt(&self, card_id: i64) {
        if self.state.borrow().active_card.map(|(id, _)| id) == Some(card_id) {
            self.finish_edit(false);
            self.state.borrow_mut().active_card = None;
        }

        let feed_width = self.current_feed_width();
        let (detached_cell, new_count) = {
            let mut st = self.state.borrow_mut();
            if st.db.soft_delete_card(card_id, now_ms()).is_err() {
                return;
            }
            st.preview_cache.remove(card_id);
            st.rendered_cache.remove(card_id);
            let detached = st.mounted_cells.remove(&card_id).inspect(|c| {
                st.recycle_pool.push(c.clone());
            });
            st.all_metas.retain(|m| m.id != card_id);
            st.visible_metas.retain(|m| m.id != card_id);
            Self::rebuild_indices_and_fenwick(&mut st, feed_width);
            (detached, st.visible_metas.len())
        };

        if let Some(cell) = detached_cell {
            cell.cancel_timers();
            cell.removeFromSuperview();
        }
        self.notify_chrome(new_count, false);
        self.update_visible_cells(true);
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
        self.insert_pasted_text(&text);
    }

    pub fn insert_pasted_text(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.collapse_active_card(true);

        let feed_width = self.current_feed_width();
        let (was_searching, needs_rebind, new_idx, new_count) = {
            let mut st = self.state.borrow_mut();
            let Ok(outcome) = st.db.insert_card(text, now_ms()) else {
                return;
            };
            if outcome.should_trigger_backup
                && let Some(ref worker) = st.backup_worker
            {
                worker.trigger();
            }

            let new_id = outcome.meta.id;
            st.all_metas.push(outcome.meta.clone());
            st.all_metas.sort_by_key(card_sort_key);

            if !st.search_query.trim().is_empty() {
                st.search_query.clear();
                st.rendered_cache.clear();
                st.visible_metas = st.all_metas.clone();
                Self::rebuild_indices_and_fenwick(&mut st, feed_width);
                let new_idx = st
                    .id_to_index
                    .get(&new_id)
                    .copied()
                    .unwrap_or_else(|| st.visible_metas.len().saturating_sub(1));
                (true, true, new_idx, st.visible_metas.len())
            } else {
                let (avg_char_w, est_line_h) = estimated_metrics_for_font(st.font_size);
                let est_h = estimate_collapsed_height(
                    outcome.meta.char_count,
                    outcome.meta.newline_count,
                    card_content_width(feed_width),
                    avg_char_w,
                    est_line_h,
                    CARD_CHROME_HEIGHT,
                );
                let append_at_end = st
                    .visible_metas
                    .last()
                    .is_none_or(|last| card_sort_key(last) <= card_sort_key(&outcome.meta));
                if append_at_end {
                    let idx = st.visible_metas.len();
                    st.id_to_index.insert(new_id, idx);
                    st.visible_metas.push(outcome.meta);
                    st.fenwick.push(est_h);
                    (false, false, idx, st.visible_metas.len())
                } else {
                    let mut heights_by_id: HashMap<i64, f64> = st
                        .visible_metas
                        .iter()
                        .enumerate()
                        .map(|(i, m)| (m.id, st.fenwick.height_at(i)))
                        .collect();
                    heights_by_id.insert(new_id, est_h);
                    st.visible_metas.push(outcome.meta);
                    st.visible_metas.sort_by_key(card_sort_key);
                    Self::rebuild_indices_preserving_heights(&mut st, &heights_by_id);
                    let new_idx = st
                        .id_to_index
                        .get(&new_id)
                        .copied()
                        .unwrap_or_else(|| st.visible_metas.len().saturating_sub(1));
                    (false, true, new_idx, st.visible_metas.len())
                }
            }
        };

        if was_searching {
            self.recycle_all_mounted();
        }
        if needs_rebind {
            self.update_visible_cells(true);
        }
        self.notify_chrome(new_count, was_searching);
        if new_idx + 1 == new_count {
            self.scroll_to_bottom();
        } else {
            let vis_h = self
                .scroll_view
                .contentView()
                .documentVisibleRect()
                .size
                .height;
            let target_y = {
                let st = self.state.borrow();
                let card_bottom =
                    TOP_PADDING + st.fenwick.prefix_sum(new_idx) + st.fenwick.height_at(new_idx);
                (card_bottom - vis_h).max(0.0)
            };
            self.scroll_to_y(target_y);
            self.update_visible_cells(false);
        }
    }

    fn refresh_active_search_results(&self) {
        self.recycle_all_mounted();
        let feed_width = self.current_feed_width();
        let count = {
            let mut st = self.state.borrow_mut();
            st.rendered_cache.clear();
            let matched_ids: HashSet<i64> = st
                .db
                .search_visible_ids(&st.search_query)
                .unwrap_or_default()
                .into_iter()
                .collect();
            st.visible_metas = st
                .all_metas
                .iter()
                .filter(|m| matched_ids.contains(&m.id))
                .cloned()
                .collect();
            Self::rebuild_indices_and_fenwick(&mut st, feed_width);
            st.visible_metas.len()
        };
        self.notify_chrome(count, false);
        self.update_visible_cells(true);
    }

    pub fn apply_search_query(&self, query: String) {
        // Keep focus on NSSearchField (restore_feed_focus = false)
        self.collapse_active_card(false);
        self.recycle_all_mounted();

        let feed_width = self.current_feed_width();
        let (is_cleared, count) = {
            let mut st = self.state.borrow_mut();
            st.search_query = query;
            st.rendered_cache.clear();

            let cleared = st.search_query.trim().is_empty();
            if cleared {
                st.visible_metas = st.all_metas.clone();
            } else {
                let matched_ids: HashSet<i64> = st
                    .db
                    .search_visible_ids(&st.search_query)
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                st.visible_metas = st
                    .all_metas
                    .iter()
                    .filter(|m| matched_ids.contains(&m.id))
                    .cloned()
                    .collect();
            }
            Self::rebuild_indices_and_fenwick(&mut st, feed_width);
            (cleared, st.visible_metas.len())
        };

        self.notify_chrome(count, false);
        if is_cleared {
            self.update_visible_cells(true);
            self.scroll_to_bottom();
        } else {
            self.scroll_to_y(0.0);
            self.update_visible_cells(true);
        }
    }

    pub fn apply_theme(&self, palette: ThemePalette) {
        let (font_size, font_family) = {
            let mut st = self.state.borrow_mut();
            st.palette = palette;
            (st.font_size, st.font_family.clone())
        };
        self.scroll_view
            .setBackgroundColor(&ns_color(palette.window_bg, 1.0));
        self.empty_label
            .setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
        self.editor().apply_style(&palette, font_size, &font_family);
        self.update_visible_cells(true);
    }

    pub fn apply_font_size(&self, requested_size: f64) {
        let new_size = clamp_font_size(requested_size);
        let current = self.state.borrow().font_size;
        if (new_size - current).abs() < 0.1 {
            return;
        }
        self.set_setting("font_size", &format!("{}", new_size as u32));
        self.state.borrow_mut().font_size = new_size;
        self.reflow_for_typography_change();
    }

    pub fn apply_font_family(&self, requested_family: &str) {
        let normalized = parse_saved_font_family(Some(requested_family));
        if self.state.borrow().font_family == normalized {
            return;
        }
        self.set_setting("font_family", &normalized);
        self.state.borrow_mut().font_family = normalized;
        self.reflow_for_typography_change();
    }

    fn reflow_for_typography_change(&self) {
        let feed_width = self.current_feed_width();
        let vis_rect = self.scroll_view.contentView().documentVisibleRect();
        let anchor = {
            let st = self.state.borrow();
            if st.visible_metas.is_empty() {
                None
            } else {
                let top_y = (vis_rect.origin.y - TOP_PADDING).max(0.0);
                let idx = st.fenwick.index_at_y(top_y);
                let offset = vis_rect.origin.y - (TOP_PADDING + st.fenwick.prefix_sum(idx));
                Some((idx, offset))
            }
        };

        let (palette, font_size, font_family, pinned_active) = {
            let mut st = self.state.borrow_mut();
            Self::rebuild_indices_and_fenwick(&mut st, feed_width);
            let pinned = st.active_card.and_then(|(id, ui_state)| {
                let idx = *st.id_to_index.get(&id)?;
                let cell = st.mounted_cells.get(&id)?.clone();
                Some((idx, ui_state, cell))
            });
            (st.palette, st.font_size, st.font_family.clone(), pinned)
        };

        self.empty_label
            .setFont(Some(&regular_font_for_family(&font_family, font_size)));
        self.editor().apply_style(&palette, font_size, &font_family);

        if let Some((idx, ui_state, cell)) = pinned_active {
            let editor_ref = if ui_state == CardUiState::ExpandedEdit {
                Some(self.editor())
            } else {
                None
            };
            let (h, _) = cell.layout_for_width(feed_width, editor_ref.as_deref());
            self.state.borrow_mut().fenwick.update_to(idx, h);
        }

        self.update_visible_cells(true);

        if let Some((anchor_idx, anchor_offset)) = anchor {
            let new_y = {
                let st = self.state.borrow();
                TOP_PADDING + st.fenwick.prefix_sum(anchor_idx) + anchor_offset
            };
            let _g = LayoutGuard::try_enter(&self.in_layout);
            self.scroll_to_y(new_y);
            drop(_g);
            self.update_visible_cells(false);
        }
    }

    pub fn shutdown(&self) {
        self.finish_edit(false);
        let worker = self.state.borrow_mut().backup_worker.take();
        if let Some(w) = worker {
            w.shutdown();
        }
    }
}
