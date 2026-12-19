use std::cmp::Reverse;
use std::ops::Range;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Heading(u8),
    Bold,
    Italic,
    Strikethrough,
    InlineCode,
    CodeBlock,
    BlockQuote,
    Link,
    ThematicBreak,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleSpan {
    pub utf16_range: Range<usize>,
    pub kind: SpanKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedMarkdown {
    pub display_text: String,
    pub utf16_len: usize,
    pub spans: Vec<StyleSpan>,
}

struct RenderState {
    display_text: String,
    utf16_pos: usize,
    spans: Vec<StyleSpan>,
    open_spans: Vec<(usize, SpanKind)>,
    list_stack: Vec<Option<u64>>,
    blockquote_depth: usize,
    image_depth: usize,
    in_code_block: bool,
    needs_block_break: bool,
    at_line_start: bool,
    pending_list_prefix: Option<String>,
}

impl RenderState {
    fn new() -> Self {
        Self {
            display_text: String::new(),
            utf16_pos: 0,
            spans: Vec::new(),
            open_spans: Vec::new(),
            list_stack: Vec::new(),
            blockquote_depth: 0,
            image_depth: 0,
            in_code_block: false,
            needs_block_break: false,
            at_line_start: true,
            pending_list_prefix: None,
        }
    }

    fn push_raw(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.display_text.push_str(s);
        self.utf16_pos += s.encode_utf16().count();
    }

    fn prepare_content_line(&mut self) {
        if self.needs_block_break && !self.display_text.is_empty() {
            let before = self.utf16_pos;
            self.push_raw("\n");
            self.needs_block_break = false;
            self.at_line_start = true;
            for (start, _) in &mut self.open_spans {
                if *start == before {
                    *start = self.utf16_pos;
                }
            }
        }
        if self.at_line_start && self.blockquote_depth > 0 {
            let before = self.utf16_pos;
            for _ in 0..self.blockquote_depth {
                self.push_raw("┃ ");
            }
            self.at_line_start = false;
            for (start, kind) in &mut self.open_spans {
                if *start == before && *kind != SpanKind::BlockQuote {
                    *start = self.utf16_pos;
                }
            }
        }
        if let Some(prefix) = self.pending_list_prefix.take() {
            let before = self.utf16_pos;
            self.push_raw(&prefix);
            self.at_line_start = false;
            for (start, kind) in &mut self.open_spans {
                if *start == before && *kind != SpanKind::BlockQuote {
                    *start = self.utf16_pos;
                }
            }
        }
    }

    fn push_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if self.in_code_block {
            self.prepare_content_line();
            self.push_raw(s);
            self.at_line_start = s.ends_with('\n');
            return;
        }
        self.prepare_content_line();
        self.push_raw(s);
        self.at_line_start = s.ends_with('\n');
    }

    fn open_span(&mut self, kind: SpanKind) {
        self.open_spans.push((self.utf16_pos, kind));
    }

    fn close_span(&mut self, kind: SpanKind) {
        if let Some(idx) = self.open_spans.iter().rposition(|(_, k)| *k == kind) {
            let (start, kind) = self.open_spans.remove(idx);
            let end = self.utf16_pos;
            if end > start {
                self.spans.push(StyleSpan {
                    utf16_range: start..end,
                    kind,
                });
            }
        }
    }

    fn mark_block_end(&mut self) {
        if !self.display_text.is_empty() {
            self.needs_block_break = true;
        }
        self.pending_list_prefix = None;
    }
}

