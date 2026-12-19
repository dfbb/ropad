use std::path::PathBuf;

const ICONSET_SPECS: [(&str, u32); 10] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
];

fn dump_iconset(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (filename, size) in ICONSET_SPECS {
        ropad::core::icons::write_app_icon_png(&dir.join(filename), size)?;
    }
    Ok(())
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    if let Some(flag) = args.next()
        && flag == "--dump-iconset"
    {
        let dir = args
            .next()
            .map(PathBuf::from)
            .expect("usage: ropad --dump-iconset <dir>");
        dump_iconset(&dir).expect("failed to generate macOS .iconset PNG files");
        return;
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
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
