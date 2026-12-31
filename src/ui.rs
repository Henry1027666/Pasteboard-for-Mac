use crate::app::{self, AppDelegate, WindowState};
use crate::model::{Entry, EntryKind, format_bytes};
use crate::storage::Storage;
use block2::RcBlock;
use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::{
    CAMediaTimingFunction, kCACornerCurveContinuous, kCAMediaTimingFunctionEaseOut,
};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

const HISTORY_WIDTH: f64 = 450.0;
const DETAIL_WIDTH: f64 = 400.0;
const WINDOW_HEIGHT: f64 = 800.0;
const PANEL_RADIUS: f64 = 10.0;
const TEXT_ROW_HEIGHT: f64 = 24.0;
const IMAGE_ROW_HEIGHT: f64 = 50.0;
const LIST_PADDING: f64 = 10.0;
const ROW_WIDTH: f64 = HISTORY_WIDTH - LIST_PADDING * 2.0;
const PREVIEW_TEXT_BYTES: usize = 262_144;
const DETAIL_PADDING: f64 = 18.0;
const PREVIEW_TOP: f64 = 30.0;
const META_ROW_HEIGHT: f64 = 17.5;
const META_BOTTOM_PADDING: f64 = 16.0;
const ACTION_TOP: f64 = 4.0;
const ACTION_SIZE: f64 = 24.0;
const ACTION_SPACING: f64 = 4.0;
const ACTION_RIGHT_PADDING: f64 = 18.0;
const RECORDING_TEXT: &str = "请按下新的快捷键  ·  Esc 取消";

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

fn label_frame(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    rect(x, y, width, height)
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[ivars = ()]
    struct FlippedView;

    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {
            DispatchQueue::main().exec_async(app::show_context_menu);
        }
    }

    unsafe impl NSObjectProtocol for FlippedView {}
);

impl FlippedView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

fn content_view(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSView> {
    unsafe { Retained::cast_unchecked::<NSView>(FlippedView::new(mtm, frame)) }
}

define_class!(
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[ivars = ()]
    struct FloatingPanel;

    impl FloatingPanel {
        #[unsafe(method(canBecomeKey))]
        fn can_become_key(&self) -> bool {
            true
        }
    }

    unsafe impl NSObjectProtocol for FloatingPanel {}
);

fn floating_panel(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSPanel> {
    let this = FloatingPanel::alloc(mtm).set_ivars(());
    let panel: Retained<FloatingPanel> = unsafe {
        msg_send![
            super(this),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    unsafe { Retained::cast_unchecked(panel) }
}

#[derive(Clone)]
pub struct RowDisplay {
    pub id: String,
    pub title: String,
    pub kind: EntryKind,
    pub shortcut: Option<String>,
    pub thumbnail_path: Option<String>,
}

#[derive(Default)]
pub struct RowViewIvars {
    row: Cell<isize>,
    entry_id: RefCell<String>,
    title: RefCell<Option<Retained<NSTextField>>>,
    shortcut: RefCell<Option<Retained<NSTextField>>>,
    image: RefCell<Option<Retained<NSImageView>>>,
    highlighted: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSTableCellView, NSView, NSResponder, NSObject))]
    #[ivars = RowViewIvars]
    pub struct RowView;

    impl RowView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
            let row = self.ivars().row.get() as usize;
            let modifiers = app::modifier_bits(event);
            DispatchQueue::main()
                .exec_async(move || app::activate_filtered_row(row, modifiers));
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {
            let row = self.ivars().row.get() as usize;
            DispatchQueue::main().exec_async(move || {
                app::highlight_filtered_row(row);
                app::show_context_menu();
            });
        }
    }

    unsafe impl NSObjectProtocol for RowView {}
);

