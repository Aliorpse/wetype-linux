//! Session lifecycle and `_wxime_session_config` (`0x138` bytes) C ABI wrapper.

use std::ffi::{CString, c_char, c_void};
use std::mem::{align_of, offset_of, size_of};
use std::ptr;

use anyhow::{Result, bail};
use wetype_common::{
    DoublePinSolution, FuzzyPinyin, InputMethod, SessionConfig, SmartCorrection, TraditionalMode,
    WubiSolution,
};

use super::common::{slice_parts, to_bounded_c_string};
use super::event::{ListenerContext, SessionEvent, raw_session_listener};
use super::{SessionId, WetypeEngine};

/// Engine ABI `keyboard_type` discriminants (`SessionConfig+0x04`).
const KEYBOARD_TYPE_FULL_PINYIN: u32 = 0;
const KEYBOARD_TYPE_WUBI: u32 = 5;

/// Binary layout of `GroupSyncInfo` (`0x28` bytes, embedded at `SessionConfig+0xF8`).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct RawGroupSyncInfo {
    info_unknown: u8,
    debug: u8,
    _pad: [u8; 6],
    group_id: u64,
    func_switch: u64,
    hot_word_ver: u64,
    dict_ver: u64,
}

impl RawGroupSyncInfo {
    const UNKNOWN: Self = Self {
        info_unknown: 1,
        debug: 0,
        _pad: [0; 6],
        group_id: 0,
        func_switch: 0,
        hot_word_ver: 0,
        dict_ver: 0,
    };
}

/// Binary layout of `_wxime_session_config` (`0x138` bytes).
#[repr(C)]
#[allow(dead_code)]
pub(super) struct RawSessionConfig {
    with_async_session_wrapper: u8,
    with_search_candidate_instantly_session_wrapper: u8,
    _pad0: [u8; 2],
    keyboard_type: u32,
    smart_correction: [u8; 5],
    fuzzy_pinyin: [u8; 19],
    double_pin_solution: u32,
    wubi_config: [u8; 7],
    _pad1: u8,
    local_most_likely_config: [u8; 7],
    local_process_input_config: [u8; 7],
    input_flags: [u8; 5],
    _pad2: u8,
    /// Reserved ABI region (`+0x40..+0xA7`, 104 bytes), always zeroed.
    _reserved_040: [u8; 0x68],
    disable_user_dict: u8,
    debug_trace: u8,
    debug_trace_with_id: u8,
    report_not_production_log: u8,
    enable_user_hot_word_recommend: u8,
    enable_user_hot_area_record: u8,
    enable_local_correction: u8,
    /// `experimental_mode` on Windows (NOT `wubi_wildcard_comment`).
    experimental_mode: u8,
    is_wifi: u8,
    _pad3: [u8; 3],
    return_key_type: u32,
    simplified_to_traditional: u32,
    _pad4: [u8; 4],
    app_name: *const c_char,
    enable_tags: *const c_void,
    text_place_holder: *const c_char,
    enable_tags_count: u32,
    app_name_len: u32,
    text_place_holder_len: u32,
    app_scene: u32,
    internal_cb0: *const c_void,
    internal_cb1: *const c_void,
    group_sync_info: RawGroupSyncInfo,
    _reserved_120: [u8; 4],
    disable_outer_wrapper: u8,
    _reserved_125: u8,
    async_extra_wrapper: u8,
    calendar_en_alias: u8,
    desktop_flag_128: u8,
    _pad5: [u8; 3],
    local_most_likely_filter_override: u32,
    _reserved_130: [u8; 8],
}

