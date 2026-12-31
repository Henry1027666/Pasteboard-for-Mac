use crate::clipboard::Clipboard;
use crate::history::History;
use crate::hotkey::{CMD_KEY, CONTROL_KEY, Hotkey, OPTION_KEY, SHIFT_KEY, display_shortcut};
use crate::imaging::make_detail_preview;
use crate::model::{EntryKind, PrepareResult, now_millis};
use crate::storage::Storage;
use crate::ui::{MainWindow, RowDisplay, RowView, install_event_monitor, install_outside_monitor};
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CGFloat, kCFBooleanTrue};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventTapLocation};
use objc2_foundation::*;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const DEFAULT_KEY_CODE: u32 = 9;
const DEFAULT_MODIFIERS: u32 = CMD_KEY | SHIFT_KEY;
const PREVIEW_DELAY: Duration = Duration::from_millis(1500);

pub const MOD_COMMAND: u8 = 1;
pub const MOD_OPTION: u8 = 2;
pub const MOD_SHIFT: u8 = 4;
pub const MOD_CONTROL: u8 = 8;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static ROW_HEIGHTS: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
    static ROW_VIEWS: RefCell<Vec<RowDisplay>> = const { RefCell::new(Vec::new()) };
    static ROW_HIGHLIGHTED: RefCell<Option<String>> = const { RefCell::new(None) };
    static MODIFIER_BITS: Cell<u8> = const { Cell::new(0) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ItemAction {
    Copy,
    Paste,
    PastePlain,
    Unknown,
}

pub struct App {
    window: MainWindow,
    history: History,
    filtered: Vec<usize>,
    highlighted_id: Option<String>,
    storage: Storage,
    clipboard: Clipboard,
    hotkey: Option<Hotkey>,
    poll_timer: Option<Retained<NSTimer>>,
    _event_monitor: Option<Retained<AnyObject>>,
    _outside_monitor: Option<Retained<AnyObject>>,
    status_item: Retained<NSStatusItem>,
    settings_menu: Retained<NSMenu>,
    pause_item: Retained<NSMenuItem>,
    plain_paste_item: Retained<NSMenuItem>,
    login_item: Retained<NSMenuItem>,
    shortcut_item: Retained<NSMenuItem>,
    paused: bool,
    ignore_next: bool,
    remove_formatting: bool,
    recording_hotkey: bool,
    key_code: u32,
    modifiers: u32,
    preview_generation: u64,
    detail_image_generation: u64,
    preview_visible: bool,
    hotkey_cycle: bool,
    hotkey_repeated: bool,
    hotkey_last_event: Instant,
    preferences: Option<Retained<NSPanel>>,
    preference_pause: Option<Retained<NSButton>>,
    preference_plain: Option<Retained<NSButton>>,
    preference_login: Option<Retained<NSButton>>,
    preference_shortcut: Option<Retained<NSButton>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    pub struct AppDelegate;

    impl AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            initialize(self);
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window(&self, _application: &NSApplication) -> bool {
            false
        }

        #[unsafe(method(pollClipboard:))]
        fn poll_clipboard(&self, _timer: &NSTimer) {
            check_clipboard();
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn did_become_active(&self, _notification: &NSNotification) {
            DispatchQueue::main().exec_async(check_clipboard);
        }

        #[unsafe(method(workspaceDidWake:))]
        fn did_wake(&self, _notification: &NSNotification) {
            DispatchQueue::main().exec_async(check_clipboard);
        }

        #[unsafe(method(toggleWindow:))]
        fn toggle_window(&self, _sender: Option<&AnyObject>) {
            toggle_window();
        }

        #[unsafe(method(showWindow:))]
        fn show_window(&self, _sender: Option<&AnyObject>) {
            check_clipboard();
            with_app(|app| app.show_from_status());
        }

        #[unsafe(method(statusItemClicked:))]
        fn status_item_clicked(&self, _sender: Option<&AnyObject>) {
            let event = MainThreadMarker::new()
                .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent());
            if event.as_ref().is_some_and(|event| event.r#type() == NSEventType::RightMouseDown) {
                show_status_menu();
                return;
            }
            let modifiers = event.as_ref().map_or(0, |event| modifier_bits(event));
            if modifiers & MOD_OPTION != 0 {
                if modifiers & MOD_SHIFT != 0 {
                    with_app(App::ignore_next_copy);
                } else {
                    with_app(App::toggle_pause);
                }
            } else {
                check_clipboard();
                with_app(|app| {
                    if app.window.panel.isVisible() {
                        app.hide();
                    } else {
                        app.show_from_status();
                    }
                });
            }
        }

        #[unsafe(method(togglePause:))]
        fn toggle_pause(&self, _sender: Option<&AnyObject>) {
            with_app(App::toggle_pause);
        }

        #[unsafe(method(togglePlainPaste:))]
        fn toggle_plain_paste(&self, _sender: Option<&AnyObject>) {
            with_app(App::toggle_remove_formatting);
        }

        #[unsafe(method(toggleLoginItem:))]
        fn toggle_login_item(&self, _sender: Option<&AnyObject>) {
            with_app(App::toggle_login_item);
        }

        #[unsafe(method(recordHotkey:))]
        fn record_hotkey(&self, _sender: Option<&AnyObject>) {
            with_app(App::begin_hotkey_recording);
        }

        #[unsafe(method(pinSelected:))]
        fn pin_selected(&self, _sender: Option<&AnyObject>) {
            with_app(App::toggle_pin_selected);
        }

        #[unsafe(method(copySelected:))]
        fn copy_selected(&self, _sender: Option<&AnyObject>) {
            with_app(App::copy_selected);
        }

        #[unsafe(method(deleteSelected:))]
        fn delete_selected(&self, _sender: Option<&AnyObject>) {
            with_app(App::delete_selected);
        }

        #[unsafe(method(togglePreview:))]
        fn toggle_preview(&self, _sender: Option<&AnyObject>) {
            with_app(App::toggle_preview);
        }

        #[unsafe(method(openPreferences:))]
        fn open_preferences(&self, _sender: Option<&AnyObject>) {
            with_app(App::open_preferences);
        }

        #[unsafe(method(openAbout:))]
        fn open_about(&self, _sender: Option<&AnyObject>) {
            with_app(|app| {
                app.hide();
                if let Some(mtm) = MainThreadMarker::new() {
                    let application = NSApplication::sharedApplication(mtm);
                    activate_application(&application);
                    application.orderFrontStandardAboutPanel(None);
                }
            });
        }

        #[unsafe(method(clearHistory:))]
        fn clear_history(&self, _sender: Option<&AnyObject>) {
            confirm_clear_history(false);
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).terminate(None);
            }
        }

        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table_view: &NSTableView) -> NSInteger {
            ROW_VIEWS.with(|rows| rows.borrow().len() as NSInteger)
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn row_height(&self, _table_view: &NSTableView, row: NSInteger) -> CGFloat {
            ROW_HEIGHTS.with(|heights| {
                heights.borrow().get(row as usize).copied().unwrap_or(
                    crate::ui::row_height_for(EntryKind::Text),
                )
            })
        }

        #[unsafe(method(tableView:viewForTableColumn:row:))]
        fn view_for_row(
            &self,
            table_view: &NSTableView,
            _column: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> *mut NSView {
            let identifier = NSString::from_str("HistoryRow");
            let view = unsafe { table_view.makeViewWithIdentifier_owner(&identifier, None) }
                .and_then(|view| view.downcast::<RowView>().ok());
            let Some(mtm) = MainThreadMarker::new() else { return std::ptr::null_mut() };
            let cell = view.unwrap_or_else(|| RowView::new(mtm));
            ROW_VIEWS.with(|rows| {
                let rows = rows.borrow();
                if let Some(entry) = rows.get(row as usize) {
                    let highlighted = ROW_HIGHLIGHTED
                        .with(|id| id.borrow().as_deref() == Some(entry.id.as_str()));
                    cell.configure(entry, row as usize, highlighted);
                }
            });
            let view: &NSView = cell.as_ref();
            Retained::autorelease_return(view.retain())
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_resign_key(&self, notification: &NSNotification) {
            if std::env::args().any(|argument| argument == "--stay-visible") {
                return;
            }
            let is_main_panel = with_app_value(|app| {
                notification.object().is_some_and(|object| {
                    object.downcast::<NSPanel>().ok().is_some_and(|panel| {
                        std::ptr::eq(&*panel, &*app.window.panel)
                    })
                })
            })
            .unwrap_or(false);
            if is_main_panel {
                DispatchQueue::main().exec_async(|| with_app(App::hide));
            }
        }
    }

    unsafe impl NSObjectProtocol for AppDelegate {}
    unsafe impl NSApplicationDelegate for AppDelegate {}
    unsafe impl NSTableViewDataSource for AppDelegate {}
    unsafe impl NSControlTextEditingDelegate for AppDelegate {}
    unsafe impl NSTableViewDelegate for AppDelegate {}
    unsafe impl NSWindowDelegate for AppDelegate {}
);

pub fn run() {
    let mtm = MainThreadMarker::new().expect("应用必须从主线程启动");
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate: Retained<AppDelegate> = unsafe { msg_send![AppDelegate::alloc(mtm), init] };
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    application.run();
}

fn initialize(delegate: &AppDelegate) {
    let mtm = MainThreadMarker::new().expect("AppKit 初始化必须位于主线程");
    let storage = match Storage::new() {
        Ok(storage) => storage,
        Err(error) => {
            show_error(&error);
            NSApplication::sharedApplication(mtm).terminate(None);
            return;
        }
    };
    let history = History::new(storage.load());
    let filtered = (0..history.entries().len()).collect();
    let highlighted_id = history.entries().first().map(|entry| entry.id.clone());
    let defaults = NSUserDefaults::standardUserDefaults();
    let remove_formatting = defaults.boolForKey(&NSString::from_str("removeFormatting"));
    let saved_key = defaults.integerForKey(&NSString::from_str("hotkeyKeyCode")) as u32;
    let saved_modifiers = defaults.integerForKey(&NSString::from_str("hotkeyModifiers")) as u32;
    let key_code = if saved_key == 0
        && defaults
            .objectForKey(&NSString::from_str("hotkeyKeyCode"))
            .is_none()
    {
        DEFAULT_KEY_CODE
    } else {
        saved_key
    };
    let modifiers = if saved_modifiers == 0 {
        DEFAULT_MODIFIERS
    } else {
        saved_modifiers
    };
    let (hotkey, hotkey_error) = match Hotkey::new(key_code, modifiers, hotkey_event) {
        Ok(hotkey) => (Some(hotkey), None),
        Err(error) => {
            let shortcut = display_shortcut(key_code, modifiers);
            (
                None,
                Some(format!(
                    "快捷键 {shortcut} 已被占用或无法注册。应用会继续运行，你可以现在重新设置。\n\n{error}"
                )),
            )
        }
    };
    let window = MainWindow::new(mtm, delegate);
    let controls = make_status_menu(mtm, delegate);
    let mut app = App {
        window,
        history,
        filtered,
        highlighted_id,
        storage,
        clipboard: Clipboard::new(),
        hotkey,
        poll_timer: None,
        _event_monitor: install_event_monitor(),
        _outside_monitor: install_outside_monitor(),
        status_item: controls.status,
        settings_menu: controls.menu,
        pause_item: controls.pause,
        plain_paste_item: controls.plain_paste,
        login_item: controls.login,
        shortcut_item: controls.shortcut,
        paused: false,
        ignore_next: false,
        remove_formatting,
        recording_hotkey: false,
        key_code,
        modifiers,
        preview_generation: 0,
        detail_image_generation: 0,
        preview_visible: false,
        hotkey_cycle: false,
        hotkey_repeated: false,
        hotkey_last_event: Instant::now(),
        preferences: None,
        preference_pause: None,
        preference_plain: None,
        preference_login: None,
        preference_shortcut: None,
    };
    app.start_polling(delegate);
    app.refresh_menu_state();
    app.update_shortcut_title();
    APP.with(|slot| slot.replace(Some(app)));
    with_app(App::refresh_history);

    let center = NSNotificationCenter::defaultCenter();
    unsafe {
        center.addObserver_selector_name_object(
            delegate,
            sel!(applicationDidBecomeActive:),
            Some(NSApplicationDidBecomeActiveNotification),
            None,
        );
    }
    let workspace_center = NSWorkspace::sharedWorkspace().notificationCenter();
    unsafe {
        workspace_center.addObserver_selector_name_object(
            delegate,
            sel!(workspaceDidWake:),
            Some(NSWorkspaceDidWakeNotification),
            None,
        );
    }
    if std::env::args().any(|argument| argument == "--show") {
        DispatchQueue::main().exec_async(|| with_app(|app| app.show()));
    }
    if let Some(error) = hotkey_error {
        show_hotkey_error(error);
    }
}

impl App {
    fn start_polling(&mut self, delegate: &AppDelegate) {
        if self.poll_timer.is_some() || self.paused {
            return;
        }
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.5,
                delegate.as_ref(),
                sel!(pollClipboard:),
                None,
                true,
            )
        };
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
        self.poll_timer = Some(timer);
    }

    fn show(&mut self) {
        self.present(None);
    }

    fn show_from_status(&mut self) {
        self.hotkey_cycle = false;
        self.hotkey_repeated = false;
        let frame = self
            .status_item
            .button(MainThreadMarker::new().expect("主线程"))
            .and_then(|button| button.window())
            .map(|window| window.frame());
        self.present(frame);
    }

    fn present(&mut self, frame: Option<NSRect>) {
        self.refresh_history();
        self.window
            .show(MainThreadMarker::new().expect("主线程"), frame);
        self.schedule_preview();
    }

    fn hide(&mut self) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        self.detail_image_generation = self.detail_image_generation.wrapping_add(1);
        self.preview_visible = false;
        self.hotkey_cycle = false;
        self.hotkey_repeated = false;
        self.window.hide();
    }

    fn refresh_history(&mut self) {
        let entries = self.history.entries();
        self.filtered = (0..entries.len()).collect();
        let current_present = self.highlighted_id.as_ref().is_some_and(|id| {
            self.filtered
                .iter()
                .any(|index| entries.get(*index).is_some_and(|entry| &entry.id == id))
        });
        if !current_present {
            self.highlighted_id = self
                .filtered
                .first()
                .and_then(|index| entries.get(*index).map(|entry| entry.id.clone()));
        }
        let mut unpinned_row = 0usize;
        let rows: Vec<RowDisplay> = self
            .filtered
            .iter()
            .filter_map(|index| entries.get(*index))
            .map(|entry| {
                let shortcut = if entry.pinned {
                    entry.pin_key.clone()
                } else {
                    let value = if unpinned_row < 9 {
                        Some((unpinned_row + 1).to_string())
                    } else {
                        None
                    };
                    unpinned_row += 1;
                    value
                };
                RowDisplay {
                    id: entry.id.clone(),
                    title: entry.title.clone(),
                    kind: entry.kind,
                    shortcut,
                    thumbnail_path: entry.thumbnail.as_ref().and_then(|name| {
                        self.storage
                            .object_path(name)
                            .ok()
                            .map(|path| path.to_string_lossy().into_owned())
                    }),
                }
            })
            .collect();
        let heights: Vec<f64> = rows
            .iter()
            .map(|row| crate::ui::row_height_for(row.kind))
            .collect();
        ROW_VIEWS.with(|stored| stored.borrow_mut().clone_from(&rows));
        ROW_HEIGHTS.with(|stored| stored.borrow_mut().clone_from(&heights));
        ROW_HIGHLIGHTED.with(|stored| {
            stored.borrow_mut().clone_from(&self.highlighted_id);
        });
        self.window.update();
        DispatchQueue::main().exec_async(|| with_app(App::schedule_preview));
    }

    fn selected_filtered_row(&self) -> Option<usize> {
        let id = self.highlighted_id.as_ref()?;
        self.filtered.iter().position(|index| {
            self.history
                .entries()
                .get(*index)
                .is_some_and(|entry| &entry.id == id)
        })
    }

    fn toggle_pin_selected(&mut self) {
        let Some(id) = self.highlighted_id.clone() else {
            return;
        };
        if self.history.toggle_pin(&id) {
            self.persist();
            self.refresh_history();
        }
    }

    fn delete_selected(&mut self) {
        let Some(id) = self.highlighted_id.clone() else {
            return;
        };
        if self.history.remove(&id) {
            self.persist();
            self.refresh_history();
        }
    }

    fn clear_history(&mut self, include_pinned: bool) {
        self.history.clear(include_pinned);
        self.persist();
        self.hide();
    }

    fn copy_selected(&mut self) {
        let Some(id) = self.highlighted_id.clone() else {
            return;
        };
        let Some(entry) = self
            .history
            .entries()
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
        else {
            return;
        };
        match self.clipboard.restore(&entry, &self.storage, false) {
            Ok(true) => {
                if self.history.promote(&id, now_millis()) {
                    self.persist();
                }
                self.refresh_history();
            }
            Ok(false) => show_error("无法写回系统剪贴板"),
            Err(error) => show_error(&error),
        }
    }

    fn persist(&self) {
        let entries = self.history.entries().to_vec();
        let storage = self.storage.clone();
        worker_queue().exec_async(move || {
            if let Err(error) = storage.persist(&entries) {
                DispatchQueue::main().exec_async(move || show_error(&error));
            }
        });
    }

    fn ignore_next_copy(&mut self) {
        self.ignore_next = true;
        self.paused = false;
        if let Some(delegate) = app_delegate() {
            self.start_polling(&delegate);
        }
        self.refresh_menu_state();
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.ignore_next = false;
        if self.paused {
            if let Some(timer) = self.poll_timer.take() {
                timer.invalidate();
            }
            self.clipboard.synchronize();
        } else if let Some(delegate) = app_delegate() {
            self.clipboard.synchronize();
            self.start_polling(&delegate);
        }
        self.refresh_menu_state();
    }

    fn toggle_remove_formatting(&mut self) {
        self.remove_formatting = !self.remove_formatting;
        NSUserDefaults::standardUserDefaults().setBool_forKey(
            self.remove_formatting,
            &NSString::from_str("removeFormatting"),
        );
        self.refresh_menu_state();
    }

    fn toggle_login_item(&mut self) {
        if launch_agent_enabled() {
            if let Err(error) = disable_launch_agent() {
                show_error(&format!("关闭开机启动失败：{error}"));
            }
            self.refresh_menu_state();
            return;
        }
        let service = unsafe { SMAppService::mainAppService() };
        let status = unsafe { service.status() };
        if status == SMAppServiceStatus::RequiresApproval {
            show_login_item_approval();
            return;
        }
        let enabled = status == SMAppServiceStatus::Enabled;
        let result = unsafe {
            if enabled {
                service.unregisterAndReturnError()
            } else {
                service.registerAndReturnError()
            }
        };
        if let Err(error) = result {
            let status = unsafe { service.status() };
            if status == SMAppServiceStatus::RequiresApproval {
                show_login_item_approval();
                return;
            }
            if !enabled {
                match enable_launch_agent() {
                    Ok(()) => {
                        self.refresh_menu_state();
                        return;
                    }
                    Err(fallback_error) => {
                        show_error(&format!(
                            "开机启动设置失败：{}；备用登录项也无法创建：{}",
                            error.localizedDescription(),
                            fallback_error
                        ));
                    }
                }
            } else {
                show_error(&format!(
                    "关闭开机启动失败：{}",
                    error.localizedDescription()
                ));
            }
        }
        self.refresh_menu_state();
    }

    fn refresh_menu_state(&self) {
        self.pause_item
            .setTitle(&NSString::from_str(if self.paused {
                "恢复记录"
            } else if self.ignore_next {
                "忽略下一次复制"
            } else {
                "暂停记录"
            }));
        self.plain_paste_item
            .setState(bool_state(self.remove_formatting));
        let enabled = unsafe { SMAppService::mainAppService().status() }
            == SMAppServiceStatus::Enabled
            || launch_agent_enabled();
        self.login_item.setState(bool_state(enabled));
        if let Some(button) = &self.preference_pause {
            button.setState(bool_state(self.paused));
        }
        if let Some(button) = &self.preference_plain {
            button.setState(bool_state(self.remove_formatting));
        }
        if let Some(button) = &self.preference_login {
            button.setState(bool_state(enabled));
        }
        self.window
            .set_recording_paused(self.paused || self.ignore_next);
    }

    fn begin_hotkey_recording(&mut self) {
        self.open_preferences();
        self.recording_hotkey = true;
        self.shortcut_item
            .setTitle(&NSString::from_str("按下新快捷键，Esc 取消"));
        self.window.set_recording_shortcut(true);
        self.update_shortcut_title();
    }

    fn finish_hotkey_recording(&mut self) {
        self.recording_hotkey = false;
        self.window.set_recording_shortcut(false);
        self.update_shortcut_title();
        self.refresh_history();
    }

    fn update_shortcut_title(&self) {
        let title = format!(
            "快捷键：{}",
            display_shortcut(self.key_code, self.modifiers)
        );
        self.shortcut_item.setTitle(&NSString::from_str(&title));
        if let Some(button) = &self.preference_shortcut {
            let button_title = if self.recording_hotkey {
                "请按下新快捷键…".to_owned()
            } else {
                display_shortcut(self.key_code, self.modifiers)
            };
            button.setTitle(&NSString::from_str(&button_title));
        }
    }

    fn schedule_preview(&mut self) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        let generation = self.preview_generation;
        if self.highlighted_id.is_none() {
            self.preview_visible = false;
            self.window.set_preview_visible(false);
            return;
        }
        if self.preview_visible {
            self.update_detail();
            return;
        }
        let _ = DispatchQueue::main().after(
            DispatchTime::try_from(PREVIEW_DELAY).expect("有效延时"),
            move || {
                with_app(|app| {
                    if app.preview_generation == generation
                        && app.window.is_visible()
                        && app.highlighted_id.is_some()
                        && !app.preview_visible
                    {
                        app.preview_visible = true;
                        app.window.set_preview_visible(true);
                        app.update_detail();
                    }
                });
            },
        );
    }

    fn update_detail(&mut self) {
        if !self.window.is_visible() || !self.preview_visible {
            return;
        }
        self.detail_image_generation = self.detail_image_generation.wrapping_add(1);
        let generation = self.detail_image_generation;
        let entry = self
            .highlighted_id
            .as_ref()
            .and_then(|id| self.history.entries().iter().find(|entry| &entry.id == id))
            .cloned();
        self.window.set_detail(entry.as_ref(), &self.storage);
        let Some(entry) = entry else {
            return;
        };
        let Some(path) = self.storage.image_path(&entry) else {
            return;
        };
        let entry_id = entry.id.clone();
        let maximum_pixel_size = self.window.detail_preview_pixel_size();
        worker_queue().exec_async(move || {
            let Some(preview) = make_detail_preview(&path, maximum_pixel_size) else {
                return;
            };
            DispatchQueue::main().exec_async(move || {
                with_app(|app| {
                    if app.detail_image_generation == generation
                        && app.preview_visible
                        && app.highlighted_id.as_deref() == Some(entry_id.as_str())
                    {
                        app.window.set_detail_preview(&preview.png);
                    }
                });
            });
        });
    }

    fn toggle_preview(&mut self) {
        if self.highlighted_id.is_none() {
            return;
        }
        self.preview_generation = self.preview_generation.wrapping_add(1);
        self.preview_visible = !self.preview_visible;
        self.window.set_preview_visible(self.preview_visible);
        if self.preview_visible {
            self.update_detail();
        }
    }

    fn move_selection(&mut self, delta: isize, cycle: bool) {
        let count = self.filtered.len();
        if count == 0 {
            return;
        }
        let current = self.selected_filtered_row().unwrap_or(0);
        let next = if cycle {
            (current as isize + delta).rem_euclid(count as isize) as usize
        } else {
            (current as isize + delta).clamp(0, count as isize - 1) as usize
        };
        highlight_history_later(next);
    }

    fn activate_current(&mut self, modifiers: u8) {
        if let Some(row) = self.selected_filtered_row() {
            activate_later(row, modifiers);
        }
    }

    fn open_preferences(&mut self) {
        self.hide();
        let mtm = MainThreadMarker::new().expect("主线程");
        let delegate = app_delegate().expect("应用代理存在");
        if self.preferences.is_none() {
            let window = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                NSRect::new(NSPoint::ZERO, NSSize::new(430.0, 248.0)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            );
            unsafe { window.setReleasedWhenClosed(false) };
            window.setTitle(&NSString::from_str("Pasteboard 设置"));
            window.setHidesOnDeactivate(false);
            window.setLevel(NSFloatingWindowLevel);
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
            window.center();
            let content = window.contentView().expect("设置内容视图");
            self.preference_pause = Some(preference_checkbox(
                mtm,
                &content,
                "暂停记录",
                188.0,
                sel!(togglePause:),
                &delegate,
            ));
            self.preference_plain = Some(preference_checkbox(
                mtm,
                &content,
                "默认粘贴为纯文本",
                150.0,
                sel!(togglePlainPaste:),
                &delegate,
            ));
            self.preference_login = Some(preference_checkbox(
                mtm,
                &content,
                "登录时启动",
                112.0,
                sel!(toggleLoginItem:),
                &delegate,
            ));
            preference_label(
                mtm,
                &content,
                "全局快捷键",
                NSRect::new(NSPoint::new(28.0, 59.0), NSSize::new(140.0, 22.0)),
            );
            let shortcut = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(NSPoint::new(240.0, 55.0), NSSize::new(162.0, 30.0)),
            );
            shortcut.setToolTip(Some(&NSString::from_str(
                "点击后按下新的全局快捷键，Esc 取消",
            )));
            unsafe {
                shortcut.setTarget(Some(delegate.as_ref()));
                shortcut.setAction(Some(sel!(recordHotkey:)));
            }
            content.addSubview(&shortcut);
            self.preference_shortcut = Some(shortcut);
            self.preferences = Some(window);
        }
        self.update_shortcut_title();
        self.refresh_menu_state();
        if let Some(window) = &self.preferences {
            activate_application(&NSApplication::sharedApplication(mtm));
            window.orderFrontRegardless();
            window.makeKeyWindow();
        }
    }
}

