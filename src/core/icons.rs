use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use flate2::Compression;
use flate2::write::ZlibEncoder;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelIcon {
    Expand,
    Collapse,
    Copy,
    Copied,
    History,
    Delete,
    Search,
    Settings,
    NewCard,
    RecycleBin,
    Restore,
}

pub const ICON_SIZE: usize = 16;

// 16x16 Full-Color 16-bit JRPG Item Sprite Grids
// Palette tokens:
// '.' / ' ' = transparent
// '#' = deep royal ink outline (#181425)
// 'W' = specular white (#fffdf5)
// 'P' = parchment light (#fff5dc), 'p' = parchment mid (#ead6b0), 'q' = parchment shadow (#bfa378)
// 'Y' = bright gold (#ffe878),     'y' = brass gold (#f2b632),    'o' = bronze shadow (#b56c1b)
// 'S' = mithril light (#e2eafc),   's' = steel mid (#94a3b8),     'd' = dark iron (#475569)
// 'L' = wood light (#d08752),      'l' = mahogany (#9c5227),      'm' = dark wood (#5e2c14)
// 'C' = ice cyan (#aef6ff),        'c' = sky magic (#4cc9f0),     'b' = sapphire (#2563eb)
// 'G' = mint glow (#b7ff9e),       'g' = emerald (#34d399),       'e' = forest shadow (#059669)
// 'R' = rose highlight (#ff9ebb),  'r' = crimson ruby (#ef4444),  'k' = deep ruby (#991b1b)
// 'V' = lilac glow (#e9d5ff),      'v' = amethyst (#a855f7)

// JRPG Unfurling Magic Scroll with Sapphire Down-Chevron
const ICON_EXPAND: [&str; ICON_SIZE] = [
    ".##.########.##.",
    "#Rr#YYYYYYYY#rR#",
    "#rk#yyyyyyyy#kr#",
    ".###PPPPPPPP###.",
    "..#PPPPPPPPPP#..",
    "..#Pp##..##pP#..",
    "..#P#WC##Cc#P#..",
    "..#p#CcCCcb#q#..",
    "..#p.#cccb#.q#..",
    "..#pp.#cb#.pq#..",
    "..#ppp.##.ppq#..",
    "..#ppqqqqqqqq#..",
    ".##############.",
    "#R#YYyyyyyyoo#r#",
    ".#.##########.#.",
    "................",
];

// JRPG Rolling-Up Magic Scroll with Emerald Up-Chevron
const ICON_COLLAPSE: [&str; ICON_SIZE] = [
    ".##.########.##.",
    "#Rr#YYYYYYYY#rR#",
    "#rk#yyyyyyyy#kr#",
    ".###PPPPPPPP###.",
    "..#PPPp##pPPP#..",
    "..#PPp#WG#pPP#..",
    "..#Pp#WGgg#pP#..",
    "..#P#GGggge#q#..",
    "..#p#Gg##ge#q#..",
    "..#pp##..##pq#..",
    "..#ppqqqqqqqq#..",
    ".##############.",
    "#R#YYyyyyyyoo#r#",
    ".#.##########.#.",
    "................",
    "................",
];

// JRPG Twin Spell Pages / Grimoire Sheets
const ICON_COPY: [&str; ICON_SIZE] = [
    "....#########...",
    "...#CCCCccccc#..",
    "...#Cbbbbbbbc#..",
    ".#########bbc#..",
    "#WPPPPPPPP#bc#..",
    "#WPrrrrrPP#bc#..",
    "#WPPPPPPPP#bc#..",
    "#PpbbbbbpP#bc#..",
    "#PpppppppP#bc#..",
    "#PpgggggpP#bb#..",
    "#PpppppppP###...",
    "#Ppyyyyppq#.....",
    "#ppqqqqqqq#.....",
    ".#########......",
    "................",
    "................",
];

// JRPG Radiant Emerald Victory Check + Golden 4-Point Sparkles
const ICON_COPIED: [&str; ICON_SIZE] = [
    "..Y.........###.",
    ".YWY.......#WGG#",
    "..Y.......#WGGg#",
    ".........#WGGge#",
    "........#WGGge#.",
    ".###...#WGGge#..",
    "#WGG#.#WGGge#...",
    "#WGGg#WGGge#....",
    ".#gGGGGgge#..Y..",
    "..#gGGGge#..YWY.",
    "...#gGge#....Y..",
    "....#ge#........",
    ".....##.........",
    "................",
    "................",
    "................",
];