impl RowView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RowViewIvars::default());
        let this: Retained<Self> = unsafe {
            msg_send![super(this), initWithFrame: rect(0.0, 0.0, ROW_WIDTH, TEXT_ROW_HEIGHT)]
        };
        let title = make_label(mtm, "", 13.0, FontWeight::Regular, &NSColor::labelColor());
        title.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        title.setFrame(label_frame(10.0, 2.0, ROW_WIDTH - 92.0, 20.0));

        let shortcut = make_label(
            mtm,
            "",
            11.0,
            FontWeight::Regular,
            &NSColor::secondaryLabelColor(),
        );
        shortcut.setAlignment(NSTextAlignment::Right);
        shortcut.setFrame(label_frame(ROW_WIDTH - 78.0, 3.0, 68.0, 18.0));

        let image =
            NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(10.0, 5.0, 40.0, 40.0));
        image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        image.setWantsLayer(true);
        if let Some(layer) = image.layer() {
            layer.setCornerRadius(5.0);
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(true);
        }

        this.addSubview(&image);
        this.addSubview(&title);
        this.addSubview(&shortcut);
        this.setWantsLayer(true);
        if let Some(layer) = this.layer() {
            layer.setCornerRadius(7.0);
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(false);
            layer.setBorderWidth(0.0);
            layer.setBackgroundColor(Some(&NSColor::clearColor().CGColor()));
        }
        this.ivars().title.replace(Some(title));
        this.ivars().shortcut.replace(Some(shortcut));
        this.ivars().image.replace(Some(image));

        this
    }

    pub fn configure(&self, entry: &RowDisplay, row: usize, highlighted: bool) {
        let entry_changed = self.ivars().entry_id.borrow().as_str() != entry.id;
        self.ivars().row.set(row as isize);
        if entry_changed {
            self.ivars().entry_id.replace(entry.id.clone());
            self.configure_image(entry);
        }

        let is_image = entry.kind == EntryKind::Image;
        let row_height = row_height_for(entry.kind);
        if let Some(title) = self.ivars().title.borrow().as_ref() {
            title.setStringValue(&NSString::from_str(&entry.title));
            title.setHidden(is_image);
            title.setFrame(label_frame(
                10.0,
                (row_height - 20.0) / 2.0,
                ROW_WIDTH - 92.0,
                20.0,
            ));
        }
        if let Some(shortcut) = self.ivars().shortcut.borrow().as_ref() {
            if let Some(key) = &entry.shortcut {
                shortcut.setStringValue(&NSString::from_str(&shortcut_title(key)));
                shortcut.setHidden(false);
            } else {
                shortcut.setStringValue(&NSString::new());
                shortcut.setHidden(true);
            }
            shortcut.setFrame(label_frame(
                ROW_WIDTH - 78.0,
                (row_height - 18.0) / 2.0,
                68.0,
                18.0,
            ));
        }

        self.ivars().highlighted.set(highlighted);
        self.apply_state(false);
    }

    fn configure_image(&self, entry: &RowDisplay) {
        let Some(image) = self.ivars().image.borrow().clone() else {
            return;
        };
        if entry.kind != EntryKind::Image {
            image.setImage(None);
            image.setHidden(true);
            return;
        }
        let thumbnail = entry.thumbnail_path.as_deref().and_then(|path| {
            NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path))
        });
        if let Some(thumbnail) = thumbnail {
            let size = thumbnail.size();
            let aspect = if size.width > 0.0 && size.height > 0.0 {
                size.width / size.height
            } else {
                1.0
            };
            let height = 40.0;
            let width = (height * aspect).min(160.0);
            image.setFrame(rect(10.0, 5.0, width, height));
            image.setImage(Some(&thumbnail));
            image.setContentTintColor(None);
            image.setHidden(false);
            return;
        }
        image.setFrame(rect(10.0, 9.0, 32.0, 32.0));
        image.setImage(
            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("photo"),
                Some(&NSString::from_str("图片")),
            )
            .as_deref(),
        );
        image.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        image.setHidden(false);
    }

    pub fn set_highlighted(&self, highlighted: bool) {
        if self.ivars().highlighted.get() == highlighted {
            return;
        }
        self.ivars().highlighted.set(highlighted);
        self.apply_state(true);
    }

    fn apply_state(&self, animate: bool) {
        let highlighted = self.ivars().highlighted.get();
        let background = if highlighted {
            NSColor::controlAccentColor().colorWithAlphaComponent(0.8)
        } else {
            NSColor::clearColor()
        };
        let text_color: Retained<NSColor> = if highlighted {
            NSColor::whiteColor()
        } else {
            NSColor::labelColor()
        };
        let shortcut_color: Retained<NSColor> = if highlighted {
            NSColor::whiteColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        if let Some(title) = self.ivars().title.borrow().as_ref() {
            title.setTextColor(Some(&text_color));
        }
        if let Some(shortcut) = self.ivars().shortcut.borrow().as_ref() {
            shortcut.setTextColor(Some(&shortcut_color));
        }
        let Some(layer) = self.layer() else {
            return;
        };
        animate_changes(animate, 0.10, || {
            layer.setBackgroundColor(Some(&background.CGColor()));
        });
    }
}

fn shortcut_title(key: &str) -> String {
    let modifiers = app::current_modifier_bits();
    let prefix = if modifiers & app::MOD_OPTION != 0 {
        if modifiers & app::MOD_SHIFT != 0 {
            "⌥⇧"
        } else {
            "⌥"
        }
    } else {
        "⌘"
    };
    format!("{prefix}{}", key.to_uppercase())
}

pub fn row_height_for(kind: EntryKind) -> f64 {
    if kind == EntryKind::Image {
        IMAGE_ROW_HEIGHT
    } else {
        TEXT_ROW_HEIGHT
    }
}

define_class!(
    #[unsafe(super(NSTableView, NSView, NSResponder, NSObject))]
    #[ivars = ()]
    struct HistoryTableView;

    impl HistoryTableView {
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {
            DispatchQueue::main().exec_async(app::show_context_menu);
        }
    }

    unsafe impl NSObjectProtocol for HistoryTableView {}
);

impl HistoryTableView {
    fn create(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSTableView> {
        let this = Self::alloc(mtm).set_ivars(());
        let table: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        unsafe { Retained::cast_unchecked(table) }
    }
}

pub fn install_outside_monitor() -> Option<Retained<AnyObject>> {
    let block = RcBlock::new(|_event: NonNull<NSEvent>| {
        app::handle_outside_mouse_down();
    });
    NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
        NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown,
        &block,
    )
}

pub fn install_event_monitor() -> Option<Retained<AnyObject>> {
    let block = RcBlock::new(|event: NonNull<NSEvent>| {
        let event = unsafe { event.as_ref() };
        if event.r#type() == NSEventType::MouseMoved {
            app::handle_mouse_moved(event);
            return event as *const NSEvent as *mut NSEvent;
        }
        if event.r#type() == NSEventType::FlagsChanged {
            app::handle_flags_changed(event);
            return event as *const NSEvent as *mut NSEvent;
        }
        if app::handle_key_event(event) {
            std::ptr::null_mut()
        } else {
            event as *const NSEvent as *mut NSEvent
        }
    });
    unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::KeyDown | NSEventMask::FlagsChanged | NSEventMask::MouseMoved,
            &block,
        )
    }
}

pub struct MainWindow {
    pub panel: Retained<NSPanel>,
    pub table: Retained<NSTableView>,
    detail: DetailPane,
    status_hint_box: Retained<NSView>,
    status_hint: Retained<NSTextField>,
    recording: Cell<bool>,
    scroll: Retained<NSScrollView>,
    host: Retained<NSView>,
    list_root: Retained<NSView>,
    backdrop: Retained<NSView>,
    divider: Retained<NSView>,
    preview_left: Cell<bool>,
    anchor_x: Cell<f64>,
    animation_generation: Rc<Cell<u64>>,
}

