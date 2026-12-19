#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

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

#[derive(Debug, Clone, Copy)]
struct ThemeSeed {
    name: &'static str,
    is_dark: bool,
    bg: Rgb,
    fg: Rgb,
    accent: Rgb,
    code: Rgb,
    danger: Rgb,
    sel_bg: Rgb,
}

const THEMES: [ThemeSeed; THEME_COUNT] = [
    ThemeSeed {
        name: "Catppuccin Mocha",
        is_dark: true,
        bg: Rgb::from_hex(0x1e1e2e),
        fg: Rgb::from_hex(0xcdd6f4),
        accent: Rgb::from_hex(0x89b4fa),
        code: Rgb::from_hex(0xa6e3a1),
        danger: Rgb::from_hex(0xf38ba8),
        sel_bg: Rgb::from_hex(0xf5e0dc),
    },
    ThemeSeed {
        name: "Catppuccin Latte",
        is_dark: false,
        bg: Rgb::from_hex(0xeff1f5),
        fg: Rgb::from_hex(0x4c4f69),
        accent: Rgb::from_hex(0x1e66f5),
        code: Rgb::from_hex(0x40a02b),
        danger: Rgb::from_hex(0xd20f39),
        sel_bg: Rgb::from_hex(0xdc8a78),
    },
    ThemeSeed {
        name: "TokyoNight",
        is_dark: true,
        bg: Rgb::from_hex(0x1a1b26),
        fg: Rgb::from_hex(0xc0caf5),
        accent: Rgb::from_hex(0x7aa2f7),
        code: Rgb::from_hex(0x9ece6a),
        danger: Rgb::from_hex(0xf7768e),
        sel_bg: Rgb::from_hex(0x33467c),
    },
    ThemeSeed {
        name: "TokyoNight Day",
        is_dark: false,
        bg: Rgb::from_hex(0xe1e2e7),
        fg: Rgb::from_hex(0x3760bf),
        accent: Rgb::from_hex(0x2e7de9),
        code: Rgb::from_hex(0x587539),
        danger: Rgb::from_hex(0xf52a65),
        sel_bg: Rgb::from_hex(0x99a7df),
    },
    ThemeSeed {
        name: "Dracula",
        is_dark: true,
        bg: Rgb::from_hex(0x282a36),
        fg: Rgb::from_hex(0xf8f8f2),
        accent: Rgb::from_hex(0xbd93f9),
        code: Rgb::from_hex(0x50fa7b),
        danger: Rgb::from_hex(0xff5555),
        sel_bg: Rgb::from_hex(0x44475a),
    },
    ThemeSeed {
        name: "Gruvbox Dark",
        is_dark: true,
        bg: Rgb::from_hex(0x282828),
        fg: Rgb::from_hex(0xebdbb2),
        accent: Rgb::from_hex(0x458588),
        code: Rgb::from_hex(0x98971a),
        danger: Rgb::from_hex(0xcc241d),
        sel_bg: Rgb::from_hex(0x665c54),
    },
    ThemeSeed {
        name: "Nord",
        is_dark: true,
        bg: Rgb::from_hex(0x2e3440),
        fg: Rgb::from_hex(0xd8dee9),
        accent: Rgb::from_hex(0x81a1c1),
        code: Rgb::from_hex(0xa3be8c),
        danger: Rgb::from_hex(0xbf616a),
        sel_bg: Rgb::from_hex(0xeceff4),
    },
    ThemeSeed {
        name: "Rose Pine",
        is_dark: true,
        bg: Rgb::from_hex(0x191724),
        fg: Rgb::from_hex(0xe0def4),
        accent: Rgb::from_hex(0x9ccfd8),
        code: Rgb::from_hex(0x31748f),
        danger: Rgb::from_hex(0xeb6f92),
        sel_bg: Rgb::from_hex(0x403d52),
    },
    ThemeSeed {
        name: "Solarized Dark",
        is_dark: true,
        bg: Rgb::from_hex(0x002b36),
        fg: Rgb::from_hex(0x839496),
        accent: Rgb::from_hex(0x268bd2),
        code: Rgb::from_hex(0x859900),
        danger: Rgb::from_hex(0xdc322f),
        sel_bg: Rgb::from_hex(0x073642),
    },
    ThemeSeed {
        name: "Solarized Light",
        is_dark: false,
        bg: Rgb::from_hex(0xfdf6e3),
        fg: Rgb::from_hex(0x657b83),
        accent: Rgb::from_hex(0x268bd2),
        code: Rgb::from_hex(0x859900),
        danger: Rgb::from_hex(0xdc322f),
        sel_bg: Rgb::from_hex(0xeee8d5),
    },
];