#[allow(deprecated)]
fn show_status_menu() {
    with_app(|app| {
        if app.window.panel.isVisible() {
            app.hide();
        }
    });
    let Some((status_item, menu)) =
        with_app_value(|app| (app.status_item.clone(), app.settings_menu.clone()))
    else {
        return;
    };
    status_item.popUpStatusItemMenu(&menu);
}

pub fn show_context_menu() {
    let Some((menu, view, location)) = with_app_value(|app| {
        let point = app
            .window
            .panel
            .convertPointFromScreen(NSEvent::mouseLocation());
        let view = app.window.panel.contentView();
        let location = view
            .as_ref()
            .map(|view| view.convertPoint_fromView(point, None));
        (app.settings_menu.clone(), view, location)
    }) else {
        return;
    };
    if let (Some(view), Some(location)) = (view, location) {
        menu.popUpMenuPositioningItem_atLocation_inView(None, location, Some(&view));
    }
}

fn bool_state(value: bool) -> NSControlStateValue {
    if value {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    }
}

fn preference_label(mtm: MainThreadMarker, content: &NSView, title: &str, frame: NSRect) {
    let label = NSTextField::initWithFrame(NSTextField::alloc(mtm), frame);
    label.setStringValue(&NSString::from_str(title));
    label.setBezeled(false);
    label.setDrawsBackground(false);
    label.setEditable(false);
    label.setSelectable(false);
    label.setFont(Some(&NSFont::systemFontOfSize(13.0)));
    label.setTextColor(Some(&NSColor::labelColor()));
    content.addSubview(&label);
}