struct ViewFrames {
    host: NSRect,
    backdrop: NSRect,
    list: NSRect,
    detail: NSRect,
    divider: NSRect,
}

impl MainWindow {
    pub fn new(mtm: MainThreadMarker, delegate: &AppDelegate) -> Self {
        let initial_height = WINDOW_HEIGHT;
        let panel = floating_panel(mtm, rect(0.0, 0.0, HISTORY_WIDTH, initial_height));
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setTitle(&NSString::from_str("Pasteboard"));
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(false);
        panel.setHidesOnDeactivate(false);
        panel.setHasShadow(true);
        panel.setLevel(NSStatusWindowLevel);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setMovableByWindowBackground(true);
        panel.setAcceptsMouseMovedEvents(true);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setDelegate(Some(ProtocolObject::from_ref(delegate)));

        let list_root = content_view(mtm, rect(0.0, 0.0, HISTORY_WIDTH, initial_height));
        list_root.setWantsLayer(true);
        if let Some(layer) = list_root.layer() {
            layer.setBackgroundColor(Some(&NSColor::clearColor().CGColor()));
        }

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            list_scroll_frame(initial_height),
        );
        scroll.setDrawsBackground(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(false);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setAutomaticallyAdjustsContentInsets(false);
        scroll.setContentInsets(list_content_insets());

        let table = HistoryTableView::create(
            mtm,
            rect(0.0, 0.0, ROW_WIDTH, WINDOW_HEIGHT - LIST_PADDING * 2.0),
        );
        table.setBackgroundColor(&NSColor::clearColor());
        table.setHeaderView(None);
        table.setStyle(NSTableViewStyle::Plain);
        table.setRowHeight(TEXT_ROW_HEIGHT);
        table.setIntercellSpacing(NSSize::new(0.0, 0.0));
        table.setSelectionHighlightStyle(NSTableViewSelectionHighlightStyle::None);
        table.setAllowsEmptySelection(true);
        table.setUsesAutomaticRowHeights(false);
        table.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(mtm),
            &NSString::from_str("history"),
        );
        column.setWidth(ROW_WIDTH);
        column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        table.addTableColumn(&column);
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(delegate)));
            table.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        }
        scroll.setDocumentView(Some(&table));
        list_root.addSubview(&scroll);

        let status_hint_box = NSView::initWithFrame(
            NSView::alloc(mtm),
            rect(
                (HISTORY_WIDTH - 300.0) / 2.0,
                LIST_PADDING + 6.0,
                300.0,
                28.0,
            ),
        );
        status_hint_box.setWantsLayer(true);
        if let Some(layer) = status_hint_box.layer() {
            layer.setCornerRadius(14.0);
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(true);
            layer.setBorderWidth(1.0);
        }
        let status_hint = make_label(mtm, "", 11.0, FontWeight::Medium, &NSColor::labelColor());
        status_hint.setAlignment(NSTextAlignment::Center);
        status_hint.setFrame(label_frame(10.0, 5.0, 280.0, 18.0));
        status_hint_box.addSubview(&status_hint);
        status_hint_box.setHidden(true);
        list_root.addSubview(&status_hint_box);

        let detail = DetailPane::new(mtm, delegate);
        detail.root.setHidden(true);
        let host = content_view(mtm, rect(0.0, 0.0, HISTORY_WIDTH, initial_height));
        host.setWantsLayer(true);
        if let Some(layer) = host.layer() {
            layer.setBackgroundColor(Some(&NSColor::clearColor().CGColor()));
        }
        let divider = NSView::initWithFrame(
            NSView::alloc(mtm),
            rect(HISTORY_WIDTH, 0.0, 1.0, initial_height),
        );
        divider.setWantsLayer(true);
        if let Some(layer) = divider.layer() {
            layer.setBackgroundColor(Some(
                &NSColor::separatorColor()
                    .colorWithAlphaComponent(0.65)
                    .CGColor(),
            ));
        }
        divider.setHidden(true);
        host.addSubview(&list_root);
        host.addSubview(&detail.root);
        host.addSubview(&divider);
        let backdrop = make_menu_backdrop(
            mtm,
            rect(0.0, 0.0, HISTORY_WIDTH, initial_height),
            PANEL_RADIUS,
            &host,
        );
        panel.setContentView(Some(&backdrop));

        Self {
            panel,
            table,
            detail,
            status_hint_box,
            status_hint,
            recording: Cell::new(false),
            scroll,
            host,
            list_root,
            backdrop,
            divider,
            preview_left: Cell::new(false),
            anchor_x: Cell::new(0.0),
            animation_generation: Rc::new(Cell::new(0)),
        }
    }

    pub fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }

    pub fn update(&self) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let views = UpdateViews {
            table: self.table.clone(),
        };
        let views = MainThreadBound::new(views, mtm);
        DispatchQueue::main().exec_async(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let views = views.into_inner(mtm);
            let Some(state) = app::window_state() else {
                return;
            };
            apply_update(&views, state);
        });
    }

    pub fn show(&self, mtm: MainThreadMarker, status_frame: Option<NSRect>) {
        self.animation_generation
            .set(self.animation_generation.get().wrapping_add(1));
        self.detail.root.setHidden(true);
        self.detail.root.setAlphaValue(0.0);
        self.divider.setHidden(true);
        self.divider.setAlphaValue(0.0);
        self.detail.clear();
        self.preview_left.set(false);
        self.layout_views(HISTORY_WIDTH, self.panel.frame().size.height);
        let mouse = NSEvent::mouseLocation();
        let target = status_frame
            .map(|frame| NSPoint::new(frame.origin.x + frame.size.width / 2.0, frame.origin.y))
            .unwrap_or(mouse);
        self.anchor_x.set(target.x);
        let size = NSSize::new(HISTORY_WIDTH, WINDOW_HEIGHT);
        let screen = NSScreen::screens(mtm)
            .iter()
            .find(|screen| NSPointInRect(target, screen.frame()))
            .or_else(|| NSScreen::mainScreen(mtm));
        if let Some(screen) = screen {
            let origin = popup_origin(target, size, screen.visibleFrame());
            self.panel
                .setFrame_display(rect(origin.x, origin.y, size.width, size.height), false);
        }

        self.panel.setAlphaValue(1.0);
        self.panel.orderFrontRegardless();
        self.panel.makeKeyWindow();
        self.panel.makeFirstResponder(Some(&self.table));
    }

    pub fn hide(&self) {
        self.animation_generation
            .set(self.animation_generation.get().wrapping_add(1));
        self.panel.orderOut(None);
        self.detail.root.setHidden(true);
        self.detail.root.setAlphaValue(0.0);
        self.divider.setHidden(true);
        self.divider.setAlphaValue(0.0);
        self.detail.clear();
        self.preview_left.set(false);
        self.layout_views(HISTORY_WIDTH, self.panel.frame().size.height);
    }

    pub fn set_detail(&self, entry: Option<&Entry>, storage: &Storage) {
        self.detail.set_content(entry, storage);
    }

    pub fn set_detail_preview(&self, bytes: &[u8]) {
        self.detail.set_preview_bytes(bytes);
    }

    pub fn detail_preview_pixel_size(&self) -> i32 {
        let size = self.detail.preview_image.frame().size;
        let points = size.width.max(size.height);
        ((points * self.panel.backingScaleFactor()).ceil() as i32).clamp(256, 1600)
    }

    pub fn set_preview_visible(&self, visible: bool) {
        if visible == !self.detail.root.isHidden() {
            return;
        }
        let generation = self.animation_generation.get().wrapping_add(1);
        self.animation_generation.set(generation);
        let old_frame = self.panel.frame();
        let list_screen_x = old_frame.origin.x + self.list_root.frame().origin.x;
        let height = old_frame.size.height;
        let screen = self
            .panel
            .screen()
            .or_else(|| MainThreadMarker::new().and_then(NSScreen::mainScreen));
        let visible_frame = screen.map(|screen| screen.visibleFrame());
        let preview_left = visible
            && visible_frame.is_some_and(|frame| {
                old_frame.origin.x + HISTORY_WIDTH + DETAIL_WIDTH
                    > frame.origin.x + frame.size.width
                    && list_screen_x - DETAIL_WIDTH >= frame.origin.x
            });
        self.preview_left.set(preview_left);
        let width = if visible {
            HISTORY_WIDTH + DETAIL_WIDTH
        } else {
            HISTORY_WIDTH
        };
        let size = NSSize::new(width, height);
        let origin = visible_frame.map_or_else(
            || {
                NSPoint::new(
                    old_frame.origin.x + (old_frame.size.width - width) / 2.0,
                    old_frame.origin.y,
                )
            },
            |frame| {
                clamp_origin(
                    NSPoint::new(self.anchor_x.get() - width / 2.0, old_frame.origin.y),
                    size,
                    frame,
                )
            },
        );
        let frame = rect(origin.x, origin.y, width, height);
        if visible {
            self.detail.root.setHidden(false);
            self.detail.root.setAlphaValue(0.0);
            self.divider.setHidden(false);
            self.divider.setAlphaValue(0.0);
        }
        if !motion_enabled() {
            self.panel.setFrame_display(frame, false);
            self.layout_views(width, height);
            self.detail.root.setAlphaValue(1.0);
            self.detail.root.setHidden(!visible);
            self.divider.setAlphaValue(1.0);
            self.divider.setHidden(!visible);
            if !visible {
                self.detail.clear();
            }
            return;
        }

        NSAnimationContext::beginGrouping();
        let context = NSAnimationContext::currentContext();
        context.setDuration(0.28);
        context.setAllowsImplicitAnimation(true);
        context.setTimingFunction(Some(&timing_function(unsafe {
            kCAMediaTimingFunctionEaseOut
        })));
        self.panel.animator().setFrame_display(frame, true);
        self.layout_views_animated(width, height);
        self.detail
            .root
            .animator()
            .setAlphaValue(if visible { 1.0 } else { 0.0 });
        self.divider
            .animator()
            .setAlphaValue(if visible { 1.0 } else { 0.0 });
        let detail_root = self.detail.root.clone();
        let divider = self.divider.clone();
        let animation_generation = self.animation_generation.clone();
        let completion = RcBlock::new(move || {
            if !visible && animation_generation.get() == generation {
                detail_root.setHidden(true);
                divider.setHidden(true);
            }
        });
        context.setCompletionHandler(Some(&completion));
        NSAnimationContext::endGrouping();
        if !visible {
            self.detail.clear();
        }
    }

    fn layout_views(&self, width: f64, height: f64) {
        let frames = self.view_frames(width, height);
        self.host.setFrame(frames.host);
        self.backdrop.setFrame(frames.backdrop);
        self.list_root.setFrame(frames.list);
        self.detail.root.setFrame(frames.detail);
        self.divider.setFrame(frames.divider);
        self.scroll.setFrame(list_scroll_frame(height));
    }

    fn layout_views_animated(&self, width: f64, height: f64) {
        let frames = self.view_frames(width, height);
        self.host.animator().setFrame(frames.host);
        self.backdrop.animator().setFrame(frames.backdrop);
        self.list_root.animator().setFrame(frames.list);
        self.detail.root.animator().setFrame(frames.detail);
        self.divider.animator().setFrame(frames.divider);
        self.scroll.animator().setFrame(list_scroll_frame(height));
    }

    fn view_frames(&self, width: f64, height: f64) -> ViewFrames {
        let preview_visible = width > HISTORY_WIDTH;
        let list_x = if preview_visible && self.preview_left.get() {
            DETAIL_WIDTH
        } else {
            0.0
        };
        let detail_x = if preview_visible && self.preview_left.get() {
            0.0
        } else {
            HISTORY_WIDTH
        };
        let divider_x = if preview_visible && self.preview_left.get() {
            DETAIL_WIDTH
        } else {
            HISTORY_WIDTH
        };
        ViewFrames {
            host: rect(0.0, 0.0, width, height),
            backdrop: rect(0.0, 0.0, width, height),
            list: rect(list_x, 0.0, HISTORY_WIDTH, height),
            detail: rect(detail_x, 0.0, DETAIL_WIDTH, height),
            divider: rect(divider_x, 0.0, 1.0, height),
        }
    }

    pub fn update_modifier_flags(&self, _modifiers: u8) {
        self.table.reloadData();
    }

    pub fn set_recording_paused(&self, _paused: bool) {}

    pub fn set_recording_shortcut(&self, recording: bool) {
        self.recording.set(recording);
        self.update_status_hint();
    }

    fn update_status_hint(&self) {
        if !self.recording.get() {
            self.status_hint_box.setHidden(true);
            return;
        }
        self.status_hint
            .setStringValue(&NSString::from_str(RECORDING_TEXT));
        self.status_hint.setTextColor(Some(&NSColor::labelColor()));
        if let Some(layer) = self.status_hint_box.layer() {
            layer.setBackgroundColor(Some(
                &NSColor::controlAccentColor()
                    .colorWithAlphaComponent(0.16)
                    .CGColor(),
            ));
            layer.setBorderColor(Some(
                &NSColor::controlAccentColor()
                    .colorWithAlphaComponent(0.42)
                    .CGColor(),
            ));
        }
        self.status_hint_box.setHidden(false);
    }
}

