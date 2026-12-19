use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::core::theme::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelIcon {
    Expand,
    Collapse,
    Copy,
    Copied,
    History,
    Delete,
    Search,
    Theme,
}

pub const ICON_SIZE: usize = 16;

// 16x16 Japanese Dot-Art icon sprites:
// ' ' = transparent (alpha 0)
// '#' = outline
// '@' = primary
// '*' = accent
const ICON_EXPAND: [&str; ICON_SIZE] = [
    "   ##########   ",
    "  #@@@@@@@@@@#  ",
    "  #@@******@@#  ",
    "   ##########   ",
    "                ",
    "  ####    ####  ",
    " #@@@@#  #@@@@# ",
    "  #@@@@##@@@@#  ",
    "   #@@@@@@@@#   ",
    "    #@@**@@#    ",
    "     #@@@@#     ",
    "      #@@#      ",
    "       ##       ",
    "    ########    ",
    "     #****#     ",
    "      ####      ",
];

const ICON_COLLAPSE: [&str; ICON_SIZE] = [
    "      ####      ",
    "     #****#     ",
    "    ########    ",
    "       ##       ",
    "      #@@#      ",
    "     #@@@@#     ",
    "    #@@**@@#    ",
    "   #@@@@@@@@#   ",
    "  #@@@@##@@@@#  ",
    " #@@@@#  #@@@@# ",
    "  ####    ####  ",
    "                ",
    "   ##########   ",
    "  #@@******@@#  ",
    "  #@@@@@@@@@@#  ",
    "   ##########   ",
];

const ICON_COPY: [&str; ICON_SIZE] = [
    "     #########  ",
    "    #@@@@@@@@@# ",
    "    #@       @# ",
    "    #@  **** @# ",
    "  ########   @# ",
    " #@@@@@@@@#  @# ",
    " #@      @#  @# ",
    " #@ **** @#  @# ",
    " #@      @#  @# ",
    " #@ @@@@ @#  @# ",
    " #@      @#  @# ",
    " #@ @@@  @# @@# ",
    " #@      @###   ",
    " #@@@@@@@@#     ",
    "  ########      ",
    "                ",
];

const ICON_COPIED: [&str; ICON_SIZE] = [
    "          *     ",
    "         ***    ",
    "          *   # ",
    "             #*#",
    "            #**#",
    "           #**@#",
    "  #       #**@# ",
    " #@#     #**@#  ",
    " #@@#   #**@#   ",
    "  #@@# #**@#    ",
    "   #@@#**@#     ",
    "    #****#      ",
    "     #**#       ",
    "      ##        ",
    "  *             ",
    "                ",
];

const ICON_HISTORY: [&str; ICON_SIZE] = [
    "     ######     ",
    "   ##@@@@@@##   ",
    "  #@@#    #@@#  ",
    " #@@#  ##  #@@# ",
    "#@@#   *@   #@@#",
    "#@@@#  *@   #@@#",
    "#@@@@# *@   #@@#",
    " #@@#  *@@@ #@@#",
    "  ##    ### #@@#",
    "            #@@#",
    "  ##       #@@# ",
    " #@@#     #@@#  ",
    "  #@@#####@@#   ",
    "   ##@@@@@##    ",
    "     #####      ",
    "                ",
];

const ICON_DELETE: [&str; ICON_SIZE] = [
    "     ######     ",
    "    #@@@@@@#    ",
    "  ############  ",
    " #@@@@@@@@@@@@# ",
    "  ############  ",
    "   #@#    #@#   ",
    "   #@# ** #@#   ",
    "   #@# @@ #@#   ",
    "   #@# ** #@#   ",
    "   #@# @@ #@#   ",
    "   #@# ** #@#   ",
    "   #@# @@ #@#   ",
    "   #@#    #@#   ",
    "   #@@@@@@@@#   ",
    "    ########    ",
    "                ",
];