fn preference_checkbox(
    mtm: MainThreadMarker,
    content: &NSView,
    title: &str,
    y: f64,
    action: Sel,
    delegate: &AppDelegate,
) -> Retained<NSButton> {
    let button = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(28.0, y), NSSize::new(360.0, 26.0)),
    );
    unsafe { msg_send![&*button, setButtonType: 3isize] }
    button.setTitle(&NSString::from_str(title));
    unsafe {
        button.setTarget(Some(delegate.as_ref()));
        button.setAction(Some(action));
    }
    content.addSubview(&button);
    button
}

fn check_clipboard() {
    let capture = with_app_value(|app| {
        if app.ignore_next {
            app.ignore_next = false;
            let _ = app.clipboard.capture_if_changed();
            app.refresh_menu_state();
            None
        } else if app.paused {
            None
        } else {
            app.clipboard.capture_if_changed()
        }
    })
    .flatten();
    let Some(capture) = capture else { return };
    let (ids, storage) = match with_app_value(|app| (app.history.ids(), app.storage.clone())) {
        Some(value) => value,
        None => return,
    };
    worker_queue().exec_async(move || {
        let result = storage.prepare(capture, &ids);
        DispatchQueue::main().exec_async(move || match result {
            Ok(PrepareResult::New(entry)) => with_app(|app| {
                app.history.insert(*entry);
                app.persist();
                app.refresh_history();
            }),
            Ok(PrepareResult::Duplicate(id)) => with_app(|app| {
                if app.history.promote(&id, now_millis()) {
                    app.persist();
                    app.refresh_history();
                }
            }),
            Ok(PrepareResult::Empty) => {}
            Err(error) => eprintln!("历史保存失败：{error}"),
        });
    });
}

