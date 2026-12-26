use std::cell::RefCell;
use std::rc::Rc;

use crate::core::db::RopadDb;
use crate::core::fonts::{clamp_font_size, parse_saved_font_family, parse_saved_font_size};
use crate::core::theme::{ThemePalette, resolve_theme};
use crate::core::window_frame::{
    WINDOW_FRAME_SETTING_KEY, WindowRect, parse_saved_window_frame,
};

const THEME_KEY: &str = "theme";
const FONT_SIZE_KEY: &str = "font_size";
const FONT_FAMILY_KEY: &str = "font_family";

pub struct Preferences {
    db: Rc<RefCell<RopadDb>>,
}

pub struct LoadedPreferences {
    pub theme: ThemePalette,
    pub font_size: f64,
    pub font_family: String,
    pub window_frame: Option<WindowRect>,
}

impl Preferences {
    pub fn new(db: Rc<RefCell<RopadDb>>) -> Self {
        Self { db }
    }

    pub fn load(&self, system_is_dark: bool) -> LoadedPreferences {
        let db = self.db.borrow();
        let read = |key: &str| db.get_setting(key).ok().flatten();
        let theme = resolve_theme(read(THEME_KEY).as_deref(), system_is_dark);
        let font_size = parse_saved_font_size(read(FONT_SIZE_KEY).as_deref());
        let font_family = parse_saved_font_family(read(FONT_FAMILY_KEY).as_deref());
        let window_frame = parse_saved_window_frame(read(WINDOW_FRAME_SETTING_KEY).as_deref());
        LoadedPreferences {
            theme,
            font_size,
            font_family,
            window_frame,
        }
    }

    fn save_raw(&self, key: &str, value: &str) {
        if let Err(e) = self.db.borrow().set_setting(key, value) {
            eprintln!("ropad: failed to save preference {key}: {e}");
        }
    }

    pub fn save_theme(&self, palette: &ThemePalette) {
        self.save_raw(THEME_KEY, palette.name);
    }

    pub fn save_font_size(&self, requested: f64) -> f64 {
        let clamped = clamp_font_size(requested);
        self.save_raw(FONT_SIZE_KEY, &format!("{}", clamped as u32));
        clamped
    }

    pub fn save_font_family(&self, requested: &str) -> String {
        let normalized = parse_saved_font_family(Some(requested));
        self.save_raw(FONT_FAMILY_KEY, &normalized);
        normalized
    }

    pub fn save_window_frame(&self, frame: WindowRect) {
        if !frame.is_valid() {
            return;
        }
        self.save_raw(WINDOW_FRAME_SETTING_KEY, &frame.format_setting());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::fonts::{
        DEFAULT_FONT_SIZE, EMBEDDED_FONT_DISPLAY_LABEL, MAX_FONT_SIZE, MIN_FONT_SIZE,
    };

    fn make_prefs() -> (Rc<RefCell<RopadDb>>, Preferences) {
        let db = Rc::new(RefCell::new(RopadDb::open_in_memory().unwrap()));
        let prefs = Preferences::new(Rc::clone(&db));
        (db, prefs)
    }

    #[test]
    fn test_defaults_on_empty_db_and_theme_system_fallback() {
        let (_db, prefs) = make_prefs();

        let dark = prefs.load(true);
        assert_eq!(dark.theme, resolve_theme(None, true));
        assert_eq!(dark.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(dark.font_family, "");
        assert_eq!(dark.window_frame, None);

        let light = prefs.load(false);
        assert_eq!(light.theme, resolve_theme(None, false));
        assert_ne!(dark.theme.name, light.theme.name);

        let tokyo = resolve_theme(Some("TokyoNight"), false);
        prefs.save_theme(&tokyo);
        assert_eq!(prefs.load(false).theme, tokyo);
    }

    #[test]
    fn test_font_size_clamp_and_integer_persistence() {
        let (db, prefs) = make_prefs();

        assert_eq!(prefs.save_font_size(4.0), MIN_FONT_SIZE);
        assert_eq!(
            db.borrow().get_setting(FONT_SIZE_KEY).unwrap().as_deref(),
            Some("10")
        );
        assert_eq!(prefs.load(true).font_size, MIN_FONT_SIZE);

        assert_eq!(prefs.save_font_size(42.0), MAX_FONT_SIZE);
        assert_eq!(
            db.borrow().get_setting(FONT_SIZE_KEY).unwrap().as_deref(),
            Some("28")
        );
        assert_eq!(prefs.load(true).font_size, MAX_FONT_SIZE);

        assert_eq!(prefs.save_font_size(19.6), 20.0);
        assert_eq!(
            db.borrow().get_setting(FONT_SIZE_KEY).unwrap().as_deref(),
            Some("20")
        );
        assert_eq!(prefs.load(true).font_size, 20.0);

        assert_eq!(prefs.save_font_size(f64::NAN), DEFAULT_FONT_SIZE);
        assert_eq!(
            db.borrow().get_setting(FONT_SIZE_KEY).unwrap().as_deref(),
            Some("14")
        );
    }

    #[test]
    fn test_font_family_normalization_and_persistence() {
        let (db, prefs) = make_prefs();

        assert_eq!(prefs.save_font_family("JetBrains Mono"), "");
        assert_eq!(
            db.borrow().get_setting(FONT_FAMILY_KEY).unwrap().as_deref(),
            Some("")
        );
        assert_eq!(prefs.save_font_family(EMBEDDED_FONT_DISPLAY_LABEL), "");
        assert_eq!(prefs.save_font_family(".AppleSystemUIFont"), "");
        assert_eq!(prefs.save_font_family("   "), "");

        assert_eq!(prefs.save_font_family(" Menlo "), "Menlo");
        assert_eq!(
            db.borrow().get_setting(FONT_FAMILY_KEY).unwrap().as_deref(),
            Some("Menlo")
        );
        assert_eq!(prefs.load(true).font_family, "Menlo");
    }

    #[test]
    fn test_window_frame_roundtrip_and_invalid_returns_none() {
        let (db, prefs) = make_prefs();

        let rect = WindowRect::new(120.25, 84.5, 800.0, 620.75);
        prefs.save_window_frame(rect);
        assert_eq!(
            db.borrow()
                .get_setting(WINDOW_FRAME_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some("120.25,84.50,800.00,620.75")
        );
        assert_eq!(prefs.load(true).window_frame, Some(rect));

        db.borrow()
            .set_setting(WINDOW_FRAME_SETTING_KEY, "bad,frame")
            .unwrap();
        assert_eq!(prefs.load(true).window_frame, None);

        db.borrow()
            .set_setting(WINDOW_FRAME_SETTING_KEY, "0,0,-10,500")
            .unwrap();
        assert_eq!(prefs.load(true).window_frame, None);
    }

    #[test]
    fn test_saving_preferences_does_not_change_total_inserted_cards() {
        let (db, prefs) = make_prefs();

        let out1 = db.borrow_mut().insert_card("first", 1000).unwrap();
        assert_eq!(out1.total_inserted_cards, 1);

        prefs.save_theme(&resolve_theme(Some("Dracula"), true));
        prefs.save_font_size(18.0);
        prefs.save_font_family("Menlo");
        prefs.save_window_frame(WindowRect::new(10.0, 20.0, 700.0, 600.0));

        let out2 = db.borrow_mut().insert_card("second", 2000).unwrap();
        assert_eq!(out2.total_inserted_cards, 2);
    }
}
