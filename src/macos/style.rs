use std::ffi::c_void;
use std::sync::Once;

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
#[allow(deprecated)]
use objc2_app_kit::NSObliquenessAttributeName;
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBackgroundColorAttributeName, NSBitmapImageRep, NSColor, NSCompositingOperation,
    NSDeviceRGBColorSpace, NSFont, NSFontAttributeName, NSFontDescriptor,
    NSFontDescriptorSymbolicTraits, NSFontManager, NSFontTraitMask, NSForegroundColorAttributeName,
    NSGraphicsContext, NSImage, NSImageInterpolation, NSLineBreakMode, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSStrikethroughStyleAttributeName, NSTextField,
    NSUnderlineStyle, NSUnderlineStyleAttributeName, NSWindow,
};
use objc2_foundation::{
    MainThreadMarker, NSMutableAttributedString, NSNumber, NSPoint, NSRange, NSRect, NSSize,
    NSString,
};

use crate::core::fonts::{
    EMBEDDED_FONT_BOLD_PS, EMBEDDED_FONT_REGULAR_PS, JETBRAINS_MONO_BOLD_TTF,
    JETBRAINS_MONO_REGULAR_TTF, clamp_font_size, filter_and_sort_local_font_families,
    parse_saved_font_family,
};
use crate::core::icons::{ICON_SIZE, PixelIcon, rasterize_app_icon_rgba, rasterize_icon_rgba};
use crate::core::markdown::{RenderedMarkdown, SpanKind, find_utf16_highlight_ranges};
use crate::core::theme::{Rgb, ThemePalette};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDataProviderCreateWithData(
        info: *mut c_void,
        data: *const c_void,
        size: usize,
        release_data: *const c_void,
    ) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    fn CGFontCreateWithDataProvider(provider: *mut c_void) -> *mut c_void;
    fn CGFontRelease(font: *mut c_void);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontManagerRegisterGraphicsFont(font: *mut c_void, error: *mut *mut c_void) -> bool;
}

fn register_ttf_bytes_in_memory(ttf: &'static [u8]) {
    unsafe {
        let provider = CGDataProviderCreateWithData(
            std::ptr::null_mut(),
            ttf.as_ptr().cast::<c_void>(),
            ttf.len(),
            std::ptr::null(),
        );
        if provider.is_null() {
            return;
        }
        let cg_font = CGFontCreateWithDataProvider(provider);
        CGDataProviderRelease(provider);
        if cg_font.is_null() {
            return;
        }
        let _ = CTFontManagerRegisterGraphicsFont(cg_font, std::ptr::null_mut());
        CGFontRelease(cg_font);
    }
}

pub fn ensure_embedded_fonts_registered() {
    static REGISTER_ONCE: Once = Once::new();
    REGISTER_ONCE.call_once(|| {
        register_ttf_bytes_in_memory(JETBRAINS_MONO_REGULAR_TTF);
        register_ttf_bytes_in_memory(JETBRAINS_MONO_BOLD_TTF);
    });
}

pub fn default_regular_font(size: f64) -> Retained<NSFont> {
    ensure_embedded_fonts_registered();
    NSFont::fontWithName_size(&NSString::from_str(EMBEDDED_FONT_REGULAR_PS), size)
        .unwrap_or_else(|| NSFont::monospacedSystemFontOfSize_weight(size, 0.0))
}

pub fn default_bold_font(size: f64) -> Retained<NSFont> {
    ensure_embedded_fonts_registered();
    NSFont::fontWithName_size(&NSString::from_str(EMBEDDED_FONT_BOLD_PS), size)
        .unwrap_or_else(|| NSFont::monospacedSystemFontOfSize_weight(size, 0.4))
}

pub fn list_local_font_families(mtm: MainThreadMarker) -> Vec<String> {
    let arr = NSFontManager::sharedFontManager(mtm).availableFontFamilies();
    let count = arr.count();
    let mut raw = Vec::with_capacity(count);
    for idx in 0..count {
        raw.push(arr.objectAtIndex(idx).to_string());
    }
    filter_and_sort_local_font_families(raw)
}

fn font_matches_family(font: &NSFont, expected_family: &str) -> bool {
    font.familyName()
        .is_some_and(|fam| fam.to_string().eq_ignore_ascii_case(expected_family))
}

pub fn regular_font_for_family(font_family: &str, size: f64) -> Retained<NSFont> {
    ensure_embedded_fonts_registered();
    let fam = parse_saved_font_family(Some(font_family));
    if fam.is_empty() {
        return default_regular_font(size);
    }
    let ns_fam = NSString::from_str(&fam);
    if let Some(mtm) = MainThreadMarker::new() {
        let fm = NSFontManager::sharedFontManager(mtm);
        if let Some(f) = fm.fontWithFamily_traits_weight_size(&ns_fam, NSFontTraitMask(0), 5, size)
        {
            return f;
        }
    }
    let desc = NSFontDescriptor::new().fontDescriptorWithFamily(&ns_fam);
    NSFont::fontWithDescriptor_size(&desc, size)
        .filter(|f| font_matches_family(f, &fam))
        .or_else(|| NSFont::fontWithName_size(&ns_fam, size))
        .unwrap_or_else(|| default_regular_font(size))
}