fn hotkey_event() {
    DispatchQueue::main().exec_async(|| {
        with_app(|app| {
            app.hotkey_last_event = Instant::now();
            if app.window.panel.isVisible() {
                if app.hotkey_cycle {
                    app.hotkey_repeated = true;
                    app.move_selection(1, true);
                } else {
                    app.hide();
                }
            } else {
                app.hotkey_cycle = true;
                app.hotkey_repeated = false;
                app.show();
            }
        });
    });
}

pub fn toggle_window() {
    with_app(|app| {
        if app.window.panel.isVisible() {
            app.hide();
        } else {
            app.show();
        }
    });
}

pub fn current_modifier_bits() -> u8 {
    MODIFIER_BITS.with(Cell::get)
}

pub fn highlight_filtered_row(row: usize) {
    let Some((table, previous_row)) = with_app_value(|app| {
        let index = app.filtered.get(row).copied()?;
        let entry = app.history.entries().get(index)?;
        let id = entry.id.clone();
        if app.highlighted_id.as_deref() == Some(&id) {
            ROW_HIGHLIGHTED.with(|stored| stored.borrow_mut().replace(id));
            return None;
        }
        let previous_row = app.highlighted_id.replace(id).and_then(|previous_id| {
            app.history
                .entries()
                .iter()
                .position(|entry| entry.id == previous_id)
                .and_then(|previous_index| {
                    app.filtered
                        .iter()
                        .position(|index| *index == previous_index)
                })
        });
        ROW_HIGHLIGHTED.with(|stored| stored.borrow_mut().clone_from(&app.highlighted_id));
        Some((app.window.table.clone(), previous_row))
    })
    .flatten() else {
        return;
    };

    if let Some(previous_row) = previous_row
        && let Some(view) = table.viewAtColumn_row_makeIfNecessary(0, previous_row as isize, false)
        && let Ok(row_view) = view.downcast::<RowView>()
    {
        row_view.set_highlighted(false);
    }
    table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row), false);
    table.scrollRowToVisible(row as isize);
    if let Some(view) = table.viewAtColumn_row_makeIfNecessary(0, row as isize, false)
        && let Ok(row_view) = view.downcast::<RowView>()
    {
        row_view.set_highlighted(true);
    }
    with_app(App::schedule_preview);
}

