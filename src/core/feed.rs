use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::core::backup::BackupWorker;
use crate::core::db::{CardMeta, CardVersion, PREVIEW_HEAD_CHARS, RopadDb, card_sort_key};
use crate::core::fenwick::{FenwickTree, LruCache, estimate_collapsed_height};
use crate::core::fonts::{DEFAULT_FONT_SIZE, clamp_font_size, parse_saved_font_family};
use crate::core::markdown::{RenderedMarkdown, render_markdown};

pub const CARD_OUTER_MARGIN_X: f64 = 16.0;
pub const CARD_OUTER_GAP_Y: f64 = 10.0;
pub const CARD_PADDING_X: f64 = 14.0;
pub const CARD_HEADER_HEIGHT: f64 = 28.0;
pub const CARD_BODY_TOP_GAP: f64 = 6.0;
pub const CARD_BODY_BOTTOM_GAP: f64 = 6.0;
pub const CARD_FOOTER_HEIGHT: f64 = 30.0;
pub const CARD_CHROME_HEIGHT: f64 = CARD_HEADER_HEIGHT
    + CARD_BODY_TOP_GAP
    + CARD_BODY_BOTTOM_GAP
    + CARD_FOOTER_HEIGHT
    + CARD_OUTER_GAP_Y;

pub fn card_content_width(feed_width: f64) -> f64 {
    (feed_width - 2.0 * CARD_OUTER_MARGIN_X - 2.0 * CARD_PADDING_X).max(64.0)
}

fn format_copy_toast(text: &str, copy_count: u64) -> (usize, String) {
    let char_count = text.chars().count();
    (char_count, format!("第{copy_count}次拷贝，拷贝{char_count}字"))
}