// JRPG Chrono Golden Hourglass with Amethyst & Gold Time-Sand
const ICON_HISTORY: [&str; ICON_SIZE] = [
    "..############..",
    ".#YYyyyyyyyyoo#.",
    "..############..",
    "...#WCcccccb#...",
    "...#WCVvvvcb#...",
    "....#CVYYYb#....",
    ".....#vYYv#.....",
    "......#YY#......",
    "......#Yy#......",
    ".....#WCcY#.....",
    "....#WCcYYc#....",
    "...#WCvYYYYb#...",
    "...#vvvvYYYY#...",
    "..############..",
    ".#YYyyyyyyyyoo#.",
    "..############..",
];

// JRPG Crimson-Enamel & Gold Discard Urn / Bin with Mithril Flutes
const ICON_DELETE: [&str; ICON_SIZE] = [
    ".....######.....",
    "....#YYyyoo#....",
    "..############..",
    ".#RRRrrrrrrrkk#.",
    "..############..",
    "..#Rrrrrrrrrk#..",
    "..#Rr#S#r#s#k#..",
    "..#Rr#S#r#s#k#..",
    "..#Rr#S#r#s#k#..",
    "..#Rr#s#r#d#k#..",
    "..#Rr#s#r#d#k#..",
    "..#Rr#s#k#d#k#..",
    "..#rr###k###k#..",
    "...#rrrkkkkk#...",
    "....########....",
    "................",
];

// JRPG Appraisal Magnifying Lens (Gold Rim + Sapphire Crystal + Mahogany Handle)
const ICON_SEARCH: [&str; ICON_SIZE] = [
    "...######.......",
    "..#YYYyyy##.....",
    ".#YY####yyo#....",
    "#YY#WCCC#yo#....",
    "#Y#WCCccc#o#....",
    "#Y#CCcccb#o#....",
    "#y#ccbbbb#o#....",
    ".#y#bbbb#oo#....",
    ".#yo####oo#.....",
    "..##oooo###.....",
    "....#####YY#....",
    ".........#LL#...",
    "..........#Ll#..",
    "...........#lm#.",
    "............###.",
    "................",
];

// JRPG Dwarven Gold & Mithril 8-Tooth Gear with Sapphire Core
const ICON_SETTINGS: [&str; ICON_SIZE] = [
    "......####......",
    "..##.#YYYY#.##..",
    ".#YY##yyyy##yy#.",
    ".#YYyySSSSyyyo#.",
    "..#yyS####Syo#..",
    "###yS#WCCC#so###",
    "#YYyS#WCcb#sooo#",
    "#YYyS#Ccbb#sooo#",
    "#yyys#cbbb#dsoo#",
    "###ys######do###",
    "..#yysdddddoo#..",
    ".#yyoossssoooo#.",
    ".#yo##oooo##oo#.",
    "..##.#oooo#.##..",
    "......####......",
    "................",
];

// JRPG Golden-Header Sticky Parchment Card with Radiant Emerald '+' Crest
const ICON_NEW_CARD: [&str; ICON_SIZE] = [
    ".#########......",
    "#YYYYyyyyo#.....",
    "#yyyyyyyoo#.....",
    "###########.....",
    "#WPPPPPPPp#.....",
    "#WPbbbbb####....",
    "#WPPPPPP#WG#....",
    "#Ppbbbbp#Gg#....",
    "#Pppp####Gg####.",
    "#Prrr#WGGGGGGg#.",
    "#Pppp#Ggggggge#.",
    "#ppqq####ge####.",
    ".########ge#....",
    "........#ge#....",
    "........####....",
    "................",
];

// JRPG Mithril & Sapphire Recycle Chest/Bin with Glowing Emerald Cycle Crest
const ICON_RECYCLE_BIN: [&str; ICON_SIZE] = [
    ".....######.....",
    "....#YYyyoo#....",
    "..############..",
    ".#SSssssssssdd#.",
    "..############..",
    "..#Cccccccccd#..",
    "..#Cc##GG##bd#..",
    "..#C#WG##Gg#d#..",
    "..#C#Ggbb#e#d#..",
    "..#c#g#bb#e#d#..",
    "..#c#GG##ge#d#..",
    "..#cb##ee##bd#..",
    "..#ccbbbbbbdd#..",
    "...#bbbbbbdd#...",
    "....########....",
    "................",
];

// JRPG Radiant Emerald Curved Revival/Restore Arrow with Golden Sparkle
const ICON_RESTORE: [&str; ICON_SIZE] = [
    "....##..........",
    "...#WG#.........",
    "..#WGG#.######..",
    ".#WGGG##WGGGGg#.",
    "#WGGGGGGGGGGgge#",
    ".#gGGGG#####gge#",
    "..#gGG#....#gge#",
    "...#ge#.....#ge#",
    "....##......#ge#",
    "............#ge#",
    "..Y........#Gge#",
    ".YWY......#Gge#.",
    "..y...####Gge#..",
    ".....#GGGGge#...",
    ".....#gggee#....",
    "......#####.....",
];