const _: () = {
    assert!(size_of::<RawGroupSyncInfo>() == 0x28);
    assert!(align_of::<RawGroupSyncInfo>() == 8);
    assert!(offset_of!(RawGroupSyncInfo, info_unknown) == 0x00);
    assert!(offset_of!(RawGroupSyncInfo, debug) == 0x01);
    assert!(offset_of!(RawGroupSyncInfo, group_id) == 0x08);
    assert!(offset_of!(RawGroupSyncInfo, func_switch) == 0x10);
    assert!(offset_of!(RawGroupSyncInfo, hot_word_ver) == 0x18);
    assert!(offset_of!(RawGroupSyncInfo, dict_ver) == 0x20);

    assert!(size_of::<RawSessionConfig>() == 0x138);
    assert!(align_of::<RawSessionConfig>() == 8);
    assert!(offset_of!(RawSessionConfig, with_async_session_wrapper) == 0x00);
    assert!(
        offset_of!(
            RawSessionConfig,
            with_search_candidate_instantly_session_wrapper
        ) == 0x01
    );
    assert!(offset_of!(RawSessionConfig, keyboard_type) == 0x04);
    assert!(offset_of!(RawSessionConfig, smart_correction) == 0x08);
    assert!(offset_of!(RawSessionConfig, fuzzy_pinyin) == 0x0D);
    assert!(offset_of!(RawSessionConfig, double_pin_solution) == 0x20);
    assert!(offset_of!(RawSessionConfig, wubi_config) == 0x24);
    assert!(offset_of!(RawSessionConfig, local_most_likely_config) == 0x2C);
    assert!(offset_of!(RawSessionConfig, local_process_input_config) == 0x33);
    assert!(offset_of!(RawSessionConfig, input_flags) == 0x3A);
    assert!(offset_of!(RawSessionConfig, _reserved_040) == 0x40);
    assert!(offset_of!(RawSessionConfig, disable_user_dict) == 0xA8);
    assert!(offset_of!(RawSessionConfig, experimental_mode) == 0xAF);
    assert!(offset_of!(RawSessionConfig, is_wifi) == 0xB0);
    assert!(offset_of!(RawSessionConfig, return_key_type) == 0xB4);
    assert!(offset_of!(RawSessionConfig, simplified_to_traditional) == 0xB8);
    assert!(offset_of!(RawSessionConfig, app_name) == 0xC0);
    assert!(offset_of!(RawSessionConfig, enable_tags) == 0xC8);
    assert!(offset_of!(RawSessionConfig, text_place_holder) == 0xD0);
    assert!(offset_of!(RawSessionConfig, enable_tags_count) == 0xD8);
    assert!(offset_of!(RawSessionConfig, app_name_len) == 0xDC);
    assert!(offset_of!(RawSessionConfig, text_place_holder_len) == 0xE0);
    assert!(offset_of!(RawSessionConfig, app_scene) == 0xE4);
    assert!(offset_of!(RawSessionConfig, internal_cb0) == 0xE8);
    assert!(offset_of!(RawSessionConfig, internal_cb1) == 0xF0);
    assert!(offset_of!(RawSessionConfig, group_sync_info) == 0xF8);
    assert!(offset_of!(RawSessionConfig, disable_outer_wrapper) == 0x124);
    assert!(offset_of!(RawSessionConfig, _reserved_125) == 0x125);
    assert!(offset_of!(RawSessionConfig, async_extra_wrapper) == 0x126);
    assert!(offset_of!(RawSessionConfig, calendar_en_alias) == 0x127);
    assert!(offset_of!(RawSessionConfig, desktop_flag_128) == 0x128);
    assert!(offset_of!(RawSessionConfig, local_most_likely_filter_override) == 0x12C);
};

/// RAII wrapper around an engine session and its registered listener.
///
/// Guarantees that:
/// 1. The listener is registered immediately after `wxime_create_session`,
///    before any input can be submitted.
/// 2. `wxime_destroy_session` runs before the heap-allocated `user_data`
///    listener context is freed.
pub struct SessionHandle<'e> {
    engine: &'e WetypeEngine,
    id: SessionId,
    listener_ctx: *mut ListenerContext<'e>,
}

impl<'e> SessionHandle<'e> {
    /// `bool wxime_process_input(uint64_t session, const char* input, uint32_t input_len, NULL, 0)`.
    ///
    /// Accepts only a single printable non-space ASCII character; passing
    /// multi-byte or multi-character input throws a C++ exception across `extern "C"`.
    pub fn process_input(&self, ch: char) -> bool {
        if !ch.is_ascii_graphic() {
            return false;
        }
        let byte = ch as u8;
        // SAFETY: `&byte` points to 1 valid printable ASCII byte for the
        // duration of the call; `extra` is unused (`NULL, 0`).
        unsafe {
            (self.engine.process_input)(self.id, (&byte as *const u8).cast(), 1, ptr::null(), 0)
                != 0
        }
    }