pub fn activate_filtered_row(row: usize, modifiers: u8) {
    let result = with_app_value(|app| {
        let entry = app
            .history
            .entries()
            .get(app.filtered.get(row).copied()?)?
            .clone();
        let action = item_action(modifiers, app.remove_formatting);
        if action == ItemAction::Unknown {
            return None;
        }
        let remove_formatting = action == ItemAction::PastePlain;
        match app
            .clipboard
            .restore(&entry, &app.storage, remove_formatting)
        {
            Ok(true) => {
                let id = entry.id.clone();
                if app.history.promote(&id, now_millis()) {
                    app.persist();
                }
                app.hide();
                Some(action != ItemAction::Copy)
            }
            Ok(false) => {
                show_error("无法写回系统剪贴板");
                None
            }
            Err(error) => {
                show_error(&error);
                None
            }
        }
    })
    .flatten();
    if result == Some(true) {
        let _ = DispatchQueue::main().after(
            DispatchTime::try_from(Duration::from_millis(120)).expect("有效延时"),
            simulate_paste,
        );
    }
}

fn item_action(modifiers: u8, plain_default: bool) -> ItemAction {
    match modifiers & (MOD_COMMAND | MOD_OPTION | MOD_SHIFT) {
        0 | MOD_COMMAND if plain_default => ItemAction::PastePlain,
        0 | MOD_COMMAND => ItemAction::Paste,
        MOD_OPTION => ItemAction::Copy,
        x if x == MOD_OPTION | MOD_SHIFT && plain_default => ItemAction::Paste,
        x if x == MOD_OPTION | MOD_SHIFT => ItemAction::PastePlain,
        x if x == MOD_COMMAND | MOD_SHIFT && plain_default => ItemAction::Paste,
        x if x == MOD_COMMAND | MOD_SHIFT => ItemAction::PastePlain,
        _ => ItemAction::Unknown,
    }
}