fn icon_grid(icon: PixelIcon) -> &'static [&'static str; ICON_SIZE] {
    match icon {
        PixelIcon::Expand => &ICON_EXPAND,
        PixelIcon::Collapse => &ICON_COLLAPSE,
        PixelIcon::Copy => &ICON_COPY,
        PixelIcon::Copied => &ICON_COPIED,
        PixelIcon::History => &ICON_HISTORY,
        PixelIcon::Delete => &ICON_DELETE,
        PixelIcon::Search => &ICON_SEARCH,
        PixelIcon::Settings => &ICON_SETTINGS,
        PixelIcon::NewCard => &ICON_NEW_CARD,
        PixelIcon::RecycleBin => &ICON_RECYCLE_BIN,
        PixelIcon::Restore => &ICON_RESTORE,
    }
}

fn jrpg_palette_rgb(token: u8) -> Option<[u8; 3]> {
    match token {
        b'#' => Some([0x18, 0x14, 0x25]),
        b'W' => Some([0xff, 0xfd, 0xf5]),
        b'P' => Some([0xff, 0xf5, 0xdc]),
        b'p' => Some([0xea, 0xd6, 0xb0]),
        b'q' => Some([0xbf, 0xa3, 0x78]),
        b'Y' => Some([0xff, 0xe8, 0x78]),
        b'y' => Some([0xf2, 0xb6, 0x32]),
        b'o' => Some([0xb5, 0x6c, 0x1b]),
        b'S' => Some([0xe2, 0xea, 0xfc]),
        b's' => Some([0x94, 0xa3, 0xb8]),
        b'd' => Some([0x47, 0x55, 0x69]),
        b'L' => Some([0xd0, 0x87, 0x52]),
        b'l' => Some([0x9c, 0x52, 0x27]),
        b'm' => Some([0x5e, 0x2c, 0x14]),
        b'C' => Some([0xae, 0xf6, 0xff]),
        b'c' => Some([0x4c, 0xc9, 0xf0]),
        b'b' => Some([0x25, 0x63, 0xeb]),
        b'G' => Some([0xb7, 0xff, 0x9e]),
        b'g' => Some([0x34, 0xd3, 0x99]),
        b'e' => Some([0x05, 0x96, 0x69]),
        b'R' => Some([0xff, 0x9e, 0xbb]),
        b'r' => Some([0xef, 0x44, 0x44]),
        b'k' => Some([0x99, 0x1b, 0x1b]),
        b'V' => Some([0xe9, 0xd5, 0xff]),
        b'v' => Some([0xa8, 0x55, 0xf7]),
        _ => None,
    }
}

pub fn rasterize_icon_rgba(icon: PixelIcon, hover: bool) -> [u8; 16 * 16 * 4] {
    let mut out = [0u8; ICON_SIZE * ICON_SIZE * 4];
    let grid = icon_grid(icon);
    for (y, row) in grid.iter().enumerate() {
        for (x, byte) in row.bytes().take(ICON_SIZE).enumerate() {
            if let Some(mut rgb) = jrpg_palette_rgb(byte) {
                if hover && byte != b'#' {
                    rgb[0] = rgb[0].saturating_add(28);
                    rgb[1] = rgb[1].saturating_add(28);
                    rgb[2] = rgb[2].saturating_add(28);
                }
                let idx = (y * ICON_SIZE + x) * 4;
                out[idx] = rgb[0];
                out[idx + 1] = rgb[1];
                out[idx + 2] = rgb[2];
                out[idx + 3] = 255;
            }
        }
    }
    out
}

// Rounded, hollow (镂空), cartoon Japanese-style sticky note (便利贴) app icon.
// Rendered analytically with smooth signed-distance fields (SDF) so every size from
// 16x16 to 1024x1024 has silky rounded curves, generous macOS Dock margins (~15-19%
// transparent padding), a truly transparent hollow interior window, warm cocoa-brown
// Japanese cartoon linework, a curled bottom-right corner flap, and sakura washi tape.

#[inline]
fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp01((x - edge0) / (edge1 - edge0));
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = clamp01(t);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn srgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

// Smooth max for rounded intersections (eliminates sharp corners where shapes meet).
#[inline]
fn smax(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.max(b) + h * h * k * 0.25
}

