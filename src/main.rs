fn main() {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .expect("HOME must be set");
        let db_path = home.join(".ropad").join("ropad.sqlite");
        let backup_path = home.join("Documents").join("ropad.sql.gz");
        ropad::macos::app::run_app(db_path, backup_path);
    }
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("Ropad GUI is supported on macOS only.");
    }
}