struct UpdateViews {
    table: Retained<NSTableView>,
}

fn apply_update(views: &UpdateViews, state: WindowState) {
    views.table.reloadData();
    if let Some(row) = state.selected {
        views
            .table
            .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row), false);
        views.table.scrollRowToVisible(row as isize);
    } else {
        unsafe { views.table.deselectAll(None) };
    }
}

fn list_content_insets() -> NSEdgeInsets {
    NSEdgeInsets {
        top: LIST_PADDING,
        left: LIST_PADDING,
        bottom: LIST_PADDING,
        right: LIST_PADDING,
    }
}

fn list_scroll_frame(height: f64) -> NSRect {
    rect(0.0, 0.0, HISTORY_WIDTH, height)
}

struct DetailPane {
    root: Retained<NSView>,
    preview_scroll: Retained<NSScrollView>,
    preview_text: Retained<NSTextView>,
    preview_image: Retained<NSImageView>,
    pin_button: Retained<NSButton>,
    copy_button: Retained<NSButton>,
    delete_button: Retained<NSButton>,
    separator: Retained<NSView>,
    app_label: Retained<NSTextField>,
    app_icon: Retained<NSImageView>,
    app_value: Retained<NSTextField>,
    size_label: Retained<NSTextField>,
    file_size_label: Retained<NSTextField>,
    first_label: Retained<NSTextField>,
    last_label: Retained<NSTextField>,
    count_label: Retained<NSTextField>,
}