#[inline]
fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - (bx - r);
    let qy = py.abs() - (by - r);
    let out_len = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_len = qx.max(qy).min(0.0);
    out_len + in_len - r
}

#[inline]
fn sd_capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = clamp01((pax * bax + pay * bay) / denom);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt() - r
}

// Exact Euclidean signed distance to a triangle (negative inside, positive outside).
#[inline]
fn sd_triangle(px: f32, py: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let e0 = (b.0 - a.0, b.1 - a.1);
    let e1 = (c.0 - b.0, c.1 - b.1);
    let e2 = (a.0 - c.0, a.1 - c.1);

    let v0 = (px - a.0, py - a.1);
    let v1 = (px - b.0, py - b.1);
    let v2 = (px - c.0, py - c.1);

    let t0 = clamp01((v0.0 * e0.0 + v0.1 * e0.1) / (e0.0 * e0.0 + e0.1 * e0.1));
    let t1 = clamp01((v1.0 * e1.0 + v1.1 * e1.1) / (e1.0 * e1.0 + e1.1 * e1.1));
    let t2 = clamp01((v2.0 * e2.0 + v2.1 * e2.1) / (e2.0 * e2.0 + e2.1 * e2.1));

    let pq0 = (v0.0 - e0.0 * t0, v0.1 - e0.1 * t0);
    let pq1 = (v1.0 - e1.0 * t1, v1.1 - e1.1 * t1);
    let pq2 = (v2.0 - e2.0 * t2, v2.1 - e2.1 * t2);

    let s = (e0.0 * e2.1 - e0.1 * e2.0).signum();
    let d0 = (pq0.0 * pq0.0 + pq0.1 * pq0.1, s * (v0.0 * e0.1 - v0.1 * e0.0));
    let d1 = (pq1.0 * pq1.0 + pq1.1 * pq1.1, s * (v1.0 * e1.1 - v1.1 * e1.0));
    let d2 = (pq2.0 * pq2.0 + pq2.1 * pq2.1, s * (v2.0 * e2.1 - v2.1 * e2.0));

    let d_sq = d0.0.min(d1.0).min(d2.0);
    let inside = d0.1.min(d1.1).min(d2.1);
    let dist = d_sq.sqrt();
    if inside > 0.0 { -dist } else { dist }
}

// Plump 4-point cartoon Japanese sparkle star.
#[inline]
fn sd_sparkle_4(px: f32, py: f32, r: f32) -> f32 {
    let ax = px.abs();
    let ay = py.abs();
    let (u, v) = if ax >= ay { (ax, ay) } else { (ay, ax) };
    // Blend a soft diamond and pinched cross for a plump kawaii star silhouette.
    let d_arm = sd_capsule(u, v, 0.0, 0.0, r * 0.78, 0.0, r * 0.22);
    let d_core = (u * u + v * v).sqrt() - r * 0.40;
    let h = (r * 0.36 - (d_arm - d_core).abs()).max(0.0) / (r * 0.36);
    d_arm.min(d_core) - h * h * (r * 0.36) * 0.25
}

// Porter-Duff source-over compositing in premultiplied RGBA space.
#[inline]
fn blend_over(dst: &mut [f32; 4], rgb: [f32; 3], alpha: f32) {
    let a = clamp01(alpha);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    dst[0] = rgb[0] * a + dst[0] * inv;
    dst[1] = rgb[1] * a + dst[1] * inv;
    dst[2] = rgb[2] * a + dst[2] * inv;
    dst[3] = a + dst[3] * inv;
}

// Evaluate SDFs of the sticky note frame, curled flap, memo pills, washi tape, and sparkle.
struct IconSdfs {
    frame: f32,
    flap: f32,
    pill1: f32,
    pill2: f32,
    tape: f32,
    tape_local: (f32, f32),
    sparkle: f32,
}

