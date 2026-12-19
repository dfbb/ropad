use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn export_sql_gz(_db_path: &Path, _dest_gz_path: &Path) -> Result<(), BackupError> {
    unimplemented!()
}

pub struct BackupWorker;

impl BackupWorker {
    pub fn spawn(_db_path: PathBuf, _dest_gz_path: PathBuf) -> Self { Self }
    pub fn trigger(&self) {}
    pub fn shutdown(self) {}
}