fn needs_full_content_for_collapsed_preview(
    char_count: usize,
    preview_head: &str,
    preview_overflowed_10_lines: bool,
) -> bool {
    char_count > PREVIEW_HEAD_CHARS
        && (!preview_overflowed_10_lines
            || crate::core::markdown::has_unclosed_markdown_link_or_image(preview_head))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardUiState {
    CollapsedView,
    ExpandedView,
    ExpandedEdit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedMode {
    Normal,
    RecycleBin,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f64,
    pub top_y: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    Feed,
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChromeState {
    pub mode: FeedMode,
    pub visible_count: usize,
    pub clear_search: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewportPlan {
    pub document_height: f64,
    pub scroll_to_y: Option<f64>,
    pub unmount_ids: Vec<i64>,
    pub cards: Vec<CardPlan>,
    pub editor_session: Option<EditorSession>,
    pub focus: Option<FocusTarget>,
    pub chrome: Option<ChromeState>,
    pub empty_message: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CardPlan {
    pub card_id: i64,
    pub y: f64,
    pub height: f64,
    pub rebind: bool,
    pub content: Option<CardContent>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CardContent {
    pub meta: CardMeta,
    pub ui_state: CardUiState,
    pub is_deleted_mode: bool,
    pub body: Option<Arc<RenderedMarkdown>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSession {
    pub card_id: i64,
    pub text: String,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardMeasurement {
    pub card_id: i64,
    pub height: f64,
    pub overflowed_10_lines: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiedCard {
    pub text: String,
    pub char_count: usize,
    pub toast: StatusToast,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusToast {
    pub text: String,
}

const TOP_PADDING: f64 = 12.0;
const BOTTOM_PADDING: f64 = 52.0;
const OVERSCAN_PX: f64 = 320.0;
const CACHE_CAPACITY: usize = 256;

#[derive(Debug, Clone, Copy)]
enum PendingScroll {
    Top,
    Bottom,
    Exact(f64),
    ReflowAnchor { idx: usize, offset: f64 },
    CardOffset { card_id: i64, rel_y: f64 },
    CardTopMinusPadding { card_id: i64 },
    CardIntoView { card_id: i64 },
}

fn estimated_metrics_for_font(font_size: f64) -> (f64, f64) {
    let avg_char_w = (font_size * 0.62).max(5.0);
    let est_line_h = (font_size * 1.45).ceil().max(15.0);
    (avg_char_w, est_line_h)
}

fn system_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy)]
struct ScrollAnchor {
    idx: usize,
    prefix_before: f64,
    top_y: f64,
}

pub struct Feed {
    db: Rc<RefCell<RopadDb>>,
    backup_worker: Option<BackupWorker>,
    clock: Rc<dyn Fn() -> i64>,
    viewport: Viewport,
    font_size: f64,
    font_family: String,
    mode: FeedMode,
    search_query: String,
    all_metas: Vec<CardMeta>,
    visible_metas: Vec<CardMeta>,
    id_to_index: HashMap<i64, usize>,
    fenwick: FenwickTree,
    preview_cache: LruCache<String>,
    rendered_cache: LruCache<RenderedMarkdown>,
    full_preview_loaded: HashSet<i64>,
    overflowed_by_id: HashMap<i64, bool>,
    next_gen: u64,
    all_dirty_gen: u64,
    card_generations: HashMap<i64, u64>,
    mounted_generations: HashMap<i64, u64>,
    active_card: Option<(i64, CardUiState)>,
    edit_buffer: Option<String>,
    edit_dirty_for_search: bool,
    editor_generation: u64,
    pending_focus: Option<FocusTarget>,
    pending_chrome: Option<ChromeState>,
    pending_scroll: Option<PendingScroll>,
    converging_scroll: Option<PendingScroll>,
    convergence_passes: u8,
    last_scroll_total: Option<f64>,
    last_scroll_target_y: Option<f64>,
    last_scroll_anchor: Option<ScrollAnchor>,
    last_visible_slice_end: Option<usize>,
}

impl Feed {
    pub fn new(db: Rc<RefCell<RopadDb>>) -> rusqlite::Result<Self> {
        let mut feed = Self {
            db,
            backup_worker: None,
            clock: Rc::new(system_now_ms),
            viewport: Viewport {
                width: 760.0,
                top_y: 0.0,
                height: 640.0,
            },
            font_size: DEFAULT_FONT_SIZE,
            font_family: String::new(),
            mode: FeedMode::Normal,
            search_query: String::new(),
            all_metas: Vec::new(),
            visible_metas: Vec::new(),
            id_to_index: HashMap::new(),
            fenwick: FenwickTree::from_heights(&[]),
            preview_cache: LruCache::new(CACHE_CAPACITY),
            rendered_cache: LruCache::new(CACHE_CAPACITY),
            full_preview_loaded: HashSet::new(),
            overflowed_by_id: HashMap::new(),
            next_gen: 1,
            all_dirty_gen: 0,
            card_generations: HashMap::new(),
            mounted_generations: HashMap::new(),
            active_card: None,
            edit_buffer: None,
            edit_dirty_for_search: false,
            editor_generation: 0,
            pending_focus: None,
            pending_chrome: None,
            pending_scroll: None,
            converging_scroll: None,
            convergence_passes: 0,
            last_scroll_total: None,
            last_scroll_target_y: None,
            last_scroll_anchor: None,
            last_visible_slice_end: None,
        };
        feed.reload()?;
        Ok(feed)
    }

    pub fn in_memory() -> Self {
        let db = Rc::new(RefCell::new(
            RopadDb::open_in_memory().expect("open :memory: RopadDb"),
        ));
        let tick = Cell::new(1_700_000_000_000_i64);
        Self::new(db)
            .expect("initialize in-memory Feed")
            .with_clock(move || {
                let ts = tick.get();
                tick.set(ts + 1_000);
                ts
            })
    }

    pub fn with_backup(mut self, worker: BackupWorker) -> Self {
        self.backup_worker = Some(worker);
        self
    }

    pub fn with_clock(mut self, clock: impl Fn() -> i64 + 'static) -> Self {
        self.clock = Rc::new(clock);
        self
    }

    pub fn with_viewport(mut self, viewport: Viewport) -> Self {
        self.set_viewport(viewport);
        self
    }

    fn effective_gen(&self, card_id: i64) -> u64 {
        self.card_generations
            .get(&card_id)
            .copied()
            .unwrap_or(0)
            .max(self.all_dirty_gen)
    }

    fn mark_dirty(&mut self, card_id: i64) {
        self.next_gen += 1;
        self.card_generations.insert(card_id, self.next_gen);
    }

    fn mark_all_dirty(&mut self) {
        self.next_gen += 1;
        self.all_dirty_gen = self.next_gen;
    }

    fn document_height(&self) -> f64 {
        if self.visible_metas.is_empty() {
            self.viewport.height.max(200.0)
        } else {
            (TOP_PADDING + self.fenwick.total() + BOTTOM_PADDING)
                .max(self.viewport.height.max(200.0))
        }
    }

    fn card_top_y(&self, card_id: i64) -> Option<f64> {
        let &idx = self.id_to_index.get(&card_id)?;
        Some(TOP_PADDING + self.fenwick.prefix_sum(idx))
    }

    fn queue_scroll(&mut self, scroll: PendingScroll) {
        self.pending_scroll = Some(scroll);
        self.converging_scroll = None;
        self.convergence_passes = 0;
        self.last_scroll_target_y = None;
    }

    fn capture_reflow_anchor(&self) -> Option<(usize, f64)> {
        if self.visible_metas.is_empty() {
            return None;
        }
        let top_y = (self.viewport.top_y - TOP_PADDING).max(0.0);
        let idx = self.fenwick.index_at_y(top_y);
        let offset = self.viewport.top_y - (TOP_PADDING + self.fenwick.prefix_sum(idx));
        Some((idx, offset))
    }

    fn compute_scroll_target(&self, scroll: PendingScroll) -> Option<f64> {
        let doc_h = self.document_height();
        let max_y = (doc_h - self.viewport.height).max(0.0);
        match scroll {
            PendingScroll::Top => Some(0.0),
            PendingScroll::Bottom => Some(max_y),
            PendingScroll::Exact(y) => Some(y.clamp(0.0, max_y)),
            PendingScroll::ReflowAnchor { idx, offset } => {
                if self.visible_metas.is_empty() {
                    None
                } else {
                    let clamped_idx = idx.min(self.visible_metas.len() - 1);
                    let y = TOP_PADDING + self.fenwick.prefix_sum(clamped_idx) + offset;
                    Some(y.clamp(0.0, max_y))
                }
            }
            PendingScroll::CardOffset { card_id, rel_y } => {
                self.card_top_y(card_id).map(|y| (y - rel_y).clamp(0.0, max_y))
            }
            PendingScroll::CardTopMinusPadding { card_id } => self
                .card_top_y(card_id)
                .map(|y| (y - TOP_PADDING).max(0.0).clamp(0.0, max_y)),
            PendingScroll::CardIntoView { card_id } => {
                let &idx = self.id_to_index.get(&card_id)?;
                let card_bottom =
                    TOP_PADDING + self.fenwick.prefix_sum(idx) + self.fenwick.height_at(idx);
                Some((card_bottom + BOTTOM_PADDING - self.viewport.height).clamp(0.0, max_y))
            }
        }
    }

    fn estimate_height(&self, meta: &CardMeta) -> f64 {
        let (avg_char_w, est_line_h) = estimated_metrics_for_font(self.font_size);
        estimate_collapsed_height(
            meta.char_count,
            meta.newline_count,
            card_content_width(self.viewport.width),
            avg_char_w,
            est_line_h,
            CARD_CHROME_HEIGHT,
        )
    }

    fn rebuild_indices_and_fenwick(&mut self) {
        self.id_to_index.clear();
        let mut heights = Vec::with_capacity(self.visible_metas.len());
        for (i, meta) in self.visible_metas.iter().enumerate() {
            self.id_to_index.insert(meta.id, i);
            heights.push(self.estimate_height(meta));
        }
        self.fenwick = FenwickTree::from_heights(&heights);
    }

    fn snapshot_heights_by_id(&self) -> HashMap<i64, f64> {
        self.visible_metas
            .iter()
            .enumerate()
            .map(|(i, m)| (m.id, self.fenwick.height_at(i)))
            .collect()
    }

    fn rebuild_indices_preserving_heights(&mut self, heights_by_id: &HashMap<i64, f64>) {
        self.id_to_index.clear();
        let mut heights = Vec::with_capacity(self.visible_metas.len());
        for (i, meta) in self.visible_metas.iter().enumerate() {
            self.id_to_index.insert(meta.id, i);
            heights.push(
                heights_by_id
                    .get(&meta.id)
                    .copied()
                    .unwrap_or_else(|| self.estimate_height(meta)),
            );
        }
        self.fenwick = FenwickTree::from_heights(&heights);
    }

    fn update_meta(&mut self, meta: CardMeta) {
        if let Some(&idx) = self.id_to_index.get(&meta.id) {
            self.visible_metas[idx] = meta.clone();
        }
        if let Some(slot) = self.all_metas.iter_mut().find(|m| m.id == meta.id) {
            *slot = meta;
        }
    }

    fn commit_active_edit_if_needed(&mut self) -> rusqlite::Result<Option<bool>> {
        let Some((card_id, CardUiState::ExpandedEdit)) = self.active_card else {
            return Ok(None);
        };
        let live_text = self.edit_buffer.clone().unwrap_or_default();
        let fin = self
            .db
            .borrow_mut()
            .finish_edit(card_id, &live_text, (self.clock)())?;
        self.update_meta(fin.meta);
        self.preview_cache.remove(card_id);
        self.rendered_cache.remove(card_id);
        self.full_preview_loaded.remove(&card_id);
        self.mark_dirty(card_id);
        if fin.version_created {
            self.edit_dirty_for_search = true;
        }
        Ok(Some(fin.version_created))
    }

    fn collapse_active_card_inner(&mut self, restore_feed_focus: bool) -> rusqlite::Result<()> {
        let collapsed_info = self
            .active_card
            .and_then(|(id, _)| self.card_top_y(id).map(|top| (id, top)));
        match self.active_card {
            Some((card_id, CardUiState::ExpandedEdit)) => {
                let version_created = self.commit_active_edit_if_needed()?.unwrap_or(false);
                let was_committed_in_session = std::mem::take(&mut self.edit_dirty_for_search);
                self.active_card = None;
                self.edit_buffer = None;
                self.mark_dirty(card_id);
                if (version_created || was_committed_in_session)
                    && !self.search_query.trim().is_empty()
                {
                    self.refresh_active_search_results()?;
                }
            }
            Some((card_id, CardUiState::ExpandedView)) => {
                self.active_card = None;
                self.edit_buffer = None;
                self.mark_dirty(card_id);
            }
            None | Some((_, CardUiState::CollapsedView)) => {}
        }
        if restore_feed_focus {
            if let Some((cid, card_top_before)) = collapsed_info
                && card_top_before < self.viewport.top_y
            {
                self.queue_scroll(PendingScroll::CardTopMinusPadding { card_id: cid });
            }
            self.pending_focus = Some(FocusTarget::Feed);
        }
        Ok(())
    }

    fn enter_expanded_view(&mut self, card_id: i64) {
        if let Some((old_id, _)) = self.active_card
            && old_id != card_id
        {
            self.mark_dirty(old_id);
        }
        self.active_card = Some((card_id, CardUiState::ExpandedView));
        self.edit_buffer = None;
        self.mark_dirty(card_id);
        self.pending_focus = Some(FocusTarget::Feed);
    }

    fn enter_edit_for_card(&mut self, card_id: i64) -> rusqlite::Result<()> {
        if let Some((aid, CardUiState::ExpandedEdit)) = self.active_card {
            if aid == card_id {
                return Ok(());
            }
            self.collapse_active_card_inner(false)?;
        }
        let full_text = self.db.borrow().load_full_content(card_id)?;
        if let Some((old_id, _)) = self.active_card
            && old_id != card_id
        {
            self.mark_dirty(old_id);
        }
        self.active_card = Some((card_id, CardUiState::ExpandedEdit));
        self.edit_buffer = Some(full_text);
        self.edit_dirty_for_search = false;
        self.editor_generation += 1;
        self.mark_dirty(card_id);
        self.pending_focus = Some(FocusTarget::Editor);
        Ok(())
    }

    fn insert_card_entry(
        &mut self,
        text: &str,
        restore_feed_focus_on_collapse: bool,
    ) -> rusqlite::Result<i64> {
        self.collapse_active_card_inner(restore_feed_focus_on_collapse)?;
        let was_recycle_bin = self.mode == FeedMode::RecycleBin;
        let was_searching = !self.search_query.trim().is_empty();

        let outcome = self.db.borrow_mut().insert_card(text, (self.clock)())?;
        if outcome.should_trigger_backup
            && let Some(ref worker) = self.backup_worker
        {
            worker.trigger();
        }

        let new_id = outcome.meta.id;
        if was_recycle_bin {
            let loaded = self.db.borrow().load_visible_metas()?;
            self.reset_loaded_metas(FeedMode::Normal, loaded);
        } else {
            self.all_metas.push(outcome.meta.clone());
            self.all_metas.sort_by_key(card_sort_key);

            if was_searching {
                self.search_query.clear();
                self.rendered_cache.clear();
                self.visible_metas = self.all_metas.clone();
                self.rebuild_indices_and_fenwick();
                self.mark_all_dirty();
            } else {
                let est_h = self.estimate_height(&outcome.meta);
                let append_at_end = self
                    .visible_metas
                    .last()
                    .is_none_or(|last| card_sort_key(last) <= card_sort_key(&outcome.meta));
                if append_at_end {
                    let idx = self.visible_metas.len();
                    self.id_to_index.insert(new_id, idx);
                    self.visible_metas.push(outcome.meta);
                    self.fenwick.push(est_h);
                } else {
                    let mut heights_by_id = self.snapshot_heights_by_id();
                    heights_by_id.insert(new_id, est_h);
                    self.visible_metas.push(outcome.meta);
                    self.visible_metas.sort_by_key(card_sort_key);
                    self.rebuild_indices_preserving_heights(&heights_by_id);
                }
                self.mark_dirty(new_id);
            }
        }

        if let Some(&new_idx) = self.id_to_index.get(&new_id) {
            if new_idx + 1 == self.visible_metas.len() {
                self.queue_scroll(PendingScroll::Bottom);
            } else {
                self.queue_scroll(PendingScroll::CardIntoView { card_id: new_id });
            }
        }

        self.pending_chrome = Some(ChromeState {
            mode: self.mode,
            visible_count: self.visible_metas.len(),
            clear_search: was_recycle_bin || was_searching,
        });
        Ok(new_id)
    }

    fn search_matched_ids(&self, query: &str) -> rusqlite::Result<HashSet<i64>> {
        let ids = match self.mode {
            FeedMode::Normal => self.db.borrow().search_visible_ids(query)?,
            FeedMode::RecycleBin => self.db.borrow().search_deleted_ids(query)?,
        };
        Ok(ids.into_iter().collect())
    }

    fn refresh_active_search_results(&mut self) -> rusqlite::Result<()> {
        let matched = self.search_matched_ids(&self.search_query)?;
        self.rendered_cache.clear();
        self.visible_metas = self
            .all_metas
            .iter()
            .filter(|m| matched.contains(&m.id))
            .cloned()
            .collect();
        self.rebuild_indices_and_fenwick();
        self.mark_all_dirty();
        self.pending_chrome = Some(ChromeState {
            mode: self.mode,
            visible_count: self.visible_metas.len(),
            clear_search: false,
        });
        Ok(())
    }

    fn remove_card_from_lists(&mut self, card_id: i64) {
        self.preview_cache.remove(card_id);
        self.rendered_cache.remove(card_id);
        self.full_preview_loaded.remove(&card_id);
        self.overflowed_by_id.remove(&card_id);
        let heights_by_id = self.snapshot_heights_by_id();
        self.all_metas.retain(|m| m.id != card_id);
        self.visible_metas.retain(|m| m.id != card_id);
        self.rebuild_indices_preserving_heights(&heights_by_id);
        self.pending_chrome = Some(ChromeState {
            mode: self.mode,
            visible_count: self.visible_metas.len(),
            clear_search: false,
        });
    }

    fn load_mode_metas(&self, mode: FeedMode) -> rusqlite::Result<Vec<CardMeta>> {
        match mode {
            FeedMode::Normal => self.db.borrow().load_visible_metas(),
            FeedMode::RecycleBin => self.db.borrow().load_deleted_metas(),
        }
    }

    fn reset_loaded_metas(&mut self, mode: FeedMode, loaded: Vec<CardMeta>) {
        self.mode = mode;
        self.search_query.clear();
        self.preview_cache.clear();
        self.rendered_cache.clear();
        self.full_preview_loaded.clear();
        self.overflowed_by_id.clear();
        self.all_metas = loaded.clone();
        self.visible_metas = loaded;
        self.rebuild_indices_and_fenwick();
        self.mark_all_dirty();
        self.convergence_passes = 0;
    }

    fn collapse_other_active_anchoring(&mut self, target_card_id: i64) -> rusqlite::Result<()> {
        let rel_y_before = if self.active_card.is_some_and(|(aid, _)| aid != target_card_id) {
            self.card_top_y(target_card_id)
                .map(|y| y - self.viewport.top_y)
        } else {
            None
        };
        if self.active_card.is_some() {
            self.collapse_active_card_inner(false)?;
            if let Some(rel_y) = rel_y_before {
                self.queue_scroll(PendingScroll::CardOffset {
                    card_id: target_card_id,
                    rel_y,
                });
            }
        }
        Ok(())
    }

    pub fn paste_text(&mut self, text: &str) -> rusqlite::Result<Option<i64>> {
        if text.is_empty() {
            return Ok(None);
        }
        let id = self.insert_card_entry(text, true)?;
        Ok(Some(id))
    }

    pub fn create_blank_card(&mut self) -> rusqlite::Result<i64> {
        let id = self.insert_card_entry("", false)?;
        self.enter_edit_for_card(id)?;
        Ok(id)
    }

    pub fn click_card_body(&mut self, card_id: i64) -> rusqlite::Result<()> {
        if !self.id_to_index.contains_key(&card_id) {
            return Ok(());
        }
        self.convergence_passes = 0;
        let overflowed = self.overflowed_by_id.get(&card_id).copied().unwrap_or(false);
        if self.mode == FeedMode::RecycleBin {
            if self.active_card == Some((card_id, CardUiState::ExpandedView)) {
                self.collapse_active_card_inner(true)?;
            } else if overflowed {
                self.enter_expanded_view(card_id);
            }
            return Ok(());
        }

        match self.active_card {
            Some((aid, CardUiState::ExpandedEdit)) if aid == card_id => return Ok(()),
            Some((aid, CardUiState::ExpandedView)) if aid == card_id => {
                return self.enter_edit_for_card(card_id);
            }
            _ => {}
        }

        self.collapse_other_active_anchoring(card_id)?;

        if overflowed {
            self.enter_expanded_view(card_id);
            Ok(())
        } else {
            self.enter_edit_for_card(card_id)
        }
    }

    pub fn toggle_card_expand(&mut self, card_id: i64) -> rusqlite::Result<()> {
        self.convergence_passes = 0;
        match self.active_card {
            Some((aid, CardUiState::ExpandedEdit | CardUiState::ExpandedView))
                if aid == card_id =>
            {
                self.collapse_active_card_inner(true)
            }
            _ => {
                self.collapse_other_active_anchoring(card_id)?;
                self.enter_expanded_view(card_id);
                Ok(())
            }
        }
    }

    pub fn update_edit_buffer(&mut self, text: &str) {
        if matches!(self.active_card, Some((_, CardUiState::ExpandedEdit))) {
            self.edit_buffer = Some(text.to_string());
        }
    }

    pub fn save_draft(&mut self) -> rusqlite::Result<()> {
        if let Some((card_id, CardUiState::ExpandedEdit)) = self.active_card
            && let Some(ref draft) = self.edit_buffer
        {
            self.db.borrow().save_draft(card_id, draft)?;
        }
        Ok(())
    }

    pub fn save_version(&mut self) -> rusqlite::Result<()> {
        self.convergence_passes = 0;
        let _ = self.commit_active_edit_if_needed()?;
        Ok(())
    }

    pub fn collapse_active_card(&mut self) -> rusqlite::Result<()> {
        self.convergence_passes = 0;
        self.collapse_active_card_inner(true)
    }

    pub fn escape(&mut self) -> rusqlite::Result<()> {
        self.convergence_passes = 0;
        if self.active_card.is_some() {
            self.collapse_active_card_inner(true)
        } else if self.mode == FeedMode::RecycleBin {
            self.set_mode(FeedMode::Normal)?;
            self.pending_focus = Some(FocusTarget::Feed);
            Ok(())
        } else {
            self.pending_focus = Some(FocusTarget::Feed);
            Ok(())
        }
    }

    pub fn copy_card(&mut self, card_id: i64) -> rusqlite::Result<CopiedCard> {
        self.convergence_passes = 0;
        let text = if self.active_card == Some((card_id, CardUiState::ExpandedEdit)) {
            self.edit_buffer.clone().unwrap_or_default()
        } else {
            let small_enough = self
                .id_to_index
                .get(&card_id)
                .and_then(|&idx| self.visible_metas.get(idx))
                .is_some_and(|m| m.char_count <= PREVIEW_HEAD_CHARS);
            if small_enough && let Some(cached) = self.preview_cache.get(card_id) {
                (*cached).clone()
            } else {
                self.db.borrow().load_full_content(card_id)?
            }
        };

        if self.mode == FeedMode::RecycleBin {
            let char_count = text.chars().count();
            return Ok(CopiedCard {
                text,
                char_count,
                toast: StatusToast {
                    text: format!("已拷贝 {char_count} 字"),
                },
            });
        }

        let copy_count = self.db.borrow_mut().increment_copy_count(card_id)?;
        if let Some(m) = self.all_metas.iter_mut().find(|m| m.id == card_id) {
            m.copy_count = copy_count;
        }
        if let Some(&idx) = self.id_to_index.get(&card_id)
            && let Some(m) = self.visible_metas.get_mut(idx)
        {
            m.copy_count = copy_count;
        }
        self.all_metas.sort_by_key(card_sort_key);

        if !self.visible_metas.is_sorted_by_key(card_sort_key) {
            let heights_by_id = self.snapshot_heights_by_id();
            self.visible_metas.sort_by_key(card_sort_key);
            self.rebuild_indices_preserving_heights(&heights_by_id);
        }
        self.mark_dirty(card_id);

        let (char_count, toast_text) = format_copy_toast(&text, copy_count);
        Ok(CopiedCard {
            text,
            char_count,
            toast: StatusToast { text: toast_text },
        })
    }

    pub fn list_versions(&self, card_id: i64) -> rusqlite::Result<Vec<CardVersion>> {
        self.db.borrow().list_versions(card_id)
    }

    pub fn restore_version(&mut self, card_id: i64, version_num: i64) -> rusqlite::Result<()> {
        self.convergence_passes = 0;
        self.collapse_active_card_inner(true)?;
        let meta = self
            .db
            .borrow_mut()
            .restore_version(card_id, version_num, (self.clock)())?;
        self.update_meta(meta);
        self.preview_cache.remove(card_id);
        self.rendered_cache.remove(card_id);
        self.full_preview_loaded.remove(&card_id);
        self.mark_dirty(card_id);
        if !self.search_query.trim().is_empty() {
            self.refresh_active_search_results()?;
        }
        Ok(())
    }

    pub fn soft_delete_card(&mut self, card_id: i64) -> rusqlite::Result<()> {
        self.convergence_passes = 0;
        self.collapse_active_card_inner(false)?;
        self.db
            .borrow_mut()
            .soft_delete_card(card_id, (self.clock)())?;
        self.remove_card_from_lists(card_id);
        Ok(())
    }

    pub fn restore_deleted_card(&mut self, card_id: i64) -> rusqlite::Result<Option<StatusToast>> {
        self.convergence_passes = 0;
        let Some(_meta) = self.db.borrow_mut().restore_deleted_card(card_id)? else {
            return Ok(None);
        };
        if self.mode == FeedMode::RecycleBin {
            if self.active_card.map(|(id, _)| id) == Some(card_id) {
                self.active_card = None;
                self.edit_buffer = None;
            }
            self.remove_card_from_lists(card_id);
        } else {
            self.reload()?;
        }
        Ok(Some(StatusToast {
            text: "已恢复卡片".to_string(),
        }))
    }

    pub fn set_mode(&mut self, mode: FeedMode) -> rusqlite::Result<()> {
        if self.mode == mode {
            return Ok(());
        }
        self.collapse_active_card_inner(true)?;
        let loaded = self.load_mode_metas(mode)?;
        self.reset_loaded_metas(mode, loaded);
        self.queue_scroll(PendingScroll::Top);
        self.pending_chrome = Some(ChromeState {
            mode,
            visible_count: self.visible_metas.len(),
            clear_search: true,
        });
        Ok(())
    }

    pub fn toggle_recycle_bin(&mut self) -> rusqlite::Result<FeedMode> {
        let next = match self.mode {
            FeedMode::Normal => FeedMode::RecycleBin,
            FeedMode::RecycleBin => FeedMode::Normal,
        };
        self.set_mode(next)?;
        Ok(next)
    }

    pub fn set_search_query(&mut self, query: &str) -> rusqlite::Result<()> {
        self.collapse_active_card_inner(false)?;
        self.pending_focus = None;
        let cleared = query.trim().is_empty();
        let next_visible = if cleared {
            self.all_metas.clone()
        } else {
            let matched = self.search_matched_ids(query)?;
            self.all_metas
                .iter()
                .filter(|m| matched.contains(&m.id))
                .cloned()
                .collect()
        };
        self.search_query = query.to_string();
        self.rendered_cache.clear();
        self.visible_metas = next_visible;
        self.rebuild_indices_and_fenwick();
        self.mark_all_dirty();
        if cleared && self.mode == FeedMode::Normal {
            self.queue_scroll(PendingScroll::Bottom);
        } else {
            self.queue_scroll(PendingScroll::Top);
        }
        self.pending_chrome = Some(ChromeState {
            mode: self.mode,
            visible_count: self.visible_metas.len(),
            clear_search: false,
        });
        Ok(())
    }

    pub fn reload(&mut self) -> rusqlite::Result<()> {
        let loaded = self.load_mode_metas(self.mode)?;
        self.active_card = None;
        self.edit_buffer = None;
        self.edit_dirty_for_search = false;
        self.reset_loaded_metas(self.mode, loaded);
        self.pending_chrome = Some(ChromeState {
            mode: self.mode,
            visible_count: self.visible_metas.len(),
            clear_search: false,
        });
        Ok(())
    }

    pub fn shutdown(&mut self) -> rusqlite::Result<()> {
        self.collapse_active_card_inner(false)?;
        if let Some(worker) = self.backup_worker.take() {
            let _ = worker.shutdown();
        }
        Ok(())
    }

    pub fn set_typography(&mut self, font_size: f64, font_family: &str) {
        let new_size = clamp_font_size(font_size);
        let new_family = parse_saved_font_family(Some(font_family));
        if (new_size - self.font_size).abs() < 0.1 && new_family == self.font_family {
            return;
        }
        let anchor = self.capture_reflow_anchor();
        self.font_size = new_size;
        self.font_family = new_family;
        self.rebuild_indices_and_fenwick();
        self.mark_all_dirty();
        self.convergence_passes = 0;
        if let Some((idx, offset)) = anchor {
            self.queue_scroll(PendingScroll::ReflowAnchor { idx, offset });
        }
    }

    pub fn invalidate_appearance(&mut self) {
        self.convergence_passes = 0;
        self.mark_all_dirty();
    }

    pub fn scroll_to_bottom(&mut self) {
        self.queue_scroll(PendingScroll::Bottom);
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        let new_width = viewport.width.max(64.0);
        let new_top_y = viewport.top_y.max(0.0);
        let new_height = viewport.height.max(0.0);
        let width_changed = (new_width - self.viewport.width).abs() >= 1.0;
        let top_changed = (new_top_y - self.viewport.top_y).abs() > 0.5;
        let anchor = if width_changed && self.pending_scroll.is_none() {
            self.capture_reflow_anchor()
        } else {
            None
        };
        if top_changed && self.pending_scroll.is_none() {
            self.converging_scroll = None;
            self.convergence_passes = 0;
            self.last_scroll_target_y = None;
        }
        self.viewport = Viewport {
            width: new_width,
            top_y: new_top_y,
            height: new_height,
        };
        if width_changed {
            self.rebuild_indices_and_fenwick();
            if let Some((idx, offset)) = anchor {
                self.queue_scroll(PendingScroll::ReflowAnchor { idx, offset });
            }
        }
    }

    fn empty_message(&self) -> Option<&'static str> {
        if !self.visible_metas.is_empty() {
            return None;
        }
        let searching = !self.search_query.trim().is_empty();
        Some(match (self.mode, searching) {
            (FeedMode::Normal, false) => "按 ⌘V 粘贴文字，自动新增卡片",
            (FeedMode::Normal, true) => "未找到匹配的卡片",
            (FeedMode::RecycleBin, false) => "回收箱为空",
            (FeedMode::RecycleBin, true) => "回收箱中未找到匹配的卡片",
        })
    }

    fn card_ui_state(&self, card_id: i64) -> CardUiState {
        match self.active_card {
            Some((aid, s)) if aid == card_id => s,
            _ => CardUiState::CollapsedView,
        }
    }

    fn build_card_body(&mut self, card_id: i64, ui_state: CardUiState) -> Option<Arc<RenderedMarkdown>> {
        match ui_state {
            CardUiState::CollapsedView => {
                let preview = if let Some(p) = self.preview_cache.get(card_id) {
                    p
                } else {
                    let full = self
                        .db
                        .borrow()
                        .load_full_content(card_id)
                        .unwrap_or_default();
                    self.preview_cache.insert(card_id, full)
                };
                if let Some(r) = self.rendered_cache.get(card_id) {
                    Some(r)
                } else {
                    let r = render_markdown(&preview);
                    Some(self.rendered_cache.insert(card_id, r))
                }
            }
            CardUiState::ExpandedView => {
                let full = self
                    .db
                    .borrow()
                    .load_full_content(card_id)
                    .unwrap_or_default();
                Some(Arc::new(render_markdown(&full)))
            }
            CardUiState::ExpandedEdit => None,
        }
    }

    pub fn pull_viewport_plan(&mut self) -> ViewportPlan {
        let document_height = self.document_height();
        let scroll_to_y = if let Some(pending) = self.pending_scroll.take() {
            let target = self.compute_scroll_target(pending);
            if let Some(y) = target {
                self.viewport.top_y = y;
            }
            self.converging_scroll = match pending {
                PendingScroll::Top | PendingScroll::Exact(_) => None,
                other => Some(other),
            };
            self.last_scroll_total = Some(document_height);
            self.last_scroll_target_y = target;
            target
        } else {
            None
        };

        let editor_session = match self.active_card {
            Some((card_id, CardUiState::ExpandedEdit)) => Some(EditorSession {
                card_id,
                text: self.edit_buffer.clone().unwrap_or_default(),
                generation: self.editor_generation,
            }),
            _ => None,
        };

        if self.visible_metas.is_empty() {
            let mut unmount_ids: Vec<i64> = self.mounted_generations.drain().map(|(id, _)| id).collect();
            unmount_ids.sort_unstable();
            self.last_scroll_anchor = None;
            self.last_visible_slice_end = None;
            return ViewportPlan {
                document_height,
                scroll_to_y,
                unmount_ids,
                cards: Vec::new(),
                editor_session,
                focus: self.pending_focus.take(),
                chrome: self.pending_chrome.take(),
                empty_message: self.empty_message(),
            };
        }

        let count = self.visible_metas.len();
        let min_y = (self.viewport.top_y - TOP_PADDING - OVERSCAN_PX).max(0.0);
        let max_y = (self.viewport.top_y + self.viewport.height - TOP_PADDING + OVERSCAN_PX).max(0.0);
        let first_idx = self.fenwick.index_at_y(min_y);
        let last_idx = self.fenwick.index_at_y(max_y).min(count - 1);
        self.last_visible_slice_end = Some(last_idx);

        let anchor_top = (self.viewport.top_y - TOP_PADDING).max(0.0);
        let anchor_idx = self.fenwick.index_at_y(anchor_top);
        self.last_scroll_anchor = Some(ScrollAnchor {
            idx: anchor_idx,
            prefix_before: self.fenwick.prefix_sum(anchor_idx),
            top_y: self.viewport.top_y,
        });

        let active_id = self.active_card.map(|(id, _)| id);
        let mut wanted_indices: Vec<usize> = (first_idx..=last_idx).collect();
        if let Some(aid) = active_id
            && let Some(&aidx) = self.id_to_index.get(&aid)
            && (aidx < first_idx || aidx > last_idx)
        {
            wanted_indices.push(aidx);
        }

        let mut wanted_ids: HashSet<i64> = HashSet::with_capacity(wanted_indices.len());
        for &idx in &wanted_indices {
            wanted_ids.insert(self.visible_metas[idx].id);
        }

        let mut unmount_ids: Vec<i64> = self
            .mounted_generations
            .keys()
            .copied()
            .filter(|id| !wanted_ids.contains(id) && Some(*id) != active_id)
            .collect();
        unmount_ids.sort_unstable();
        for id in &unmount_ids {
            self.mounted_generations.remove(id);
        }

        let mut missing_preview_ids = Vec::new();
        for &idx in &wanted_indices {
            let card_id = self.visible_metas[idx].id;
            if Some(card_id) == active_id {
                continue;
            }
            let card_gen = self.effective_gen(card_id);
            let needs_rebind = self.mounted_generations.get(&card_id).copied() != Some(card_gen);
            if needs_rebind
                && self.preview_cache.get(card_id).is_none()
                && !self.full_preview_loaded.contains(&card_id)
            {
                missing_preview_ids.push(card_id);
            }
        }
        if !missing_preview_ids.is_empty() {
            let loaded = self
                .db
                .borrow()
                .load_preview_heads(&missing_preview_ids)
                .unwrap_or_default();
            for (id, head) in loaded {
                self.preview_cache.insert(id, head);
            }
        }

        let is_deleted_mode = self.mode == FeedMode::RecycleBin;
        let mut cards = Vec::with_capacity(wanted_indices.len());
        for idx in wanted_indices {
            let meta = self.visible_metas[idx].clone();
            let card_gen = self.effective_gen(meta.id);
            let rebind = self.mounted_generations.get(&meta.id).copied() != Some(card_gen);
            let content = if rebind {
                let ui_state = self.card_ui_state(meta.id);
                let body = self.build_card_body(meta.id, ui_state);
                self.mounted_generations.insert(meta.id, card_gen);
                Some(CardContent {
                    meta,
                    ui_state,
                    is_deleted_mode,
                    body,
                })
            } else {
                None
            };
            let card_id = self.visible_metas[idx].id;
            cards.push(CardPlan {
                card_id,
                y: TOP_PADDING + self.fenwick.prefix_sum(idx),
                height: self.fenwick.height_at(idx),
                rebind,
                content,
            });
        }

        ViewportPlan {
            document_height,
            scroll_to_y,
            unmount_ids,
            cards,
            editor_session,
            focus: self.pending_focus.take(),
            chrome: self.pending_chrome.take(),
            empty_message: None,
        }
    }

    pub fn report_measurements(&mut self, measured: &[CardMeasurement]) -> bool {
        let mut needs_repull = false;

        for m in measured {
            self.overflowed_by_id
                .insert(m.card_id, m.overflowed_10_lines);
            if let Some(&idx) = self.id_to_index.get(&m.card_id) {
                if (m.height - self.fenwick.height_at(idx)).abs() > 0.5 {
                    self.fenwick.update_to(idx, m.height);
                    needs_repull = true;
                }
                let char_count = self.visible_metas[idx].char_count;
                if self.card_ui_state(m.card_id) == CardUiState::CollapsedView
                    && char_count > PREVIEW_HEAD_CHARS
                    && !self.full_preview_loaded.contains(&m.card_id)
                {
                    let preview_opt = self.preview_cache.get(m.card_id).or_else(|| {
                        let loaded = self
                            .db
                            .borrow()
                            .load_preview_heads(&[m.card_id])
                            .unwrap_or_default();
                        let (_, head) = loaded.into_iter().next()?;
                        Some(self.preview_cache.insert(m.card_id, head))
                    });
                    if let Some(preview_arc) = preview_opt
                        && needs_full_content_for_collapsed_preview(
                            char_count,
                            &preview_arc,
                            m.overflowed_10_lines,
                        )
                    {
                        let full = self
                            .db
                            .borrow()
                            .load_full_content(m.card_id)
                            .unwrap_or_default();
                        self.preview_cache.insert(m.card_id, full);
                        self.rendered_cache.remove(m.card_id);
                        self.full_preview_loaded.insert(m.card_id);
                        self.mark_dirty(m.card_id);
                        needs_repull = true;
                    }
                }
            }
        }

        if let Some(scroll) = self.converging_scroll {
            match scroll {
                PendingScroll::Bottom => {
                    let doc_after = self.document_height();
                    let target_after = (doc_after - self.viewport.height).max(0.0);
                    let total_changed = self
                        .last_scroll_total
                        .is_some_and(|before| (doc_after - before).abs() > 0.5);
                    let off_bottom = (self.viewport.top_y - target_after).abs() > 0.5;
                    if total_changed || off_bottom {
                        self.pending_scroll = Some(PendingScroll::Bottom);
                        needs_repull = true;
                    }
                }
                PendingScroll::CardIntoView { .. }
                | PendingScroll::CardOffset { .. }
                | PendingScroll::CardTopMinusPadding { .. }
                | PendingScroll::ReflowAnchor { .. } => {
                    if let Some(target_after) = self.compute_scroll_target(scroll)
                        && self
                            .last_scroll_target_y
                            .is_some_and(|before| (target_after - before).abs() > 0.5)
                    {
                        self.pending_scroll = Some(scroll);
                        needs_repull = true;
                    }
                }
                PendingScroll::Top | PendingScroll::Exact(_) => {}
            }
        } else if let Some(anchor) = self.last_scroll_anchor {
            let prefix_after = self.fenwick.prefix_sum(anchor.idx);
            let delta = prefix_after - anchor.prefix_before;
            if delta.abs() > 0.5 {
                self.pending_scroll = Some(PendingScroll::Exact((anchor.top_y + delta).max(0.0)));
                needs_repull = true;
            }
        }

        if !needs_repull
            && !self.visible_metas.is_empty()
            && let Some(prev_last) = self.last_visible_slice_end
        {
            let max_y =
                (self.viewport.top_y + self.viewport.height - TOP_PADDING + OVERSCAN_PX).max(0.0);
            let new_last = self.fenwick.index_at_y(max_y).min(self.visible_metas.len() - 1);
            if new_last > prev_last {
                needs_repull = true;
            }
        }

        if needs_repull && self.convergence_passes < 2 {
            self.convergence_passes += 1;
            true
        } else {
            self.converging_scroll = None;
            self.convergence_passes = 0;
            false
        }
    }

    pub fn mode(&self) -> FeedMode {
        self.mode
    }

    pub fn visible_card_ids(&self) -> Vec<i64> {
        self.visible_metas.iter().map(|m| m.id).collect()
    }

    pub fn visible_card_count(&self) -> usize {
        self.visible_metas.len()
    }

    pub fn active_card(&self) -> Option<(i64, CardUiState)> {
        self.active_card
    }

    pub fn edit_buffer(&self) -> Option<&str> {
        self.edit_buffer.as_deref()
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ropad_feed_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_format_copy_toast() {
        let (count, toast) = format_copy_toast("Hello 世界 🦀", 1);
        assert_eq!(count, 10);
        assert_eq!(toast, "第1次拷贝，拷贝10字");

        let (count3, toast3) = format_copy_toast("Hello 世界 🦀", 3);
        assert_eq!(count3, 10);
        assert_eq!(toast3, "第3次拷贝，拷贝10字");
    }

    #[test]
    fn test_frequent_card_ordering_promotion_and_restart_persistence() {
        let dir = temp_dir("freq_order");
        let db_path = dir.join("ropad.sqlite");

        let (c1, c2, c3) = {
            let db = Rc::new(RefCell::new(RopadDb::open(&db_path).unwrap()));
            let mut feed = Feed::new(db).unwrap();
            let c1 = feed.paste_text("first").unwrap().unwrap();
            let c2 = feed.paste_text("second").unwrap().unwrap();
            let c3 = feed.paste_text("third").unwrap().unwrap();
            assert_eq!(feed.visible_card_ids(), vec![c1, c2, c3]);

            // Copy c1 twice -> still chronological (threshold is > 2)
            feed.copy_card(c1).unwrap();
            feed.copy_card(c1).unwrap();
            assert_eq!(feed.visible_card_ids(), vec![c1, c2, c3]);

            // 3rd copy promotes c1 below chronological cards
            feed.copy_card(c1).unwrap();
            assert_eq!(feed.visible_card_ids(), vec![c2, c3, c1]);

            // Promote c2 with 4 copies -> ascending copy-count order: c1 (3), c2 (4)
            for _ in 0..4 {
                feed.copy_card(c2).unwrap();
            }
            assert_eq!(feed.visible_card_ids(), vec![c3, c1, c2]);

            // Copy count survives edit & version restore
            feed.click_card_body(c1).unwrap();
            feed.update_edit_buffer("first edited");
            feed.collapse_active_card().unwrap();
            feed.restore_version(c1, 1).unwrap();
            assert_eq!(feed.visible_card_ids(), vec![c3, c1, c2]);
            (c1, c2, c3)
        };

        // Survives restart via Feed::new on temp file
        let db2 = Rc::new(RefCell::new(RopadDb::open(&db_path).unwrap()));
        let feed2 = Feed::new(db2).unwrap();
        assert_eq!(feed2.visible_card_ids(), vec![c3, c1, c2]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_copy_card_sources_toasts_and_recycle_bin_no_increment() {
        let mut feed = Feed::in_memory();
        let short_id = feed.paste_text("Hello 世界").unwrap().unwrap();
        let long_text = "长".repeat(PREVIEW_HEAD_CHARS + 50);
        let long_id = feed.paste_text(&long_text).unwrap().unwrap();

        // Populate preview cache for short_id via pull_viewport_plan
        let _ = feed.pull_viewport_plan();
        let c_short = feed.copy_card(short_id).unwrap();
        assert_eq!(c_short.text, "Hello 世界");
        assert_eq!(c_short.char_count, 8);
        assert_eq!(c_short.toast.text, "第1次拷贝，拷贝8字");

        // Long card (> 4096) reads full content, not truncated preview head
        let c_long = feed.copy_card(long_id).unwrap();
        assert_eq!(c_long.text, long_text);
        assert_eq!(c_long.char_count, PREVIEW_HEAD_CHARS + 50);
        assert_eq!(
            c_long.toast.text,
            format!("第1次拷贝，拷贝{}字", PREVIEW_HEAD_CHARS + 50)
        );

        // Live edit buffer overrides stored text while editing
        feed.click_card_body(short_id).unwrap();
        feed.update_edit_buffer("live buffer 🦀");
        let c_live = feed.copy_card(short_id).unwrap();
        assert_eq!(c_live.text, "live buffer 🦀");
        assert_eq!(c_live.char_count, 13);
        assert_eq!(c_live.toast.text, "第2次拷贝，拷贝13字");
        feed.collapse_active_card().unwrap();

        // Soft delete and copy inside Recycle Bin -> no increment, different toast
        feed.soft_delete_card(short_id).unwrap();
        feed.set_mode(FeedMode::RecycleBin).unwrap();
        let c_bin = feed.copy_card(short_id).unwrap();
        assert_eq!(c_bin.text, "live buffer 🦀");
        assert_eq!(c_bin.char_count, 13);
        assert_eq!(c_bin.toast.text, "已拷贝 13 字");

        // Restoring returns copy_count=2 (unchanged by Recycle Bin copy)
        feed.restore_deleted_card(short_id).unwrap();
        feed.set_mode(FeedMode::Normal).unwrap();
        let c_after = feed.copy_card(short_id).unwrap();
        assert_eq!(c_after.toast.text, "第3次拷贝，拷贝13字");
    }

    #[test]
    fn test_soft_delete_restore_and_toggle_recycle_bin() {
        let mut feed = Feed::in_memory();
        let c1 = feed.paste_text("one").unwrap().unwrap();
        let c2 = feed.paste_text("two").unwrap().unwrap();
        let c3 = feed.paste_text("three").unwrap().unwrap();

        feed.soft_delete_card(c1).unwrap();
        feed.soft_delete_card(c3).unwrap();
        assert_eq!(feed.visible_card_ids(), vec![c2]);

        let next = feed.toggle_recycle_bin().unwrap();
        assert_eq!(next, FeedMode::RecycleBin);
        assert_eq!(feed.mode(), FeedMode::RecycleBin);
        // Reverse deletion order: c3 deleted after c1
        assert_eq!(feed.visible_card_ids(), vec![c3, c1]);
        let plan = feed.pull_viewport_plan();
        assert_eq!(
            plan.chrome,
            Some(ChromeState {
                mode: FeedMode::RecycleBin,
                visible_count: 2,
                clear_search: true,
            })
        );

        let toast = feed.restore_deleted_card(c1).unwrap();
        assert_eq!(
            toast,
            Some(StatusToast {
                text: "已恢复卡片".to_string()
            })
        );
        assert_eq!(feed.visible_card_ids(), vec![c3]);

        let back = feed.toggle_recycle_bin().unwrap();
        assert_eq!(back, FeedMode::Normal);
        assert_eq!(feed.visible_card_ids(), vec![c1, c2]);
    }

    #[test]
    fn test_normal_mode_three_state_and_recycle_bin_click_rules() {
        let mut feed = Feed::in_memory();
        let short_id = feed.paste_text("short").unwrap().unwrap();
        let long_id = feed.paste_text("long overflow").unwrap().unwrap();

        // Report overflowed_10_lines = true for long_id, false for short_id
        feed.report_measurements(&[
            CardMeasurement {
                card_id: short_id,
                height: 100.0,
                overflowed_10_lines: false,
            },
            CardMeasurement {
                card_id: long_id,
                height: 220.0,
                overflowed_10_lines: true,
            },
        ]);

        // Normal Mode: overflowed goes collapsed -> ExpandedView -> ExpandedEdit -> no-op
        feed.click_card_body(long_id).unwrap();
        assert_eq!(feed.active_card(), Some((long_id, CardUiState::ExpandedView)));
        feed.click_card_body(long_id).unwrap();
        assert_eq!(feed.active_card(), Some((long_id, CardUiState::ExpandedEdit)));
        feed.click_card_body(long_id).unwrap();
        assert_eq!(feed.active_card(), Some((long_id, CardUiState::ExpandedEdit)));

        // Clicking another card commits & collapses previous active card; short enters ExpandedEdit directly
        feed.update_edit_buffer("long edited");
        feed.click_card_body(short_id).unwrap();
        assert_eq!(feed.active_card(), Some((short_id, CardUiState::ExpandedEdit)));
        assert_eq!(feed.list_versions(long_id).unwrap().len(), 2);

        // toggle_card_expand never enters edit
        feed.toggle_card_expand(short_id).unwrap();
        assert_eq!(feed.active_card(), None);
        feed.toggle_card_expand(short_id).unwrap();
        assert_eq!(feed.active_card(), Some((short_id, CardUiState::ExpandedView)));

        // Recycle Bin: overflowed toggles collapsed <-> ExpandedView, short is no-op, never edits
        feed.soft_delete_card(short_id).unwrap();
        feed.soft_delete_card(long_id).unwrap();
        feed.set_mode(FeedMode::RecycleBin).unwrap();
        feed.report_measurements(&[
            CardMeasurement {
                card_id: short_id,
                height: 100.0,
                overflowed_10_lines: false,
            },
            CardMeasurement {
                card_id: long_id,
                height: 220.0,
                overflowed_10_lines: true,
            },
        ]);

        feed.click_card_body(short_id).unwrap();
        assert_eq!(feed.active_card(), None);
        feed.click_card_body(long_id).unwrap();
        assert_eq!(feed.active_card(), Some((long_id, CardUiState::ExpandedView)));
        feed.click_card_body(long_id).unwrap();
        assert_eq!(feed.active_card(), None);
    }

    #[test]
    fn test_escape_collapse_blank_card_and_editor_session_generation() {
        let mut feed = Feed::in_memory();
        let blank_id = feed.create_blank_card().unwrap();
        assert_eq!(feed.active_card(), Some((blank_id, CardUiState::ExpandedEdit)));
        let p1 = feed.pull_viewport_plan();
        let s1 = p1.editor_session.expect("editor session active");
        assert_eq!(s1.card_id, blank_id);
        let card_plan = p1.cards.iter().find(|c| c.card_id == blank_id).unwrap();
        assert_eq!(card_plan.content.as_ref().unwrap().body, None);

        // update_edit_buffer and save_version keep generation unchanged and stay in edit
        feed.update_edit_buffer("draft text");
        feed.save_version().unwrap();
        assert_eq!(feed.active_card(), Some((blank_id, CardUiState::ExpandedEdit)));
        let p2 = feed.pull_viewport_plan();
        let s2 = p2.editor_session.expect("still editing");
        assert_eq!(s2.generation, s1.generation);
        assert_eq!(s2.text, "draft text");
        // Blank card initial fill stays v1
        assert_eq!(feed.list_versions(blank_id).unwrap().len(), 1);

        // collapse_active_card focuses Feed and never changes mode
        feed.collapse_active_card().unwrap();
        assert_eq!(feed.active_card(), None);
        assert_eq!(feed.pull_viewport_plan().focus, Some(FocusTarget::Feed));

        // Re-entering edit bumps generation
        feed.click_card_body(blank_id).unwrap();
        let s3 = feed.pull_viewport_plan().editor_session.unwrap();
        assert_ne!(s3.generation, s1.generation);

        // escape collapses active card first, then exits Recycle Bin when no active card
        feed.escape().unwrap();
        assert_eq!(feed.active_card(), None);
        assert_eq!(feed.pull_viewport_plan().focus, Some(FocusTarget::Feed));

        feed.soft_delete_card(blank_id).unwrap();
        feed.set_mode(FeedMode::RecycleBin).unwrap();
        feed.report_measurements(&[CardMeasurement {
            card_id: blank_id,
            height: 200.0,
            overflowed_10_lines: true,
        }]);
        feed.click_card_body(blank_id).unwrap();
        assert_eq!(feed.active_card(), Some((blank_id, CardUiState::ExpandedView)));

        // collapse_active_card in Recycle Bin stays in Recycle Bin
        feed.collapse_active_card().unwrap();
        assert_eq!(feed.mode(), FeedMode::RecycleBin);
        assert_eq!(feed.pull_viewport_plan().focus, Some(FocusTarget::Feed));

        // escape with active card collapses without exiting Recycle Bin
        feed.click_card_body(blank_id).unwrap();
        feed.escape().unwrap();
        assert_eq!(feed.active_card(), None);
        assert_eq!(feed.mode(), FeedMode::RecycleBin);
        assert_eq!(feed.pull_viewport_plan().focus, Some(FocusTarget::Feed));

        // escape with no active card in Recycle Bin exits to Normal Mode
        feed.escape().unwrap();
        assert_eq!(feed.mode(), FeedMode::Normal);
        assert_eq!(feed.pull_viewport_plan().focus, Some(FocusTarget::Feed));
    }

    #[test]
    fn test_paste_empty_noop_non_empty_exits_bin_and_clears_search() {
        let mut feed = Feed::in_memory();
        let c1 = feed.paste_text("alpha").unwrap().unwrap();
        let _ = feed.pull_viewport_plan();

        feed.set_search_query("alpha").unwrap();
        let _ = feed.pull_viewport_plan();

        // Empty paste is a strict no-op
        assert_eq!(feed.paste_text("").unwrap(), None);
        assert_eq!(feed.search_query(), "alpha");
        let p_noop = feed.pull_viewport_plan();
        assert_eq!(p_noop.chrome, None);
        assert_eq!(p_noop.focus, None);

        // Non-empty paste exits Recycle Bin and clears search
        feed.soft_delete_card(c1).unwrap();
        feed.set_mode(FeedMode::RecycleBin).unwrap();
        feed.set_search_query("alpha").unwrap();
        let _ = feed.pull_viewport_plan();

        let c2 = feed.paste_text("beta").unwrap().unwrap();
        assert_eq!(feed.mode(), FeedMode::Normal);
        assert_eq!(feed.search_query(), "");
        assert_eq!(feed.visible_card_ids(), vec![c2]);
        assert_eq!(feed.pull_viewport_plan().chrome.unwrap().clear_search, true);

        // create_blank_card also exits Recycle Bin and clears search
        feed.set_mode(FeedMode::RecycleBin).unwrap();
        feed.set_search_query("alp").unwrap();
        let _ = feed.pull_viewport_plan();

        let blank_id = feed.create_blank_card().unwrap();
        assert_eq!(feed.mode(), FeedMode::Normal);
        assert_eq!(feed.search_query(), "");
        assert_eq!(feed.active_card(), Some((blank_id, CardUiState::ExpandedEdit)));
        assert_eq!(feed.pull_viewport_plan().chrome.unwrap().clear_search, true);
    }

    #[test]
    fn test_set_search_query_commits_edit_and_keeps_focus_none() {
        let mut feed = Feed::in_memory();
        let c1 = feed.paste_text("hello world").unwrap().unwrap();
        feed.click_card_body(c1).unwrap();
        feed.update_edit_buffer("hello rust");
        let _ = feed.pull_viewport_plan();

        feed.set_search_query("rust").unwrap();
        assert_eq!(feed.active_card(), None);
        assert_eq!(feed.visible_card_ids(), vec![c1]);
        assert_eq!(feed.pull_viewport_plan().focus, None);
    }

    #[test]
    fn test_version_rules_and_draft_recovery_across_reopen() {
        let dir = temp_dir("draft_recover");
        let db_path = dir.join("ropad.sqlite");

        let c1 = {
            let db = Rc::new(RefCell::new(RopadDb::open(&db_path).unwrap()));
            let mut feed = Feed::new(db).unwrap();
            let id = feed.paste_text("original").unwrap().unwrap();

            // Revert to original creates no new version and leaves no draft
            feed.click_card_body(id).unwrap();
            feed.update_edit_buffer("temporary");
            feed.save_draft().unwrap();
            feed.update_edit_buffer("original");
            feed.collapse_active_card().unwrap();
            assert_eq!(feed.list_versions(id).unwrap().len(), 1);

            // Real edit creates v2; restore_version(1) appends v3
            feed.click_card_body(id).unwrap();
            feed.update_edit_buffer("v2 content");
            feed.collapse_active_card().unwrap();
            assert_eq!(feed.list_versions(id).unwrap().len(), 2);

            feed.restore_version(id, 1).unwrap();
            let versions = feed.list_versions(id).unwrap();
            assert_eq!(versions.len(), 3);
            assert_eq!(versions[0].version_num, 3);
            assert_eq!(versions[0].content, "original");

            // Save uncommitted draft and drop without collapsing
            feed.click_card_body(id).unwrap();
            feed.update_edit_buffer("crash draft");
            feed.save_draft().unwrap();
            id
        };

        let db2 = Rc::new(RefCell::new(RopadDb::open(&db_path).unwrap()));
        let feed2 = Feed::new(db2).unwrap();
        let versions = feed2.list_versions(c1).unwrap();
        assert_eq!(versions.len(), 4);
        assert_eq!(versions[0].version_num, 4);
        assert_eq!(versions[0].content, "crash draft");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_search_fts_short_cjk_mode_scope_refresh_and_empty_messages() {
        let mut feed = Feed::in_memory();
        assert_eq!(
            feed.pull_viewport_plan().empty_message,
            Some("按 ⌘V 粘贴文字，自动新增卡片")
        );

        let c1 = feed
            .paste_text("cargo build --release && foo:bar")
            .unwrap()
            .unwrap();
        let c2 = feed.paste_text("切换主题配色").unwrap().unwrap();
        let c3 = feed.paste_text("已删除主题").unwrap().unwrap();
        feed.soft_delete_card(c3).unwrap();

        feed.set_search_query("foo:bar").unwrap();
        assert_eq!(feed.visible_card_ids(), vec![c1]);
        assert_eq!(feed.visible_card_count(), 1);

        feed.set_search_query("主题").unwrap();
        assert_eq!(feed.visible_card_ids(), vec![c2]);

        // Editing card out of active search refreshes search results
        feed.click_card_body(c2).unwrap();
        feed.update_edit_buffer("不包含关键词");
        feed.collapse_active_card().unwrap();
        assert_eq!(feed.visible_card_count(), 0);
        assert_eq!(
            feed.pull_viewport_plan().empty_message,
            Some("未找到匹配的卡片")
        );

        // Clearing search restores full Normal feed
        feed.set_search_query("").unwrap();
        assert_eq!(feed.visible_card_ids(), vec![c1, c2]);

        // Recycle Bin search & empty message
        feed.set_mode(FeedMode::RecycleBin).unwrap();
        feed.set_search_query("主题").unwrap();
        assert_eq!(feed.visible_card_ids(), vec![c3]);
        feed.set_search_query("nonexistent").unwrap();
        assert_eq!(
            feed.pull_viewport_plan().empty_message,
            Some("回收箱中未找到匹配的卡片")
        );
        feed.restore_deleted_card(c3).unwrap();
        feed.set_search_query("").unwrap();
        assert_eq!(feed.pull_viewport_plan().empty_message, Some("回收箱为空"));
    }

    #[test]
    fn test_search_refreshes_on_collapse_after_save_version() {
        let mut feed = Feed::in_memory();
        let c1 = feed.paste_text("rust alpha").unwrap().unwrap();
        let _c2 = feed.paste_text("other beta").unwrap().unwrap();

        feed.set_search_query("rust").unwrap();
        assert_eq!(feed.visible_card_ids(), vec![c1]);

        feed.click_card_body(c1).unwrap();
        feed.update_edit_buffer("python gamma");
        feed.save_version().unwrap();
        feed.collapse_active_card().unwrap();

        assert!(feed.visible_card_ids().is_empty());
        assert_eq!(feed.visible_card_count(), 0);
        assert_eq!(
            feed.pull_viewport_plan().empty_message,
            Some("未找到匹配的卡片")
        );
    }

    #[test]
    fn test_commit_before_detach_atomicity_on_sqlite_error() {
        let db = Rc::new(RefCell::new(RopadDb::open_in_memory().unwrap()));
        let mut feed = Feed::new(Rc::clone(&db)).unwrap();
        let c1 = feed.paste_text("initial").unwrap().unwrap();

        feed.click_card_body(c1).unwrap();
        feed.update_edit_buffer("unsaved precious text");
        let before_session = feed.pull_viewport_plan().editor_session.unwrap();

        db.borrow()
            .exec_raw_sql_for_test(
                "CREATE TRIGGER fail_version_insert BEFORE INSERT ON card_versions
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();

        let err = feed.collapse_active_card();
        assert!(err.is_err());
        assert_eq!(feed.active_card(), Some((c1, CardUiState::ExpandedEdit)));
        assert_eq!(feed.edit_buffer(), Some("unsaved precious text"));
        let after_session = feed.pull_viewport_plan().editor_session.unwrap();
        assert_eq!(after_session, before_session);
    }

    #[test]
    fn test_backup_triggered_on_10th_insert_and_shutdown_commits_edit() {
        let dir = temp_dir("backup_shutdown");
        let db_path = dir.join("ropad.sqlite");
        let gz_path = dir.join("ropad.sql.gz");

        let db = Rc::new(RefCell::new(RopadDb::open(&db_path).unwrap()));
        let worker = BackupWorker::spawn(db_path.clone(), gz_path.clone());
        let mut feed = Feed::new(db).unwrap().with_backup(worker);

        let mut last_id = 0;
        for i in 1..=10 {
            last_id = feed.paste_text(&format!("card {i}")).unwrap().unwrap();
        }
        feed.click_card_body(last_id).unwrap();
        feed.update_edit_buffer("edited before shutdown");

        feed.shutdown().unwrap();
        assert!(gz_path.is_file());

        // Verify edit was committed before shutdown
        let db_reopen = RopadDb::open(&db_path).unwrap();
        assert_eq!(
            db_reopen.load_full_content(last_id).unwrap(),
            "edited before shutdown"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_preview_fallback_rules() {
        assert!(needs_full_content_for_collapsed_preview(
            5000,
            "short visible text",
            false
        ));
        assert!(needs_full_content_for_collapsed_preview(
            5000,
            "prefix ![alt](https://unclosed...",
            true
        ));
        assert!(!needs_full_content_for_collapsed_preview(
            5000,
            "normal text",
            true
        ));
        assert!(!needs_full_content_for_collapsed_preview(
            1200,
            "short",
            false
        ));
    }

    #[test]
    fn test_viewport_virtualization_overscan_active_card_and_unmount_ids() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..80 {
            ids.push(feed.paste_text(&format!("card {i}\nline2")).unwrap().unwrap());
        }

        // Consume initial paste scroll-to-bottom, then position at top
        let _ = feed.pull_viewport_plan();
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let p1 = feed.pull_viewport_plan();
        assert!(
            p1.cards.len() < ids.len(),
            "plan must virtualize instead of returning all {} cards",
            ids.len()
        );
        assert!(p1.cards.iter().all(|c| c.rebind && c.content.is_some()));

        // Activate first card in ExpandedEdit, then scroll to bottom
        let active_id = ids[0];
        feed.click_card_body(active_id).unwrap();
        let _ = feed.pull_viewport_plan();

        let bottom_y = (p1.document_height - 400.0).max(0.0);
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: bottom_y,
            height: 400.0,
        });
        let p2 = feed.pull_viewport_plan();
        assert!(
            p2.cards.iter().any(|c| c.card_id == active_id),
            "off-screen Active Card must remain mounted"
        );
        assert!(
            !p2.unmount_ids.contains(&active_id),
            "unmount_ids must never include Active Card"
        );
        assert!(
            !p2.unmount_ids.is_empty(),
            "scrolled-out non-active cards must be emitted in unmount_ids"
        );
        assert!(p2.cards.iter().any(|c| c.card_id == *ids.last().unwrap()));
    }

    #[test]
    fn test_rebind_dirty_generations_typography_and_appearance() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 600.0,
        });
        let c1 = feed.paste_text("first card").unwrap().unwrap();
        let c2 = feed.paste_text("second card").unwrap().unwrap();

        let p1 = feed.pull_viewport_plan();
        assert!(p1.cards.iter().all(|c| c.rebind && c.content.is_some()));

        // Stable pull: neither card is dirty, so rebind=false and content=None
        let p2 = feed.pull_viewport_plan();
        assert!(p2.cards.iter().all(|c| !c.rebind && c.content.is_none()));

        // Width change does not force rebind
        feed.set_viewport(Viewport {
            width: 500.0,
            top_y: 0.0,
            height: 600.0,
        });
        let p_resize = feed.pull_viewport_plan();
        assert!(p_resize.cards.iter().all(|c| !c.rebind && c.content.is_none()));

        // Editing c1 marks only c1 dirty
        feed.click_card_body(c1).unwrap();
        let p_edit = feed.pull_viewport_plan();
        let c1_plan = p_edit.cards.iter().find(|c| c.card_id == c1).unwrap();
        let c2_plan = p_edit.cards.iter().find(|c| c.card_id == c2).unwrap();
        assert!(c1_plan.rebind && c1_plan.content.is_some());
        assert!(!c2_plan.rebind && c2_plan.content.is_none());
        feed.collapse_active_card().unwrap();
        let _ = feed.pull_viewport_plan();

        // invalidate_appearance rebinds all without changing heights
        let heights_before: Vec<f64> = p2.cards.iter().map(|c| c.height).collect();
        feed.invalidate_appearance();
        let p_app = feed.pull_viewport_plan();
        assert!(p_app.cards.iter().all(|c| c.rebind && c.content.is_some()));
        let heights_after: Vec<f64> = p_app.cards.iter().map(|c| c.height).collect();
        assert_eq!(heights_after, heights_before);

        // set_typography rebinds all and re-estimates heights
        feed.set_typography(22.0, "Menlo");
        let p_typo = feed.pull_viewport_plan();
        assert!(p_typo.cards.iter().all(|c| c.rebind && c.content.is_some()));
        assert!(
            p_typo.cards[0].height > heights_before[0],
            "larger font must increase estimated height"
        );
    }

    #[test]
    fn test_long_preview_fallback_marks_dirty_for_both_causes() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 600.0,
        });
        // Case 1: > 4096 chars where collapsed preview reports overflowed_10_lines == false
        let hidden_tail_text = format!("{}TAIL_MARKER", "a".repeat(PREVIEW_HEAD_CHARS + 40));
        let c_short_overflow = feed.paste_text(&hidden_tail_text).unwrap().unwrap();
        // Case 2: > 4096 chars whose preview head ends inside an unclosed Markdown link/image
        let unclosed_text = format!(
            "{}![alt](https://example.com/{})",
            "b".repeat(PREVIEW_HEAD_CHARS - 20),
            "x".repeat(80)
        );
        let c_unclosed = feed.paste_text(&unclosed_text).unwrap().unwrap();

        let p1 = feed.pull_viewport_plan();
        assert!(p1.cards.iter().all(|c| c.rebind));

        let need_more = feed.report_measurements(&[
            CardMeasurement {
                card_id: c_short_overflow,
                height: 180.0,
                overflowed_10_lines: false,
            },
            CardMeasurement {
                card_id: c_unclosed,
                height: 240.0,
                overflowed_10_lines: true,
            },
        ]);
        assert!(need_more, "fallback must trigger another pull");

        let p2 = feed.pull_viewport_plan();
        let m1 = p2.cards.iter().find(|c| c.card_id == c_short_overflow).unwrap();
        let m2 = p2.cards.iter().find(|c| c.card_id == c_unclosed).unwrap();
        assert!(m1.rebind);
        assert!(
            m1.content
                .as_ref()
                .unwrap()
                .body
                .as_ref()
                .unwrap()
                .display_text
                .contains("TAIL_MARKER")
        );
        assert!(m2.rebind);
        assert!(m2.content.as_ref().unwrap().body.is_some());

        // Subsequent measurement must NOT loop infinitely
        let need_more_2 = feed.report_measurements(&[
            CardMeasurement {
                card_id: c_short_overflow,
                height: 180.0,
                overflowed_10_lines: false,
            },
            CardMeasurement {
                card_id: c_unclosed,
                height: 240.0,
                overflowed_10_lines: true,
            },
        ]);
        assert!(!need_more_2);
    }

    #[test]
    fn test_long_preview_fallback_survives_lru_eviction() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let hidden_tail_text = format!("{}TAIL_MARKER", "a".repeat(PREVIEW_HEAD_CHARS + 40));
        let long_id = feed.paste_text(&hidden_tail_text).unwrap().unwrap();
        for i in 1..270 {
            feed.paste_text(&format!("filler card {i}")).unwrap();
        }
        // Consume pending scroll-to-bottom from paste_text
        let _ = feed.pull_viewport_plan();

        // Mount card 0 at top and trigger full-preview fallback
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let p1 = feed.pull_viewport_plan();
        assert!(p1.cards.iter().any(|c| c.card_id == long_id && c.rebind));
        assert!(feed.report_measurements(&[CardMeasurement {
            card_id: long_id,
            height: 180.0,
            overflowed_10_lines: false,
        }]));
        let p2 = feed.pull_viewport_plan();
        let body_before = p2
            .cards
            .iter()
            .find(|c| c.card_id == long_id)
            .unwrap()
            .content
            .as_ref()
            .unwrap()
            .body
            .as_ref()
            .unwrap();
        assert!(body_before.display_text.contains("TAIL_MARKER"));

        // Scroll across 269 other cards to unmount card 0 and evict both LruCache(256) entries
        let doc_h = p2.document_height;
        let mut y = 400.0;
        while y < doc_h {
            feed.set_viewport(Viewport {
                width: 760.0,
                top_y: y,
                height: 400.0,
            });
            let _ = feed.pull_viewport_plan();
            y += 300.0;
        }
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: (doc_h - 400.0).max(0.0),
            height: 400.0,
        });
        let _ = feed.pull_viewport_plan();

        // Scroll back to top; remounted card 0 must still render full content
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let p_back = feed.pull_viewport_plan();
        let card_back = p_back.cards.iter().find(|c| c.card_id == long_id).unwrap();
        assert!(card_back.rebind);
        let body_after = card_back
            .content
            .as_ref()
            .unwrap()
            .body
            .as_ref()
            .unwrap();
        assert!(
            body_after.display_text.contains("TAIL_MARKER"),
            "remounted long card must keep full content after LRU eviction"
        );
    }

    #[test]
    fn test_scroll_rule_1_scroll_to_bottom_converges_within_3_passes() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..30 {
            ids.push(feed.paste_text(&format!("card {i}")).unwrap().unwrap());
        }

        feed.scroll_to_bottom();
        let mut final_scroll_y = 0.0;
        let mut final_doc_h = 0.0;
        let mut converged = false;
        for pass in 0..3 {
            let plan = feed.pull_viewport_plan();
            final_doc_h = plan.document_height;
            if let Some(y) = plan.scroll_to_y {
                final_scroll_y = y;
                feed.set_viewport(Viewport {
                    width: 760.0,
                    top_y: y,
                    height: 400.0,
                });
            }
            let measured: Vec<CardMeasurement> = plan
                .cards
                .iter()
                .map(|c| CardMeasurement {
                    card_id: c.card_id,
                    height: if pass == 0 && c.card_id == *ids.last().unwrap() {
                        260.0
                    } else {
                        c.height
                    },
                    overflowed_10_lines: false,
                })
                .collect();
            if !feed.report_measurements(&measured) {
                converged = true;
                break;
            }
        }
        assert!(converged, "scroll_to_bottom must converge in <= 3 passes");
        let expected_bottom = (final_doc_h - 400.0).max(0.0);
        assert!((final_scroll_y - expected_bottom).abs() <= 0.5);
    }

    #[test]
    fn test_scroll_rule_2_width_and_typography_reflow_preserve_anchor() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        for i in 0..40 {
            feed.paste_text(&format!("{}#{i}", "wrapping text ".repeat(12)))
                .unwrap();
        }
        // Consume initial paste scroll-to-bottom, then inspect top slice
        let _ = feed.pull_viewport_plan();
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let p0 = feed.pull_viewport_plan();
        let anchor_card = p0.cards[2].clone();
        let anchor_offset = 17.0;
        let start_y = anchor_card.y + anchor_offset;
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: start_y,
            height: 400.0,
        });
        let _ = feed.pull_viewport_plan();

        // Width reflow keeps anchor card at the same viewport offset
        feed.set_viewport(Viewport {
            width: 420.0,
            top_y: start_y,
            height: 400.0,
        });
        let p_w = feed.pull_viewport_plan();
        let new_y_w = p_w.scroll_to_y.expect("width reflow must emit scroll_to_y");
        let card_w = p_w.cards.iter().find(|c| c.card_id == anchor_card.card_id).unwrap();
        assert!(((new_y_w - card_w.y) - anchor_offset).abs() <= 0.5);

        // Typography reflow keeps the anchored card at the same viewport offset
        feed.set_typography(22.0, "Menlo");
        let p_t = feed.pull_viewport_plan();
        let new_y_t = p_t
            .scroll_to_y
            .expect("typography reflow must emit scroll_to_y");
        let card_t = p_t.cards.iter().find(|c| c.card_id == anchor_card.card_id).unwrap();
        assert!(((new_y_t - card_t.y) - anchor_offset).abs() <= 0.5);
    }

    #[test]
    fn test_scroll_rule_3_above_viewport_remeasure_compensates_delta() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..30 {
            ids.push(feed.paste_text(&format!("card {i}")).unwrap().unwrap());
        }
        // Consume initial paste scroll-to-bottom, inspect top to grab card 0 height
        let _ = feed.pull_viewport_plan();
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let p_top = feed.pull_viewport_plan();
        let above_id = ids[0];
        let old_h = p_top.cards.iter().find(|c| c.card_id == above_id).unwrap().height;

        // Scroll well below card 0 so it sits strictly above the viewport anchor
        let start_y = 1000.0;
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: start_y,
            height: 400.0,
        });
        let _ = feed.pull_viewport_plan();

        let need_more = feed.report_measurements(&[CardMeasurement {
            card_id: above_id,
            height: old_h + 120.0,
            overflowed_10_lines: false,
        }]);
        assert!(need_more);
        let p1 = feed.pull_viewport_plan();
        assert!((p1.scroll_to_y.unwrap() - (start_y + 120.0)).abs() <= 0.5);

        // Delta <= 0.5 px must NOT trigger compensation
        let small = feed.report_measurements(&[CardMeasurement {
            card_id: above_id,
            height: old_h + 120.4,
            overflowed_10_lines: false,
        }]);
        assert!(!small);
        assert_eq!(feed.pull_viewport_plan().scroll_to_y, None);
    }

    #[test]
    fn test_scroll_rule_4_body_click_keeps_clicked_card_offset_when_other_collapses() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..20 {
            ids.push(feed.paste_text(&format!("card {i}")).unwrap().unwrap());
        }
        let upper_id = ids[4];
        let clicked_id = ids[6];

        // Consume initial paste scroll-to-bottom, move to top so both cards are in slice
        let _ = feed.pull_viewport_plan();
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 800.0,
        });
        let _ = feed.pull_viewport_plan();
        feed.click_card_body(upper_id).unwrap();
        let _ = feed.pull_viewport_plan();
        feed.report_measurements(&[CardMeasurement {
            card_id: upper_id,
            height: 500.0,
            overflowed_10_lines: true,
        }]);
        let p_exp = feed.pull_viewport_plan();
        let clicked_before = p_exp.cards.iter().find(|c| c.card_id == clicked_id).unwrap();
        let start_y = clicked_before.y - 120.0;
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: start_y,
            height: 400.0,
        });
        let _ = feed.pull_viewport_plan();
        let rel_before = clicked_before.y - start_y;

        // Click clicked_id while upper_id collapses from 500px to 100px
        feed.click_card_body(clicked_id).unwrap();
        let _ = feed.pull_viewport_plan();
        let need_more = feed.report_measurements(&[CardMeasurement {
            card_id: upper_id,
            height: 100.0,
            overflowed_10_lines: true,
        }]);
        assert!(need_more);
        let p_after = feed.pull_viewport_plan();
        let clicked_after = p_after
            .cards
            .iter()
            .find(|c| c.card_id == clicked_id)
            .unwrap();
        let new_y = p_after.scroll_to_y.expect("must emit scroll compensation");
        assert!(((clicked_after.y - new_y) - rel_before).abs() <= 0.5);
    }

    #[test]
    fn test_scroll_rule_5_collapse_card_above_viewport_scrolls_to_top_minus_padding() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..20 {
            ids.push(feed.paste_text(&format!("card {i}")).unwrap().unwrap());
        }
        let target_id = ids[3];
        feed.click_card_body(target_id).unwrap();
        let p1 = feed.pull_viewport_plan();
        let target_top = p1.cards.iter().find(|c| c.card_id == target_id).unwrap().y;

        // Scroll past the top of target_id
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: target_top + 250.0,
            height: 400.0,
        });
        let _ = feed.pull_viewport_plan();

        feed.collapse_active_card().unwrap();
        let p2 = feed.pull_viewport_plan();
        assert!((p2.scroll_to_y.unwrap() - (target_top - TOP_PADDING).max(0.0)).abs() <= 0.5);
    }

    #[test]
    fn test_scroll_rule_6_pasted_and_blank_cards_scroll_into_view_within_3_passes() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..25 {
            ids.push(feed.paste_text(&format!("card {i}")).unwrap().unwrap());
        }
        // Make last card a Frequent Card so new cards insert BEFORE it (non-append branch)
        for _ in 0..3 {
            feed.copy_card(*ids.last().unwrap()).unwrap();
        }
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });

        let inserted = feed.paste_text("middle insert").unwrap().unwrap();
        let mut converged = false;
        let mut final_y = 0.0;
        let mut card_bottom = 0.0;
        for _ in 0..3 {
            let plan = feed.pull_viewport_plan();
            if let Some(y) = plan.scroll_to_y {
                final_y = y;
            }
            if let Some(c) = plan.cards.iter().find(|c| c.card_id == inserted) {
                card_bottom = c.y + c.height;
            }
            let measured: Vec<CardMeasurement> = plan
                .cards
                .iter()
                .map(|c| CardMeasurement {
                    card_id: c.card_id,
                    height: if c.card_id == inserted { 180.0 } else { c.height },
                    overflowed_10_lines: false,
                })
                .collect();
            if !feed.report_measurements(&measured) {
                converged = true;
                break;
            }
        }
        assert!(converged);
        assert!(
            card_bottom <= final_y + 400.0 + 0.5 && card_bottom >= final_y,
            "inserted card bottom {card_bottom} must be within viewport [{final_y}, {}]",
            final_y + 400.0
        );

        // Blank card at bottom (after scrolling back to top)
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let blank_id = feed.create_blank_card().unwrap();
        let p_blank = feed.pull_viewport_plan();
        let y_blank = p_blank.scroll_to_y.expect("blank card must scroll into view");
        let blank_card = p_blank.cards.iter().find(|c| c.card_id == blank_id).unwrap();
        assert!(blank_card.y + blank_card.height <= y_blank + 400.0 + 0.5);
    }

    #[test]
    fn test_scroll_rule_7_search_and_mode_scroll_rules() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..25 {
            ids.push(feed.paste_text(&format!("card {i}")).unwrap().unwrap());
        }
        let _ = feed.pull_viewport_plan();

        // Non-empty search in Normal Mode scrolls to top
        feed.set_search_query("card 1").unwrap();
        assert_eq!(feed.pull_viewport_plan().scroll_to_y, Some(0.0));

        // Clearing search in Normal Mode scrolls to bottom
        feed.set_search_query("").unwrap();
        let p_clear = feed.pull_viewport_plan();
        let expected_bottom = (p_clear.document_height - 400.0).max(0.0);
        assert!((p_clear.scroll_to_y.unwrap() - expected_bottom).abs() <= 0.5);

        // Mode switch to Recycle Bin scrolls to top
        feed.soft_delete_card(ids[0]).unwrap();
        feed.set_mode(FeedMode::RecycleBin).unwrap();
        assert_eq!(feed.pull_viewport_plan().scroll_to_y, Some(0.0));

        // Clearing search in Recycle Bin scrolls to top
        feed.set_search_query("card").unwrap();
        assert_eq!(feed.pull_viewport_plan().scroll_to_y, Some(0.0));
        feed.set_search_query("").unwrap();
        assert_eq!(feed.pull_viewport_plan().scroll_to_y, Some(0.0));

        // Mode switch back to Normal scrolls to top
        feed.set_mode(FeedMode::Normal).unwrap();
        assert_eq!(feed.pull_viewport_plan().scroll_to_y, Some(0.0));
    }

    #[test]
    fn test_report_measurements_always_stops_within_3_passes() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        for i in 0..20 {
            feed.paste_text(&format!("card {i}")).unwrap();
        }
        feed.scroll_to_bottom();
        let mut stopped = false;
        for pass in 0..3 {
            let plan = feed.pull_viewport_plan();
            let measured: Vec<CardMeasurement> = plan
                .cards
                .iter()
                .map(|c| CardMeasurement {
                    card_id: c.card_id,
                    height: 120.0 + (pass as f64) * 50.0,
                    overflowed_10_lines: false,
                })
                .collect();
            if !feed.report_measurements(&measured) {
                stopped = true;
                break;
            }
        }
        assert!(stopped, "report_measurements must return false within 3 passes");
    }

    #[test]
    fn test_report_measurements_repulls_when_height_changes_at_or_below_anchor() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 600.0,
        });
        let c1 = feed.paste_text("first card").unwrap().unwrap();
        let c2 = feed.paste_text("second card").unwrap().unwrap();
        let p0 = feed.pull_viewport_plan();
        let card1 = p0.cards.iter().find(|c| c.card_id == c1).unwrap();
        let card2 = p0.cards.iter().find(|c| c.card_id == c2).unwrap();
        let old_h1 = card1.height;
        let old_y2 = card2.y;
        let old_doc_h = p0.document_height;

        let repull = feed.report_measurements(&[CardMeasurement {
            card_id: c1,
            height: old_h1 + 60.0,
            overflowed_10_lines: false,
        }]);
        assert!(
            repull,
            "height delta > 0.5 at/below anchor must request repull so cards below shift"
        );

        let p1 = feed.pull_viewport_plan();
        let card2_after = p1.cards.iter().find(|c| c.card_id == c2).unwrap();
        assert!((card2_after.y - (old_y2 + 60.0)).abs() <= 0.5);
        assert!((p1.document_height - old_doc_h).abs() <= 0.5 || p1.document_height >= old_doc_h);
    }

    #[test]
    fn test_feed_50k_cards_viewport_plan_performance() {
        use std::time::Instant;

        let db = Rc::new(RefCell::new(RopadDb::open_in_memory().unwrap()));
        {
            let mut sql = String::from("BEGIN;");
            for i in 0..50_000 {
                let ts = 1_700_000_000_000_i64 + i;
                sql.push_str(&format!(
                    "INSERT INTO cards (created_at_ms, updated_at_ms, current_version, char_count, newline_count, copy_count, is_deleted, deleted_at_ms, preview_head, current_content, draft_content) VALUES ({ts}, {ts}, 1, 12, 0, 0, 0, NULL, 'card content', 'card content', NULL);"
                ));
            }
            sql.push_str("COMMIT;");
            db.borrow().exec_raw_sql_for_test(&sql).unwrap();
        }

        let mut feed = Feed::new(db).unwrap().with_viewport(Viewport {
            width: 760.0,
            top_y: 250_000.0,
            height: 800.0,
        });
        assert_eq!(feed.visible_card_count(), 50_000);

        let start = Instant::now();
        let plan = feed.pull_viewport_plan();
        let elapsed = start.elapsed();

        assert!(
            !plan.cards.is_empty() && plan.cards.len() <= 40,
            "expected bounded mounted slice for 50k feed, got {}",
            plan.cards.len()
        );
        assert!(
            elapsed.as_millis() < 100,
            "50k viewport plan took too long: {elapsed:?}"
        );
    }

    #[test]
    fn test_set_search_query_clears_stale_pending_focus() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 600.0,
        });
        feed.paste_text("alpha card").unwrap();
        let _ = feed.pull_viewport_plan();

        // create_blank_card queues pending_focus = Some(FocusTarget::Editor)
        let _blank_id = feed.create_blank_card().unwrap();
        // Without pulling first, user types into search field
        feed.set_search_query("alpha").unwrap();
        let plan = feed.pull_viewport_plan();
        assert_eq!(
            plan.focus, None,
            "set_search_query must leave ViewportPlan.focus == None even if a prior intent queued focus"
        );
        assert!(plan.editor_session.is_none());
    }

    #[test]
    fn test_report_measurements_resets_convergence_budget_and_applies_pass3_compensation() {
        let mut feed = Feed::in_memory().with_viewport(Viewport {
            width: 760.0,
            top_y: 0.0,
            height: 400.0,
        });
        let mut ids = Vec::new();
        for i in 0..10 {
            ids.push(feed.paste_text(&format!("card {i}")).unwrap().unwrap());
        }
        let _ = feed.pull_viewport_plan();

        // Scroll partway down so ids[0] sits above the top-visible anchor
        let mid_y = 260.0;
        feed.set_viewport(Viewport {
            width: 760.0,
            top_y: mid_y,
            height: 400.0,
        });
        let p0 = feed.pull_viewport_plan();
        let h0 = p0.cards.iter().find(|c| c.card_id == ids[0]).unwrap().height;

        // Pass 1 & 2 leave convergence_passes = 2 without draining to false
        assert!(feed.report_measurements(&[CardMeasurement {
            card_id: ids[0],
            height: h0 + 20.0,
            overflowed_10_lines: false,
        }]));
        let _ = feed.pull_viewport_plan();
        assert!(feed.report_measurements(&[CardMeasurement {
            card_id: ids[0],
            height: h0 + 40.0,
            overflowed_10_lines: false,
        }]));

        // A fresh non-scroll intent must reset the convergence pass budget
        feed.invalidate_appearance();
        let p_fresh = feed.pull_viewport_plan();
        let h_fresh = p_fresh
            .cards
            .iter()
            .find(|c| c.card_id == ids[0])
            .unwrap()
            .height;
        assert!(
            feed.report_measurements(&[CardMeasurement {
                card_id: ids[0],
                height: h_fresh + 15.0,
                overflowed_10_lines: false,
            }]),
            "fresh intent must reset convergence_passes instead of inheriting pass=2"
        );

        // Pass 2 -> true, Pass 3 -> false, AND Pass 3 must still queue anchor compensation
        let _ = feed.pull_viewport_plan();
        assert!(feed.report_measurements(&[CardMeasurement {
            card_id: ids[0],
            height: h_fresh + 30.0,
            overflowed_10_lines: false,
        }]));
        let p_pass3 = feed.pull_viewport_plan();
        let top_before_pass3 = p_pass3.scroll_to_y.unwrap_or(mid_y);
        assert!(
            !feed.report_measurements(&[CardMeasurement {
                card_id: ids[0],
                height: h_fresh + 75.0,
                overflowed_10_lines: false,
            }]),
            "3rd pass must stop returning true"
        );
        let settled = feed.pull_viewport_plan();
        let expected_y = top_before_pass3 + 45.0;
        assert!(
            settled
                .scroll_to_y
                .is_some_and(|y| (y - expected_y).abs() <= 0.5),
            "Pass 3 must still compute anchor compensation before stopping: got {:?}, expected ~{expected_y}",
            settled.scroll_to_y
        );
    }
}