#[inline]
fn eval_icon_sdfs(x: f32, y: f32) -> IconSdfs {
    const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;

    // 1. Main sticky-note body (sleek ~54% half-width so icon isn't oversized in macOS Dock).
    // Spans x in [-0.54, +0.54], y in [-0.46, +0.58], generous corner radius 0.165.
    let d_outer_box = sd_rounded_box(x, y - 0.06, 0.54, 0.52, 0.165);
    // Classic ~30% bottom-right sticky-note fold diagonal: x + y = 0.80.
    let d_outer_peel = (x + y - 0.80) * INV_SQRT2;
    let d_note_outer = smax(d_outer_box, d_outer_peel, 0.075);

    // Concentric hollow interior cutout (slightly thicker top edge for sticky adhesive band).
    // Spans x in [-0.405, +0.405], y in [-0.295, +0.445] -> airy, unmistakably hollow center.
    let d_inner_box = sd_rounded_box(x, y - 0.075, 0.405, 0.37, 0.105);
    let d_inner_peel = (x + y - 0.60) * INV_SQRT2;
    let d_note_inner = smax(d_inner_box, d_inner_peel, 0.065);

    let frame = d_note_outer.max(-d_note_inner);

    // 2. Plump rounded curled bottom-right corner flap folding flush across x + y = 0.80.
    // Inset right triangle + corner radius 0.042 places outer hypotenuse cleanly on x + y = 0.80
    // with hinges flush inside x <= 0.54 and y <= 0.58 (no edge protrusion).
    let flap_tri = sd_triangle(
        x,
        y,
        (0.220, 0.260), // rounded upper-left peeled tip
        (0.481, 0.260), // right-edge hinge (flush at x = 0.523)
        (0.220, 0.521), // bottom-edge hinge (flush at y = 0.563)
    );
    let flap = flap_tri - 0.042;

    // 3. Two cute floating rounded pill memo lines inside the hollow window.
    let pill1 = sd_capsule(x, y, -0.22, -0.075, 0.21, -0.075, 0.044);
    let pill2 = sd_capsule(x, y, -0.22, 0.105, 0.03, 0.105, 0.044);

    // 4. Pastel Japanese sakura washi tape at top-center, tilted gently by -5 deg.
    let tx0 = x;
    let ty0 = y + 0.465;
    let cos_t: f32 = 0.996_194_7; // cos(-5 deg)
    let sin_t: f32 = -0.087_155_74; // sin(-5 deg)
    let tx = tx0 * cos_t + ty0 * sin_t;
    let ty = -tx0 * sin_t + ty0 * cos_t;
    let tape = sd_rounded_box(tx, ty, 0.205, 0.088, 0.044);

    // 5. Tiny kawaii 4-point cartoon sparkle kissing the top-right corner.
    let sparkle = sd_sparkle_4(x - 0.565, y + 0.455, 0.098);

    IconSdfs {
        frame,
        flap,
        pill1,
        pill2,
        tape,
        tape_local: (tx, ty),
        sparkle,
    }
}