fn heading_level_u8(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

pub fn render_markdown(src: &str) -> RenderedMarkdown {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(src, options);
    let mut state = RenderState::new();

    for event in parser {
        match event {
            Event::Start(Tag::Image { .. }) => {
                state.image_depth += 1;
                continue;
            }
            Event::End(TagEnd::Image) => {
                state.image_depth = state.image_depth.saturating_sub(1);
                continue;
            }
            _ if state.image_depth > 0 => continue,
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    state.open_span(SpanKind::Heading(heading_level_u8(level)));
                }
                Tag::Strong => state.open_span(SpanKind::Bold),
                Tag::Emphasis => state.open_span(SpanKind::Italic),
                Tag::Strikethrough => state.open_span(SpanKind::Strikethrough),
                Tag::Link { .. } => state.open_span(SpanKind::Link),
                Tag::BlockQuote(_) => {
                    state.blockquote_depth += 1;
                    state.open_span(SpanKind::BlockQuote);
                }
                Tag::CodeBlock(_) => {
                    state.in_code_block = true;
                    state.open_span(SpanKind::CodeBlock);
                }
                Tag::List(start_num) => {
                    state.list_stack.push(start_num);
                }
                Tag::Item => {
                    if !state.display_text.is_empty() {
                        state.needs_block_break = true;
                    }
                    let indent = "  ".repeat(state.list_stack.len().saturating_sub(1));
                    let bullet = match state.list_stack.last_mut() {
                        Some(Some(n)) => {
                            let b = format!("{indent}{n}. ");
                            *n += 1;
                            b
                        }
                        _ => format!("{indent}• "),
                    };
                    state.pending_list_prefix = Some(bullet);
                }
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Heading(level) => {
                    state.close_span(SpanKind::Heading(heading_level_u8(level)));
                    state.mark_block_end();
                }
                TagEnd::Strong => state.close_span(SpanKind::Bold),
                TagEnd::Emphasis => state.close_span(SpanKind::Italic),
                TagEnd::Strikethrough => state.close_span(SpanKind::Strikethrough),
                TagEnd::Link => state.close_span(SpanKind::Link),
                TagEnd::BlockQuote(_) => {
                    state.close_span(SpanKind::BlockQuote);
                    state.blockquote_depth = state.blockquote_depth.saturating_sub(1);
                    state.mark_block_end();
                }
                TagEnd::CodeBlock => {
                    if state.display_text.ends_with('\n')
                        && state
                            .open_spans
                            .iter()
                            .rev()
                            .find(|(_, k)| *k == SpanKind::CodeBlock)
                            .is_some_and(|(start, _)| state.utf16_pos > *start)
                    {
                        state.display_text.pop();
                        state.utf16_pos -= 1;
                    }
                    state.in_code_block = false;
                    state.close_span(SpanKind::CodeBlock);
                    state.mark_block_end();
                }
                TagEnd::Paragraph => state.mark_block_end(),
                TagEnd::Item => state.mark_block_end(),
                TagEnd::List(_) => {
                    state.list_stack.pop();
                    state.mark_block_end();
                }
                _ => {}
            },
            Event::Text(text) => {
                state.push_text(&text);
            }
            Event::Code(code) => {
                state.prepare_content_line();
                let start = state.utf16_pos;
                state.push_raw(&code);
                let end = state.utf16_pos;
                state.at_line_start = false;
                if end > start {
                    state.spans.push(StyleSpan {
                        utf16_range: start..end,
                        kind: SpanKind::InlineCode,
                    });
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if !state.display_text.is_empty() {
                    state.push_raw("\n");
                    state.at_line_start = true;
                }
            }
            Event::Rule => {
                state.prepare_content_line();
                let start = state.utf16_pos;
                state.push_raw("────────────────────");
                let end = state.utf16_pos;
                state.at_line_start = false;
                state.spans.push(StyleSpan {
                    utf16_range: start..end,
                    kind: SpanKind::ThematicBreak,
                });
                state.mark_block_end();
            }
            Event::TaskListMarker(checked) => {
                let marker = if checked { "☑ " } else { "☐ " };
                if let Some(prefix) = state.pending_list_prefix.as_mut()
                    && let Some(stripped) = prefix.strip_suffix("• ")
                {
                    *prefix = format!("{stripped}{marker}");
                } else {
                    state.push_text(marker);
                }
            }
            Event::InlineHtml(html) => state.push_text(&html),
            Event::Html(html) => {
                let trimmed = html.trim_end_matches('\n');
                if !trimmed.is_empty() {
                    state.push_text(trimmed);
                    state.mark_block_end();
                }
            }
            Event::FootnoteReference(label) => {
                state.push_text(&format!("[^{label}]"));
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                state.push_text(&math);
            }
        }
    }

    state.spans.sort_by(|a, b| {
        a.utf16_range
            .start
            .cmp(&b.utf16_range.start)
            .then_with(|| Reverse(a.utf16_range.end).cmp(&Reverse(b.utf16_range.end)))
    });

    RenderedMarkdown {
        display_text: state.display_text,
        utf16_len: state.utf16_pos,
        spans: state.spans,
    }
}