pub fn bold_font_for_family(font_family: &str, size: f64) -> Retained<NSFont> {
    ensure_embedded_fonts_registered();
    let fam = parse_saved_font_family(Some(font_family));
    if fam.is_empty() {
        return default_bold_font(size);
    }
    let ns_fam = NSString::from_str(&fam);
    if let Some(mtm) = MainThreadMarker::new() {
        let fm = NSFontManager::sharedFontManager(mtm);
        if let Some(bold) =
            fm.fontWithFamily_traits_weight_size(&ns_fam, NSFontTraitMask::BoldFontMask, 9, size)
        {
            return bold;
        }
        let reg = regular_font_for_family(&fam, size);
        return fm.convertFont_toHaveTrait(&reg, NSFontTraitMask::BoldFontMask);
    }
    let reg = regular_font_for_family(&fam, size);
    if font_matches_family(&reg, &fam) {
        let bold_desc = reg
            .fontDescriptor()
            .fontDescriptorWithSymbolicTraits(NSFontDescriptorSymbolicTraits::TraitBold);
        NSFont::fontWithDescriptor_size(&bold_desc, size)
            .filter(|f| font_matches_family(f, &fam))
            .unwrap_or(reg)
    } else {
        default_bold_font(size)
    }
}

pub fn ns_color(rgb: Rgb, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        rgb.r as f64 / 255.0,
        rgb.g as f64 / 255.0,
        rgb.b as f64 / 255.0,
        alpha,
    )
}

pub fn apply_window_appearance(window: &NSWindow, palette: &ThemePalette) {
    let appearance_name = if palette.is_dark {
        unsafe { NSAppearanceNameDarkAqua }
    } else {
        unsafe { NSAppearanceNameAqua }
    };
    if let Some(app_appearance) = NSAppearance::appearanceNamed(appearance_name) {
        window.setAppearance(Some(&app_appearance));
    }
    window.setBackgroundColor(Some(&ns_color(palette.window_bg, 1.0)));
}

pub fn draw_pixel_sprite(image: &NSImage, rect: NSRect) {
    let src = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(ICON_SIZE as f64, ICON_SIZE as f64),
    );
    if let Some(ctx) = NSGraphicsContext::currentContext() {
        let prev = ctx.imageInterpolation();
        ctx.setImageInterpolation(NSImageInterpolation::None);
        unsafe {
            image.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                rect,
                src,
                NSCompositingOperation::SourceOver,
                1.0,
                true,
                None,
            );
        }
        ctx.setImageInterpolation(prev);
    }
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

pub fn build_pixel_ns_image(icon: PixelIcon, hover: bool) -> Retained<NSImage> {
    let rgba = rasterize_icon_rgba(icon, hover);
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

pub fn build_app_icon_ns_image() -> Retained<NSImage> {
    const DOCK_PIXELS: u32 = 512;
    const DOCK_POINTS: f64 = 256.0;
    let rgba = rasterize_app_icon_rgba(DOCK_PIXELS);
    let mut premul = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        let a = u16::from(px[3]);
        premul.push(((u16::from(px[0]) * a + 127) / 255) as u8);
        premul.push(((u16::from(px[1]) * a + 127) / 255) as u8);
        premul.push(((u16::from(px[2]) * a + 127) / 255) as u8);
        premul.push(px[3]);
    }
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            DOCK_PIXELS as isize,
            DOCK_PIXELS as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            (DOCK_PIXELS * 4) as isize,
            32,
        )
    }
    .expect("failed to allocate 512x512 app icon NSBitmapImageRep");

    let dst_ptr = rep.bitmapData();
    unsafe {
        std::ptr::copy_nonoverlapping(premul.as_ptr(), dst_ptr, premul.len());
    }

    let img = NSImage::initWithSize(
        NSImage::alloc(),
        NSSize::new(DOCK_POINTS, DOCK_POINTS),
    );
    img.addRepresentation(&rep);
    img
}

fn apply_bold_font_preserving_size(
    attr: &NSMutableAttributedString,
    range: NSRange,
    fallback_size: f64,
    font_family: &str,
) {
    let end = range.location + range.length;
    let mut pos = range.location;
    while pos < end {
        let mut eff = NSRange::new(0, 0);
        let existing =
            unsafe { attr.attribute_atIndex_effectiveRange(NSFontAttributeName, pos, &mut eff) };
        let run_end = (eff.location + eff.length).min(end).max(pos + 1);
        let pt_size = existing
            .as_deref()
            .and_then(|obj| obj.downcast_ref::<NSFont>())
            .map(|f| f.pointSize())
            .unwrap_or(fallback_size);
        let bold_font = bold_font_for_family(font_family, pt_size);
        let val: &AnyObject = &bold_font;
        unsafe {
            attr.addAttribute_value_range(
                NSFontAttributeName,
                val,
                NSRange::new(pos, run_end - pos),
            );
        }
        pos = run_end;
    }
}

