#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self { Self { r, g, b } }
    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub name: &'static str,
    pub is_dark: bool,
    pub window_bg: Rgb,
    pub bar_bg: Rgb,
    pub card_bg: Rgb,
    pub card_active_bg: Rgb,
    pub hover_bg: Rgb,
    pub code_bg: Rgb,
    pub fg: Rgb,
    pub fg_muted: Rgb,
    pub border: Rgb,
    pub accent: Rgb,
    pub code_fg: Rgb,
    pub danger: Rgb,
    pub selection_bg: Rgb,
}

pub const THEME_COUNT: usize = 10;

pub fn theme_names() -> [&'static str; 10] {
    [
        "Catppuccin Mocha", "Catppuccin Latte", "TokyoNight", "TokyoNight Day",
        "Dracula", "Gruvbox Dark", "Nord", "Rose Pine", "Solarized Dark", "Solarized Light",
    ]
}

pub fn resolve_theme(_name: Option<&str>, _system_is_dark: bool) -> ThemePalette { unimplemented!() }
pub fn wcag_contrast(_a: Rgb, _b: Rgb) -> f64 { unimplemented!() }
