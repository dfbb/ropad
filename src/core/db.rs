use std::path::{Path, PathBuf};

pub const PREVIEW_HEAD_CHARS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardMeta {
    pub id: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub current_version: i64,
    pub char_count: usize,
    pub newline_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardVersion {
    pub version_num: i64,
    pub content: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertCardOutcome {
    pub meta: CardMeta,
    pub total_inserted_cards: u64,
    pub should_trigger_backup: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishEditOutcome {
    pub version_created: bool,
    pub meta: CardMeta,
}

pub struct RopadDb {
    path: PathBuf,
}

impl RopadDb {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Ok(Self { path: path.to_path_buf() })
    }
    pub fn path(&self) -> &Path { &self.path }
    pub fn load_visible_metas(&self) -> rusqlite::Result<Vec<CardMeta>> { unimplemented!() }
    pub fn insert_card(&mut self, _content: &str, _now_ms: i64) -> rusqlite::Result<InsertCardOutcome> { unimplemented!() }
    pub fn save_draft(&self, _card_id: i64, _draft: &str) -> rusqlite::Result<()> { unimplemented!() }
    pub fn finish_edit(&mut self, _card_id: i64, _new_content: &str, _now_ms: i64) -> rusqlite::Result<FinishEditOutcome> { unimplemented!() }
    pub fn load_preview_heads(&self, _ids: &[i64]) -> rusqlite::Result<Vec<(i64, String)>> { unimplemented!() }
    pub fn load_full_content(&self, _card_id: i64) -> rusqlite::Result<String> { unimplemented!() }
    pub fn list_versions(&self, _card_id: i64) -> rusqlite::Result<Vec<CardVersion>> { unimplemented!() }
    pub fn restore_version(&mut self, _card_id: i64, _target_version_num: i64, _now_ms: i64) -> rusqlite::Result<CardMeta> { unimplemented!() }
    pub fn soft_delete_card(&mut self, _card_id: i64, _now_ms: i64) -> rusqlite::Result<()> { unimplemented!() }
    pub fn search_visible_ids(&self, _query: &str) -> rusqlite::Result<Vec<i64>> { unimplemented!() }
    pub fn get_setting(&self, _key: &str) -> rusqlite::Result<Option<String>> { unimplemented!() }
    pub fn set_setting(&self, _key: &str, _value: &str) -> rusqlite::Result<()> { unimplemented!() }
}
