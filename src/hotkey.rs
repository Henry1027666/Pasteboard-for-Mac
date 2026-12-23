use std::ffi::c_void;
use std::sync::OnceLock;

const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOTKEY_PRESSED: u32 = 5;
const HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"pbrd");
const NO_ERR: i32 = 0;

pub const CMD_KEY: u32 = 1 << 8;
pub const SHIFT_KEY: u32 = 1 << 9;
pub const OPTION_KEY: u32 = 1 << 11;
pub const CONTROL_KEY: u32 = 1 << 12;

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

type EventRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHotKeyRef = *mut c_void;
type EventTargetRef = *mut c_void;
type EventHandlerUPP = unsafe extern "C" fn(*mut c_void, EventRef, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerUPP,
        num_types: u32,
        types: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> i32;
    fn RemoveEventHandler(handler: EventHandlerRef) -> i32;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        hotkey_id: EventHotKeyID,
        target: EventTargetRef,
        options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> i32;
    fn UnregisterEventHotKey(hotkey: EventHotKeyRef) -> i32;
}

static CALLBACK: OnceLock<fn()> = OnceLock::new();

pub struct Hotkey {
    key_code: u32,
    modifiers: u32,
    reference: EventHotKeyRef,
    handler: EventHandlerRef,
}

impl Hotkey {
    pub fn new(key_code: u32, modifiers: u32, callback: fn()) -> Result<Self, String> {
        let _ = CALLBACK.set(callback);
        let spec = EventTypeSpec {
            event_class: K_EVENT_CLASS_KEYBOARD,
            event_kind: K_EVENT_HOTKEY_PRESSED,
        };
        let mut handler = std::ptr::null_mut();
        let status = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                event_handler,
                1,
                &spec,
                std::ptr::null_mut(),
                &mut handler,
            )
        };
        if status != NO_ERR {
            return Err(format!("无法安装全局快捷键处理器（{status}）"));
        }
        let mut hotkey = Self {
            key_code,
            modifiers,
            reference: std::ptr::null_mut(),
            handler,
        };
        hotkey.register()?;
        Ok(hotkey)
    }

    pub fn update(&mut self, key_code: u32, modifiers: u32) -> Result<(), String> {
        let old_key_code = self.key_code;
        let old_modifiers = self.modifiers;
        self.unregister();
        self.key_code = key_code;
        self.modifiers = modifiers;
        if let Err(error) = self.register() {
            self.key_code = old_key_code;
            self.modifiers = old_modifiers;
            self.register()?;
            return Err(error);
        }
        Ok(())
    }

    fn register(&mut self) -> Result<(), String> {
        let id = EventHotKeyID {
            signature: HOTKEY_SIGNATURE,
            id: 1,
        };
        let status = unsafe {
            RegisterEventHotKey(
                self.key_code,
                self.modifiers,
                id,
                GetApplicationEventTarget(),
                1,
                &mut self.reference,
            )
        };
        if status == NO_ERR {
            Ok(())
        } else {
            Err(format!("快捷键已被占用或无效（{status}）"))
        }
    }

    fn unregister(&mut self) {
        if !self.reference.is_null() {
            unsafe { UnregisterEventHotKey(self.reference) };
            self.reference = std::ptr::null_mut();
        }
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        self.unregister();
        if !self.handler.is_null() {
            unsafe { RemoveEventHandler(self.handler) };
        }
    }
}

unsafe extern "C" fn event_handler(
    _call_ref: *mut c_void,
    _event: EventRef,
    _user_data: *mut c_void,
) -> i32 {
    if let Some(callback) = CALLBACK.get() {
        callback();
    }
    NO_ERR
}

pub fn display_shortcut(key_code: u32, modifiers: u32) -> String {
    let mut result = String::new();
    if modifiers & CONTROL_KEY != 0 {
        result.push('⌃');
    }
    if modifiers & OPTION_KEY != 0 {
        result.push('⌥');
    }
    if modifiers & SHIFT_KEY != 0 {
        result.push('⇧');
    }
    if modifiers & CMD_KEY != 0 {
        result.push('⌘');
    }
    result.push_str(match key_code {
        0 => "A",
        1 => "S",
        2 => "D",
        3 => "F",
        4 => "H",
        5 => "G",
        6 => "Z",
        7 => "X",
        8 => "C",
        9 => "V",
        11 => "B",
        12 => "Q",
        13 => "W",
        14 => "E",
        15 => "R",
        16 => "Y",
        17 => "T",
        18 => "1",
        19 => "2",
        20 => "3",
        21 => "4",
        22 => "6",
        23 => "5",
        24 => "=",
        25 => "9",
        26 => "7",
        27 => "-",
        28 => "8",
        29 => "0",
        30 => "]",
        31 => "O",
        32 => "U",
        33 => "[",
        34 => "I",
        35 => "P",
        37 => "L",
        38 => "J",
        39 => "'",
        40 => "K",
        41 => ";",
        42 => "\\",
        43 => ",",
        44 => "/",
        45 => "N",
        46 => "M",
        47 => ".",
        48 => "⇥",
        49 => "Space",
        50 => "`",
        51 => "⌫",
        36 => "↩",
        53 => "⎋",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        99 => "F3",
        100 => "F8",
        101 => "F9",
        103 => "F11",
        105 => "F13",
        109 => "F10",
        111 => "F12",
        118 => "F4",
        120 => "F2",
        122 => "F1",
        _ => "?",
    });
    result
}
