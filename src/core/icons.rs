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

// 32x32 Full-Color Eye-Catching JRPG Sticky Note (便利贴) Master App Icon:
// - Vivid sunshine-yellow sticky note front sheet with warm honey top adhesive band
// - Ornate JRPG ruby-in-gold pushpin tack centered at top
// - Signature 7x7 peeled-up bottom-right folded corner (右下折角) revealing shadow & cyan pad
// - Peeking sky-cyan (left/bottom) and sakura-coral (right) sticky note layers
// - Emerald quest diamond, ruby gem bullet, royal sapphire lines & golden 4-point star sparkle
const APP_ICON_32: [&str; 32] = [
    "..............#####.............",
    "............##GGGGG##...........",
    "...........#GG#####mm#..........",
    "...........#G#WRRrr#m#..........",
    "....########G#WRrrr#m########...",
    "....#HHHHHH#G#rrrrk#m#HHHHHH###.",
    ".####HHHHHHH#G#####m#HHHHHHH#Pp#",
    ".#Cc#hhhhhhhh##mmm##hhhhhhhh#Pp#",
    ".#Cc#hhhhhhhhhh###hhhhhhhhhh#Pp#",
    ".#Cc#YYYYYYYYYYYooYYYYYYYYYY#Pp#",
    ".#Cc#YYYYYYYYYYYYYYYYYYYGYYY#Pp#",
    ".#Cc#YYeeYYYYvvvvvvvvvvGWGYY#Pp#",
    ".#Cc#YeEEeYYYvvvvvvvvvvvGyyy#Pp#",
    ".#Cc#YeeeeYYYyyyyyyyyyyyyyyy#Pp#",
    ".#Cc#YYeeYYYYyyyyyyyyyyyyyyy#Pp#",
    ".#Cc#YYYYyyyyyyyyyyyyyyyyyyy#pp#",
    ".#Cc#YYbbbbbbbbbbbbbbbbbyyyy#pp#",
    ".#Cc#YYyyyyyyyyyyyyyyyyyyyyy#pp#",
    ".#Cc#YYRRyyyyyyyyyyyyyyyyyya#pp#",
    ".#Cc#YYrryybbbbbbbbbbbbbyyaa###.",
    ".#Cc#YYyyyyyyyyyyyyyyyyaaaaa#...",
    ".#Cc#YYbbbbbbbbbyyaaa########...",
    ".#Cc#YYyyyyyyyyyyyaaa#WFFFf#D#..",
    ".#Cc#Yyyyyyyyyyyaaaaa#WFff#Dc#..",
    ".#Cc#Yyyyyyyyyaaaaaaa#Fff#Dcc#..",
    ".#cc#yaaaaaaaaaaaaaao#Ff#Dccb#..",
    ".#cc#aaaaaaaaaaaaaaoo#f#Dccbb#..",
    ".#cb#oooooooooooooooo##Dccbbb#..",
    ".#cb##################Dccbbbb#..",
    ".#ccccccccccccccccccbbbbbbbbb#..",
    ".#############################..",
    "................................",
];

fn app_icon_pixel(ch: u8) -> [u8; 4] {
    match ch {
        b'#' => [0x18, 0x12, 0x2b, 255], // deep royal JRPG ink outline
        b'D' => [0x2e, 0x22, 0x4a, 255], // cast shadow under peeled corner
        b'W' => [0xff, 0xff, 0xf7, 255], // pure specular glint
        b'R' => [0xff, 0x8f, 0xab, 255], // rose-ruby highlight
        b'r' => [0xef, 0x23, 0x3c, 255], // vivid crimson ruby pushpin
        b'k' => [0x9b, 0x0a, 0x26, 255], // deep ruby shadow
        b'G' => [0xff, 0xf0, 0x8a, 255], // bright gold pin bezel & star sparkle
        b'm' => [0xd9, 0x77, 0x06, 255], // brass-bronze pin shadow
        b'H' => [0xff, 0xc9, 0x3c, 255], // sticky top adhesive band highlight
        b'h' => [0xf5, 0x9e, 0x0b, 255], // sticky top adhesive band honey gold
        b'Y' => [0xff, 0xf8, 0xa6, 255], // bright lemon sticky highlight
        b'y' => [0xff, 0xe1, 0x4d, 255], // vivid sunshine sticky yellow
        b'a' => [0xff, 0xc3, 0x1f, 255], // warm golden lower shading
        b'o' => [0xe0, 0x8e, 0x0b, 255], // rich amber edge shading
        b'F' => [0xff, 0xfd, 0xe8, 255], // peeled flap ivory highlight
        b'f' => [0xfd, 0xe0, 0x68, 255], // peeled flap warm cream-gold
        b'C' => [0x7d, 0xe8, 0xff, 255], // peeking sky-cyan sheet highlight
        b'c' => [0x00, 0xb4, 0xd8, 255], // vivid azure-cyan backing sheet
        b'b' => [0x1d, 0x4e, 0xd8, 255], // royal sapphire ink & cyan shadow
        b'P' => [0xff, 0x75, 0x8f, 255], // peeking sakura-coral sheet highlight
        b'p' => [0xe1, 0x1d, 0x48, 255], // rich magenta-coral sheet
        b'E' => [0x80, 0xff, 0xdb, 255], // mint-emerald gem highlight
        b'e' => [0x10, 0xb9, 0x81, 255], // vivid emerald quest gem
        b'v' => [0x5b, 0x21, 0xb6, 255], // royal violet rune title ink
        _ => [0, 0, 0, 0],
    }
}

pub fn rasterize_app_icon_rgba(size: u32) -> Vec<u8> {
    let sz = size as usize;
    let mut out = Vec::with_capacity(sz * sz * 4);
    for y in 0..sz {
        let src_y = (y * 32) / sz;
        let row = APP_ICON_32[src_y].as_bytes();
        for x in 0..sz {
            let src_x = (x * 32) / sz;
            out.extend_from_slice(&app_icon_pixel(row[src_x]));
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
        for (y, row) in APP_ICON_32.iter().enumerate() {
            assert_eq!(row.len(), 32, "APP_ICON_32 row {y} length must be 32");
            assert!(
                row.bytes()
                    .all(|b| b == b'.' || app_icon_pixel(b)[3] == 255),
                "APP_ICON_32 row {y} contains unknown palette token"
            );
        }
        let app_rgba = rasterize_app_icon_rgba(32);
        let app_colors: HashSet<[u8; 3]> = app_rgba
            .chunks_exact(4)
            .filter(|px| px[3] == 255)
            .map(|px| [px[0], px[1], px[2]])
            .collect();
        assert!(
            app_colors.len() >= 15,
            "JRPG sticky-note app icon must use >=15 vibrant colors, got {}",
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
