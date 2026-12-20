use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBezierPath, NSCompositingOperation, NSCursor, NSEvent, NSGraphicsContext, NSImage,
    NSImageInterpolation, NSLayoutManager, NSLineBreakMode, NSMenu, NSMenuItem, NSTextContainer,
    NSTextDelegate, NSTextField, NSTextStorage, NSTextView, NSTextViewDelegate, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRange, NSRect, NSSize, NSString, NSTimer,
};

use crate::core::db::{CardMeta, CardVersion};
use crate::core::fonts::{clamp_font_size, parse_saved_font_family};
use crate::core::icons::PixelIcon;
use crate::core::theme::ThemePalette;
use crate::macos::style::{
    build_pixel_ns_image, default_bold_font, default_regular_font, format_local_timestamp_ms,
    ns_color, regular_font_for_family,
};

pub const CARD_OUTER_MARGIN_X: f64 = 16.0;
pub const CARD_OUTER_GAP_Y: f64 = 10.0;
pub const CARD_PADDING_X: f64 = 14.0;
pub const CARD_HEADER_HEIGHT: f64 = 28.0;
pub const CARD_BODY_TOP_GAP: f64 = 6.0;
pub const CARD_BODY_BOTTOM_GAP: f64 = 6.0;
pub const CARD_FOOTER_HEIGHT: f64 = 30.0;
pub const FOOTER_ACTION_BTN_SIZE: f64 = 24.0;
pub const FOOTER_ACTION_GAP: f64 = 8.0;
pub const CARD_CHROME_HEIGHT: f64 =
    CARD_HEADER_HEIGHT + CARD_BODY_TOP_GAP + CARD_BODY_BOTTOM_GAP + CARD_FOOTER_HEIGHT + CARD_OUTER_GAP_Y;

