use std::ops::Range;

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

pub fn render_markdown(_src: &str) -> RenderedMarkdown { unimplemented!() }
pub fn has_unclosed_markdown_link_or_image(_src: &str) -> bool { false }
pub fn find_utf16_highlight_ranges(_display_text: &str, _query: &str) -> Vec<Range<usize>> { unimplemented!() }