impl DetailPane {
    fn new(mtm: MainThreadMarker, delegate: &AppDelegate) -> Self {
        let root = content_view(mtm, rect(0.0, 0.0, DETAIL_WIDTH, WINDOW_HEIGHT));
        root.setWantsLayer(true);
        if let Some(layer) = root.layer() {
            layer.setBackgroundColor(Some(&NSColor::clearColor().CGColor()));
        }

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            rect(
                DETAIL_PADDING,
                PREVIEW_TOP,
                DETAIL_WIDTH - DETAIL_PADDING * 2.0,
                600.0,
            ),
        );
        scroll.setDrawsBackground(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);

        let text = NSTextView::initWithFrame(
            NSTextView::alloc(mtm),
            rect(0.0, 0.0, DETAIL_WIDTH - DETAIL_PADDING * 2.0, 600.0),
        );
        text.setEditable(false);
        text.setSelectable(true);
        text.setDrawsBackground(false);
        text.setFont(Some(&system_font(13.0, FontWeight::Regular)));
        text.setTextColor(Some(&NSColor::labelColor()));
        text.setTextContainerInset(NSSize::new(2.0, 1.0));
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        scroll.setDocumentView(Some(&text));
        root.addSubview(&scroll);

        let image = NSImageView::initWithFrame(
            NSImageView::alloc(mtm),
            rect(
                DETAIL_PADDING,
                PREVIEW_TOP,
                DETAIL_WIDTH - DETAIL_PADDING * 2.0,
                600.0,
            ),
        );
        image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        image.setWantsLayer(true);
        if let Some(layer) = image.layer() {
            layer.setCornerRadius(5.0);
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(true);
        }
        image.setHidden(true);
        root.addSubview(&image);

        let separator = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        separator.setWantsLayer(true);
        if let Some(layer) = separator.layer() {
            layer.setBackgroundColor(Some(
                &NSColor::labelColor()
                    .colorWithAlphaComponent(0.08)
                    .CGColor(),
            ));
        }
        separator.setHidden(true);
        root.addSubview(&separator);

