use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSBackgroundColorAttributeName, NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace, NSFont,
    NSFontAttributeName, NSFontDescriptorSymbolicTraits, NSForegroundColorAttributeName, NSImage,
    NSLineBreakMode, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
    NSStrikethroughStyleAttributeName, NSUnderlineStyle, NSUnderlineStyleAttributeName,
};
use objc2_foundation::{NSMutableAttributedString, NSNumber, NSRange, NSSize, NSString};

use crate::core::icons::{ICON_SIZE, PixelIcon, rasterize_icon_rgba};
use crate::core::markdown::{RenderedMarkdown, SpanKind, find_utf16_highlight_ranges};
use crate::core::theme::{Rgb, ThemePalette};

pub fn ns_color(rgb: Rgb, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        rgb.r as f64 / 255.0,
        rgb.g as f64 / 255.0,
        rgb.b as f64 / 255.0,
        alpha,
    )
}

pub fn format_local_timestamp_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000) as libc::time_t;
    let mut tm_uninit = std::mem::MaybeUninit::<libc::tm>::zeroed();
    let ptr = unsafe { libc::localtime_r(&secs, tm_uninit.as_mut_ptr()) };
    if ptr.is_null() {
        return String::from("1970-01-01 00:00:00");
    }
    let tm = unsafe { tm_uninit.assume_init() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
    )
}

pub fn build_pixel_ns_image(
    icon: PixelIcon,
    primary: Rgb,
    outline: Rgb,
    accent: Rgb,
) -> Retained<NSImage> {
    let rgba = rasterize_icon_rgba(icon, primary, outline, accent);
    let mut premul = [0u8; ICON_SIZE * ICON_SIZE * 4];
    for (dst, src) in premul.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        if src[3] == 0 {
            dst.copy_from_slice(&[0, 0, 0, 0]);
        } else {
            dst.copy_from_slice(&[src[0], src[1], src[2], 255]);
        }
    }

    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            ICON_SIZE as isize,
            ICON_SIZE as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            (ICON_SIZE * 4) as isize,
            32,
        )
    }
    .expect("failed to allocate 16x16 NSBitmapImageRep");

    let dst_ptr = rep.bitmapData();
    unsafe {
        std::ptr::copy_nonoverlapping(premul.as_ptr(), dst_ptr, premul.len());
    }

    let img = NSImage::initWithSize(
        NSImage::alloc(),
        NSSize::new(ICON_SIZE as f64, ICON_SIZE as f64),
    );
    img.addRepresentation(&rep);
    img
}

fn apply_symbolic_trait(
    attr: &NSMutableAttributedString,
    range: NSRange,
    trait_flag: NSFontDescriptorSymbolicTraits,
    fallback_font: &NSFont,
) {
    let end = range.location + range.length;
    let mut pos = range.location;
    while pos < end {
        let mut eff = NSRange::new(0, 0);
        let existing = unsafe {
            attr.attribute_atIndex_effectiveRange(NSFontAttributeName, pos, &mut eff)
        };
        let run_end = (eff.location + eff.length).min(end).max(pos + 1);
        let base_font = existing
            .as_deref()
            .and_then(|obj| obj.downcast_ref::<NSFont>())
            .unwrap_or(fallback_font);
        let desc = base_font.fontDescriptor();
        let combined = desc.symbolicTraits() | trait_flag;
        let new_desc = desc.fontDescriptorWithSymbolicTraits(combined);
        if let Some(new_font) = NSFont::fontWithDescriptor_size(&new_desc, base_font.pointSize()) {
            let val: &AnyObject = &new_font;
            unsafe {
                attr.addAttribute_value_range(
                    NSFontAttributeName,
                    val,
                    NSRange::new(pos, run_end - pos),
                );
            }
        }
        pos = run_end;
    }
}