fn activate_later(row: usize, modifiers: u8) {
    DispatchQueue::main().exec_async(move || activate_filtered_row(row, modifiers));
}

fn highlight_history_later(row: usize) {
    DispatchQueue::main().exec_async(move || highlight_filtered_row(row));
}

fn quit_application() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).terminate(None);
    }
}

fn confirm_clear_history(include_pinned: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(if include_pinned {
        "清空全部剪贴板历史？"
    } else {
        "清空未置顶的剪贴板历史？"
    }));
    alert.setInformativeText(&NSString::from_str("此操作无法撤销。"));
    alert.addButtonWithTitle(&NSString::from_str("清空"));
    alert.addButtonWithTitle(&NSString::from_str("取消"));
    if alert.runModal() == 1000 {
        with_app(|app| app.clear_history(include_pinned));
    }
}

pub fn handle_outside_mouse_down() {
    if std::env::var_os("PB_QA_KEEP_OPEN").is_some() {
        return;
    }
    with_app(|app| {
        if !app.window.panel.isVisible() {
            return;
        }
        let mouse = NSEvent::mouseLocation();
        if NSPointInRect(mouse, app.window.panel.frame()) {
            return;
        }
        let clicked_status_item = app
            .status_item
            .button(MainThreadMarker::new().expect("主线程"))
            .and_then(|button| button.window())
            .is_some_and(|window| NSPointInRect(mouse, window.frame()));
        if !clicked_status_item {
            app.hide();
        }
    });
}

pub fn handle_mouse_moved(event: &NSEvent) {
    let row = with_app_value(|app| {
        if !app.window.panel.isVisible()
            || event
                .window(MainThreadMarker::new().expect("主线程"))
                .is_none_or(|window| !std::ptr::eq(&*window, &**app.window.panel))
        {
            return None;
        }
        let point = app
            .window
            .table
            .convertPoint_fromView(event.locationInWindow(), None);
        let row = app.window.table.rowAtPoint(point);
        (row >= 0).then_some(row as usize)
    })
    .flatten();
    if let Some(row) = row {
        highlight_filtered_row(row);
    }
}

pub fn modifier_bits(event: &NSEvent) -> u8 {
    let flags = event.modifierFlags();
    let mut modifiers = 0;
    if flags.contains(NSEventModifierFlags::Command) {
        modifiers |= MOD_COMMAND;
    }
    if flags.contains(NSEventModifierFlags::Option) {
        modifiers |= MOD_OPTION;
    }
    if flags.contains(NSEventModifierFlags::Shift) {
        modifiers |= MOD_SHIFT;
    }
    if flags.contains(NSEventModifierFlags::Control) {
        modifiers |= MOD_CONTROL;
    }
    modifiers
}

pub fn handle_flags_changed(event: &NSEvent) {
    let modifiers = modifier_bits(event);
    MODIFIER_BITS.with(|stored| stored.set(modifiers));
    with_app(|app| {
        app.window.update_modifier_flags(modifiers);
        if app.hotkey_cycle && modifiers == 0 {
            let should_select = app.hotkey_repeated
                && app.hotkey_last_event.elapsed() <= Duration::from_millis(500);
            app.hotkey_cycle = false;
            app.hotkey_repeated = false;
            if should_select {
                app.activate_current(0);
            }
        }
    });
}

