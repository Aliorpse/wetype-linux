//! Framework-independent keyboard input model shared by Linux frontends.

/// Modifier bitmask normalized across IME frameworks (IBus, Fcitx5, etc.).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1 << 0);
    pub const CONTROL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);
    pub const CAPS_LOCK: Self = Self(1 << 4);
    pub const RELEASE: Self = Self(1 << 5);

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn is_release(self) -> bool {
        self.contains(Self::RELEASE)
    }

    #[inline]
    pub const fn shift(self) -> bool {
        self.contains(Self::SHIFT)
    }

    #[inline]
    pub const fn control(self) -> bool {
        self.contains(Self::CONTROL)
    }

    #[inline]
    pub const fn alt(self) -> bool {
        self.contains(Self::ALT)
    }

    #[inline]
    pub const fn super_key(self) -> bool {
        self.contains(Self::SUPER)
    }

    #[inline]
    pub const fn caps_lock(self) -> bool {
        self.contains(Self::CAPS_LOCK)
    }

    #[inline]
    pub const fn has_ctrl_alt_super(self) -> bool {
        self.control() || self.alt() || self.super_key()
    }
}

/// Normalized key identity independent of X11/Wayland/IBus/Fcitx5 constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Printable non-space ASCII character (`'!'..='~'`).
    Char(char),
    Space,
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    ShiftLeft,
    ShiftRight,
    ControlLeft,
    ControlRight,
    /// Any other key (function keys, other modifiers, media keys, non-ASCII keysyms).
    Other,
}

/// Normalized key event passed from a frontend FFI adapter into [`crate::InputController`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl KeyEvent {
    #[inline]
    pub const fn new(key: Key, modifiers: Modifiers) -> Self {
        Self { key, modifiers }
    }

    #[inline]
    pub const fn is_release(self) -> bool {
        self.modifiers.is_release()
    }
}