#[inline]
fn sample_app_icon(x: f32, y: f32, aa: f32) -> [f32; 4] {
    // Warm Japanese illustration palette (cocoa outline + sunshine yellow + sakura pink).
    let ink = srgb(0x4E, 0x2E, 0x28); // warm cocoa-brown cartoon outline
    let shadow_col = srgb(0x3D, 0x23, 0x30);

    let outline_w: f32 = 0.034;
    let small_outline_w: f32 = 0.028;
    let mut dst = [0.0f32; 4];

    // Layer 0: Tight, clean floating drop shadow (keeps hollow window crystal-clear).
    {
        let sh = eval_icon_sdfs(x, y - 0.032);
        let d_union = sh
            .frame
            .min(sh.flap)
            .min(sh.pill1)
            .min(sh.pill2)
            .min(sh.tape)
            .min(sh.sparkle);
        let sh_a = 0.15 * smoothstep(0.052, -0.015, d_union - outline_w * 0.55);
        blend_over(&mut dst, shadow_col, sh_a);
    }

    let s = eval_icon_sdfs(x, y);

    // Layer 1: Plump rounded hollow sticky-note frame.
    {
        let d_out = s.frame - outline_w;
        let outer_cov = 1.0 - smoothstep(-aa, aa, d_out);
        if outer_cov > 0.0 {
            let fill_t = 1.0 - smoothstep(-aa, aa, s.frame);
            // Warm cel-shaded sunshine yellow gradient.
            let grad = clamp01((x + 0.55) * 0.35 + (y + 0.48) * 0.55);
            let mut fill = mix3(srgb(0xFF, 0xF3, 0x9C), srgb(0xFF, 0xCE, 0x45), grad);
            // Slightly warmer honey-apricot sticky adhesive strip along top bar.
            let top_band = 1.0 - smoothstep(-0.33, -0.23, y);
            fill = mix3(fill, srgb(0xFF, 0xBC, 0x42), top_band * 0.52);
            // Soft warm cel-shadow along lower-right curve.
            let lower_shade = smoothstep(0.30, 0.54, y + x * 0.25);
            fill = mix3(fill, srgb(0xF5, 0xA6, 0x23), lower_shade * 0.34);
            // Pillowy glossy rim highlight along top-left edge.
            let rim = smoothstep(-0.052, -0.012, s.frame)
                * (1.0 - smoothstep(-0.012, 0.0, s.frame))
                * clamp01((-x - y + 0.32) * 0.9);
            fill = mix3(fill, srgb(0xFF, 0xFE, 0xE6), rim * 0.68);
            // Soft cast shadow from curled flap onto nearby frame.
            let flap_cast = 1.0 - smoothstep(0.0, 0.08, s.flap);
            fill = mix3(fill, srgb(0xD9, 0x82, 0x1E), flap_cast * 0.34);
            // Soft cast shadow from washi tape onto top frame.
            let tape_cast = 1.0 - smoothstep(0.0, 0.065, s.tape - 0.018);
            fill = mix3(fill, srgb(0xD9, 0x7E, 0x3A), tape_cast * 0.26);

            let col = mix3(ink, fill, fill_t);
            blend_over(&mut dst, col, outer_cov);
        }
    }

    // Layer 2: Floating rounded memo pills inside the hollow cavity.
    for (d_pill, cy) in [(s.pill1, -0.075f32), (s.pill2, 0.105f32)] {
        let d_out = d_pill - small_outline_w;
        let outer_cov = 1.0 - smoothstep(-aa, aa, d_out);
        if outer_cov > 0.0 {
            let fill_t = 1.0 - smoothstep(-aa, aa, d_pill);
            let local_y = clamp01((y - (cy - 0.044)) / 0.088);
            let mut fill = mix3(srgb(0xFF, 0xFA, 0xDC), srgb(0xFF, 0xDC, 0x6E), local_y);
            // Tiny cartoon top specular gleam.
            let gleam = (1.0 - smoothstep(-0.036, -0.008, y - cy)) * 0.55;
            fill = mix3(fill, srgb(0xFF, 0xFF, 0xF8), gleam);
            let col = mix3(ink, fill, fill_t);
            blend_over(&mut dst, col, outer_cov);
        }
    }

    // Layer 3: Plump rounded curled bottom-right corner flap.
    {
        let d_out = s.flap - outline_w;
        let outer_cov = 1.0 - smoothstep(-aa, aa, d_out);
        if outer_cov > 0.0 {
            let fill_t = 1.0 - smoothstep(-aa, aa, s.flap);
            let fold_t = clamp01(((x - 0.22) + (y - 0.26)) * 2.1);
            let mut fill = mix3(srgb(0xFF, 0xFD, 0xEA), srgb(0xFF, 0xE0, 0x7D), fold_t);
            // Bright glossy highlight near upper-left peeled tip.
            let tip_glint = 1.0
                - smoothstep(
                    0.02,
                    0.18,
                    ((x - 0.25).powi(2) + (y - 0.29).powi(2)).sqrt(),
                );
            fill = mix3(fill, srgb(0xFF, 0xFF, 0xFC), tip_glint * 0.55);
            let col = mix3(ink, fill, fill_t);
            blend_over(&mut dst, col, outer_cov);
        }
    }

    // Layer 4: Japanese sakura-pink washi tape strip at top-center.
    {
        let d_out = s.tape - small_outline_w;
        let outer_cov = 1.0 - smoothstep(-aa, aa, d_out);
        if outer_cov > 0.0 {
            let fill_t = 1.0 - smoothstep(-aa, aa, s.tape);
            let (tx, ty) = s.tape_local;
            let grad = clamp01((ty + 0.088) / 0.176);
            let mut fill = mix3(srgb(0xFF, 0xBC, 0xCC), srgb(0xFF, 0x8F, 0xA8), grad);
            // Subtle diagonal cream-pink washi stripes.
            let stripe_wave = ((tx + ty * 0.75) * 28.0).sin();
            let stripe = smoothstep(0.35, 0.75, stripe_wave);
            fill = mix3(fill, srgb(0xFF, 0xE8, 0xEE), stripe * 0.36);
            // Soft top gloss pill.
            let gloss = 1.0 - smoothstep(-0.07, -0.018, ty);
            fill = mix3(fill, srgb(0xFF, 0xF5, 0xF8), gloss * 0.30);
            let col = mix3(ink, fill, fill_t);
            blend_over(&mut dst, col, outer_cov);
        }
    }

    // Layer 5: Tiny kawaii 4-point cartoon sparkle near top-right.
    {
        let d_out = s.sparkle - 0.024;
        let outer_cov = 1.0 - smoothstep(-aa, aa, d_out);
        if outer_cov > 0.0 {
            let fill_t = 1.0 - smoothstep(-aa, aa, s.sparkle);
            let dist_c = ((x - 0.565).powi(2) + (y + 0.455).powi(2)).sqrt();
            let fill = mix3(
                srgb(0xFF, 0xFF, 0xF0),
                srgb(0xFF, 0xE0, 0x66),
                clamp01(dist_c / 0.085),
            );
            let col = mix3(ink, fill, fill_t);
            blend_over(&mut dst, col, outer_cov);
        }
    }

    dst
}