pub fn has_unclosed_markdown_link_or_image(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut bracket_depth: usize = 0;
    let mut link_paren_depth: usize = 0;
    let mut in_code_fence = false;

    while i < bytes.len() {
        if bytes[i] == b'\\' && !in_code_fence {
            i += 2;
            continue;
        }
        if (i == 0 || bytes[i - 1] == b'\n') && bytes[i..].starts_with(b"```") {
            in_code_fence = !in_code_fence;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if in_code_fence {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'[' if link_paren_depth == 0 => {
                bracket_depth += 1;
            }
            b']' if link_paren_depth == 0 && bracket_depth > 0 => {
                bracket_depth -= 1;
                if bracket_depth == 0 && bytes.get(i + 1) == Some(&b'(') {
                    link_paren_depth = 1;
                    i += 2;
                    continue;
                }
            }
            b'(' if link_paren_depth > 0 => {
                link_paren_depth += 1;
            }
            b')' if link_paren_depth > 0 => {
                link_paren_depth -= 1;
            }
            b'\n' if bytes.get(i + 1) == Some(&b'\n') => {
                bracket_depth = 0;
                link_paren_depth = 0;
            }
            _ => {}
        }
        i += 1;
    }

    bracket_depth > 0 || link_paren_depth > 0
}

pub fn find_utf16_highlight_ranges(display_text: &str, query: &str) -> Vec<Range<usize>> {
    let q = query.trim();
    if q.is_empty() || display_text.is_empty() {
        return Vec::new();
    }

    let needle: Vec<char> = q.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }

    let mut folded: Vec<(char, usize, usize)> = Vec::with_capacity(display_text.len());
    let mut u16_pos = 0usize;
    for ch in display_text.chars() {
        let start = u16_pos;
        let end = start + ch.len_utf16();
        u16_pos = end;
        for lc in ch.to_lowercase() {
            folded.push((lc, start, end));
        }
    }

    if needle.len() > folded.len() {
        return Vec::new();
    }

    let mut ranges = Vec::new();
    let mut i = 0usize;
    let limit = folded.len() - needle.len();
    while i <= limit {
        if (0..needle.len()).all(|k| folded[i + k].0 == needle[k]) {
            let start = folded[i].1;
            let end = folded[i + needle.len() - 1].2;
            ranges.push(start..end);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_markdown_utf16_offsets_with_cjk_emoji_and_stripped_images() {
        let md = "# 标题 🦀\n\n前缀 ![忽略图片](https://example.com/pic.png) **粗体 👨‍👩‍👧‍👦** `code`\n\n> 引用\n- 列表\n```rust\nlet x = 1;\n```";
        let r = render_markdown(md);
        assert!(!r.display_text.contains("https://example.com/pic.png"));
        assert!(!r.display_text.contains("忽略图片"));
        let u16_vec: Vec<u16> = r.display_text.encode_utf16().collect();
        assert_eq!(r.utf16_len, u16_vec.len());

        let slice_u16 = |range: &Range<usize>| String::from_utf16(&u16_vec[range.clone()]).unwrap();
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::Heading(1) && slice_u16(&s.utf16_range) == "标题 🦀")
        );
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::Bold && slice_u16(&s.utf16_range) == "粗体 👨‍👩‍👧‍👦")
        );
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::InlineCode && slice_u16(&s.utf16_range) == "code")
        );
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::CodeBlock && slice_u16(&s.utf16_range) == "let x = 1;")
        );
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::BlockQuote && slice_u16(&s.utf16_range) == "┃ 引用")
        );
        assert!(r.display_text.contains("• 列表"));

        let hits = find_utf16_highlight_ranges(&r.display_text, "粗体");
        assert_eq!(hits.len(), 1);
        assert_eq!(slice_u16(&hits[0]), "粗体");
    }

    #[test]
    fn test_markdown_blocks_rules_lists_links_and_span_ordering() {
        let md = "## **嵌套 `code`**\n\n1. 第一项\n2. 第二项\n\n- [x] 完成\n- [ ] 待办\n\n---\n\n[链接](https://example.com) ~~删除~~ *斜体*";
        let r = render_markdown(md);
        let u16_vec: Vec<u16> = r.display_text.encode_utf16().collect();
        let slice_u16 = |range: &Range<usize>| String::from_utf16(&u16_vec[range.clone()]).unwrap();

        assert!(!r.display_text.starts_with('\n'));
        assert!(!r.display_text.ends_with('\n'));
        assert!(r.display_text.contains("1. 第一项\n2. 第二项"));
        assert!(r.display_text.contains("☑ 完成\n☐ 待办"));
        assert!(r.display_text.contains("────────────────────"));
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::Link && slice_u16(&s.utf16_range) == "链接")
        );
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::Strikethrough && slice_u16(&s.utf16_range) == "删除")
        );
        assert!(
            r.spans
                .iter()
                .any(|s| s.kind == SpanKind::Italic && slice_u16(&s.utf16_range) == "斜体")
        );
        assert!(r.spans.iter().any(|s| s.kind == SpanKind::ThematicBreak));

        // Verify outer-to-inner sorting invariant: (start ASC, end DESC)
        for w in r.spans.windows(2) {
            let a = (w[0].utf16_range.start, Reverse(w[0].utf16_range.end));
            let b = (w[1].utf16_range.start, Reverse(w[1].utf16_range.end));
            assert!(a <= b, "spans must be sorted outer-to-inner");
        }
    }

    #[test]
    fn test_unclosed_markdown_link_or_image_detection() {
        assert!(has_unclosed_markdown_link_or_image(
            "prefix ![alt](https://example.com/very-long-truncated"
        ));
        assert!(has_unclosed_markdown_link_or_image("prefix [unclosed text"));
        assert!(has_unclosed_markdown_link_or_image(
            "prefix [ok](https://a.com/foo(bar)"
        ));
        assert!(!has_unclosed_markdown_link_or_image(
            "prefix [ok](https://a.com/foo(bar)) suffix"
        ));
        assert!(!has_unclosed_markdown_link_or_image(
            "normal text without links"
        ));
    }

    #[test]
    fn test_case_insensitive_unicode_highlight_ranges() {
        let text = "Hello 🦀 RUST & rust 主题";
        let u16_vec: Vec<u16> = text.encode_utf16().collect();
        let slice_u16 = |range: &Range<usize>| String::from_utf16(&u16_vec[range.clone()]).unwrap();

        let hits = find_utf16_highlight_ranges(text, "Rust");
        assert_eq!(hits.len(), 2);
        assert_eq!(slice_u16(&hits[0]), "RUST");
        assert_eq!(slice_u16(&hits[1]), "rust");

        assert!(find_utf16_highlight_ranges(text, "   ").is_empty());
        let emoji_hits = find_utf16_highlight_ranges(text, "🦀");
        assert_eq!(emoji_hits.len(), 1);
        assert_eq!(slice_u16(&emoji_hits[0]), "🦀");
    }
}
