use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

pub const PREVIEW_HEAD_CHARS: usize = 4096;
pub const PINNED_COPY_COUNT_THRESHOLD: u64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardMeta {
    pub id: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub current_version: i64,
    pub char_count: usize,
    pub newline_count: usize,
    pub copy_count: u64,
}

pub fn card_sort_key(meta: &CardMeta) -> (u8, u64, i64, i64) {
    if meta.copy_count > PINNED_COPY_COUNT_THRESHOLD {
        (1, meta.copy_count, meta.created_at_ms, meta.id)
    } else {
        (0, 0, meta.created_at_ms, meta.id)
    }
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
    conn: Connection,
}

const SCHEMA_SQL: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cards (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL,
    current_version INTEGER NOT NULL DEFAULT 1,
    char_count      INTEGER NOT NULL,
    newline_count   INTEGER NOT NULL,
    copy_count      INTEGER NOT NULL DEFAULT 0,
    is_deleted      INTEGER NOT NULL DEFAULT 0,
    deleted_at_ms   INTEGER,
    preview_head    TEXT    NOT NULL,
    current_content TEXT    NOT NULL,
    draft_content   TEXT
);

CREATE INDEX IF NOT EXISTS idx_cards_visible_order
    ON cards(is_deleted, created_at_ms ASC, id ASC);

CREATE TABLE IF NOT EXISTS card_versions (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    card_id       INTEGER NOT NULL REFERENCES cards(id),
    version_num   INTEGER NOT NULL,
    content       TEXT    NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE(card_id, version_num)
);

