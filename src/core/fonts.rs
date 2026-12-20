pub const JETBRAINS_MONO_REGULAR_TTF: &[u8] =
    include_bytes!("../../font/JetBrainsMono-Regular.ttf");

pub const JETBRAINS_MONO_BOLD_TTF: &[u8] =
    include_bytes!("../../font/JetBrainsMono-Bold.ttf");

pub const EMBEDDED_FONT_REGULAR_PS: &str = "JetBrainsMono-Regular";
pub const EMBEDDED_FONT_BOLD_PS: &str = "JetBrainsMono-Bold";
pub const EMBEDDED_FONT_FAMILY: &str = "JetBrains Mono";
pub const EMBEDDED_FONT_DISPLAY_LABEL: &str = "JetBrains Mono (内置默认)";

pub const DEFAULT_FONT_SIZE: f64 = 14.0;
pub const MIN_FONT_SIZE: f64 = 10.0;
pub const MAX_FONT_SIZE: f64 = 28.0;
pub const FONT_SIZE_STEP: f64 = 1.0;

pub fn clamp_font_size(size: f64) -> f64 {
    if !size.is_finite() {
        DEFAULT_FONT_SIZE
    } else {
        size.round().clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    }
}

pub fn parse_saved_font_size(raw: Option<&str>) -> f64 {
    raw.and_then(|s| s.trim().parse::<f64>().ok())
        .map(clamp_font_size)
        .unwrap_or(DEFAULT_FONT_SIZE)
}

pub fn parse_saved_font_family(raw: Option<&str>) -> String {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    if trimmed.eq_ignore_ascii_case(EMBEDDED_FONT_FAMILY)
        || trimmed == EMBEDDED_FONT_DISPLAY_LABEL
        || trimmed.starts_with('.')
    {
        String::new()
    } else {
        trimmed.to_string()
    }
}

pub fn filter_and_sort_local_font_families<I, S>(families: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut cleaned: Vec<String> = families
        .into_iter()
        .map(|s| s.as_ref().trim().to_string())
        .filter(|name| {
            !name.is_empty()
                && !name.starts_with('.')
                && !name.eq_ignore_ascii_case("LastResort")
                && !name.eq_ignore_ascii_case(EMBEDDED_FONT_FAMILY)
        })
        .collect();
    cleaned.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    cleaned.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    cleaned
}

pub fn format_copy_tip(text: &str, copy_count: u64) -> (usize, String) {
    let char_count = text.chars().count();
    (char_count, format!("第{copy_count}次拷贝，拷贝{char_count}字"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_jetbrains_mono_fonts_present_and_valid_ttf() {
        assert!(JETBRAINS_MONO_REGULAR_TTF.len() > 200_000);
        assert!(JETBRAINS_MONO_BOLD_TTF.len() > 200_000);
        assert_eq!(&JETBRAINS_MONO_REGULAR_TTF[0..4], &[0x00, 0x01, 0x00, 0x00]);
        assert_eq!(&JETBRAINS_MONO_BOLD_TTF[0..4], &[0x00, 0x01, 0x00, 0x00]);
        assert_ne!(JETBRAINS_MONO_REGULAR_TTF, JETBRAINS_MONO_BOLD_TTF);
    }

    #[test]
    fn test_font_size_clamping_and_copy_tip_format() {
        assert_eq!(parse_saved_font_size(None), DEFAULT_FONT_SIZE);
        assert_eq!(parse_saved_font_size(Some("abc")), DEFAULT_FONT_SIZE);
        assert_eq!(parse_saved_font_size(Some("16")), 16.0);
        assert_eq!(parse_saved_font_size(Some("6")), MIN_FONT_SIZE);
        assert_eq!(parse_saved_font_size(Some("99")), MAX_FONT_SIZE);
        assert_eq!(clamp_font_size(f64::NAN), DEFAULT_FONT_SIZE);

        let (count, tip) = format_copy_tip("Hello 世界 🦀", 1);
        assert_eq!(count, 10);
        assert_eq!(tip, "第1次拷贝，拷贝10字");

        let (count3, tip3) = format_copy_tip("Hello 世界 🦀", 3);
        assert_eq!(count3, 10);
        assert_eq!(tip3, "第3次拷贝，拷贝10字");
    }

    #[test]
    fn test_font_family_parsing_and_local_list_filtering() {
        assert_eq!(parse_saved_font_family(None), "");
        assert_eq!(parse_saved_font_family(Some("   ")), "");
        assert_eq!(parse_saved_font_family(Some("JetBrains Mono")), "");
        assert_eq!(
            parse_saved_font_family(Some(EMBEDDED_FONT_DISPLAY_LABEL)),
            ""
        );
        assert_eq!(parse_saved_font_family(Some(".AppleSystemUIFont")), "");
        assert_eq!(parse_saved_font_family(Some(" Menlo ")), "Menlo");

        let list = filter_and_sort_local_font_families([
            "PingFang SC",
            ".AppleSystemUIFont",
            "LastResort",
            "JetBrains Mono",
            "menlo",
            "Menlo",
            "Fira Code",
            "  ",
        ]);
        assert_eq!(list, vec!["Fira Code", "Menlo", "PingFang SC"]);
    }
}