        let field = |value: &str| -> Retained<NSTextField> {
            make_label(
                mtm,
                value,
                11.5,
                FontWeight::Regular,
                &NSColor::labelColor(),
            )
        };
        let app_label = field("应用:");
        app_label.setHidden(true);
        root.addSubview(&app_label);
        let app_icon =
            NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(0.0, 0.0, 13.0, 13.0));
        app_icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        app_icon.setHidden(true);
        root.addSubview(&app_icon);
        let app_value = field("");
        app_value.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        app_value.setHidden(true);
        root.addSubview(&app_value);
        let size_label = field("");
        size_label.setHidden(true);
        root.addSubview(&size_label);
        let file_size_label = field("");
        file_size_label.setHidden(true);
        root.addSubview(&file_size_label);
        let first_label = field("");
        first_label.setHidden(true);
        root.addSubview(&first_label);
        let last_label = field("");
        last_label.setHidden(true);
        root.addSubview(&last_label);
        let count_label = field("");
        count_label.setHidden(true);
        root.addSubview(&count_label);

        let pin_button = make_action_button(mtm, "pin", "置顶（⌥P）", sel!(pinSelected:), delegate);
        let copy_button =
            make_action_button(mtm, "doc.on.doc", "复制", sel!(copySelected:), delegate);
        let delete_button =
            make_action_button(mtm, "trash", "删除（⌥⌫）", sel!(deleteSelected:), delegate);
        let total_actions = ACTION_SIZE * 3.0 + ACTION_SPACING * 2.0;
        let action_x = DETAIL_WIDTH - ACTION_RIGHT_PADDING - total_actions;
        pin_button.setFrame(rect(action_x, ACTION_TOP, ACTION_SIZE, ACTION_SIZE));
        copy_button.setFrame(rect(
            action_x + ACTION_SIZE + ACTION_SPACING,
            ACTION_TOP,
            ACTION_SIZE,
            ACTION_SIZE,
        ));
        delete_button.setFrame(rect(
            action_x + (ACTION_SIZE + ACTION_SPACING) * 2.0,
            ACTION_TOP,
            ACTION_SIZE,
            ACTION_SIZE,
        ));
        root.addSubview(&pin_button);
        root.addSubview(&copy_button);
        root.addSubview(&delete_button);

        let detail = Self {
            root,
            preview_scroll: scroll,
            preview_text: text,
            preview_image: image,
            pin_button,
            copy_button,
            delete_button,
            separator,
            app_label,
            app_icon,
            app_value,
            size_label,
            file_size_label,
            first_label,
            last_label,
            count_label,
        };
        detail.clear();
        detail
    }

    fn set_content(&self, entry: Option<&Entry>, storage: &Storage) {
        let Some(entry) = entry else {
            self.clear();
            return;
        };
        self.pin_button.setHidden(false);
        self.copy_button.setHidden(false);
        self.delete_button.setHidden(false);
        let thumbnail = entry.thumbnail.as_ref().and_then(|name| {
            storage.object_path(name).ok().and_then(|path| {
                NSImage::initWithContentsOfFile(
                    NSImage::alloc(),
                    &NSString::from_str(&path.to_string_lossy()),
                )
            })
        });
        if let Some(thumbnail) = thumbnail {
            self.preview_image.setImage(Some(&thumbnail));
            self.preview_image.setContentTintColor(None);
            self.preview_image.setHidden(false);
            self.preview_scroll.setHidden(true);
            self.preview_text.setString(&NSString::new());
        } else if entry.kind == EntryKind::Image {
            self.preview_image.setImage(
                NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &NSString::from_str("photo"),
                    Some(&NSString::from_str("图片")),
                )
                .as_deref(),
            );
            self.preview_image
                .setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            self.preview_image.setHidden(false);
            self.preview_scroll.setHidden(true);
            self.preview_text.setString(&NSString::new());
        } else {
            self.preview_image.setImage(None);
            self.preview_image.setHidden(true);
            self.preview_scroll.setHidden(false);
            self.preview_text
                .setString(&NSString::from_str(&preview_text(entry, storage)));
        }

        self.separator.setHidden(false);
        self.app_label.setHidden(false);
        self.app_value.setStringValue(&NSString::from_str(
            entry.source_name.as_deref().unwrap_or("未知应用"),
        ));
        self.app_value.setHidden(false);
        let icon = source_app_icon(entry);
        self.app_icon.setImage(icon.as_deref());
        self.app_icon.setHidden(icon.is_none());
        let show_size = entry.image_width.is_some() && entry.image_height.is_some();
        let show_file_size = matches!(entry.kind, EntryKind::Image | EntryKind::File);
        if let (Some(width), Some(height)) = (entry.image_width, entry.image_height) {
            self.size_label
                .setStringValue(&NSString::from_str(&format!("尺寸: {width}×{height}")));
        }
        self.size_label.setHidden(!show_size);
        if show_file_size {
            self.file_size_label
                .setStringValue(&NSString::from_str(&format!(
                    "文件大小: {}",
                    format_bytes(entry.size)
                )));
        }
        self.file_size_label.setHidden(!show_file_size);
        self.first_label
            .setStringValue(&NSString::from_str(&format!(
                "首次复制时间: {}",
                format_datetime(entry.first_copy_time())
            )));
        self.last_label.setStringValue(&NSString::from_str(&format!(
            "上次复制时间: {}",
            format_datetime(entry.created_at)
        )));
        self.count_label
            .setStringValue(&NSString::from_str(&format!(
                "复制次数: {}",
                entry.times_copied()
            )));
        self.first_label.setHidden(false);
        self.last_label.setHidden(false);
        self.count_label.setHidden(false);
        self.update_pin_button(entry.pinned);
        self.layout(show_size, show_file_size, icon.is_some());
    }

    fn set_preview_bytes(&self, bytes: &[u8]) {
        let data = NSData::with_bytes(bytes);
        let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
            return;
        };
        self.preview_image.setImage(Some(&image));
        self.preview_image.setContentTintColor(None);
        self.preview_image.setHidden(false);
        self.preview_scroll.setHidden(true);
    }

    fn layout(&self, show_size: bool, show_file_size: bool, has_app_icon: bool) {
        let height = self.root.bounds().size.height;
        let preview_width = DETAIL_WIDTH - DETAIL_PADDING * 2.0;
        let row_count = 4 + usize::from(show_size) + usize::from(show_file_size);
        let meta_top = height - META_BOTTOM_PADDING - row_count as f64 * META_ROW_HEIGHT;
        let separator_y = meta_top - 10.0;
        let preview_bottom = separator_y - 10.0;
        let preview_height = (preview_bottom - PREVIEW_TOP).max(40.0);
        let preview = rect(DETAIL_PADDING, PREVIEW_TOP, preview_width, preview_height);
        self.preview_scroll.setFrame(preview);
        self.preview_image.setFrame(preview);
        self.preview_text
            .setFrameSize(NSSize::new(preview_width, preview_height));
        self.separator
            .setFrame(rect(DETAIL_PADDING, separator_y, preview_width, 1.0));
        let mut y = meta_top;
        self.app_label
            .setFrame(label_frame(DETAIL_PADDING, y, 32.0, 16.0));
        if has_app_icon {
            self.app_icon
                .setFrame(rect(DETAIL_PADDING + 34.0, y + 1.0, 13.0, 13.0));
        }
        let value_x = if has_app_icon {
            DETAIL_PADDING + 51.0
        } else {
            DETAIL_PADDING + 34.0
        };
        self.app_value.setFrame(label_frame(
            value_x,
            y,
            DETAIL_WIDTH - DETAIL_PADDING - value_x,
            16.0,
        ));
        y += META_ROW_HEIGHT;
        if show_size {
            self.size_label
                .setFrame(label_frame(DETAIL_PADDING, y, preview_width, 16.0));
            y += META_ROW_HEIGHT;
        } else {
            self.size_label.setFrame(NSRect::ZERO);
        }
        if show_file_size {
            self.file_size_label
                .setFrame(label_frame(DETAIL_PADDING, y, preview_width, 16.0));
            y += META_ROW_HEIGHT;
        } else {
            self.file_size_label.setFrame(NSRect::ZERO);
        }
        self.first_label
            .setFrame(label_frame(DETAIL_PADDING, y, preview_width, 16.0));
        y += META_ROW_HEIGHT;
        self.last_label
            .setFrame(label_frame(DETAIL_PADDING, y, preview_width, 16.0));
        y += META_ROW_HEIGHT;
        self.count_label
            .setFrame(label_frame(DETAIL_PADDING, y, preview_width, 16.0));
    }

    fn update_pin_button(&self, pinned: bool) {
        let symbol = if pinned { "pin.fill" } else { "pin" };
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(symbol),
            Some(&NSString::from_str(if pinned {
                "取消置顶"
            } else {
                "置顶"
            })),
        ) {
            self.pin_button.setImage(Some(&image));
        }
        let color = if pinned {
            NSColor::controlAccentColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        self.pin_button.setContentTintColor(Some(&color));
    }

    fn clear(&self) {
        self.preview_scroll.setHidden(true);
        self.preview_text.setString(&NSString::new());
        self.preview_image.setImage(None);
        self.preview_image.setHidden(true);
        self.pin_button.setHidden(true);
        self.copy_button.setHidden(true);
        self.delete_button.setHidden(true);
        self.separator.setHidden(true);
        self.app_label.setHidden(true);
        self.app_icon.setImage(None);
        self.app_icon.setHidden(true);
        self.app_value.setHidden(true);
        self.size_label.setHidden(true);
        self.file_size_label.setHidden(true);
        self.first_label.setHidden(true);
        self.last_label.setHidden(true);
        self.count_label.setHidden(true);
    }
}