pub fn handle_key_event(event: &NSEvent) -> bool {
    let key_code = event.keyCode() as u32;
    with_app_value(|app| {
        if !app.window.panel.isVisible() && !app.recording_hotkey {
            return false;
        }
        let modifiers = modifier_bits(event);
        if app.recording_hotkey {
            if key_code == 53 {
                app.finish_hotkey_recording();
                return true;
            }
            let flags = event.modifierFlags();
            let mut hotkey_modifiers = 0;
            if flags.contains(NSEventModifierFlags::Command) {
                hotkey_modifiers |= CMD_KEY;
            }
            if flags.contains(NSEventModifierFlags::Shift) {
                hotkey_modifiers |= SHIFT_KEY;
            }
            if flags.contains(NSEventModifierFlags::Option) {
                hotkey_modifiers |= OPTION_KEY;
            }
            if flags.contains(NSEventModifierFlags::Control) {
                hotkey_modifiers |= CONTROL_KEY;
            }
            if hotkey_modifiers & (CMD_KEY | OPTION_KEY | CONTROL_KEY) == 0 {
                return true;
            }
            let result = if let Some(hotkey) = app.hotkey.as_mut() {
                hotkey.update(key_code, hotkey_modifiers)
            } else {
                Hotkey::new(key_code, hotkey_modifiers, hotkey_event)
                    .map(|hotkey| app.hotkey = Some(hotkey))
            };
            match result {
                Ok(()) => {
                    app.key_code = key_code;
                    app.modifiers = hotkey_modifiers;
                    let defaults = NSUserDefaults::standardUserDefaults();
                    defaults.setInteger_forKey(
                        key_code as NSInteger,
                        &NSString::from_str("hotkeyKeyCode"),
                    );
                    defaults.setInteger_forKey(
                        hotkey_modifiers as NSInteger,
                        &NSString::from_str("hotkeyModifiers"),
                    );
                    app.update_shortcut_title();
                    app.finish_hotkey_recording();
                }
                Err(error) => {
                    app.finish_hotkey_recording();
                    let shortcut = display_shortcut(key_code, hotkey_modifiers);
                    show_hotkey_error(format!(
                        "快捷键 {shortcut} 已被占用或无效，请尝试其他组合键。\n\n{error}"
                    ));
                }
            }
            return true;
        }
        if key_code == 53 {
            app.hide();
            return true;
        }
        if key_code == 51 && modifiers & (MOD_COMMAND | MOD_OPTION) == (MOD_COMMAND | MOD_OPTION) {
            let include_pinned = modifiers & MOD_SHIFT != 0;
            DispatchQueue::main().exec_async(move || confirm_clear_history(include_pinned));
            return true;
        }
        if key_code == 51 && modifiers == MOD_OPTION {
            app.delete_selected();
            return true;
        }
        if key_code == 35 && modifiers == MOD_OPTION {
            app.toggle_pin_selected();
            return true;
        }
        if key_code == 49 && modifiers == MOD_CONTROL {
            app.toggle_preview();
            return true;
        }
        if key_code == 43 && modifiers == MOD_COMMAND {
            app.open_preferences();
            return true;
        }
        if key_code == 12 && modifiers == MOD_COMMAND {
            DispatchQueue::main().exec_async(quit_application);
            return true;
        }
        if key_code == 125 || key_code == 126 {
            if modifiers & (MOD_COMMAND | MOD_OPTION) != 0 {
                if key_code == 126 {
                    if !app.filtered.is_empty() {
                        highlight_history_later(0);
                    }
                } else if !app.filtered.is_empty() {
                    highlight_history_later(app.filtered.len() - 1);
                }
            } else {
                let delta = if key_code == 125 { 1 } else { -1 };
                app.move_selection(delta, false);
            }
            return true;
        }
        if modifiers == MOD_CONTROL && matches!(key_code, 45 | 38) {
            app.move_selection(1, false);
            return true;
        }
        if modifiers == MOD_CONTROL && matches!(key_code, 35 | 40) {
            app.move_selection(-1, false);
            return true;
        }
        if key_code == 36 || key_code == 76 {
            app.activate_current(modifiers);
            return true;
        }
        if modifiers & (MOD_COMMAND | MOD_OPTION) != 0
            && let Some(characters) = event.charactersIgnoringModifiers()
        {
            let value = characters.to_string().to_lowercase();
            if let Ok(number) = value.parse::<usize>()
                && (1..=9).contains(&number)
            {
                let row = app
                    .filtered
                    .iter()
                    .enumerate()
                    .filter(|(_, index)| {
                        app.history
                            .entries()
                            .get(**index)
                            .is_some_and(|entry| !entry.pinned)
                    })
                    .nth(number - 1)
                    .map(|(row, _)| row);
                if let Some(row) = row {
                    activate_later(row, modifiers);
                    return true;
                }
            } else if value.chars().count() == 1 {
                let row = app.filtered.iter().position(|index| {
                    app.history.entries().get(*index).is_some_and(|entry| {
                        entry.pinned && entry.pin_key.as_deref() == Some(value.as_str())
                    })
                });
                if let Some(row) = row {
                    activate_later(row, modifiers);
                    return true;
                }
            }
        }
        false
    })
    .unwrap_or(false)
}

struct StatusControls {
    status: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    pause: Retained<NSMenuItem>,
    plain_paste: Retained<NSMenuItem>,
    login: Retained<NSMenuItem>,
    shortcut: Retained<NSMenuItem>,
}

fn make_status_menu(mtm: MainThreadMarker, delegate: &AppDelegate) -> StatusControls {
    let status = NSStatusBar::systemStatusBar().statusItemWithLength(NSSquareStatusItemLength);
    if let Some(button) = status.button(mtm) {
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("clipboard"),
            Some(&NSString::from_str("Pasteboard")),
        );
        button.setImage(image.as_deref());
        unsafe {
            button.setTarget(Some(delegate.as_ref()));
            button.setAction(Some(sel!(statusItemClicked:)));
        }
        button.sendActionOn(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown);
    }
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Pasteboard"));
    let clear = menu_item(mtm, "清空历史", "trash", sel!(clearHistory:), delegate);
    clear.setKeyEquivalent(&NSString::from_str("\u{8}"));
    clear
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    menu.addItem(&clear);
    let shortcut = menu_item(mtm, "快捷键", "keyboard", sel!(recordHotkey:), delegate);
    menu.addItem(&shortcut);
    let preferences = menu_item(mtm, "设置…", "gearshape", sel!(openPreferences:), delegate);
    preferences.setKeyEquivalent(&NSString::from_str(","));
    menu.addItem(&preferences);
    menu.addItem(&menu_item(
        mtm,
        "关于 Pasteboard",
        "info.circle",
        sel!(openAbout:),
        delegate,
    ));
    let pause = menu_item(
        mtm,
        "暂停记录",
        "pause.circle",
        sel!(togglePause:),
        delegate,
    );
    let plain_paste = menu_item(
        mtm,
        "默认粘贴为纯文本",
        "textformat",
        sel!(togglePlainPaste:),
        delegate,
    );
    let login = menu_item(mtm, "登录时启动", "power", sel!(toggleLoginItem:), delegate);

    let quit = menu_item(
        mtm,
        "退出 Pasteboard",
        "rectangle.portrait.and.arrow.right",
        sel!(quit:),
        delegate,
    );
    quit.setKeyEquivalent(&NSString::from_str("q"));
    menu.addItem(&quit);
    StatusControls {
        status,
        menu,
        pause,
        plain_paste,
        login,
        shortcut,
    }
}

fn menu_item(
    mtm: MainThreadMarker,
    title: &str,
    symbol: &str,
    action: Sel,
    delegate: &AppDelegate,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::new(),
        )
    };
    if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(symbol),
        Some(&NSString::from_str(title)),
    ) {
        item.setImage(Some(&image));
    }
    unsafe { item.setTarget(Some(delegate.as_ref())) };
    item
}

fn worker_queue() -> &'static DispatchQueue {
    static WORKER: OnceLock<dispatch2::DispatchRetained<DispatchQueue>> = OnceLock::new();
    WORKER.get_or_init(|| {
        DispatchQueue::new("com.henry.pasteboard.storage", DispatchQueueAttr::SERIAL)
    })
}

