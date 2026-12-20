use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;
use rusqlite::{Connection, OpenFlags};

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

const BACKUP_PREAMBLE_SQL: &str = "\
PRAGMA foreign_keys = OFF;
BEGIN TRANSACTION;
DROP TRIGGER IF EXISTS trg_cards_au;
DROP TRIGGER IF EXISTS trg_cards_ai;
DROP TABLE IF EXISTS cards_fts;
DROP TABLE IF EXISTS card_versions;
DROP TABLE IF EXISTS cards;
DROP TABLE IF EXISTS settings;

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE cards (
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

CREATE INDEX idx_cards_visible_order ON cards(is_deleted, created_at_ms ASC, id ASC);
CREATE INDEX idx_cards_visible_copy_order ON cards(is_deleted, copy_count, created_at_ms ASC, id ASC);

CREATE TABLE card_versions (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    card_id       INTEGER NOT NULL REFERENCES cards(id),
    version_num   INTEGER NOT NULL,
    content       TEXT    NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE(card_id, version_num)
);
";

const BACKUP_EPILOGUE_SQL: &str = "\
CREATE VIRTUAL TABLE cards_fts USING fts5(
    current_content,
    content='cards',
    content_rowid='id',
    tokenize='trigram'
);

CREATE TRIGGER trg_cards_ai AFTER INSERT ON cards BEGIN
    INSERT INTO cards_fts(rowid, current_content) VALUES (new.id, new.current_content);
END;

CREATE TRIGGER trg_cards_au AFTER UPDATE OF current_content ON cards BEGIN
    INSERT INTO cards_fts(cards_fts, rowid, current_content) VALUES ('delete', old.id, old.current_content);
    INSERT INTO cards_fts(rowid, current_content) VALUES (new.id, new.current_content);
END;

INSERT INTO cards_fts(cards_fts) VALUES('rebuild');
COMMIT;
PRAGMA foreign_keys = ON;
";

fn write_sql_text(w: &mut impl Write, s: &str) -> std::io::Result<()> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    w.write_all(b"CAST(X'")?;
    let mut buf = [0u8; 1024];
    for chunk in s.as_bytes().chunks(512) {
        for (i, &b) in chunk.iter().enumerate() {
            buf[i * 2] = HEX[(b >> 4) as usize];
            buf[i * 2 + 1] = HEX[(b & 0x0F) as usize];
        }
        w.write_all(&buf[..chunk.len() * 2])?;
    }
    w.write_all(b"' AS TEXT)")
}

fn write_opt_sql_text(w: &mut impl Write, s: Option<&str>) -> std::io::Result<()> {
    match s {
        Some(text) => write_sql_text(w, text),
        None => w.write_all(b"NULL"),
    }
}

pub fn export_sql_gz(db_path: &Path, dest_gz_path: &Path) -> Result<(), BackupError> {
    if let Some(parent) = dest_gz_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let tmp_path = match dest_gz_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(".ropad.sql.gz.tmp"),
        _ => PathBuf::from(".ropad.sql.gz.tmp"),
    };

    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.execute_batch("BEGIN DEFERRED TRANSACTION;")?;

    let tmp_file = File::create(&tmp_path)?;
    let mut w = GzEncoder::new(BufWriter::new(tmp_file), Compression::default());

    w.write_all(BACKUP_PREAMBLE_SQL.as_bytes())?;

    // Export settings
    {
        let mut stmt = conn.prepare("SELECT key, value FROM settings ORDER BY key ASC")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let value: String = row.get(1)?;
            w.write_all(b"INSERT INTO settings (key, value) VALUES (")?;
            write_sql_text(&mut w, &key)?;
            w.write_all(b", ")?;
            write_sql_text(&mut w, &value)?;
            w.write_all(b");\n")?;
        }
    }

    // Export all cards (including soft-deleted rows)
    {
        let mut stmt = conn.prepare(
            "SELECT id, created_at_ms, updated_at_ms, current_version, char_count, newline_count,
                    copy_count, is_deleted, deleted_at_ms, preview_head, current_content, draft_content
             FROM cards
             ORDER BY id ASC",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let created_at_ms: i64 = row.get(1)?;
            let updated_at_ms: i64 = row.get(2)?;
            let current_version: i64 = row.get(3)?;
            let char_count: i64 = row.get(4)?;
            let newline_count: i64 = row.get(5)?;
            let copy_count: i64 = row.get(6)?;
            let is_deleted: i64 = row.get(7)?;
            let deleted_at_ms: Option<i64> = row.get(8)?;
            let preview_head: String = row.get(9)?;
            let current_content: String = row.get(10)?;
            let draft_content: Option<String> = row.get(11)?;

            write!(
                w,
                "INSERT INTO cards (id, created_at_ms, updated_at_ms, current_version, char_count, newline_count, copy_count, is_deleted, deleted_at_ms, preview_head, current_content, draft_content) VALUES ({id}, {created_at_ms}, {updated_at_ms}, {current_version}, {char_count}, {newline_count}, {copy_count}, {is_deleted}, "
            )?;
            match deleted_at_ms {
                Some(ts) => write!(w, "{ts}")?,
                None => w.write_all(b"NULL")?,
            }
            w.write_all(b", ")?;
            write_sql_text(&mut w, &preview_head)?;
            w.write_all(b", ")?;
            write_sql_text(&mut w, &current_content)?;
            w.write_all(b", ")?;
            write_opt_sql_text(&mut w, draft_content.as_deref())?;
            w.write_all(b");\n")?;
        }
    }

    // Export all card_versions
    {
        let mut stmt = conn.prepare(
            "SELECT id, card_id, version_num, content, created_at_ms
             FROM card_versions
             ORDER BY id ASC",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let card_id: i64 = row.get(1)?;
            let version_num: i64 = row.get(2)?;
            let content: String = row.get(3)?;
            let created_at_ms: i64 = row.get(4)?;

            write!(
                w,
                "INSERT INTO card_versions (id, card_id, version_num, content, created_at_ms) VALUES ({id}, {card_id}, {version_num}, "
            )?;
            write_sql_text(&mut w, &content)?;
            writeln!(w, ", {created_at_ms});")?;
        }
    }

    w.write_all(BACKUP_EPILOGUE_SQL.as_bytes())?;
    drop(conn);

    let mut buf_writer = w.finish()?;
    buf_writer.flush()?;
    let file = buf_writer.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    drop(file);

    std::fs::rename(&tmp_path, dest_gz_path)?;
    Ok(())
}