    /// `bool wxime_select_candidate(...)` (12 arguments).
    pub fn select_candidate(&self, text: &str, id: &[u8]) -> bool {
        let (text_ptr, text_len) = slice_parts(text.as_bytes());
        let (id_ptr, id_len) = slice_parts(id);
        // SAFETY: `text` and `id` slices are valid for the duration of the call;
        // optional trailing pointers are passed as NULL with length 0.
        unsafe {
            (self.engine.select_candidate)(
                self.id,
                text_ptr,
                text_len,
                id_ptr,
                id_len,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                ptr::null(),
            ) != 0
        }
    }

    /// `bool wxime_drop_last(uint64_t session, 1, NULL, 0)`.
    ///
    /// Always passes `flag = 1, NULL, 0`; passing `flag = 0` throws an
    /// unhandled C++ exception (`0xe06d7363`) inside `libwxhld.dll`.
    pub fn drop_last(&self) -> bool {
        // SAFETY: `self.id` is an active session owned by `self`.
        unsafe { (self.engine.drop_last)(self.id, 1, ptr::null(), 0) != 0 }
    }

    /// `void wxime_reset_session(uint64_t session)`.
    pub fn reset(&self) {
        // SAFETY: `self.id` is an active session owned by `self`.
        unsafe { (self.engine.reset_session)(self.id) }
    }

    /// `void wxime_reset_internal_cursor(uint64_t session, uint32_t reverse_pos)`.
    pub fn reset_internal_cursor(&self, reverse_pos: u32) {
        // SAFETY: `self.id` is an active session owned by `self`.
        unsafe { (self.engine.reset_internal_cursor)(self.id, reverse_pos) }
    }
}

impl Drop for SessionHandle<'_> {
    fn drop(&mut self) {
        // SAFETY: Destroy the engine session first so `CCallbackHolder` is torn
        // down and can no longer invoke `raw_session_listener` with `listener_ctx`.
        unsafe {
            let _ = (self.engine.destroy_session)(self.id);
            drop(Box::from_raw(self.listener_ctx));
        }
    }
}

pub(super) fn open_session<'e, F>(
    engine: &'e WetypeEngine,
    config: &SessionConfig,
    on_event: F,
) -> Result<SessionHandle<'e>>
where
    F: Fn(SessionEvent) + Send + Sync + 'e,
{
    let app_name_c = (!config.app_name.is_empty())
        .then(|| to_bounded_c_string(&config.app_name))
        .transpose()?;
    let raw = build_raw_session_config(config, app_name_c.as_ref());

    // SAFETY: `RawSessionConfig` matches `_wxime_session_config`'s exact
    // `0x138`-byte layout (enforced by compile-time assertions) and
    // `app_name_c` stays alive for the duration of the call.
    let id = unsafe { (engine.create_session)(&raw) };
    if id == 0 {
        bail!("wxime_create_session returned 0");
    }

    let listener_ctx = Box::into_raw(Box::new(ListenerContext {
        engine,
        on_event: Box::new(on_event),
    }));

    // SAFETY: `id` is a valid session and `listener_ctx` remains pinned on
    // the heap until `SessionHandle::drop` destroys the session.
    unsafe {
        (engine.add_session_listener)(id, raw_session_listener, listener_ctx.cast());
    }

    Ok(SessionHandle {
        engine,
        id,
        listener_ctx,
    })
}