fn app_delegate() -> Option<Retained<AppDelegate>> {
    let mtm = MainThreadMarker::new()?;
    let application = NSApplication::sharedApplication(mtm);
    let delegate = application.delegate()?;
    let object: &AnyObject = delegate.as_ref();
    let object = object.retain();
    Some(unsafe { Retained::cast_unchecked::<AppDelegate>(object) })
}

#[allow(deprecated)]
pub fn activate_application(application: &NSApplication) {
    application.activateIgnoringOtherApps(true);
}

fn simulate_paste() {
    if !is_process_trusted() {
        request_accessibility_permission();
        show_error(
            "自动粘贴需要辅助功能权限。请在系统设置中允许 Pasteboard，然后重新选择历史条目。",
        );
        open_accessibility_settings();
        return;
    }
    let Some(down) = CGEvent::new_keyboard_event(None, 9, true) else {
        return;
    };
    let Some(up) = CGEvent::new_keyboard_event(None, 9, false) else {
        return;
    };
    CGEvent::set_flags(Some(&down), CGEventFlags::MaskCommand);
    CGEvent::set_flags(Some(&up), CGEventFlags::MaskCommand);
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
}

fn is_process_trusted() -> bool {
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }
    unsafe { AXIsProcessTrusted() }
}

fn request_accessibility_permission() {
    unsafe extern "C" {
        fn AXIsProcessTrustedWithOptions(
            options: Option<&CFDictionary<CFString, CFBoolean>>,
        ) -> bool;
    }
    let prompt = CFString::from_str("AXTrustedCheckOptionPrompt");
    let enabled = unsafe { kCFBooleanTrue }.expect("CFBoolean true 可用");
    let options = CFDictionary::from_slices(&[&*prompt], &[enabled]);
    unsafe {
        AXIsProcessTrustedWithOptions(Some(&*options));
    }
}

fn launch_agent_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("无法定位用户目录")?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join("com.henry.pasteboard.plist"))
}

fn launch_agent_enabled() -> bool {
    launch_agent_path().is_ok_and(|path| path.is_file())
}

fn enable_launch_agent() -> Result<(), String> {
    let executable =
        std::env::current_exe().map_err(|error| format!("无法定位应用可执行文件：{error}"))?;
    let path = launch_agent_path()?;
    let parent = path.parent().ok_or("无法定位登录项目录")?;
    fs::create_dir_all(parent).map_err(|error| format!("无法创建登录项目录：{error}"))?;
    fs::write(&path, launch_agent_plist(&executable))
        .map_err(|error| format!("无法写入登录项：{error}"))
}

fn disable_launch_agent() -> Result<(), String> {
    let path = launch_agent_path()?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("无法移除登录项：{error}")),
    }
}

fn launch_agent_plist(executable: &Path) -> String {
    let executable = executable
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
             <key>Label</key>\n\
             <string>com.henry.pasteboard</string>\n\
             <key>ProgramArguments</key>\n\
             <array>\n\
                 <string>{executable}</string>\n\
             </array>\n\
             <key>RunAtLoad</key>\n\
             <true/>\n\
             <key>ProcessType</key>\n\
             <string>Interactive</string>\n\
             <key>LimitLoadToSessionType</key>\n\
             <string>Aqua</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

fn show_login_item_approval() {
    show_error("开机启动正在等待系统批准。请在“系统设置 > 通用 > 登录项与扩展”中允许 Pasteboard。");
    unsafe { SMAppService::openSystemSettingsLoginItems() };
}

fn open_accessibility_settings() {
    let url = NSURL::URLWithString(&NSString::from_str(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
    ));
    if let Some(url) = url {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn show_hotkey_error(message: String) {
    DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str("快捷键无法使用"));
        alert.setInformativeText(&NSString::from_str(&message));
        alert.addButtonWithTitle(&NSString::from_str("重新设置快捷键"));
        alert.addButtonWithTitle(&NSString::from_str("稍后"));
        if alert.runModal() == 1000 {
            with_app(App::begin_hotkey_recording);
        }
    });
}

fn show_error(message: &str) {
    eprintln!("{message}");
    if APP.with(|slot| slot.try_borrow().is_err()) {
        let message = message.to_owned();
        DispatchQueue::main().exec_async(move || show_error(&message));
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("Pasteboard"));
    alert.setInformativeText(&NSString::from_str(message));
    alert.addButtonWithTitle(&NSString::from_str("好"));
    alert.runModal();
}

pub struct WindowState {
    pub selected: Option<usize>,
}

pub fn window_state() -> Option<WindowState> {
    with_app_value(|app| {
        let selected = app.highlighted_id.as_ref().and_then(|id| {
            app.filtered.iter().position(|index| {
                app.history
                    .entries()
                    .get(*index)
                    .is_some_and(|entry| &entry.id == id)
            })
        });
        WindowState { selected }
    })
}

fn with_app(callback: impl FnOnce(&mut App)) {
    APP.with(|slot| {
        if let Some(app) = slot.borrow_mut().as_mut() {
            callback(app);
        }
    });
}

fn with_app_value<T>(callback: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|slot| slot.borrow_mut().as_mut().map(callback))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hotkey_is_command_shift_v() {
        assert_eq!(DEFAULT_KEY_CODE, 9);
        assert_eq!(DEFAULT_MODIFIERS, CMD_KEY | SHIFT_KEY);
        assert!(display_shortcut(DEFAULT_KEY_CODE, DEFAULT_MODIFIERS).ends_with('V'));
    }

    #[test]
    fn selection_always_pastes_and_modifier_rules_cover_copy_and_plain_paste() {
        assert_eq!(item_action(0, false), ItemAction::Paste);
        assert_eq!(item_action(0, true), ItemAction::PastePlain);
        assert_eq!(item_action(MOD_COMMAND, false), ItemAction::Paste);
        assert_eq!(item_action(MOD_OPTION, false), ItemAction::Copy);
        assert_eq!(item_action(MOD_OPTION, true), ItemAction::Copy);
        assert_eq!(
            item_action(MOD_OPTION | MOD_SHIFT, false),
            ItemAction::PastePlain
        );
        assert_eq!(item_action(MOD_OPTION | MOD_SHIFT, true), ItemAction::Paste);
        assert_eq!(
            item_action(MOD_COMMAND | MOD_SHIFT, false),
            ItemAction::PastePlain
        );
        assert_eq!(
            item_action(MOD_COMMAND | MOD_SHIFT, true),
            ItemAction::Paste
        );
    }
}