pub fn rasterize_app_icon_rgba(size: u32) -> Vec<u8> {
    let sz = size as usize;
    let mut out = Vec::with_capacity(sz * sz * 4);
    if sz == 0 {
        return out;
    }

    let inv_sz = 1.0 / (sz as f32);
    // Use 2x2 supersampling at smaller icon sizes for crisp detail; analytical AA
    // alone at >=128px is already butter-smooth and 4x faster.
    let ss: usize = if sz < 128 { 2 } else { 1 };
    let ss_count = (ss * ss) as f32;
    let aa = (1.75 * inv_sz).max(0.0025);

    for py in 0..sz {
        for px in 0..sz {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                let fy = (py as f32 + (sy as f32 + 0.5) / ss as f32) * inv_sz * 2.0 - 1.0;
                for sx in 0..ss {
                    let fx = (px as f32 + (sx as f32 + 0.5) / ss as f32) * inv_sz * 2.0 - 1.0;
                    let s = sample_app_icon(fx, fy, aa);
                    acc[0] += s[0];
                    acc[1] += s[1];
                    acc[2] += s[2];
                    acc[3] += s[3];
                }
            }
            let a = clamp01(acc[3] / ss_count);
            if a <= 1e-4 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                // Unpremultiply back to straight RGBA for PNG encoding.
                let r = clamp01((acc[0] / ss_count) / a);
                let g = clamp01((acc[1] / ss_count) / a);
                let b = clamp01((acc[2] / ss_count) / a);
                out.push((r * 255.0 + 0.5) as u8);
                out.push((g * 255.0 + 0.5) as u8);
                out.push((b * 255.0 + 0.5) as u8);
                out.push((a * 255.0 + 0.5) as u8);
            }
        }
    }
    out
}

pub fn write_app_icon_png(path: &Path, size: u32) -> io::Result<()> {
    if size == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "icon size must be > 0",
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let sz = size as usize;
    let rgba = rasterize_app_icon_rgba(size);
    let mut raw_scanlines = Vec::with_capacity(sz * (1 + sz * 4));
    for row_px in rgba.chunks_exact(sz * 4) {
        raw_scanlines.push(0u8); // PNG filter type 0 (None)
        raw_scanlines.extend_from_slice(row_px);
    }

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&raw_scanlines)?;
    let idat_payload = encoder.finish()?;

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&size.to_be_bytes());
    ihdr[4..8].copy_from_slice(&size.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    ihdr[10] = 0; // deflate compression
    ihdr[11] = 0; // adaptive filtering
    ihdr[12] = 0; // no interlace

    let mut file = File::create(path)?;
    file.write_all(&[137, 80, 78, 71, 13, 10, 26, 10])?;
    write_png_chunk(&mut file, b"IHDR", &ihdr)?;
    write_png_chunk(&mut file, b"IDAT", &idat_payload)?;
    write_png_chunk(&mut file, b"IEND", &[])?;
    file.flush()
}

fn write_png_chunk(w: &mut impl Write, kind: &[u8; 4], data: &[u8]) -> io::Result<()> {
    let len = u32::try_from(data.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "PNG chunk too large"))?;
    w.write_all(&len.to_be_bytes())?;
    w.write_all(kind)?;
    w.write_all(data)?;
    let crc = crc32_ieee(kind, data);
    w.write_all(&crc.to_be_bytes())
}