pub fn build_markdown_attributed_string(
    rendered: &RenderedMarkdown,
    query: &str,
    palette: &ThemePalette,
    font_size: f64,
    font_family: &str,
) -> Retained<NSMutableAttributedString> {
    let ns_text = NSString::from_str(&rendered.display_text);
    let attr =
        NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &ns_text);
    let total_len = rendered.utf16_len;
    if total_len == 0 {
        return attr;
    }

    let base_size = clamp_font_size(font_size);
    let full_range = NSRange::new(0, total_len);
    let body_font = regular_font_for_family(font_family, base_size);
    let code_font = regular_font_for_family(font_family, base_size);
    let fg_color = ns_color(palette.fg, 1.0);
    let muted_color = ns_color(palette.fg_muted, 1.0);
    let accent_color = ns_color(palette.accent, 1.0);
    let code_fg_color = ns_color(palette.code_fg, 1.0);
    let code_bg_color = ns_color(palette.code_bg, 1.0);
    let single_style = NSNumber::numberWithInteger(NSUnderlineStyle::Single.0);
    let oblique_slant = NSNumber::numberWithDouble(0.16);

    let para = NSMutableParagraphStyle::new();
    para.setLineSpacing((base_size * 0.28).round().max(3.0));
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
                let scale = match level {
                    1 => 1.42,
                    2 => 1.28,
                    3 => 1.15,
                    4 => 1.07,
                    _ => 1.0,
                };
                let h_font = bold_font_for_family(font_family, (base_size * scale).round());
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
                apply_bold_font_preserving_size(&attr, range, base_size, font_family);
            }
            SpanKind::Italic => unsafe {
                #[allow(deprecated)]
                let key = NSObliquenessAttributeName;
                attr.addAttribute_value_range(key, &oblique_slant, range);
            },
            SpanKind::Strikethrough => unsafe {
                attr.addAttribute_value_range(
                    NSStrikethroughStyleAttributeName,
                    &single_style,
                    range,
                );
                attr.addAttribute_value_range(NSForegroundColorAttributeName, &muted_color, range);
            },
            SpanKind::InlineCode | SpanKind::CodeBlock => unsafe {
                attr.addAttribute_value_range(NSFontAttributeName, &code_font, range);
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
                attr.addAttribute_value_range(NSForegroundColorAttributeName, &muted_color, range);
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

pub fn make_static_label(
    mtm: MainThreadMarker,
    text: &str,
    font: &NSFont,
    color: &NSColor,
) -> Retained<NSTextField> {
    let lbl = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    lbl.setFont(Some(font));
    lbl.setTextColor(Some(color));
    lbl.setDrawsBackground(false);
    lbl.setBezeled(false);
    lbl.setEditable(false);
    lbl.setSelectable(false);
    lbl
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::fonts::DEFAULT_FONT_SIZE;

    #[test]
    fn test_embedded_fonts_and_attributed_string_utf16_length() {
        let reg = default_regular_font(14.0);
        let bold = default_bold_font(14.0);
        assert_eq!(reg.fontName().to_string(), EMBEDDED_FONT_REGULAR_PS);
        assert_eq!(bold.fontName().to_string(), EMBEDDED_FONT_BOLD_PS);

        let ts = format_local_timestamp_ms(1_734_600_000_000);
        assert_eq!(ts.len(), 19);
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[13..14], ":");

        let palette = crate::core::theme::resolve_theme(Some("Catppuccin Mocha"), true);
        let md = crate::core::markdown::render_markdown(
            "# 标题 🦀\n**粗体** *斜体* ![img](https://x/y.png) `code`",
        );
        let attr14 = build_markdown_attributed_string(&md, "粗体", &palette, DEFAULT_FONT_SIZE, "");
        let attr22 = build_markdown_attributed_string(&md, "粗体", &palette, 22.0, "Menlo");
        assert_eq!(attr14.length(), md.utf16_len);
        assert_eq!(attr22.length(), md.utf16_len);

        let menlo_reg = regular_font_for_family("Menlo", 14.0);
        assert_eq!(
            menlo_reg.familyName().map(|s| s.to_string()).as_deref(),
            Some("Menlo")
        );
        let fallback_reg = regular_font_for_family("__NonExistentFontFamily_Ropad__", 14.0);
        assert_eq!(fallback_reg.fontName().to_string(), EMBEDDED_FONT_REGULAR_PS);

        let img = build_pixel_ns_image(crate::core::icons::PixelIcon::Copy, false);
        assert_eq!(img.size().width, 16.0);
        assert_eq!(img.size().height, 16.0);
    }
}
