//! Translation from IBus/X11 keysyms and modifier masks to `wetype-frontend-common`.

use wetype_frontend_common::{Key, KeyEvent, Modifiers};

use crate::ffi::{
    IBUS_CONTROL_MASK, IBUS_LOCK_MASK, IBUS_MOD1_MASK, IBUS_MOD4_MASK, IBUS_RELEASE_MASK,
    IBUS_SHIFT_MASK, IBUS_SUPER_MASK,
};

const KEY_BACKSPACE: u32 = 0xff08;
const KEY_TAB: u32 = 0xff09;
const KEY_RETURN: u32 = 0xff0d;
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_DELETE: u32 = 0xffff;
const KEY_ISO_LEFT_TAB: u32 = 0xfe20;

const KEY_HOME: u32 = 0xff50;
const KEY_LEFT: u32 = 0xff51;
const KEY_UP: u32 = 0xff52;
const KEY_RIGHT: u32 = 0xff53;
const KEY_DOWN: u32 = 0xff54;
const KEY_PAGE_UP: u32 = 0xff55;
const KEY_PAGE_DOWN: u32 = 0xff56;
const KEY_END: u32 = 0xff57;

const KEY_KP_SPACE: u32 = 0xff80;
const KEY_KP_TAB: u32 = 0xff89;
const KEY_KP_ENTER: u32 = 0xff8d;
const KEY_KP_HOME: u32 = 0xff95;
const KEY_KP_LEFT: u32 = 0xff96;
const KEY_KP_UP: u32 = 0xff97;
const KEY_KP_RIGHT: u32 = 0xff98;
const KEY_KP_DOWN: u32 = 0xff99;
const KEY_KP_PAGE_UP: u32 = 0xff9a;
const KEY_KP_PAGE_DOWN: u32 = 0xff9b;
const KEY_KP_END: u32 = 0xff9c;
const KEY_KP_DELETE: u32 = 0xff9f;
const KEY_KP_MULTIPLY: u32 = 0xffaa;
const KEY_KP_ADD: u32 = 0xffab;
const KEY_KP_SUBTRACT: u32 = 0xffad;
const KEY_KP_DECIMAL: u32 = 0xffae;
const KEY_KP_DIVIDE: u32 = 0xffaf;
const KEY_KP_0: u32 = 0xffb0;
const KEY_KP_9: u32 = 0xffb9;
const KEY_KP_EQUAL: u32 = 0xffbd;

const KEY_SHIFT_L: u32 = 0xffe1;
const KEY_SHIFT_R: u32 = 0xffe2;
const KEY_CONTROL_L: u32 = 0xffe3;
const KEY_CONTROL_R: u32 = 0xffe4;
const KEY_SPACE: u32 = 0x0020;

pub fn translate_key_event(keyval: u32, state: u32) -> KeyEvent {
    let mut modifiers = Modifiers::NONE;
    if (state & IBUS_SHIFT_MASK) != 0 {
        modifiers = modifiers.union(Modifiers::SHIFT);
    }
    if (state & IBUS_CONTROL_MASK) != 0 {
        modifiers = modifiers.union(Modifiers::CONTROL);
    }
    if (state & IBUS_MOD1_MASK) != 0 {
        modifiers = modifiers.union(Modifiers::ALT);
    }
    if (state & (IBUS_SUPER_MASK | IBUS_MOD4_MASK)) != 0 {
        modifiers = modifiers.union(Modifiers::SUPER);
    }
    if (state & IBUS_LOCK_MASK) != 0 {
        modifiers = modifiers.union(Modifiers::CAPS_LOCK);
    }
    if (state & IBUS_RELEASE_MASK) != 0 {
        modifiers = modifiers.union(Modifiers::RELEASE);
    }

    let key = match keyval {
        KEY_SPACE | KEY_KP_SPACE => Key::Space,
        KEY_RETURN | KEY_KP_ENTER => Key::Enter,
        KEY_ESCAPE => Key::Escape,
        KEY_BACKSPACE => Key::Backspace,
        KEY_DELETE | KEY_KP_DELETE => Key::Delete,
        KEY_TAB | KEY_KP_TAB | KEY_ISO_LEFT_TAB => Key::Tab,
        KEY_LEFT | KEY_KP_LEFT => Key::Left,
        KEY_RIGHT | KEY_KP_RIGHT => Key::Right,
        KEY_UP | KEY_KP_UP => Key::Up,
        KEY_DOWN | KEY_KP_DOWN => Key::Down,
        KEY_HOME | KEY_KP_HOME => Key::Home,
        KEY_END | KEY_KP_END => Key::End,
        KEY_PAGE_UP | KEY_KP_PAGE_UP => Key::PageUp,
        KEY_PAGE_DOWN | KEY_KP_PAGE_DOWN => Key::PageDown,
        KEY_SHIFT_L => Key::ShiftLeft,
        KEY_SHIFT_R => Key::ShiftRight,
        KEY_CONTROL_L => Key::ControlLeft,
        KEY_CONTROL_R => Key::ControlRight,
        0x21..=0x7e => Key::Char(keyval as u8 as char),
        KEY_KP_0..=KEY_KP_9 => Key::Char((b'0' + (keyval - KEY_KP_0) as u8) as char),
        KEY_KP_DECIMAL => Key::Char('.'),
        KEY_KP_ADD => Key::Char('+'),
        KEY_KP_SUBTRACT => Key::Char('-'),
        KEY_KP_MULTIPLY => Key::Char('*'),
        KEY_KP_DIVIDE => Key::Char('/'),
        KEY_KP_EQUAL => Key::Char('='),
        _ => Key::Other,
    };

    KeyEvent::new(key, modifiers)
}