pub fn card_content_width(feed_width: f64) -> f64 {
    (feed_width - 2.0 * CARD_OUTER_MARGIN_X - 2.0 * CARD_PADDING_X).max(64.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardUiState {
    CollapsedView,
    ExpandedView,
    ExpandedEdit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextKitMeasureResult {
    pub text_height: f64,
    pub overflowed_10_lines: bool,
}

pub fn measure_attributed_text(
    attr: &NSAttributedString,
    width: f64,
    max_lines: usize,
) -> TextKitMeasureResult {
    let text_storage = NSTextStorage::new();
    let layout_manager = NSLayoutManager::new();
    let text_container = NSTextContainer::initWithSize(
        NSTextContainer::alloc(),
        NSSize::new(width.max(64.0), f64::MAX),
    );
    text_container.setLineFragmentPadding(0.0);
    text_container.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    text_container.setMaximumNumberOfLines(max_lines);
    layout_manager.addTextContainer(&text_container);
    text_storage.addLayoutManager(&layout_manager);
    text_storage.setAttributedString(attr);

    layout_manager.ensureLayoutForTextContainer(&text_container);
    let used = layout_manager.usedRectForTextContainer(&text_container);
    let glyph_range = layout_manager.glyphRangeForTextContainer(&text_container);
    let total_glyphs = layout_manager.numberOfGlyphs();

    let text_height = used.size.height.ceil().max(20.0);
    let overflowed_10_lines = max_lines > 0
        && total_glyphs > 0
        && (glyph_range.location + glyph_range.length) < total_glyphs;

    TextKitMeasureResult {
        text_height,
        overflowed_10_lines,
    }
}

// ---------------------------------------------------------------------------
// PixelIconButton (16x16 nearest-neighbor Japanese pixel-art button)
// ---------------------------------------------------------------------------

struct PixelIconButtonState {
    icon: PixelIcon,
    palette: ThemePalette,
    is_danger: bool,
    is_accent_active: bool,
    hovered: bool,
    normal_img: Retained<NSImage>,
    hover_img: Retained<NSImage>,
    on_click: Rc<dyn Fn(&PixelIconButton)>,
    tracking_area: Option<Retained<NSTrackingArea>>,
}

pub struct PixelIconButtonIvars {
    state: RefCell<PixelIconButtonState>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadPixelIconButton"]
    #[ivars = PixelIconButtonIvars]
    pub struct PixelIconButton;

    unsafe impl NSObjectProtocol for PixelIconButton {}

    impl PixelIconButton {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            unsafe {
                let _: () = msg_send![super(self), updateTrackingAreas];
            }
            let mut st = self.ivars().state.borrow_mut();
            if let Some(old) = st.tracking_area.take() {
                self.removeTrackingArea(&old);
            }
            let opts = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect;
            let owner: &AnyObject = self;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    opts,
                    Some(owner),
                    None,
                )
            };
            self.addTrackingArea(&area);
            st.tracking_area = Some(area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().state.borrow_mut().hovered = true;
            NSCursor::pointingHandCursor().set();
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().state.borrow_mut().hovered = false;
            NSCursor::arrowCursor().set();
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let loc = self.convertPoint_fromView(event.locationInWindow(), None);
            let b = self.bounds();
            let inside = loc.x >= 0.0
                && loc.y >= 0.0
                && loc.x <= b.size.width
                && loc.y <= b.size.height;
            if inside {
                let cb = Rc::clone(&self.ivars().state.borrow().on_click);
                cb(self);
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let st = self.ivars().state.borrow();
            let bounds = self.bounds();
            if st.hovered {
                if st.is_danger {
                    ns_color(st.palette.danger, 0.20).setFill();
                } else {
                    ns_color(st.palette.hover_bg, 1.0).setFill();
                }
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, 5.0, 5.0).fill();
            } else if st.is_accent_active {
                ns_color(st.palette.accent, 0.16).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, 5.0, 5.0).fill();
            }

            let img = if st.hovered {
                &st.hover_img
            } else {
                &st.normal_img
            };
            let x = ((bounds.size.width - 16.0) * 0.5).floor();
            let y = ((bounds.size.height - 16.0) * 0.5).floor();
            let dst = NSRect::new(NSPoint::new(x, y), NSSize::new(16.0, 16.0));
            let src = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(16.0, 16.0));

            if let Some(ctx) = NSGraphicsContext::currentContext() {
                let prev = ctx.imageInterpolation();
                ctx.setImageInterpolation(NSImageInterpolation::None);
                unsafe {
                    img.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                        dst,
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
    }
);

impl PixelIconButton {
    fn build_images(icon: PixelIcon) -> (Retained<NSImage>, Retained<NSImage>) {
        (
            build_pixel_ns_image(icon, false),
            build_pixel_ns_image(icon, true),
        )
    }

    pub fn new(
        mtm: MainThreadMarker,
        icon: PixelIcon,
        palette: ThemePalette,
        is_danger: bool,
        on_click: Rc<dyn Fn(&PixelIconButton)>,
    ) -> Retained<Self> {
        let (normal_img, hover_img) = Self::build_images(icon);
        let this = mtm.alloc::<Self>().set_ivars(PixelIconButtonIvars {
            state: RefCell::new(PixelIconButtonState {
                icon,
                palette,
                is_danger,
                is_accent_active: false,
                hovered: false,
                normal_img,
                hover_img,
                on_click,
                tracking_area: None,
            }),
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(24.0, 24.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    pub fn set_icon(&self, icon: PixelIcon, is_accent_active: bool) {
        {
            let mut st = self.ivars().state.borrow_mut();
            if st.icon == icon && st.is_accent_active == is_accent_active {
                return;
            }
            if st.icon != icon {
                let (normal, hover) = Self::build_images(icon);
                st.normal_img = normal;
                st.hover_img = hover;
                st.icon = icon;
            }
            st.is_accent_active = is_accent_active;
        }
        self.setNeedsDisplay(true);
    }

    pub fn apply_theme(&self, palette: ThemePalette) {
        self.ivars().state.borrow_mut().palette = palette;
        self.setNeedsDisplay(true);
    }

    pub fn reset_hover(&self) {
        self.ivars().state.borrow_mut().hovered = false;
    }
}

// ---------------------------------------------------------------------------
// MarkdownBodyView (TextKit flipped NSView)
// ---------------------------------------------------------------------------

pub struct MarkdownBodyIvars {
    text_storage: Retained<NSTextStorage>,
    layout_manager: Retained<NSLayoutManager>,
    text_container: Retained<NSTextContainer>,
    card_id: Cell<i64>,
    overflowed_10_lines: Cell<bool>,
    on_click: Rc<dyn Fn(i64)>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadMarkdownBodyView"]
    #[ivars = MarkdownBodyIvars]
    pub struct MarkdownBodyView;

    unsafe impl NSObjectProtocol for MarkdownBodyView {}

    impl MarkdownBodyView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let iv = self.ivars();
            let glyph_range = iv
                .layout_manager
                .glyphRangeForTextContainer(&iv.text_container);
            if glyph_range.length > 0 {
                let origin = NSPoint::new(0.0, 0.0);
                iv.layout_manager
                    .drawBackgroundForGlyphRange_atPoint(glyph_range, origin);
                iv.layout_manager
                    .drawGlyphsForGlyphRange_atPoint(glyph_range, origin);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let loc = self.convertPoint_fromView(event.locationInWindow(), None);
            let b = self.bounds();
            if loc.x >= 0.0 && loc.y >= 0.0 && loc.x <= b.size.width && loc.y <= b.size.height {
                let card_id = self.ivars().card_id.get();
                let cb = Rc::clone(&self.ivars().on_click);
                cb(card_id);
            }
        }
    }
);

impl MarkdownBodyView {
    pub fn new(mtm: MainThreadMarker, on_click: Rc<dyn Fn(i64)>) -> Retained<Self> {
        let text_storage = NSTextStorage::new();
        let layout_manager = NSLayoutManager::new();
        let text_container = NSTextContainer::initWithSize(
            NSTextContainer::alloc(),
            NSSize::new(500.0, f64::MAX),
        );
        text_container.setLineFragmentPadding(0.0);
        text_container.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        text_container.setMaximumNumberOfLines(10);
        layout_manager.addTextContainer(&text_container);
        text_storage.addLayoutManager(&layout_manager);

        let this = mtm.alloc::<Self>().set_ivars(MarkdownBodyIvars {
            text_storage,
            layout_manager,
            text_container,
            card_id: Cell::new(0),
            overflowed_10_lines: Cell::new(false),
            on_click,
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(500.0, 20.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    pub fn set_card_content(&self, card_id: i64, attr: &NSAttributedString) {
        let iv = self.ivars();
        iv.card_id.set(card_id);
        iv.text_storage.setAttributedString(attr);
    }

    pub fn relayout(&self, width: f64, max_lines: usize) -> TextKitMeasureResult {
        let iv = self.ivars();
        iv.text_container
            .setContainerSize(NSSize::new(width.max(64.0), f64::MAX));
        iv.text_container.setLineFragmentPadding(0.0);
        iv.text_container
            .setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        iv.text_container.setMaximumNumberOfLines(max_lines);

        iv.layout_manager
            .ensureLayoutForTextContainer(&iv.text_container);
        let used = iv
            .layout_manager
            .usedRectForTextContainer(&iv.text_container);
        let glyph_range = iv
            .layout_manager
            .glyphRangeForTextContainer(&iv.text_container);
        let total_glyphs = iv.layout_manager.numberOfGlyphs();

        let text_height = used.size.height.ceil().max(20.0);
        let overflowed_10_lines = max_lines > 0
            && total_glyphs > 0
            && (glyph_range.location + glyph_range.length) < total_glyphs;

        iv.overflowed_10_lines.set(overflowed_10_lines);
        self.setNeedsDisplay(true);

        TextKitMeasureResult {
            text_height,
            overflowed_10_lines,
        }
    }

    pub fn overflowed_10_lines(&self) -> bool {
        self.ivars().overflowed_10_lines.get()
    }
}

// ---------------------------------------------------------------------------
// SharedCardEditor (singleton plain-text NSTextView + delegate + 400ms draft timer)
// ---------------------------------------------------------------------------

pub struct EditorCallbacks {
    pub on_text_changed: Rc<dyn Fn(i64, String, f64)>,
    pub on_draft_timer: Rc<dyn Fn(i64, String)>,
    pub on_cancel_escape: Rc<dyn Fn()>,
}

struct EditorDelegateIvars {
    bound_card_id: Cell<Option<i64>>,
    suppress_change: Cell<bool>,
    draft_timer: RefCell<Option<Retained<NSTimer>>>,
    text_view: RefCell<Option<Retained<NSTextView>>>,
    callbacks: EditorCallbacks,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadCardEditorDelegate"]
    #[ivars = EditorDelegateIvars]
    struct CardEditorDelegate;

    unsafe impl NSObjectProtocol for CardEditorDelegate {}

    unsafe impl NSTextDelegate for CardEditorDelegate {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            let iv = self.ivars();
            if iv.suppress_change.get() {
                return;
            }
            let Some(card_id) = iv.bound_card_id.get() else {
                return;
            };
            self.reschedule_draft_timer();

            let tv_opt = iv.text_view.borrow().clone();
            if let Some(tv) = tv_opt {
                let text = tv.string().to_string();
                let height = measure_text_view_height(&tv);
                let cb = Rc::clone(&iv.callbacks.on_text_changed);
                cb(card_id, text, height);
                let sel_range = tv.selectedRange();
                tv.scrollRangeToVisible(sel_range);
            }
        }
    }

    unsafe impl NSTextViewDelegate for CardEditorDelegate {
        #[unsafe(method(textView:doCommandBySelector:))]
        unsafe fn text_view_do_command_by_selector(
            &self,
            _text_view: &NSTextView,
            command_selector: Sel,
        ) -> bool {
            if command_selector == sel!(cancelOperation:) {
                let cb = Rc::clone(&self.ivars().callbacks.on_cancel_escape);
                cb();
                true
            } else {
                false
            }
        }
    }

    impl CardEditorDelegate {
        #[unsafe(method(onDraftTimerFired:))]
        fn on_draft_timer_fired(&self, _timer: &NSTimer) {
            let iv = self.ivars();
            iv.draft_timer.borrow_mut().take();
            let Some(card_id) = iv.bound_card_id.get() else {
                return;
            };
            let text_opt = iv
                .text_view
                .borrow()
                .as_ref()
                .map(|tv| tv.string().to_string());
            if let Some(text) = text_opt {
                let cb = Rc::clone(&iv.callbacks.on_draft_timer);
                cb(card_id, text);
            }
        }
    }
);

impl CardEditorDelegate {
    fn new(mtm: MainThreadMarker, callbacks: EditorCallbacks) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(EditorDelegateIvars {
            bound_card_id: Cell::new(None),
            suppress_change: Cell::new(false),
            draft_timer: RefCell::new(None),
            text_view: RefCell::new(None),
            callbacks,
        });
        unsafe { msg_send![super(this), init] }
    }

    fn cancel_draft_timer(&self) {
        if let Some(timer) = self.ivars().draft_timer.borrow_mut().take() {
            timer.invalidate();
        }
    }

    fn reschedule_draft_timer(&self) {
        self.cancel_draft_timer();
        let target: &AnyObject = self;
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                0.4,
                target,
                sel!(onDraftTimerFired:),
                None,
                false,
            )
        };
        *self.ivars().draft_timer.borrow_mut() = Some(timer);
    }
}

fn measure_text_view_height(tv: &NSTextView) -> f64 {
    unsafe {
        if let (Some(lm), Some(tc)) = (tv.layoutManager(), tv.textContainer()) {
            lm.ensureLayoutForTextContainer(&tc);
            let used = lm.usedRectForTextContainer(&tc);
            return used.size.height.ceil().max(24.0);
        }
    }
    tv.frame().size.height.ceil().max(24.0)
}

pub struct SharedCardEditor {
    text_view: Retained<NSTextView>,
    delegate: Retained<CardEditorDelegate>,
    font_size: Cell<f64>,
    font_family: RefCell<String>,
}

impl SharedCardEditor {
    pub fn new(
        mtm: MainThreadMarker,
        callbacks: EditorCallbacks,
        font_size: f64,
        font_family: &str,
    ) -> Self {
        let initial_size = clamp_font_size(font_size);
        let initial_family = parse_saved_font_family(Some(font_family));
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(500.0, 40.0));
        let tv = NSTextView::initWithFrame(mtm.alloc(), frame);
        tv.setRichText(false);
        tv.setImportsGraphics(false);
        tv.setAutomaticQuoteSubstitutionEnabled(false);
        tv.setAutomaticDashSubstitutionEnabled(false);
        tv.setAutomaticTextReplacementEnabled(false);
        tv.setAllowsUndo(true);
        tv.setEditable(true);
        tv.setSelectable(true);
        tv.setVerticallyResizable(true);
        tv.setHorizontallyResizable(false);
        tv.setMinSize(NSSize::new(64.0, 24.0));
        tv.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
        tv.setDrawsBackground(false);
        tv.setTextContainerInset(NSSize::new(0.0, 0.0));
        tv.setFont(Some(&regular_font_for_family(&initial_family, initial_size)));

        unsafe {
            if let Some(tc) = tv.textContainer() {
                tc.setLineFragmentPadding(0.0);
                tc.setWidthTracksTextView(true);
                tc.setContainerSize(NSSize::new(500.0, f64::MAX));
            }
            if let Some(lm) = tv.layoutManager() {
                lm.setAllowsNonContiguousLayout(false);
            }
        }

        let delegate = CardEditorDelegate::new(mtm, callbacks);
        *delegate.ivars().text_view.borrow_mut() = Some(tv.clone());
        tv.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

        Self {
            text_view: tv,
            delegate,
            font_size: Cell::new(initial_size),
            font_family: RefCell::new(initial_family),
        }
    }

    pub fn view(&self) -> &NSTextView {
        &self.text_view
    }

    pub fn bind(
        &self,
        card_id: i64,
        text: &str,
        width: f64,
        palette: &ThemePalette,
        font_size: f64,
        font_family: &str,
    ) -> f64 {
        self.delegate.cancel_draft_timer();
        let iv = self.delegate.ivars();
        iv.suppress_change.set(true);
        iv.bound_card_id.set(Some(card_id));

        self.apply_style(palette, font_size, font_family);
        let ns_text = NSString::from_str(text);
        self.text_view.setString(&ns_text);
        if let Some(um) = self.text_view.undoManager() {
            um.removeAllActions();
        }

        let height = self.layout_for_width(width);
        let end_utf16 = ns_text.length();
        self.text_view.setSelectedRange(NSRange::new(end_utf16, 0));

        iv.suppress_change.set(false);
        height
    }

    pub fn layout_for_width(&self, width: f64) -> f64 {
        let w = width.max(64.0);
        self.text_view.setMinSize(NSSize::new(w, 24.0));
        self.text_view.setFrameSize(NSSize::new(w, 24.0));
        unsafe {
            if let Some(tc) = self.text_view.textContainer() {
                tc.setContainerSize(NSSize::new(w, f64::MAX));
            }
        }
        let h = measure_text_view_height(&self.text_view);
        self.text_view.setFrameSize(NSSize::new(w, h));
        h
    }

    pub fn apply_style(&self, palette: &ThemePalette, font_size: f64, font_family: &str) {
        let size = clamp_font_size(font_size);
        let fam = parse_saved_font_family(Some(font_family));
        self.font_size.set(size);
        *self.font_family.borrow_mut() = fam.clone();
        let iv = self.delegate.ivars();
        let prev_suppress = iv.suppress_change.get();
        iv.suppress_change.set(true);
        self.text_view
            .setFont(Some(&regular_font_for_family(&fam, size)));
        self.text_view
            .setTextColor(Some(&ns_color(palette.fg, 1.0)));
        self.text_view
            .setInsertionPointColor(Some(&ns_color(palette.accent, 1.0)));
        iv.suppress_change.set(prev_suppress);
    }

    pub fn apply_theme(&self, palette: &ThemePalette) {
        let fam = self.font_family.borrow().clone();
        self.apply_style(palette, self.font_size.get(), &fam);
    }

    pub fn current_text(&self) -> String {
        self.text_view.string().to_string()
    }

    pub fn clear_undo_history(&self) {
        if let Some(um) = self.text_view.undoManager() {
            um.removeAllActions();
        }
    }

    pub fn cancel_draft_timer(&self) {
        self.delegate.cancel_draft_timer();
    }

    pub fn detach(&self) {
        self.delegate.cancel_draft_timer();
        self.delegate.ivars().bound_card_id.set(None);
        self.text_view.removeFromSuperview();
    }
}

impl Drop for SharedCardEditor {
    fn drop(&mut self) {
        self.delegate.cancel_draft_timer();
        self.text_view.setDelegate(None);
    }
}

// ---------------------------------------------------------------------------
// CardCellView (3-state reusable card view)
// ---------------------------------------------------------------------------

pub struct CardActionCallbacks {
    pub on_body_click: Rc<dyn Fn(i64)>,
    pub on_toggle_expand: Rc<dyn Fn(i64)>,
    pub on_copy: Rc<dyn Fn(i64)>,
    pub on_delete: Rc<dyn Fn(i64)>,
    pub on_request_versions: Rc<dyn Fn(i64) -> Vec<CardVersion>>,
    pub on_restore_version: Rc<dyn Fn(i64, i64)>,
}

struct CardCellState {
    card_id: i64,
    current_version: i64,
    ui_state: CardUiState,
    palette: ThemePalette,
    overflowed_10_lines: bool,
    copied_timer: Option<Retained<NSTimer>>,
}

pub struct CardCellIvars {
    card_id_cell: Rc<Cell<i64>>,
    state: RefCell<CardCellState>,
    callbacks: CardActionCallbacks,
    timestamp_label: Retained<NSTextField>,
    version_label: Retained<NSTextField>,
    header_history_btn: Retained<PixelIconButton>,
    body_view: Retained<MarkdownBodyView>,
    delete_btn: Retained<PixelIconButton>,
    footer_history_btn: Retained<PixelIconButton>,
    expand_btn: Retained<PixelIconButton>,
    copy_btn: Retained<PixelIconButton>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RopadCardCellView"]
    #[ivars = CardCellIvars]
    pub struct CardCellView;

    unsafe impl NSObjectProtocol for CardCellView {}

    impl CardCellView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let st = self.ivars().state.borrow();
            let bounds = self.bounds();
            let card_w = (bounds.size.width - 2.0 * CARD_OUTER_MARGIN_X).max(40.0);
            let card_h = (bounds.size.height - CARD_OUTER_GAP_Y).max(40.0);
            let card_rect = NSRect::new(
                NSPoint::new(CARD_OUTER_MARGIN_X, 0.0),
                NSSize::new(card_w, card_h),
            );
            let bg = match st.ui_state {
                CardUiState::CollapsedView => st.palette.card_bg,
                CardUiState::ExpandedView | CardUiState::ExpandedEdit => st.palette.card_active_bg,
            };
            let (border_rgb, border_alpha) = match st.ui_state {
                CardUiState::CollapsedView => (st.palette.border, 1.0),
                CardUiState::ExpandedView => (st.palette.accent, 0.55),
                CardUiState::ExpandedEdit => (st.palette.accent, 0.9),
            };

            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(card_rect, 8.0, 8.0);
            ns_color(bg, 1.0).setFill();
            path.fill();

            let stroke_rect = NSRect::new(
                NSPoint::new(card_rect.origin.x + 0.5, card_rect.origin.y + 0.5),
                NSSize::new((card_rect.size.width - 1.0).max(1.0), (card_rect.size.height - 1.0).max(1.0)),
            );
            let stroke_path =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(stroke_rect, 8.0, 8.0);
            stroke_path.setLineWidth(if st.ui_state == CardUiState::ExpandedEdit {
                1.5
            } else {
                1.0
            });
            ns_color(border_rgb, border_alpha).setStroke();
            stroke_path.stroke();
        }

        #[unsafe(method(onVersionMenuItem:))]
        fn on_version_menu_item(&self, sender: &NSMenuItem) {
            let card_id = self.ivars().state.borrow().card_id;
            let version_num = sender.tag() as i64;
            if version_num > 0 {
                let cb = Rc::clone(&self.ivars().callbacks.on_restore_version);
                cb(card_id, version_num);
            }
        }

        #[unsafe(method(onCopiedFeedbackEnded:))]
        fn on_copied_feedback_ended(&self, _timer: &NSTimer) {
            self.ivars().state.borrow_mut().copied_timer.take();
            self.ivars().copy_btn.set_icon(PixelIcon::Copy, false);
        }
    }
);

fn first_line_snippet(content: &str) -> String {
    let first = content
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let mut out = String::new();
    for (idx, ch) in first.chars().enumerate() {
        if idx >= 36 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

impl CardCellView {
    pub fn new(
        mtm: MainThreadMarker,
        palette: ThemePalette,
        callbacks: CardActionCallbacks,
    ) -> Retained<Self> {
        let timestamp_label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        timestamp_label.setFont(Some(&default_regular_font(11.5)));
        timestamp_label.setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));
        timestamp_label.setDrawsBackground(false);
        timestamp_label.setBezeled(false);
        timestamp_label.setEditable(false);
        timestamp_label.setSelectable(false);

        let version_label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        version_label.setFont(Some(&default_bold_font(11.0)));
        version_label.setTextColor(Some(&ns_color(palette.accent, 1.0)));
        version_label.setDrawsBackground(false);
        version_label.setBezeled(false);
        version_label.setEditable(false);
        version_label.setSelectable(false);

        let body_view = MarkdownBodyView::new(mtm, Rc::clone(&callbacks.on_body_click));

        let card_id_cell = Rc::new(Cell::new(0i64));

        let make_history_cb = || -> Rc<dyn Fn(&PixelIconButton)> {
            Rc::new(move |btn: &PixelIconButton| {
                if let Some(sv) = unsafe { btn.superview() }
                    && let Some(cell) = sv.downcast_ref::<CardCellView>()
                {
                    cell.show_version_menu(btn);
                }
            })
        };

        let header_history_btn = PixelIconButton::new(
            mtm,
            PixelIcon::History,
            palette,
            false,
            make_history_cb(),
        );
        let footer_history_btn = PixelIconButton::new(
            mtm,
            PixelIcon::History,
            palette,
            false,
            make_history_cb(),
        );

        let delete_cb_src = Rc::clone(&callbacks.on_delete);
        let delete_id = Rc::clone(&card_id_cell);
        let delete_btn = PixelIconButton::new(
            mtm,
            PixelIcon::Delete,
            palette,
            true,
            Rc::new(move |_| {
                delete_cb_src(delete_id.get());
            }),
        );

        let expand_cb_src = Rc::clone(&callbacks.on_toggle_expand);
        let expand_id = Rc::clone(&card_id_cell);
        let expand_btn = PixelIconButton::new(
            mtm,
            PixelIcon::Expand,
            palette,
            false,
            Rc::new(move |_| {
                expand_cb_src(expand_id.get());
            }),
        );

        let copy_cb_src = Rc::clone(&callbacks.on_copy);
        let copy_id = Rc::clone(&card_id_cell);
        let copy_btn = PixelIconButton::new(
            mtm,
            PixelIcon::Copy,
            palette,
            false,
            Rc::new(move |_| {
                copy_cb_src(copy_id.get());
            }),
        );

        let this = mtm.alloc::<Self>().set_ivars(CardCellIvars {
            card_id_cell,
            state: RefCell::new(CardCellState {
                card_id: 0,
                current_version: 1,
                ui_state: CardUiState::CollapsedView,
                palette,
                overflowed_10_lines: false,
                copied_timer: None,
            }),
            callbacks,
            timestamp_label: timestamp_label.clone(),
            version_label: version_label.clone(),
            header_history_btn: header_history_btn.clone(),
            body_view: body_view.clone(),
            delete_btn: delete_btn.clone(),
            footer_history_btn: footer_history_btn.clone(),
            expand_btn: expand_btn.clone(),
            copy_btn: copy_btn.clone(),
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(600.0, 100.0));
        let cell: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };

        cell.addSubview(&timestamp_label);
        cell.addSubview(&version_label);
        cell.addSubview(&header_history_btn);
        cell.addSubview(&body_view);
        cell.addSubview(&delete_btn);
        cell.addSubview(&footer_history_btn);
        cell.addSubview(&expand_btn);
        cell.addSubview(&copy_btn);
        cell
    }

    fn show_version_menu(&self, anchor: &PixelIconButton) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let (card_id, current_ver) = {
            let st = self.ivars().state.borrow();
            (st.card_id, st.current_version)
        };
        let versions = (self.ivars().callbacks.on_request_versions)(card_id);
        if versions.is_empty() {
            return;
        }

        let menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("历史版本"));
        let target: &AnyObject = self;

        for v in versions {
            let ts = format_local_timestamp_ms(v.created_at_ms);
            let tag_suffix = if v.version_num == current_ver {
                " (当前)"
            } else if v.version_num == 1 {
                " (初始)"
            } else {
                ""
            };
            let snippet = first_line_snippet(&v.content);
            let title = if snippet.is_empty() {
                format!("v{} · {}{}", v.version_num, ts, tag_suffix)
            } else {
                format!("v{} · {}{} — {}", v.version_num, ts, tag_suffix, snippet)
            };

            let action = if v.version_num == current_ver {
                None
            } else {
                Some(sel!(onVersionMenuItem:))
            };
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc(),
                    &NSString::from_str(&title),
                    action,
                    &NSString::from_str(""),
                )
            };
            if v.version_num == current_ver {
                item.setEnabled(false);
            } else {
                unsafe {
                    item.setTarget(Some(target));
                }
                item.setTag(v.version_num as isize);
            }
            menu.addItem(&item);
        }

        let b = anchor.bounds();
        menu.popUpMenuPositioningItem_atLocation_inView(
            None,
            NSPoint::new(0.0, b.size.height),
            Some(anchor),
        );
    }

    pub fn bind(
        &self,
        meta: &CardMeta,
        ui_state: CardUiState,
        attr: Option<&NSAttributedString>,
        palette: ThemePalette,
    ) {
        self.cancel_timers();
        let iv = self.ivars();
        iv.card_id_cell.set(meta.id);
        {
            let mut st = iv.state.borrow_mut();
            st.card_id = meta.id;
            st.current_version = meta.current_version;
            st.ui_state = ui_state;
            st.palette = palette;
        }

        let ts_str = format_local_timestamp_ms(meta.created_at_ms);
        iv.timestamp_label
            .setStringValue(&NSString::from_str(&ts_str));
        iv.timestamp_label
            .setTextColor(Some(&ns_color(palette.fg_muted, 1.0)));

        let has_history = meta.current_version >= 2;
        if has_history {
            iv.version_label
                .setStringValue(&NSString::from_str(&format!("v{}", meta.current_version)));
            iv.version_label
                .setTextColor(Some(&ns_color(palette.accent, 1.0)));
        }
        iv.version_label.setHidden(!has_history);
        iv.header_history_btn.setHidden(!has_history);
        iv.footer_history_btn.setHidden(!has_history);

        iv.header_history_btn.apply_theme(palette);
        iv.footer_history_btn.apply_theme(palette);
        iv.delete_btn.apply_theme(palette);
        iv.expand_btn.apply_theme(palette);
        iv.copy_btn.apply_theme(palette);
        iv.copy_btn.set_icon(PixelIcon::Copy, false);

        for btn in [
            &iv.header_history_btn,
            &iv.footer_history_btn,
            &iv.delete_btn,
            &iv.expand_btn,
            &iv.copy_btn,
        ] {
            btn.reset_hover();
        }

        if let Some(attr_str) = attr {
            iv.body_view.set_card_content(meta.id, attr_str);
        }
        iv.body_view.setHidden(ui_state == CardUiState::ExpandedEdit);
        self.setNeedsDisplay(true);
    }

    pub fn layout_for_width(
        &self,
        feed_width: f64,
        editor: Option<&SharedCardEditor>,
    ) -> (f64, bool) {
        let iv = self.ivars();
        let (ui_state, has_history) = {
            let st = iv.state.borrow();
            (st.ui_state, st.current_version >= 2)
        };

        let content_w = card_content_width(feed_width);
        let card_left = CARD_OUTER_MARGIN_X;
        let card_w = (feed_width - 2.0 * CARD_OUTER_MARGIN_X).max(64.0 + 2.0 * CARD_PADDING_X);
        let inner_x = card_left + CARD_PADDING_X;

        // Header row
        iv.timestamp_label.setFrame(NSRect::new(
            NSPoint::new(inner_x, 7.0),
            NSSize::new(152.0, 16.0),
        ));
        iv.version_label.setFrame(NSRect::new(
            NSPoint::new(inner_x + 158.0, 7.0),
            NSSize::new(34.0, 16.0),
        ));
        iv.header_history_btn.setFrame(NSRect::new(
            NSPoint::new(inner_x + 192.0, 3.0),
            NSSize::new(24.0, 24.0),
        ));

        // Body area
        let body_y = CARD_HEADER_HEIGHT + CARD_BODY_TOP_GAP;
        let (body_h, overflowed) = match ui_state {
            CardUiState::CollapsedView => {
                let res = iv.body_view.relayout(content_w, 10);
                iv.body_view.setFrame(NSRect::new(
                    NSPoint::new(inner_x, body_y),
                    NSSize::new(content_w, res.text_height),
                ));
                (res.text_height, res.overflowed_10_lines)
            }
            CardUiState::ExpandedView => {
                let res = iv.body_view.relayout(content_w, 0);
                iv.body_view.setFrame(NSRect::new(
                    NSPoint::new(inner_x, body_y),
                    NSSize::new(content_w, res.text_height),
                ));
                (res.text_height, true)
            }
            CardUiState::ExpandedEdit => {
                let h = if let Some(ed) = editor {
                    let h = ed.layout_for_width(content_w);
                    let tv = ed.view();
                    let self_view: &NSView = self;
                    let attached_here = unsafe { tv.superview() }
                        .map(|sv| std::ptr::eq(&*sv as *const NSView, self_view as *const NSView))
                        .unwrap_or(false);
                    if !attached_here {
                        tv.removeFromSuperview();
                        self.addSubview(tv);
                        if let Some(um) = tv.undoManager() {
                            um.removeAllActions();
                        }
                    }
                    tv.setFrame(NSRect::new(
                        NSPoint::new(inner_x, body_y),
                        NSSize::new(content_w, h),
                    ));
                    h
                } else {
                    24.0
                };
                (h, true)
            }
        };

        iv.state.borrow_mut().overflowed_10_lines = overflowed;

        // Footer action bar (right-aligned with uniform spacing: [删除] [历史] [展开/收起] [拷贝])
        let footer_y = body_y + body_h + CARD_BODY_BOTTOM_GAP + 2.0;
        let right_edge = card_left + card_w - CARD_PADDING_X;
        let btn_size = FOOTER_ACTION_BTN_SIZE;
        let gap = FOOTER_ACTION_GAP;
        let mut cursor_x = right_edge;

        // Copy button (always rightmost)
        cursor_x -= btn_size;
        iv.copy_btn.setFrame(NSRect::new(
            NSPoint::new(cursor_x, footer_y),
            NSSize::new(btn_size, btn_size),
        ));

        // Expand / Collapse button
        let show_expand_btn = match ui_state {
            CardUiState::CollapsedView => overflowed,
            CardUiState::ExpandedView | CardUiState::ExpandedEdit => true,
        };
        iv.expand_btn.setHidden(!show_expand_btn);
        if show_expand_btn {
            let icon = match ui_state {
                CardUiState::CollapsedView => PixelIcon::Expand,
                CardUiState::ExpandedView | CardUiState::ExpandedEdit => PixelIcon::Collapse,
            };
            iv.expand_btn.set_icon(icon, false);
            cursor_x -= gap + btn_size;
            iv.expand_btn.setFrame(NSRect::new(
                NSPoint::new(cursor_x, footer_y),
                NSSize::new(btn_size, btn_size),
            ));
        }

        // Footer History button (when current_version >= 2)
        iv.footer_history_btn.setHidden(!has_history);
        if has_history {
            cursor_x -= gap + btn_size;
            iv.footer_history_btn.setFrame(NSRect::new(
                NSPoint::new(cursor_x, footer_y),
                NSSize::new(btn_size, btn_size),
            ));
        }

        // Delete button (same uniform spacing as all other footer icons)
        cursor_x -= gap + btn_size;
        iv.delete_btn.setFrame(NSRect::new(
            NSPoint::new(cursor_x, footer_y),
            NSSize::new(btn_size, btn_size),
        ));

        let total_height = CARD_CHROME_HEIGHT + body_h;
        (total_height, overflowed)
    }

    pub fn visible_footer_button_frames(&self) -> Vec<NSRect> {
        let iv = self.ivars();
        let mut frames = Vec::with_capacity(4);
        for btn in [
            &iv.delete_btn,
            &iv.footer_history_btn,
            &iv.expand_btn,
            &iv.copy_btn,
        ] {
            if !btn.isHidden() {
                frames.push(btn.frame());
            }
        }
        frames
    }

    pub fn flash_copied_icon(&self) {
        self.cancel_timers();
        self.ivars().copy_btn.set_icon(PixelIcon::Copied, true);
        let target: &AnyObject = self;
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                0.9,
                target,
                sel!(onCopiedFeedbackEnded:),
                None,
                false,
            )
        };
        self.ivars().state.borrow_mut().copied_timer = Some(timer);
    }

    pub fn cancel_timers(&self) {
        if let Some(t) = self.ivars().state.borrow_mut().copied_timer.take() {
            t.invalidate();
        }
    }

    pub fn overflowed_10_lines(&self) -> bool {
        self.ivars().state.borrow().overflowed_10_lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::fonts::DEFAULT_FONT_SIZE;

    #[test]
    fn test_textkit_10_visual_line_width_reflow() {
        let palette = crate::core::theme::resolve_theme(Some("Catppuccin Mocha"), true);
        let long_para = "Rust macOS 原生无限记事本动态折行测试 ".repeat(22);
        let md = crate::core::markdown::render_markdown(&long_para);
        let attr = crate::macos::style::build_markdown_attributed_string(
            &md,
            "",
            &palette,
            DEFAULT_FONT_SIZE,
            "",
        );

        let narrow_collapsed = measure_attributed_text(&attr, 240.0, 10);
        let narrow_full = measure_attributed_text(&attr, 240.0, 0);
        assert!(narrow_collapsed.overflowed_10_lines);
        assert!(narrow_full.text_height > narrow_collapsed.text_height);

        let wide_collapsed = measure_attributed_text(&attr, 900.0, 10);
        assert!(!wide_collapsed.overflowed_10_lines);
    }
}