const ICON_SEARCH: [&str; ICON_SIZE] = [
    "    ######      ",
    "  ##@@@@@@##    ",
    " #@@#    #@@#   ",
    " #@#  **  #@#   ",
    "#@#  *     #@#  ",
    "#@#        #@#  ",
    "#@#        #@#  ",
    " #@#      #@#   ",
    " #@@#    #@@#   ",
    "  ##@@@@@@##    ",
    "    #####@@#    ",
    "         #@@#   ",
    "          #@@#  ",
    "           #@@# ",
    "            ##  ",
    "                ",
];

const ICON_THEME: [&str; ICON_SIZE] = [
    "     ######     ",
    "   ##@@@@@@##   ",
    "  #@@#    #@@#  ",
    " #@@#  **  #@@# ",
    " #@# **  ** #@# ",
    "#@#  **  **  #@#",
    "#@#          #@#",
    "#@# **    ## #@#",
    "#@# **   #  #@# ",
    " #@#     #  #@# ",
    " #@@#     ##@#  ",
    "  #@@#   #@@#   ",
    "   ##@@@@@##    ",
    "     #####      ",
    "                ",
    "                ",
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
        PixelIcon::Theme => &ICON_THEME,
    }
}

pub fn rasterize_icon_rgba(
    icon: PixelIcon,
    primary: Rgb,
    outline: Rgb,
    accent: Rgb,
) -> [u8; 16 * 16 * 4] {
    let mut out = [0u8; ICON_SIZE * ICON_SIZE * 4];
    let grid = icon_grid(icon);
    for (y, row) in grid.iter().enumerate() {
        for (x, byte) in row.bytes().take(ICON_SIZE).enumerate() {
            let color = match byte {
                b'#' => Some(outline),
                b'@' => Some(primary),
                b'*' => Some(accent),
                _ => None,
            };
            if let Some(c) = color {
                let idx = (y * ICON_SIZE + x) * 4;
                out[idx] = c.r;
                out[idx + 1] = c.g;
                out[idx + 2] = c.b;
                out[idx + 3] = 255;
            }
        }
    }
    out
}

// 32x32 Japanese pixel-art notepad master app icon:
// '.' = transparent
// 'b' = dark indigo tile bg (#1e1e2e)
// 'e' = tile border/shadow (#313244)
// 'o' = ink outline (#181825)
// 'p' = cream paper (#f5f0e1)
// 's' = paper shadow (#dfd6be)
// 'r' = spiral ring steel (#89b4fa)
// 'h' = heading/accent line (#cba6f7)
// 't' = text line (#585b70)
// 'k' = red bookmark ribbon (#f38ba8)
// 'g' = green code dot (#a6e3a1)
const APP_ICON_32: [&str; 32] = [
    "......eeeeeeeeeeeeeeeeeeee......",
    "....eebbbbbbbbbbbbbbbbbbbbee....",
    "...ebbbbbbbbbbbbbbbbbbbbbbbbe...",
    "..ebbbbbbbbbbbbbbbbbbbbbbbbbbe..",
    ".ebbbbbbooobbooobbooobbooobbbbe.",
    ".ebbbbbborobborobborobborobbbbe.",
    "ebbbboooooroooorooooroooorooobbe",
    "ebbboooooooooooooooooooooooooobe",
    "ebbbooppppppppppppppppppppkkoobe",
    "ebbbooppppppppppppppppppppkkoobe",
    "ebbboopppphhhhhhhhhhhpppppkkoobe",
    "ebbbooppppppppppppppppppppkkoobe",
    "ebbboopppptttttttttttttpppkkoobe",
    "ebbbooppppppppppppppppppppkkoobe",
    "ebbbooppppgttttttttttppppppkoobe",
    "ebbboopppppppppppppppppppppppobe",
    "ebbboopppptttttttttttttttppppobe",
    "ebbboopppppppppppppppppppppppobe",
    "ebbboopppphhhhhhhppppppppppppobe",
    "ebbboopppppppppppppppppppppppobe",
    "ebbboopppptttttttttttttpppppsobe",
    "ebbboopppppppppppppppppppppssobe",
    "ebbbooppppgttttttttpppppppsssobe",
    "ebbboopppppppppppppppppppssssobe",
    "ebbboosssssssssssssssssssssssobe",
    "ebbboooooooooooooooooooooooooobe",
    ".ebbbbbbbbbbbbbbbbbbbbbbbbbbbbe.",
    ".ebbbbbbbbbbbbbbbbbbbbbbbbbbbbe.",
    "..ebbbbbbbbbbbbbbbbbbbbbbbbbbe..",
    "...ebbbbbbbbbbbbbbbbbbbbbbbbe...",
    "....eebbbbbbbbbbbbbbbbbbbbee....",
    "......eeeeeeeeeeeeeeeeeeee......",
];