CREATE VIRTUAL TABLE IF NOT EXISTS cards_fts USING fts5(
    current_content,
    content='cards',
    content_rowid='id',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS trg_cards_ai AFTER INSERT ON cards BEGIN
    INSERT INTO cards_fts(rowid, current_content) VALUES (new.id, new.current_content);
END;

CREATE TRIGGER IF NOT EXISTS trg_cards_au AFTER UPDATE OF current_content ON cards BEGIN
    INSERT INTO cards_fts(cards_fts, rowid, current_content) VALUES ('delete', old.id, old.current_content);
    INSERT INTO cards_fts(rowid, current_content) VALUES (new.id, new.current_content);
END;
";

fn compute_content_stats(content: &str) -> (usize, usize, &str) {
    let mut char_count = 0usize;
    let mut preview_end = content.len();
    for (byte_idx, _) in content.char_indices() {
        if char_count == PREVIEW_HEAD_CHARS {
            preview_end = byte_idx;
        }
        char_count += 1;
    }
    let newline_count = content.bytes().filter(|&b| b == b'\n').count();
    (char_count, newline_count, &content[..preview_end])
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl RopadDb {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(e)));
        }

        let mut conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA_SQL)?;

        // Migrate pre-existing cards tables that predate copy_count before indexing it.
        let has_copy_count = {
            let mut stmt = conn.prepare("PRAGMA table_info(cards)")?;
            let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut found = false;
            for name in names {
                if name? == "copy_count" {
                    found = true;
                    break;
                }
            }
            found
        };
        if !has_copy_count {
            conn.execute(
                "ALTER TABLE cards ADD COLUMN copy_count INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_cards_visible_copy_order
             ON cards(is_deleted, copy_count, created_at_ms ASC, id ASC)",
            [],
        )?;

        // Recover any uncommitted crash drafts before exposing visible card metadata.
        {
            let tx = conn.transaction()?;
            let pending: Vec<(i64, i64, String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, current_version, current_content, draft_content
                     FROM cards
                     WHERE draft_content IS NOT NULL AND is_deleted = 0",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };

            let now_ms = current_unix_ms();
            for (card_id, current_version, current_content, draft_content) in pending {
                if draft_content != current_content {
                    let next_version = current_version + 1;
                    let (char_count, newline_count, preview_head) =
                        compute_content_stats(&draft_content);
                    tx.execute(
                        "INSERT INTO card_versions (card_id, version_num, content, created_at_ms)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![card_id, next_version, &draft_content, now_ms],
                    )?;
                    tx.execute(
                        "UPDATE cards
                         SET updated_at_ms = ?1,
                             current_version = ?2,
                             char_count = ?3,
                             newline_count = ?4,
                             preview_head = ?5,
                             current_content = ?6,
                             draft_content = NULL
                         WHERE id = ?7",
                        params![
                            now_ms,
                            next_version,
                            char_count as i64,
                            newline_count as i64,
                            preview_head,
                            &draft_content,
                            card_id,
                        ],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE cards SET draft_content = NULL WHERE id = ?1",
                        params![card_id],
                    )?;
                }
            }
            tx.commit()?;
        }

        Ok(Self {
            path: path.to_path_buf(),
            conn,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load_visible_metas(&self) -> rusqlite::Result<Vec<CardMeta>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, created_at_ms, updated_at_ms, current_version, char_count, newline_count, copy_count
             FROM cards
             WHERE is_deleted = 0
             ORDER BY
                 CASE WHEN copy_count > 2 THEN 1 ELSE 0 END ASC,
                 CASE WHEN copy_count > 2 THEN copy_count ELSE 0 END ASC,
                 created_at_ms ASC,
                 id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CardMeta {
                id: row.get(0)?,
                created_at_ms: row.get(1)?,
                updated_at_ms: row.get(2)?,
                current_version: row.get(3)?,
                char_count: row.get::<_, i64>(4)? as usize,
                newline_count: row.get::<_, i64>(5)? as usize,
                copy_count: row.get::<_, i64>(6)? as u64,
            })
        })?;
        rows.collect()
    }

    pub fn insert_card(&mut self, content: &str, now_ms: i64) -> rusqlite::Result<InsertCardOutcome> {
        let (char_count, newline_count, preview_head) = compute_content_stats(content);
        let tx = self.conn.transaction()?;

        tx.execute(
            "INSERT INTO cards (
                created_at_ms, updated_at_ms, current_version, char_count, newline_count,
                copy_count, is_deleted, deleted_at_ms, preview_head, current_content, draft_content
             ) VALUES (?1, ?1, 1, ?2, ?3, 0, 0, NULL, ?4, ?5, NULL)",
            params![
                now_ms,
                char_count as i64,
                newline_count as i64,
                preview_head,
                content,
            ],
        )?;
        let card_id = tx.last_insert_rowid();

        tx.execute(
            "INSERT INTO card_versions (card_id, version_num, content, created_at_ms)
             VALUES (?1, 1, ?2, ?3)",
            params![card_id, content, now_ms],
        )?;

        let prev_total: u64 = tx
            .query_row(
                "SELECT value FROM settings WHERE key = 'total_inserted_cards'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let total_inserted_cards = prev_total + 1;

        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('total_inserted_cards', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![total_inserted_cards.to_string()],
        )?;

        tx.commit()?;

        Ok(InsertCardOutcome {
            meta: CardMeta {
                id: card_id,
                created_at_ms: now_ms,
                updated_at_ms: now_ms,
                current_version: 1,
                char_count,
                newline_count,
                copy_count: 0,
            },
            total_inserted_cards,
            should_trigger_backup: total_inserted_cards > 0 && total_inserted_cards % 10 == 0,
        })
    }

    pub fn increment_copy_count(&mut self, card_id: i64) -> rusqlite::Result<u64> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE cards SET copy_count = copy_count + 1 WHERE id = ?1",
            params![card_id],
        )?;
        let copy_count: i64 = tx.query_row(
            "SELECT copy_count FROM cards WHERE id = ?1",
            params![card_id],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(copy_count as u64)
    }

    pub fn save_draft(&self, card_id: i64, draft: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE cards SET draft_content = ?1 WHERE id = ?2",
            params![draft, card_id],
        )?;
        Ok(())
    }

    pub fn finish_edit(
        &mut self,
        card_id: i64,
        new_content: &str,
        now_ms: i64,
    ) -> rusqlite::Result<FinishEditOutcome> {
        let tx = self.conn.transaction()?;
        let (
            created_at_ms,
            updated_at_ms,
            current_version,
            old_char_count,
            old_newline_count,
            copy_count,
            current_content,
        ): (i64, i64, i64, i64, i64, i64, String) = tx.query_row(
            "SELECT created_at_ms, updated_at_ms, current_version, char_count, newline_count, copy_count, current_content
             FROM cards
             WHERE id = ?1",
            params![card_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )?;

        if new_content != current_content {
            let next_version = current_version + 1;
            let (char_count, newline_count, preview_head) = compute_content_stats(new_content);
            tx.execute(
                "INSERT INTO card_versions (card_id, version_num, content, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4)",
                params![card_id, next_version, new_content, now_ms],
            )?;
            tx.execute(
                "UPDATE cards
                 SET updated_at_ms = ?1,
                     current_version = ?2,
                     char_count = ?3,
                     newline_count = ?4,
                     preview_head = ?5,
                     current_content = ?6,
                     draft_content = NULL
                 WHERE id = ?7",
                params![
                    now_ms,
                    next_version,
                    char_count as i64,
                    newline_count as i64,
                    preview_head,
                    new_content,
                    card_id,
                ],
            )?;
            tx.commit()?;
            Ok(FinishEditOutcome {
                version_created: true,
                meta: CardMeta {
                    id: card_id,
                    created_at_ms,
                    updated_at_ms: now_ms,
                    current_version: next_version,
                    char_count,
                    newline_count,
                    copy_count: copy_count as u64,
                },
            })
        } else {
            tx.execute(
                "UPDATE cards SET draft_content = NULL WHERE id = ?1",
                params![card_id],
            )?;
            tx.commit()?;
            Ok(FinishEditOutcome {
                version_created: false,
                meta: CardMeta {
                    id: card_id,
                    created_at_ms,
                    updated_at_ms,
                    current_version,
                    char_count: old_char_count as usize,
                    newline_count: old_newline_count as usize,
                    copy_count: copy_count as u64,
                },
            })
        }
    }

    pub fn load_preview_heads(&self, ids: &[i64]) -> rusqlite::Result<Vec<(i64, String)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut results = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!("SELECT id, preview_head FROM cards WHERE id IN ({placeholders})");
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
            for row in rows {
                results.push(row?);
            }
        }
        Ok(results)
    }

    pub fn load_full_content(&self, card_id: i64) -> rusqlite::Result<String> {
        self.conn.query_row(
            "SELECT current_content FROM cards WHERE id = ?1",
            params![card_id],
            |row| row.get(0),
        )
    }

    pub fn list_versions(&self, card_id: i64) -> rusqlite::Result<Vec<CardVersion>> {
        let mut stmt = self.conn.prepare(
            "SELECT version_num, content, created_at_ms
             FROM card_versions
             WHERE card_id = ?1
             ORDER BY version_num DESC",
        )?;
        let rows = stmt.query_map(params![card_id], |row| {
            Ok(CardVersion {
                version_num: row.get(0)?,
                content: row.get(1)?,
                created_at_ms: row.get(2)?,
            })
        })?;
        rows.collect()
    }

    pub fn restore_version(
        &mut self,
        card_id: i64,
        target_version_num: i64,
        now_ms: i64,
    ) -> rusqlite::Result<CardMeta> {
        let tx = self.conn.transaction()?;
        let target_content: String = tx.query_row(
            "SELECT content FROM card_versions WHERE card_id = ?1 AND version_num = ?2",
            params![card_id, target_version_num],
            |row| row.get(0),
        )?;
        let (
            created_at_ms,
            updated_at_ms,
            current_version,
            old_char_count,
            old_newline_count,
            copy_count,
        ): (i64, i64, i64, i64, i64, i64) = tx.query_row(
            "SELECT created_at_ms, updated_at_ms, current_version, char_count, newline_count, copy_count
             FROM cards
             WHERE id = ?1",
            params![card_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )?;

        if target_version_num == current_version {
            tx.execute(
                "UPDATE cards SET draft_content = NULL WHERE id = ?1",
                params![card_id],
            )?;
            tx.commit()?;
            return Ok(CardMeta {
                id: card_id,
                created_at_ms,
                updated_at_ms,
                current_version,
                char_count: old_char_count as usize,
                newline_count: old_newline_count as usize,
                copy_count: copy_count as u64,
            });
        }

        let next_version = current_version + 1;
        let (char_count, newline_count, preview_head) = compute_content_stats(&target_content);
        tx.execute(
            "INSERT INTO card_versions (card_id, version_num, content, created_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![card_id, next_version, &target_content, now_ms],
        )?;
        tx.execute(
            "UPDATE cards
             SET updated_at_ms = ?1,
                 current_version = ?2,
                 char_count = ?3,
                 newline_count = ?4,
                 preview_head = ?5,
                 current_content = ?6,
                 draft_content = NULL
             WHERE id = ?7",
            params![
                now_ms,
                next_version,
                char_count as i64,
                newline_count as i64,
                preview_head,
                &target_content,
                card_id,
            ],
        )?;
        tx.commit()?;

        Ok(CardMeta {
            id: card_id,
            created_at_ms,
            updated_at_ms: now_ms,
            current_version: next_version,
            char_count,
            newline_count,
            copy_count: copy_count as u64,
        })
    }

    pub fn soft_delete_card(&mut self, card_id: i64, now_ms: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE cards SET is_deleted = 1, deleted_at_ms = ?1, draft_content = NULL WHERE id = ?2",
            params![now_ms, card_id],
        )?;
        Ok(())
    }

    pub fn search_visible_ids(&self, query: &str) -> rusqlite::Result<Vec<i64>> {
        let q = query.trim();
        if q.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT id
                 FROM cards
                 WHERE is_deleted = 0
                 ORDER BY
                     CASE WHEN copy_count > 2 THEN 1 ELSE 0 END ASC,
                     CASE WHEN copy_count > 2 THEN copy_count ELSE 0 END ASC,
                     created_at_ms ASC,
                     id ASC",
            )?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            return rows.collect();
        }

        if q.chars().count() >= 3 {
            let fts_query = format!("\"{}\"", q.replace('"', "\"\""));
            let mut stmt = self.conn.prepare(
                "SELECT c.id
                 FROM cards_fts f
                 JOIN cards c ON c.id = f.rowid
                 WHERE cards_fts MATCH ?1 AND c.is_deleted = 0
                 ORDER BY
                     CASE WHEN c.copy_count > 2 THEN 1 ELSE 0 END ASC,
                     CASE WHEN c.copy_count > 2 THEN c.copy_count ELSE 0 END ASC,
                     c.created_at_ms ASC,
                     c.id ASC",
            )?;
            let rows = stmt.query_map(params![fts_query], |row| row.get(0))?;
            rows.collect()
        } else if q.is_ascii() {
            let mut stmt = self.conn.prepare(
                "SELECT id
                 FROM cards
                 WHERE is_deleted = 0 AND INSTR(LOWER(current_content), LOWER(?1)) > 0
                 ORDER BY
                     CASE WHEN copy_count > 2 THEN 1 ELSE 0 END ASC,
                     CASE WHEN copy_count > 2 THEN copy_count ELSE 0 END ASC,
                     created_at_ms ASC,
                     id ASC",
            )?;
            let rows = stmt.query_map(params![q], |row| row.get(0))?;
            rows.collect()
        } else if q.chars().all(|c| c.to_lowercase().eq(c.to_uppercase())) {
            let mut stmt = self.conn.prepare(
                "SELECT id
                 FROM cards
                 WHERE is_deleted = 0 AND INSTR(current_content, ?1) > 0
                 ORDER BY
                     CASE WHEN copy_count > 2 THEN 1 ELSE 0 END ASC,
                     CASE WHEN copy_count > 2 THEN copy_count ELSE 0 END ASC,
                     created_at_ms ASC,
                     id ASC",
            )?;
            let rows = stmt.query_map(params![q], |row| row.get(0))?;
            rows.collect()
        } else {
            let needle = q.to_lowercase();
            let mut stmt = self.conn.prepare(
                "SELECT id, current_content
                 FROM cards
                 WHERE is_deleted = 0
                 ORDER BY
                     CASE WHEN copy_count > 2 THEN 1 ELSE 0 END ASC,
                     CASE WHEN copy_count > 2 THEN copy_count ELSE 0 END ASC,
                     created_at_ms ASC,
                     id ASC",
            )?;
            let mut matched = Vec::new();
            let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
            for row in rows {
                let (id, content) = row?;
                if content.to_lowercase().contains(&needle) {
                    matched.push(id);
                }
            }
            Ok(matched)
        }
    }

    pub fn get_setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_insert_backup_counter_and_chronological_order() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t1_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");
        let mut db = RopadDb::open(&db_path).unwrap();

        for i in 1..=10 {
            let out = db
                .insert_card(&format!("card #{i}"), 1_700_000_000_000 + i)
                .unwrap();
            assert_eq!(out.total_inserted_cards, i as u64);
            assert_eq!(out.should_trigger_backup, i == 10);
        }
        let metas = db.load_visible_metas().unwrap();
        assert_eq!(metas.len(), 10);
        assert!(
            metas
                .windows(2)
                .all(|w| (w[0].created_at_ms, w[0].id) < (w[1].created_at_ms, w[1].id))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_draft_revert_clears_draft_without_phantom_version_on_restart() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");
        {
            let mut db = RopadDb::open(&db_path).unwrap();
            let c = db.insert_card("hello", 100).unwrap().meta;
            db.save_draft(c.id, "hello modified").unwrap();
            // User reverts back to original "hello" and exits edit mode
            let fin = db.finish_edit(c.id, "hello", 200).unwrap();
            assert!(!fin.version_created);
            assert_eq!(fin.meta.current_version, 1);
        }
        // Reopen DB: stale draft must NOT resurrect as phantom v2
        let db = RopadDb::open(&db_path).unwrap();
        let metas = db.load_visible_metas().unwrap();
        assert_eq!(metas[0].current_version, 1);
        assert_eq!(db.load_full_content(metas[0].id).unwrap(), "hello");

        // Simulate real crash with uncommitted draft != current_content
        db.save_draft(metas[0].id, "crashed draft\nline 2").unwrap();
        drop(db);

        let db2 = RopadDb::open(&db_path).unwrap();
        let m2 = &db2.load_visible_metas().unwrap()[0];
        assert_eq!(m2.current_version, 2);
        assert_eq!(m2.newline_count, 1);
        assert_eq!(
            db2.load_full_content(m2.id).unwrap(),
            "crashed draft\nline 2"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_version_history_restore_and_soft_delete_permanence() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t3_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");
        let mut db = RopadDb::open(&db_path).unwrap();

        let c = db.insert_card("v1 text", 100).unwrap().meta;
        let v2 = db.finish_edit(c.id, "v2 text", 200).unwrap();
        assert!(v2.version_created && v2.meta.current_version == 2);
        let v3 = db.finish_edit(c.id, "v3 text", 300).unwrap();
        assert_eq!(v3.meta.current_version, 3);

        // Restore v1 -> appends v4 with "v1 text", keeping v1..v3 intact
        let restored = db.restore_version(c.id, 1, 400).unwrap();
        assert_eq!(restored.current_version, 4);
        assert_eq!(db.load_full_content(c.id).unwrap(), "v1 text");
        let versions = db.list_versions(c.id).unwrap();
        assert_eq!(versions.len(), 4);
        assert_eq!(versions[0].version_num, 4);
        assert_eq!(versions[1].content, "v3 text");

        // Restoring current version clears draft without creating a new version
        db.save_draft(c.id, "unsaved draft").unwrap();
        let same = db.restore_version(c.id, 4, 450).unwrap();
        assert_eq!(same.current_version, 4);

        // Soft-delete hides from UI/search but keeps row + versions in SQLite
        db.soft_delete_card(c.id, 500).unwrap();
        assert!(db.load_visible_metas().unwrap().is_empty());
        assert_eq!(db.list_versions(c.id).unwrap().len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_search_fts_syntax_chars_and_short_cjk_and_soft_delete() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t4_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");
        let mut db = RopadDb::open(&db_path).unwrap();

        let c1 = db
            .insert_card("cargo build --release && println!(\"ok\")", 100)
            .unwrap()
            .meta;
        let c2 = db
            .insert_card("切换主题配色 AND NOT OR foo:bar", 200)
            .unwrap()
            .meta;
        let c3 = db.insert_card("软删除卡片不展示 主题", 300).unwrap().meta;
        db.soft_delete_card(c3.id, 350).unwrap();

        assert_eq!(db.search_visible_ids("--release").unwrap(), vec![c1.id]);
        assert_eq!(
            db.search_visible_ids("println!(\"ok\")").unwrap(),
            vec![c1.id]
        );
        assert_eq!(db.search_visible_ids("foo:bar").unwrap(), vec![c2.id]);
        assert_eq!(db.search_visible_ids("AND").unwrap(), vec![c2.id]);
        // 1-char and 2-char CJK fallback (6 UTF-8 bytes, 2 Unicode chars!)
        assert_eq!(db.search_visible_ids("主").unwrap(), vec![c2.id]);
        assert_eq!(db.search_visible_ids("主题").unwrap(), vec![c2.id]);
        // Empty query returns all visible cards in chronological order
        assert_eq!(db.search_visible_ids("   ").unwrap(), vec![c1.id, c2.id]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_preview_head_unicode_slicing_and_batch_load() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t5_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");
        let mut db = RopadDb::open(&db_path).unwrap();

        assert!(db.load_preview_heads(&[]).unwrap().is_empty());

        let long_cjk = "中".repeat(PREVIEW_HEAD_CHARS + 25);
        let c = db.insert_card(&long_cjk, 100).unwrap().meta;
        assert_eq!(c.char_count, PREVIEW_HEAD_CHARS + 25);
        let heads = db.load_preview_heads(&[c.id]).unwrap();
        assert_eq!(heads.len(), 1);
        assert_eq!(heads[0].0, c.id);
        assert_eq!(heads[0].1.chars().count(), PREVIEW_HEAD_CHARS);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_migrate_legacy_cards_table_without_copy_count() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t6_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("ropad.sqlite");

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE cards (
                    id              INTEGER PRIMARY KEY AUTOINCREMENT,
                    created_at_ms   INTEGER NOT NULL,
                    updated_at_ms   INTEGER NOT NULL,
                    current_version INTEGER NOT NULL DEFAULT 1,
                    char_count      INTEGER NOT NULL,
                    newline_count   INTEGER NOT NULL,
                    is_deleted      INTEGER NOT NULL DEFAULT 0,
                    deleted_at_ms   INTEGER,
                    preview_head    TEXT    NOT NULL,
                    current_content TEXT    NOT NULL,
                    draft_content   TEXT
                );
                INSERT INTO cards (
                    created_at_ms, updated_at_ms, current_version, char_count, newline_count,
                    is_deleted, deleted_at_ms, preview_head, current_content, draft_content
                ) VALUES (1000, 1000, 1, 6, 0, 0, NULL, 'legacy', 'legacy', NULL);",
            )
            .unwrap();
        }

        let mut db = RopadDb::open(&db_path).unwrap();
        let metas = db.load_visible_metas().unwrap();
        assert_eq!(metas.len(), 1);
        assert_eq!(metas[0].copy_count, 0);
        assert_eq!(db.increment_copy_count(metas[0].id).unwrap(), 1);
        assert_eq!(db.load_visible_metas().unwrap()[0].copy_count, 1);

        let idx_exists: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_cards_visible_copy_order'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(idx_exists, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_increment_copy_count_persists_and_survives_edit_and_restore() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t7_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");

        let card_id = {
            let mut db = RopadDb::open(&db_path).unwrap();
            let c = db.insert_card("v1 payload", 1000).unwrap().meta;
            assert_eq!(c.copy_count, 0);

            assert_eq!(db.increment_copy_count(c.id).unwrap(), 1);
            assert_eq!(db.increment_copy_count(c.id).unwrap(), 2);
            assert_eq!(db.increment_copy_count(c.id).unwrap(), 3);

            // Must not touch updated_at_ms, current_version, or card_versions
            let m = &db.load_visible_metas().unwrap()[0];
            assert_eq!(m.copy_count, 3);
            assert_eq!(m.updated_at_ms, 1000);
            assert_eq!(m.current_version, 1);
            assert_eq!(db.list_versions(c.id).unwrap().len(), 1);

            // finish_edit (no-op and real edit) preserves copy_count
            let same = db.finish_edit(c.id, "v1 payload", 1500).unwrap();
            assert!(!same.version_created);
            assert_eq!(same.meta.copy_count, 3);

            let edited = db.finish_edit(c.id, "v2 payload", 2000).unwrap();
            assert!(edited.version_created);
            assert_eq!(edited.meta.copy_count, 3);

            // restore_version (same version and older version) preserves copy_count
            let restored_same = db.restore_version(c.id, 2, 2500).unwrap();
            assert_eq!(restored_same.copy_count, 3);

            let restored_v1 = db.restore_version(c.id, 1, 3000).unwrap();
            assert_eq!(restored_v1.current_version, 3);
            assert_eq!(restored_v1.copy_count, 3);

            c.id
        };

        // Persists across DB reopen
        let db = RopadDb::open(&db_path).unwrap();
        let metas = db.load_visible_metas().unwrap();
        assert_eq!(metas.len(), 1);
        assert_eq!(metas[0].id, card_id);
        assert_eq!(metas[0].copy_count, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_copy_count_ordering_in_load_and_search_branches() {
        let dir = std::env::temp_dir().join(format!("ropad_db_t8_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");
        let mut db = RopadDb::open(&db_path).unwrap();

        // Insert cards in chronological order (older to newer) and assign copy_count in {5, 2, 3, 1, 4, 0}.
        let c_cnt5 = db.insert_card("alpha 主题 Ä c5", 100).unwrap().meta;
        let c_cnt2 = db.insert_card("alpha 主题 Ä c2", 200).unwrap().meta;
        let c_cnt3 = db.insert_card("alpha 主题 Ä c3", 300).unwrap().meta;
        let c_cnt1 = db.insert_card("alpha 主题 Ä c1", 400).unwrap().meta;
        let c_cnt4 = db.insert_card("alpha 主题 Ä c4", 500).unwrap().meta;
        let c_cnt0 = db.insert_card("alpha 主题 Ä c0", 600).unwrap().meta;

        for (id, count) in [
            (c_cnt5.id, 5),
            (c_cnt2.id, 2),
            (c_cnt3.id, 3),
            (c_cnt1.id, 1),
            (c_cnt4.id, 4),
            (c_cnt0.id, 0),
        ] {
            for _ in 0..count {
                db.increment_copy_count(id).unwrap();
            }
        }

        // Expected order:
        // 1) copy_count <= 2 in chronological order (ending with newest pasted c_cnt0): c_cnt2 (200), c_cnt1 (400), c_cnt0 (600)
        // 2) copy_count > 2 after newest pasted, sorted ascending by copy_count (3, 4, 5): c_cnt3 (3), c_cnt4 (4), c_cnt5 (5)
        let expected_ids = vec![
            c_cnt2.id, c_cnt1.id, c_cnt0.id, c_cnt3.id, c_cnt4.id, c_cnt5.id,
        ];

        let metas = db.load_visible_metas().unwrap();
        let actual_ids: Vec<i64> = metas.iter().map(|m| m.id).collect();
        assert_eq!(actual_ids, expected_ids);

        // Verify card_sort_key matches SQL ordering
        let mut sorted_by_key = metas.clone();
        sorted_by_key.reverse();
        sorted_by_key.sort_by_key(card_sort_key);
        assert_eq!(sorted_by_key, metas);

        // All search_visible_ids branches preserve the exact same order
        assert_eq!(db.search_visible_ids("").unwrap(), expected_ids);
        assert_eq!(db.search_visible_ids("alpha").unwrap(), expected_ids);
        assert_eq!(db.search_visible_ids("al").unwrap(), expected_ids);
        assert_eq!(db.search_visible_ids("主题").unwrap(), expected_ids);
        assert_eq!(db.search_visible_ids("ä").unwrap(), expected_ids);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