fn build_raw_session_config(cfg: &SessionConfig, app_name_c: Option<&CString>) -> RawSessionConfig {
    let simplified_to_traditional = match cfg.traditional {
        TraditionalMode::Simplified => 0,
        TraditionalMode::Traditional => 1,
    };

    let (keyboard_type, double_pin_solution, smart_correction, fuzzy_pinyin, wubi_config) =
        match &cfg.input_method {
            InputMethod::Pinyin(pinyin) => {
                let (smart, fuzzy) =
                    encode_pinyin_options(&pinyin.smart_correction, &pinyin.fuzzy_pinyin);
                (KEYBOARD_TYPE_FULL_PINYIN, 0, smart, fuzzy, [0; 7])
            }
            InputMethod::DoublePin(dp) => {
                let solution = match dp.solution {
                    DoublePinSolution::Sogou => 1,
                    DoublePinSolution::Microsoft => 2,
                    DoublePinSolution::Xiaohe => 3,
                    DoublePinSolution::PinyinJiajia => 4,
                    DoublePinSolution::Ziranma => 5,
                    DoublePinSolution::Ziguang => 6,
                    DoublePinSolution::SmartAbc => 7,
                };
                let (smart, fuzzy) = encode_pinyin_options(&dp.smart_correction, &dp.fuzzy_pinyin);
                (KEYBOARD_TYPE_FULL_PINYIN, solution, smart, fuzzy, [0; 7])
            }
            InputMethod::Wubi(wubi) => {
                let solution = match wubi.solution {
                    WubiSolution::Wubi86 => 0,
                    WubiSolution::Wubi98 => 1,
                    WubiSolution::NewCentury => 2,
                };
                let wubi_cfg = [
                    u8::from(wubi.enable_pinyin),
                    u8::from(wubi.emit_unique),
                    u8::from(wubi.emit_next_rune),
                    0, // wildcard_comment (unused on desktop)
                    solution,
                    0, // enable_comment (unused on desktop)
                    0, // enable_candidate (unused on desktop)
                ];
                (KEYBOARD_TYPE_WUBI, 0, [0; 5], [0; 19], wubi_cfg)
            }
        };

    let emoji = &cfg.emoji;
    let local_emoji = [
        u8::from(emoji.wechat_emoji),
        u8::from(emoji.normal_emoji),
        u8::from(emoji.kaomoji),
        u8::from(emoji.emoji_plus),
        u8::from(emoji.emoji_in_user_dict),
        u8::from(emoji.ask_ai),
        u8::from(emoji.symbol_emoji),
    ];

    let (app_name_ptr, app_name_len) = match app_name_c {
        Some(c) => (c.as_ptr(), c.as_bytes().len() as u32),
        None => (ptr::null(), 0),
    };

    RawSessionConfig {
        with_async_session_wrapper: 0,
        with_search_candidate_instantly_session_wrapper: 1,
        _pad0: [0; 2],
        keyboard_type,
        smart_correction,
        fuzzy_pinyin,
        double_pin_solution,
        wubi_config,
        _pad1: 0,
        local_most_likely_config: [0; 7],
        local_process_input_config: local_emoji,
        input_flags: [0; 5],
        _pad2: 0,
        _reserved_040: [0; 0x68],
        disable_user_dict: u8::from(cfg.disable_user_dict),
        debug_trace: 0,
        debug_trace_with_id: 0,
        report_not_production_log: 0,
        enable_user_hot_word_recommend: 0,
        enable_user_hot_area_record: 0,
        enable_local_correction: 0,
        experimental_mode: 0,
        is_wifi: 0,
        _pad3: [0; 3],
        return_key_type: 0,
        simplified_to_traditional,
        _pad4: [0; 4],
        app_name: app_name_ptr,
        enable_tags: ptr::null(),
        text_place_holder: ptr::null(),
        enable_tags_count: 0,
        app_name_len,
        text_place_holder_len: 0,
        app_scene: 0,
        internal_cb0: ptr::null(),
        internal_cb1: ptr::null(),
        group_sync_info: RawGroupSyncInfo::UNKNOWN,
        _reserved_120: [0; 4],
        disable_outer_wrapper: 0,
        _reserved_125: 0,
        async_extra_wrapper: 0,
        calendar_en_alias: u8::from(cfg.calendar_en_alias),
        desktop_flag_128: 1,
        _pad5: [0; 3],
        local_most_likely_filter_override: 0,
        _reserved_130: [0; 8],
    }
}

fn encode_pinyin_options(sc: &SmartCorrection, fp: &FuzzyPinyin) -> ([u8; 5], [u8; 19]) {
    let smart = [
        u8::from(sc.shift_key),
        u8::from(sc.exchange),
        u8::from(sc.keyboard_neighbour),
        u8::from(sc.insert_at_middle),
        u8::from(sc.skip),
    ];
    let fuzzy = [
        u8::from(fp.nl),
        u8::from(fp.rl),
        u8::from(fp.hf),
        u8::from(fp.gk),
        u8::from(fp.an_ang),
        u8::from(fp.ian_iang),
        u8::from(fp.uan_uang),
        u8::from(fp.c_ch),
        u8::from(fp.s_sh),
        u8::from(fp.z_zh),
        u8::from(fp.hui_fei),
        u8::from(fp.en_eng),
        u8::from(fp.in_ing),
        u8::from(fp.on_ong),
        u8::from(fp.huang_wang),
        u8::from(fp.un_ong),
        u8::from(fp.un_iong),
        u8::from(fp.an_ai),
        u8::from(fp.eng_ong),
    ];
    (smart, fuzzy)
}