fn app_icon_pixel(ch: u8) -> [u8; 4] {
    match ch {
        b'b' => [0x1e, 0x1e, 0x2e, 255],
        b'e' => [0x31, 0x32, 0x44, 255],
        b'o' => [0x18, 0x18, 0x25, 255],
        b'p' => [0xf5, 0xf0, 0xe1, 255],
        b's' => [0xdf, 0xd6, 0xbe, 255],
        b'r' => [0x89, 0xb4, 0xfa, 255],
        b'h' => [0xcb, 0xa6, 0xf7, 255],
        b't' => [0x58, 0x5b, 0x70, 255],
        b'k' => [0xf3, 0x8b, 0xa8, 255],
        b'g' => [0xa6, 0xe3, 0xa1, 255],
        _ => [0, 0, 0, 0],
    }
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
    let mut raw_scanlines = Vec::with_capacity(sz * (1 + sz * 4));
    for y in 0..sz {
        raw_scanlines.push(0u8); // PNG filter type 0 (None)
        let src_y = (y * 32) / sz;
        let row = APP_ICON_32[src_y].as_bytes();
        for x in 0..sz {
            let src_x = (x * 32) / sz;
            let px = app_icon_pixel(row[src_x]);
            raw_scanlines.extend_from_slice(&px);
        }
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
    use super::*;

    #[test]
    fn test_all_16x16_pixel_icons_distinct_and_crisp_alpha() {
        let all = [
            PixelIcon::Expand,
            PixelIcon::Collapse,
            PixelIcon::Copy,
            PixelIcon::Copied,
            PixelIcon::History,
            PixelIcon::Delete,
            PixelIcon::Search,
            PixelIcon::Theme,
        ];
        for icon in all {
            for (y, row) in icon_grid(icon).iter().enumerate() {
                assert_eq!(row.len(), ICON_SIZE, "{icon:?} row {y} length must be 16");
                assert!(
                    row.bytes().all(|b| matches!(b, b' ' | b'#' | b'@' | b'*')),
                    "{icon:?} row {y} contains invalid pixel token"
                );
            }
        }
        for (y, row) in APP_ICON_32.iter().enumerate() {
            assert_eq!(row.len(), 32, "APP_ICON_32 row {y} length must be 32");
        }

        let fg = Rgb::from_hex(0xcdd6f4);
        let out = Rgb::from_hex(0x313244);
        let acc = Rgb::from_hex(0x89b4fa);
        let mut rendered = Vec::new();
        for icon in all {
            let buf = rasterize_icon_rgba(icon, fg, out, acc);
            assert!(buf.chunks_exact(4).all(|px| px[3] == 0 || px[3] == 255));
            let opaque = buf.chunks_exact(4).filter(|px| px[3] == 255).count();
            assert!(
                (20..=220).contains(&opaque),
                "{icon:?} opaque pixel count={opaque}"
            );
            rendered.push(buf);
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

            // Walk and verify IHDR -> IDAT -> IEND chunks and CRC32 checksums
            let mut cursor = 8usize;
            let mut chunks = Vec::new();
            while cursor < bytes.len() {
                let len = u32::from_be_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
                let kind: [u8; 4] = bytes[cursor + 4..cursor + 8].try_into().unwrap();
                let data = &bytes[cursor + 8..cursor + 8 + len];
                let stored_crc =
                    u32::from_be_bytes(bytes[cursor + 8 + len..cursor + 12 + len].try_into().unwrap());
                assert_eq!(stored_crc, crc32_ieee(&kind, data), "CRC mismatch on {:?}", kind);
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