pub struct BackupWorker {
    tx: Option<mpsc::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl BackupWorker {
    pub fn spawn(db_path: PathBuf, dest_gz_path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel::<()>();
        let handle = thread::spawn(move || {
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                let _ = export_sql_gz(&db_path, &dest_gz_path);
            }
        });
        Self {
            tx: Some(tx),
            handle: Some(handle),
        }
    }

    pub fn trigger(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(());
        }
    }

    pub fn shutdown(mut self) {
        drop(self.tx.take());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sql_gz_backup_lossless_roundtrip_into_existing_db() {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let dir = std::env::temp_dir().join(format!("ropad_bak_t1_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src_db_path = dir.join("src.sqlite");
        let gz_path = dir.join("ropad.sql.gz");
        let dst_db_path = dir.join("dst.sqlite");

        let tricky = "line1\r\nline2'quote\"double\0nul_byte 🦀 主题";
        let mut src_db = crate::core::db::RopadDb::open(&src_db_path).unwrap();
        src_db.set_setting("theme", "TokyoNight").unwrap();
        let c1 = src_db.insert_card(tricky, 1000).unwrap().meta;
        src_db
            .finish_edit(c1.id, &format!("{tricky} v2"), 2000)
            .unwrap();
        for _ in 0..4 {
            src_db.increment_copy_count(c1.id).unwrap();
        }
        let c2 = src_db.insert_card("to be soft deleted", 3000).unwrap().meta;
        src_db.soft_delete_card(c2.id, 3500).unwrap();
        let c3 = src_db.insert_card("newer unpinned card", 4000).unwrap().meta;

        export_sql_gz(&src_db_path, &gz_path).unwrap();
        assert!(gz_path.is_file());

        // Pre-populate dst_db so IF NOT EXISTS collisions would fail if not dropped idempotently
        let mut dst_db = crate::core::db::RopadDb::open(&dst_db_path).unwrap();
        dst_db
            .insert_card("pre-existing row that should be replaced", 50)
            .unwrap();
        drop(dst_db);

        let mut sql = String::new();
        GzDecoder::new(std::fs::File::open(&gz_path).unwrap())
            .read_to_string(&mut sql)
            .unwrap();
        let conn = rusqlite::Connection::open(&dst_db_path).unwrap();
        conn.execute_batch(&sql).unwrap();
        drop(conn);

        let restored = crate::core::db::RopadDb::open(&dst_db_path).unwrap();
        assert_eq!(
            restored.get_setting("theme").unwrap().as_deref(),
            Some("TokyoNight")
        );
        let metas = restored.load_visible_metas().unwrap();
        assert_eq!(metas.len(), 2);
        // c3 (copy_count=0) stays in chronological group before c1 (copy_count=4 > 2)
        assert_eq!(metas[0].id, c3.id);
        assert_eq!(metas[0].copy_count, 0);
        assert_eq!(metas[1].id, c1.id);
        assert_eq!(metas[1].copy_count, 4);
        assert_eq!(
            restored.load_full_content(c1.id).unwrap(),
            format!("{tricky} v2")
        );
        assert_eq!(restored.list_versions(c1.id).unwrap().len(), 2);
        // Soft-deleted card versions remain intact in SQLite, and rebuilt FTS5 works immediately
        assert_eq!(restored.list_versions(c2.id).unwrap().len(), 1);
        assert_eq!(restored.search_visible_ids("nul_byte").unwrap(), vec![c1.id]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_backup_worker_trigger_and_shutdown() {
        let dir = std::env::temp_dir().join(format!("ropad_bak_t2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("ropad.sqlite");
        let gz_path = dir.join("nested").join("ropad.sql.gz");

        let mut db = crate::core::db::RopadDb::open(&db_path).unwrap();
        db.insert_card("worker backup payload", 1234).unwrap();
        drop(db);

        let worker = BackupWorker::spawn(db_path, gz_path.clone());
        worker.trigger();
        worker.trigger();
        worker.shutdown();

        assert!(gz_path.is_file());
        assert!(!gz_path.parent().unwrap().join(".ropad.sql.gz.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