pub fn theme_names() -> [&'static str; 10] {
    [
        "Catppuccin Mocha",
        "Catppuccin Latte",
        "TokyoNight",
        "TokyoNight Day",
        "Dracula",
        "Gruvbox Dark",
        "Nord",
        "Rose Pine",
        "Solarized Dark",
        "Solarized Light",
    ]
}

pub fn resolve_theme(name: Option<&str>, system_is_dark: bool) -> ThemePalette {
    let seed = name
        .and_then(|n| THEMES.iter().find(|t| t.name == n))
        .unwrap_or_else(|| if system_is_dark { &THEMES[0] } else { &THEMES[1] });
    derive_chrome_palette(*seed)
}

pub fn wcag_contrast(a: Rgb, b: Rgb) -> f64 {
    let la = wcag_luminance(a);
    let lb = wcag_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn derive_chrome_palette(seed: ThemeSeed) -> ThemePalette {
    let dark = seed.is_dark;
    let bg = linear_of(seed.bg);

    const ANCHOR_BAR_BG: Rgb = Rgb::new(33, 35, 38);
    const ANCHOR_POPOVER_BG: Rgb = Rgb::new(42, 44, 49);
    const ANCHOR_HOVER_BG: Rgb = Rgb::new(60, 61, 64);
    const ANCHOR_BORDER: Rgb = Rgb::new(79, 79, 84);
    const ANCHOR_FG: Rgb = Rgb::new(235, 235, 240);
    const ANCHOR_FG_MUTED: Rgb = Rgb::new(166, 166, 173);

    let bar_lin = clamp_channels(target_linear(bg, linear_of(ANCHOR_BAR_BG), dark));
    let on_chrome = |anchor: Rgb| -> Rgb {
        linear_to_rgb(cap_toward(bar_lin, target_linear(bg, linear_of(anchor), dark)))
    };

    let bar_bg = linear_to_rgb(bar_lin);
    let mut card_bg = on_chrome(ANCHOR_POPOVER_BG);
    let hover_bg = on_chrome(ANCHOR_HOVER_BG);
    let mut card_active_bg = blend_rgb(card_bg, hover_bg, 0.35);
    let border = on_chrome(ANCHOR_BORDER);

    let anchor_fg = on_chrome(ANCHOR_FG);
    let fg_is_light = wcag_luminance(anchor_fg) > wcag_luminance(bar_bg);

    // Start from the theme's authentic foreground and lift contrast only if needed
    // to guarantee WCAG AA (>= 4.5) on bar_bg, card_bg, and card_active_bg.
    let mut fg = seed.fg;
    let hardest_surface = hardest_bg_for(&[bar_bg, card_bg, card_active_bg], fg_is_light);
    if wcag_contrast(hardest_surface, fg) < 4.5 {
        fg = ensure_min_contrast(hardest_surface, fg, 4.5, fg_is_light);
    }
    if wcag_contrast(bar_bg, fg) < 4.5 {
        fg = ensure_min_contrast(bar_bg, fg, 4.5, fg_is_light);
    }
    if wcag_contrast(card_bg, fg) < 4.5 {
        card_bg = ensure_min_contrast(fg, card_bg, 4.5, !fg_is_light);
    }
    if wcag_contrast(card_active_bg, fg) < 4.5 {
        card_active_bg = ensure_min_contrast(fg, card_active_bg, 4.5, !fg_is_light);
    }

    let raw_muted = on_chrome(ANCHOR_FG_MUTED);
    let muted_same_polarity = (wcag_luminance(raw_muted) > wcag_luminance(bar_bg)) == fg_is_light;
    let muted_seed = if muted_same_polarity {
        raw_muted
    } else {
        blend_rgb(bar_bg, fg, 0.65)
    };
    let fg_muted = ensure_min_contrast(
        hardest_bg_for(&[bar_bg, card_bg], fg_is_light),
        muted_seed,
        3.0,
        fg_is_light,
    );

    let code_bg = blend_rgb(card_bg, fg, 0.12);
    let accent = ensure_min_contrast(
        hardest_bg_for(&[bar_bg, card_bg], fg_is_light),
        seed.accent,
        3.5,
        fg_is_light,
    );
    let code_fg = ensure_min_contrast(
        hardest_bg_for(&[bar_bg, card_bg, code_bg], fg_is_light),
        seed.code,
        3.5,
        fg_is_light,
    );
    let danger = ensure_min_contrast(
        hardest_bg_for(&[bar_bg, card_bg], fg_is_light),
        seed.danger,
        3.5,
        fg_is_light,
    );

    let selection_bg = if wcag_contrast(seed.sel_bg, fg) < 3.0 {
        blend_rgb(card_bg, seed.sel_bg, 0.32)
    } else {
        seed.sel_bg
    };

    ThemePalette {
        name: seed.name,
        is_dark: dark,
        window_bg: seed.bg,
        bar_bg,
        card_bg,
        card_active_bg,
        hover_bg,
        code_bg,
        fg,
        fg_muted,
        border,
        accent,
        code_fg,
        danger,
        selection_bg,
    }
}

fn hardest_bg_for(surfaces: &[Rgb], fg_is_light: bool) -> Rgb {
    surfaces
        .iter()
        .copied()
        .max_by(|&a, &b| {
            let la = wcag_luminance(a);
            let lb = wcag_luminance(b);
            if fg_is_light {
                la.total_cmp(&lb)
            } else {
                lb.total_cmp(&la)
            }
        })
        .unwrap_or(Rgb::new(0, 0, 0))
}

fn srgb_to_linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f64) -> f64 {
    let c = v.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn linear_of(c: Rgb) -> [f64; 3] {
    [
        srgb_to_linear(f64::from(c.r) / 255.0),
        srgb_to_linear(f64::from(c.g) / 255.0),
        srgb_to_linear(f64::from(c.b) / 255.0),
    ]
}

fn linear_to_rgb(l: [f64; 3]) -> Rgb {
    Rgb::new(
        (linear_to_srgb(l[0]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(l[1]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(l[2]) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn linear_luminance(l: [f64; 3]) -> f64 {
    0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
}

fn wcag_luminance(c: Rgb) -> f64 {
    linear_luminance(linear_of(c))
}

fn target_linear(bg: [f64; 3], anchor: [f64; 3], dark: bool) -> [f64; 3] {
    let k = 1.0 + linear_luminance(anchor) / 0.05;
    if dark {
        [
            k * bg[0] + anchor[0],
            k * bg[1] + anchor[1],
            k * bg[2] + anchor[2],
        ]
    } else {
        [
            (bg[0] - anchor[0]) / k,
            (bg[1] - anchor[1]) / k,
            (bg[2] - anchor[2]) / k,
        ]
    }
}

fn cap_toward(chrome: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let mut s = 1.0_f64;
    for i in 0..3 {
        let d = target[i] - chrome[i];
        if d > 0.0 && chrome[i] + d > 1.0 {
            s = s.min((1.0 - chrome[i]) / d);
        }
        if d < 0.0 && chrome[i] + d < 0.0 {
            s = s.min(-chrome[i] / d);
        }
    }
    if s <= 0.0 {
        return clamp_channels(target);
    }
    [
        (chrome[0] + s * (target[0] - chrome[0])).clamp(0.0, 1.0),
        (chrome[1] + s * (target[1] - chrome[1])).clamp(0.0, 1.0),
        (chrome[2] + s * (target[2] - chrome[2])).clamp(0.0, 1.0),
    ]
}

fn clamp_channels(v: [f64; 3]) -> [f64; 3] {
    [
        v[0].clamp(0.0, 1.0),
        v[1].clamp(0.0, 1.0),
        v[2].clamp(0.0, 1.0),
    ]
}

fn blend_rgb(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    Rgb::new(
        (f64::from(a.r) * (1.0 - t) + f64::from(b.r) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(a.g) * (1.0 - t) + f64::from(b.g) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(a.b) * (1.0 - t) + f64::from(b.b) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

fn ensure_min_contrast(bg: Rgb, candidate: Rgb, min_contrast: f64, prefer_light: bool) -> Rgb {
    if wcag_contrast(bg, candidate) >= min_contrast {
        return candidate;
    }

    let white = Rgb::new(255, 255, 255);
    let black = Rgb::new(0, 0, 0);
    let primary_goal = if prefer_light { white } else { black };
    let goal = if wcag_contrast(bg, primary_goal) >= min_contrast {
        primary_goal
    } else if wcag_contrast(bg, white) >= wcag_contrast(bg, black) {
        white
    } else {
        black
    };

    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    let mut best = goal;
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        let blended = blend_rgb(candidate, goal, mid);
        if wcag_contrast(bg, blended) >= min_contrast {
            best = blended;
            hi = mid;
        } else {
            lo = mid;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_10_dorat_themes_exist_and_meet_contrast() {
        let names = theme_names();
        assert_eq!(names.len(), THEME_COUNT);
        assert_eq!(
            names,
            [
                "Catppuccin Mocha",
                "Catppuccin Latte",
                "TokyoNight",
                "TokyoNight Day",
                "Dracula",
                "Gruvbox Dark",
                "Nord",
                "Rose Pine",
                "Solarized Dark",
                "Solarized Light",
            ]
        );
        assert_eq!(resolve_theme(None, true).name, "Catppuccin Mocha");
        assert_eq!(resolve_theme(None, false).name, "Catppuccin Latte");
        assert_eq!(resolve_theme(Some("Unknown"), true).name, "Catppuccin Mocha");
        assert_eq!(resolve_theme(Some("Unknown"), false).name, "Catppuccin Latte");

        for name in names {
            let p = resolve_theme(Some(name), true);
            assert_eq!(p.name, name);
            assert!(
                wcag_contrast(p.card_bg, p.fg) >= 4.5,
                "{name} card_bg/fg contrast={:.2}",
                wcag_contrast(p.card_bg, p.fg)
            );
            assert!(
                wcag_contrast(p.card_active_bg, p.fg) >= 4.5,
                "{name} card_active_bg/fg contrast={:.2}",
                wcag_contrast(p.card_active_bg, p.fg)
            );
            assert!(
                wcag_contrast(p.bar_bg, p.fg) >= 4.5,
                "{name} bar_bg/fg contrast={:.2}",
                wcag_contrast(p.bar_bg, p.fg)
            );
            assert!(
                wcag_contrast(p.bar_bg, p.fg_muted) >= 3.0,
                "{name} bar_bg/fg_muted contrast={:.2}",
                wcag_contrast(p.bar_bg, p.fg_muted)
            );
            assert!(
                wcag_contrast(p.card_bg, p.accent) >= 3.5 && wcag_contrast(p.bar_bg, p.accent) >= 3.5,
                "{name} accent contrast"
            );
            assert!(
                wcag_contrast(p.code_bg, p.code_fg) >= 3.5 && wcag_contrast(p.card_bg, p.code_fg) >= 3.5,
                "{name} code_fg contrast"
            );
            assert!(
                wcag_contrast(p.card_bg, p.danger) >= 3.5 && wcag_contrast(p.bar_bg, p.danger) >= 3.5,
                "{name} danger contrast"
            );
        }
    }

    #[test]
    fn test_exact_spec_seed_colors() {
        let mocha = resolve_theme(Some("Catppuccin Mocha"), true);
        assert!(mocha.is_dark);
        assert_eq!(mocha.window_bg, Rgb::from_hex(0x1e1e2e));

        let latte = resolve_theme(Some("Catppuccin Latte"), true);
        assert!(!latte.is_dark);
        assert_eq!(latte.window_bg, Rgb::from_hex(0xeff1f5));

        let sol_light = resolve_theme(Some("Solarized Light"), true);
        assert!(!sol_light.is_dark);
        assert_eq!(sol_light.window_bg, Rgb::from_hex(0xfdf6e3));
    }
}