fn make_action_button(
    mtm: MainThreadMarker,
    symbol: &str,
    description: &str,
    action: Sel,
    delegate: &AppDelegate,
) -> Retained<NSButton> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(symbol),
        Some(&NSString::from_str(description)),
    )
    .expect("系统操作图标不可用");
    let button = unsafe {
        NSButton::buttonWithImage_target_action(&image, Some(delegate.as_ref()), Some(action), mtm)
    };
    button.setBordered(false);
    button.setImagePosition(NSCellImagePosition::ImageOnly);
    button.setImageScaling(NSImageScaling::ScaleProportionallyDown);
    button.setContentTintColor(Some(
        &NSColor::secondaryLabelColor().colorWithAlphaComponent(0.85),
    ));
    button.setRefusesFirstResponder(true);
    button.setToolTip(Some(&NSString::from_str(description)));
    button
}

fn source_app_icon(entry: &Entry) -> Option<Retained<NSImage>> {
    let bundle = entry.source_bundle.as_deref()?;
    let workspace = NSWorkspace::sharedWorkspace();
    let url = workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle))?;
    let path = url.path()?;
    Some(workspace.iconForFile(&path))
}

fn format_datetime(timestamp_ms: u64) -> String {
    let seconds = (timestamp_ms / 1000) as libc::time_t;
    let mut time: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&seconds, &mut time).is_null() };
    if !ok {
        return String::new();
    }
    format!(
        "{}年{}月{}日 {:02}:{:02}",
        time.tm_year + 1900,
        time.tm_mon + 1,
        time.tm_mday,
        time.tm_hour,
        time.tm_min
    )
}