fn crc32_ieee(kind: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in kind.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn test_all_16x16_jrpg_pixel_icons_multicolor_distinct_and_crisp_alpha() {
        let all = [
            PixelIcon::Expand,
            PixelIcon::Collapse,
            PixelIcon::Copy,
            PixelIcon::Copied,
            PixelIcon::History,
            PixelIcon::Delete,
            PixelIcon::Search,
            PixelIcon::Settings,
            PixelIcon::NewCard,
            PixelIcon::RecycleBin,
            PixelIcon::Restore,
        ];
        for icon in all {
            for (y, row) in icon_grid(icon).iter().enumerate() {
                assert_eq!(row.len(), ICON_SIZE, "{icon:?} row {y} length must be 16");
                assert!(
                    row.bytes()
                        .all(|b| b == b'.' || b == b' ' || jrpg_palette_rgb(b).is_some()),
                    "{icon:?} row {y} contains unknown JRPG palette token"
                );
            }
        }
        let app_rgba = rasterize_app_icon_rgba(128);
        let sz = 128usize;

        // Verify generous transparent outer margins (not oversized in macOS Dock).
        for y in 0..sz {
            for x in 0..sz {
                let on_outer_margin = x < 10 || x >= sz - 10 || y < 10 || y >= sz - 10;
                if on_outer_margin {
                    let alpha = app_rgba[(y * sz + x) * 4 + 3];
                    assert_eq!(
                        alpha, 0,
                        "app icon outer margin pixel ({x},{y}) must be transparent, got alpha={alpha}"
                    );
                }
            }
        }

        // Verify genuinely hollow transparent interior cutout inside the sticky note window.
        let mut interior_transparent = 0usize;
        for y in 48..88 {
            for x in 40..88 {
                if app_rgba[(y * sz + x) * 4 + 3] == 0 {
                    interior_transparent += 1;
                }
            }
        }
        assert!(
            interior_transparent >= 400,
            "hollow sticky-note app icon must have transparent cutout interior, got {interior_transparent} px"
        );

        // Verify smooth rounded anti-aliasing and vibrant multi-color palette.
        let partial_alpha = app_rgba
            .chunks_exact(4)
            .filter(|px| px[3] > 0 && px[3] < 255)
            .count();
        assert!(
            partial_alpha >= 200,
            "rounded cartoon icon must have smooth anti-aliased edges, got {partial_alpha}"
        );
        let app_colors: HashSet<[u8; 3]> = app_rgba
            .chunks_exact(4)
            .filter(|px| px[3] == 255)
            .map(|px| [px[0], px[1], px[2]])
            .collect();
        assert!(
            app_colors.len() >= 20,
            "cartoon Japanese sticky-note app icon must use rich cel-shaded colors, got {}",
            app_colors.len()
        );

        let mut rendered = Vec::new();
        for icon in all {
            let normal = rasterize_icon_rgba(icon, false);
            let hovered = rasterize_icon_rgba(icon, true);
            assert_ne!(normal, hovered, "{icon:?} hover state must brighten sprite");
            assert!(normal.chunks_exact(4).all(|px| px[3] == 0 || px[3] == 255));

            let mut opaque = 0usize;
            let mut unique_colors: HashSet<[u8; 3]> = HashSet::new();
            for px in normal.chunks_exact(4) {
                if px[3] == 255 {
                    opaque += 1;
                    unique_colors.insert([px[0], px[1], px[2]]);
                }
            }
            assert!(
                (40..=230).contains(&opaque),
                "{icon:?} opaque pixel count={opaque}"
            );
            assert!(
                unique_colors.len() >= 5,
                "{icon:?} must be multi-color JRPG pixel art (>=5 colors), got {}",
                unique_colors.len()
            );
            rendered.push(normal);
        }
        for i in 0..rendered.len() {
            for j in (i + 1)..rendered.len() {
                assert_ne!(rendered[i], rendered[j], "icons {i} and {j} must differ");
            }
        }
    }

    #[test]
    fn test_write_app_icon_png_valid_chunks_and_crc() {
        let dir = std::env::temp_dir().join(format!("ropad_icon_png_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        for size in [16u32, 32, 64, 128, 256, 512, 1024] {
            let path = dir.join(format!("icon_{size}x{size}.png"));
            write_app_icon_png(&path, size).unwrap();
            let bytes = fs::read(&path).unwrap();

            assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

            let mut cursor = 8usize;
            let mut chunks = Vec::new();
            while cursor < bytes.len() {
                let len =
                    u32::from_be_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
                let kind: [u8; 4] = bytes[cursor + 4..cursor + 8].try_into().unwrap();
                let data = &bytes[cursor + 8..cursor + 8 + len];
                let stored_crc = u32::from_be_bytes(
                    bytes[cursor + 8 + len..cursor + 12 + len]
                        .try_into()
                        .unwrap(),
                );
                assert_eq!(
                    stored_crc,
                    crc32_ieee(&kind, data),
                    "CRC mismatch on {:?}",
                    kind
                );
                if &kind == b"IHDR" {
                    assert_eq!(len, 13);
                    assert_eq!(u32::from_be_bytes(data[0..4].try_into().unwrap()), size);
                    assert_eq!(u32::from_be_bytes(data[4..8].try_into().unwrap()), size);
                    assert_eq!(data[8], 8);
                    assert_eq!(data[9], 6);
                }
                chunks.push(kind);
                cursor += 12 + len;
            }
            assert_eq!(cursor, bytes.len());
            assert_eq!(chunks, vec![*b"IHDR", *b"IDAT", *b"IEND"]);
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