pub fn build_markdown_attributed_string(
    rendered: &RenderedMarkdown,
    query: &str,
    palette: &ThemePalette,
) -> Retained<NSMutableAttributedString> {
    let ns_text = NSString::from_str(&rendered.display_text);
    let attr = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &ns_text);
    let total_len = rendered.utf16_len;
    if total_len == 0 {
        return attr;
    }

    let full_range = NSRange::new(0, total_len);
    let body_font = NSFont::systemFontOfSize(14.0);
    let mono_font = NSFont::monospacedSystemFontOfSize_weight(13.0, 0.0);
    let fg_color = ns_color(palette.fg, 1.0);
    let muted_color = ns_color(palette.fg_muted, 1.0);
    let accent_color = ns_color(palette.accent, 1.0);
    let code_fg_color = ns_color(palette.code_fg, 1.0);
    let code_bg_color = ns_color(palette.code_bg, 1.0);
    let single_style = NSNumber::numberWithInteger(NSUnderlineStyle::Single.0);

    let para = NSMutableParagraphStyle::new();
    para.setLineSpacing(4.0);
    para.setLineBreakMode(NSLineBreakMode::ByWordWrapping);

    unsafe {
        attr.addAttribute_value_range(NSFontAttributeName, &body_font, full_range);
        attr.addAttribute_value_range(NSForegroundColorAttributeName, &fg_color, full_range);
        attr.addAttribute_value_range(NSParagraphStyleAttributeName, &para, full_range);
    }

    for span in &rendered.spans {
        let start = span.utf16_range.start.min(total_len);
        let end = span.utf16_range.end.min(total_len);
        if start >= end {
            continue;
        }
        let range = NSRange::new(start, end - start);
        match span.kind {
            SpanKind::Heading(level) => {
                let size = match level {
                    1 => 20.0,
                    2 => 18.0,
                    3 => 16.0,
                    4 => 15.0,
                    _ => 14.0,
                };
                let h_font = NSFont::boldSystemFontOfSize(size);
                unsafe {
                    attr.addAttribute_value_range(NSFontAttributeName, &h_font, range);
                    attr.addAttribute_value_range(
                        NSForegroundColorAttributeName,
                        &accent_color,
                        range,
                    );
                }
            }
            SpanKind::Bold => {
                apply_symbolic_trait(
                    &attr,
                    range,
                    NSFontDescriptorSymbolicTraits::TraitBold,
                    &body_font,
                );
            }
            SpanKind::Italic => {
                apply_symbolic_trait(
                    &attr,
                    range,
                    NSFontDescriptorSymbolicTraits::TraitItalic,
                    &body_font,
                );
            }
            SpanKind::Strikethrough => unsafe {
                attr.addAttribute_value_range(
                    NSStrikethroughStyleAttributeName,
                    &single_style,
                    range,
                );
                attr.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &muted_color,
                    range,
                );
            },
            SpanKind::InlineCode | SpanKind::CodeBlock => unsafe {
                attr.addAttribute_value_range(NSFontAttributeName, &mono_font, range);
                attr.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &code_fg_color,
                    range,
                );
                attr.addAttribute_value_range(
                    NSBackgroundColorAttributeName,
                    &code_bg_color,
                    range,
                );
            },
            SpanKind::BlockQuote | SpanKind::ThematicBreak => unsafe {
                attr.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &muted_color,
                    range,
                );
            },
            SpanKind::Link => unsafe {
                attr.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &accent_color,
                    range,
                );
                attr.addAttribute_value_range(NSUnderlineStyleAttributeName, &single_style, range);
            },
        }
    }

    if !query.trim().is_empty() {
        let highlight_bg = ns_color(palette.accent, 0.32);
        for hit in find_utf16_highlight_ranges(&rendered.display_text, query) {
            let s = hit.start.min(total_len);
            let e = hit.end.min(total_len);
            if s < e {
                unsafe {
                    attr.addAttribute_value_range(
                        NSBackgroundColorAttributeName,
                        &highlight_bg,
                        NSRange::new(s, e - s),
                    );
                }
            }
        }
    }

    attr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_attributed_string_utf16_length_and_timestamp_format() {
        let ts = format_local_timestamp_ms(1_734_600_000_000);
        assert_eq!(ts.len(), 19);
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[13..14], ":");

        let palette = crate::core::theme::resolve_theme(Some("Catppuccin Mocha"), true);
        let md = crate::core::markdown::render_markdown(
            "# 标题 🦀\n**粗体** ![img](https://x/y.png) `code`",
        );
        let attr = build_markdown_attributed_string(&md, "粗体", &palette);
        assert_eq!(attr.length(), md.utf16_len);

        let img = build_pixel_ns_image(
            crate::core::icons::PixelIcon::Copy,
            palette.fg_muted,
            palette.border,
            palette.accent,
        );
        assert_eq!(img.size().width, 16.0);
        assert_eq!(img.size().height, 16.0);
    }
}