fn make_menu_backdrop(
    mtm: MainThreadMarker,
    frame: NSRect,
    radius: f64,
    content: &NSView,
) -> Retained<NSView> {
    let reduce_transparency =
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency();
    if !reduce_transparency {
        let effect = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
        effect.setMaterial(NSVisualEffectMaterial::Menu);
        effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        effect.setState(NSVisualEffectState::Active);
        effect.setWantsLayer(true);
        if let Some(layer) = effect.layer() {
            layer.setCornerRadius(radius);
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(true);
            layer.setBorderWidth(0.5);
            layer.setBorderColor(Some(
                &NSColor::separatorColor()
                    .colorWithAlphaComponent(0.25)
                    .CGColor(),
            ));
        }
        content.setFrame(rect(0.0, 0.0, frame.size.width, frame.size.height));
        content.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        effect.addSubview(content);
        return unsafe { Retained::cast_unchecked::<NSView>(effect) };
    }
    let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setCornerRadius(radius);
        layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
        layer.setMasksToBounds(true);
        layer.setBackgroundColor(Some(&NSColor::windowBackgroundColor().CGColor()));
        layer.setBorderWidth(1.0);
        layer.setBorderColor(Some(
            &NSColor::separatorColor()
                .colorWithAlphaComponent(0.45)
                .CGColor(),
        ));
    }
    content.setFrame(rect(0.0, 0.0, frame.size.width, frame.size.height));
    content.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    view.addSubview(content);
    view
}

fn animate_changes(animate: bool, duration: f64, changes: impl FnOnce()) {
    let enabled = animate && motion_enabled();
    NSAnimationContext::beginGrouping();
    let context = NSAnimationContext::currentContext();
    context.setDuration(if enabled { duration } else { 0.0 });
    context.setAllowsImplicitAnimation(enabled);
    if enabled {
        context.setTimingFunction(Some(&timing_function(unsafe {
            kCAMediaTimingFunctionEaseOut
        })));
    }
    changes();
    NSAnimationContext::endGrouping();
}

fn timing_function(name: &NSString) -> Retained<CAMediaTimingFunction> {
    CAMediaTimingFunction::functionWithName(name)
}

fn motion_enabled() -> bool {
    !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[derive(Clone, Copy)]
enum FontWeight {
    Regular,
    Medium,
}

fn system_font(size: f64, weight: FontWeight) -> Retained<NSFont> {
    let weight = match weight {
        FontWeight::Regular => unsafe { NSFontWeightRegular },
        FontWeight::Medium => unsafe { NSFontWeightMedium },
    };
    NSFont::systemFontOfSize_weight(size, weight)
}

fn make_label(
    mtm: MainThreadMarker,
    value: &str,
    size: f64,
    weight: FontWeight,
    color: &NSColor,
) -> Retained<NSTextField> {
    let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), NSRect::ZERO);
    field.setStringValue(&NSString::from_str(value));
    field.setBezeled(false);
    field.setDrawsBackground(false);
    field.setEditable(false);
    field.setSelectable(false);
    field.setFont(Some(&system_font(size, weight)));
    field.setTextColor(Some(color));
    field.setFocusRingType(NSFocusRingType::None);
    field
}

fn preview_text(entry: &Entry, storage: &Storage) -> String {
    for item in &entry.items {
        for representation in &item.representations {
            if matches!(
                representation.type_name.as_str(),
                "public.utf8-plain-text" | "public.file-url" | "public.url"
            ) && let Ok(bytes) = storage.read_prefix(&representation.object, PREVIEW_TEXT_BYTES)
            {
                return String::from_utf8_lossy(&bytes).into_owned();
            }
        }
    }
    entry.title.clone()
}

fn popup_origin(anchor: NSPoint, size: NSSize, visible: NSRect) -> NSPoint {
    clamp_origin(
        NSPoint::new(anchor.x - size.width / 2.0, anchor.y - size.height),
        size,
        visible,
    )
}

fn clamp_origin(origin: NSPoint, size: NSSize, visible: NSRect) -> NSPoint {
    let min_x = visible.origin.x;
    let max_x = (visible.origin.x + visible.size.width - size.width).max(min_x);
    let min_y = visible.origin.y;
    let max_y = (visible.origin.y + visible.size.height - size.height).max(min_y);
    NSPoint::new(origin.x.clamp(min_x, max_x), origin.y.clamp(min_y, max_y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> NSRect {
        rect(0.0, 0.0, 1512.0, 982.0)
    }

    #[test]
    fn popup_is_centered_below_its_anchor_and_clamped() {
        let size = NSSize::new(HISTORY_WIDTH, 300.0);
        assert_eq!(
            popup_origin(NSPoint::new(756.0, 900.0), size, screen()),
            NSPoint::new(531.0, 600.0)
        );
        assert_eq!(
            popup_origin(NSPoint::new(1490.0, 900.0), size, screen()),
            NSPoint::new(1062.0, 600.0)
        );
        let expanded = NSSize::new(HISTORY_WIDTH + DETAIL_WIDTH, 300.0);
        assert_eq!(
            popup_origin(NSPoint::new(756.0, 900.0), expanded, screen()),
            NSPoint::new(331.0, 600.0)
        );
    }

    #[test]
    fn popup_height_stays_fixed_and_list_padding_is_equal() {
        assert_eq!(WINDOW_HEIGHT, 800.0);
        let frame = list_scroll_frame(WINDOW_HEIGHT);
        assert_eq!(frame, rect(0.0, 0.0, HISTORY_WIDTH, WINDOW_HEIGHT));
        let insets = list_content_insets();
        assert_eq!(insets.top, LIST_PADDING);
        assert_eq!(insets.left, LIST_PADDING);
        assert_eq!(insets.bottom, LIST_PADDING);
        assert_eq!(insets.right, LIST_PADDING);
    }
}
