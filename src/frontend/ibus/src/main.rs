//! IBus frontend for `wetype-linux`.
//!
//! Thin FFI adapter over `libibus-1.0` that delegates all input state,
//! configuration, and backend IPC management to `wetype-frontend-common`.

mod ffi;
mod keys;

use std::borrow::Cow;
use std::env;
use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use anyhow::{Context, Result, bail};
use tracing::Level;
use wetype_frontend_common::{
    BackendRuntime, CandidateOrientation, InputController, PanelUpdate, PreeditView, StatusInfo,
    UiUpdate, WetypePaths,
};

use crate::ffi::*;

const COMPONENT_NAME: &CStr = c"org.freedesktop.IBus.WeType";
const ENGINE_NAME: &CStr = c"wetype";
const PROP_INPUT_MODE: &CStr = c"InputMode";
const PROP_PUNCTUATION: &CStr = c"Punctuation";
const PROP_TRADITIONAL: &CStr = c"Traditional";

struct FactoryContext {
    runtime: Arc<BackendRuntime>,
    connection: *mut GDBusConnection,
    next_id: AtomicU64,
}

struct EngineContext {
    controller: InputController,
    lookup_table: OwnedGObject<IBusLookupTable>,
    prop_list: OwnedGObject<IBusPropList>,
    mode_prop: OwnedGObject<IBusProperty>,
    punct_prop: OwnedGObject<IBusProperty>,
    trad_prop: OwnedGObject<IBusProperty>,
}

impl EngineContext {
    unsafe fn new(runtime: Arc<BackendRuntime>) -> Self {
        let controller = InputController::new(runtime, "ibus");
        let status = controller.status();

        let (lookup_table, prop_list, mode_prop, punct_prop, trad_prop) = unsafe {
            let table = OwnedGObject::from_floating(ibus_lookup_table_new(5, 0, GTRUE, GFALSE))
                .expect("ibus_lookup_table_new returned NULL");
            let list = OwnedGObject::from_floating(ibus_prop_list_new())
                .expect("ibus_prop_list_new returned NULL");
            let mode =
                OwnedGObject::from_floating(make_property(PROP_INPUT_MODE, "", "切换中英文"))
                    .expect("ibus_property_new returned NULL");
            let punct = OwnedGObject::from_floating(make_property(
                PROP_PUNCTUATION,
                "",
                "切换全角/半角标点 (Ctrl+.)",
            ))
            .expect("ibus_property_new returned NULL");
            let trad =
                OwnedGObject::from_floating(make_property(PROP_TRADITIONAL, "", "切换简体/繁体"))
                    .expect("ibus_property_new returned NULL");

            ibus_prop_list_append(list.as_ptr(), mode.as_ptr());
            ibus_prop_list_append(list.as_ptr(), punct.as_ptr());
            ibus_prop_list_append(list.as_ptr(), trad.as_ptr());
            (table, list, mode, punct, trad)
        };

        let ctx = Self {
            controller,
            lookup_table,
            prop_list,
            mode_prop,
            punct_prop,
            trad_prop,
        };
        unsafe { ctx.sync_properties(status, None) };
        ctx
    }

    unsafe fn sync_properties(&self, status: StatusInfo, engine: Option<*mut IBusEngine>) {
        let (mode_label, mode_symbol) = if status.ascii_mode {
            ("英文", "英")
        } else {
            ("中文", "中")
        };
        let punct_label = if status.full_width_punctuation {
            "中文标点"
        } else {
            "英文标点"
        };
        let trad_label = if status.traditional {
            "繁体"
        } else {
            "简体"
        };

        unsafe {
            ibus_property_set_label(self.mode_prop.as_ptr(), make_ibus_text(mode_label));
            ibus_property_set_symbol(self.mode_prop.as_ptr(), make_ibus_text(mode_symbol));
            ibus_property_set_label(self.punct_prop.as_ptr(), make_ibus_text(punct_label));
            ibus_property_set_label(self.trad_prop.as_ptr(), make_ibus_text(trad_label));

            if let Some(engine) = engine {
                ibus_engine_update_property(engine, self.mode_prop.as_ptr());
                ibus_engine_update_property(engine, self.punct_prop.as_ptr());
                ibus_engine_update_property(engine, self.trad_prop.as_ptr());
            }
        }
    }

    unsafe fn apply_ui(&self, engine: *mut IBusEngine, ui: UiUpdate) {
        unsafe {
            for text in ui.commits {
                if !text.is_empty() {
                    ibus_engine_commit_text(engine, make_ibus_text(&text));
                }
            }

            match ui.preedit {
                PanelUpdate::Show(view) => {
                    let text = make_ibus_text(&view.text);
                    let char_len = view.text.chars().count() as u32;
                    if view.editable_begin_chars < char_len {
                        ibus_text_append_attribute(
                            text,
                            IBUS_ATTR_TYPE_UNDERLINE,
                            IBUS_ATTR_UNDERLINE_SINGLE,
                            view.editable_begin_chars,
                            char_len as i32,
                        );
                    }
                    ibus_engine_update_preedit_text_with_mode(
                        engine,
                        text,
                        view.cursor_chars,
                        GTRUE,
                        IBUS_ENGINE_PREEDIT_CLEAR,
                    );
                }
                PanelUpdate::Hide => {
                    ibus_engine_update_preedit_text_with_mode(
                        engine,
                        make_ibus_text(""),
                        0,
                        GFALSE,
                        IBUS_ENGINE_PREEDIT_CLEAR,
                    );
                    ibus_engine_hide_preedit_text(engine);
                }
                PanelUpdate::Unchanged => {}
            }

            match ui.panel_preedit {
                PanelUpdate::Show(view) => {
                    let text = format_auxiliary_text(&view);
                    ibus_engine_update_auxiliary_text(engine, make_ibus_text(&text), GTRUE);
                }
                PanelUpdate::Hide => {
                    ibus_engine_update_auxiliary_text(engine, make_ibus_text(""), GFALSE);
                    ibus_engine_hide_auxiliary_text(engine);
                }
                PanelUpdate::Unchanged => {}
            }

            match ui.candidates {
                PanelUpdate::Show(page) => {
                    let table = self.lookup_table.as_ptr();
                    ibus_lookup_table_clear(table);
                    ibus_lookup_table_set_page_size(table, page.page_size as guint);
                    ibus_lookup_table_set_orientation(
                        table,
                        match page.orientation {
                            CandidateOrientation::Horizontal => IBUS_ORIENTATION_HORIZONTAL,
                            CandidateOrientation::Vertical => IBUS_ORIENTATION_VERTICAL,
                            CandidateOrientation::System => IBUS_ORIENTATION_SYSTEM,
                        },
                    );
                    for cand in &page.items {
                        ibus_lookup_table_append_candidate(table, make_ibus_text(cand));
                    }
                    ibus_lookup_table_set_cursor_pos(table, page.cursor as guint);
                    ibus_engine_update_lookup_table_fast(engine, table, GTRUE);
                }
                PanelUpdate::Hide => {
                    ibus_lookup_table_clear(self.lookup_table.as_ptr());
                    ibus_engine_hide_lookup_table(engine);
                }
                PanelUpdate::Unchanged => {}
            }

            if let Some(status) = ui.status {
                self.sync_properties(status, Some(engine));
            }
        }
    }
}

fn format_auxiliary_text(view: &PreeditView) -> Cow<'_, str> {
    let cursor = view.cursor_chars as usize;
    match view.text.char_indices().nth(cursor) {
        Some((byte_idx, _)) => {
            let mut out = String::with_capacity(view.text.len() + 1);
            out.push_str(&view.text[..byte_idx]);
            out.push('|');
            out.push_str(&view.text[byte_idx..]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(&view.text),
    }
}

fn main() -> Result<()> {
    let mut ibus_mode = false;
    for arg in env::args().skip(1) {
        match arg.as_str() {
            "--ibus" | "-i" => ibus_mode = true,
            "--version" | "-V" => {
                println!("ibus-engine-wetype {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "Usage: ibus-engine-wetype [--ibus]\n\n\
                     Options:\n  \
                     -i, --ibus     Run as an IBus-launched component (default: standalone register)\n  \
                     -V, --version  Print version\n  \
                     -h, --help     Print this help"
                );
                return Ok(());
            }
            other => bail!("unknown argument `{other}`"),
        }
    }

    let log_level = env::var("WETYPE_LOG_LEVEL")
        .ok()
        .and_then(|s| s.parse::<Level>().ok())
        .unwrap_or(Level::INFO);
    tracing_subscriber::fmt().with_max_level(log_level).init();

    let paths = WetypePaths::resolve().context("failed to resolve WeType paths")?;
    tracing::info!(
        config = %paths.config_file.display(),
        engine = %paths.engine_dir.display(),
        work_dir = %paths.work_dir.display(),
        backend = %paths.backend_exe.display(),
        socket = %paths.socket_path.display(),
        "starting ibus-engine-wetype"
    );

    let runtime = Arc::new(BackendRuntime::new(paths));

    unsafe {
        ibus_init();
        let bus = OwnedGObject::from_owned(ibus_bus_new())
            .filter(|b| ibus_bus_is_connected(b.as_ptr()) != GFALSE)
            .context("cannot connect to ibus-daemon (is IBus running?)")?;

        connect_signal(
            bus.as_ptr().cast(),
            c"disconnected",
            on_bus_disconnected as *const (),
            ptr::null_mut(),
        );

        let conn = ibus_bus_get_connection(bus.as_ptr());
        let factory = OwnedGObject::from_floating(ibus_factory_new(conn))
            .context("ibus_factory_new returned NULL")?;

        let factory_ctx = attach_object_data(
            factory.as_ptr().cast(),
            c"wetype-factory-ctx",
            Box::new(FactoryContext {
                runtime: Arc::clone(&runtime),
                connection: conn,
                next_id: AtomicU64::new(1),
            }),
        );
        connect_signal(
            factory.as_ptr().cast(),
            c"create-engine",
            on_create_engine as *const (),
            factory_ctx.cast(),
        );

        if ibus_mode {
            let reply = ibus_bus_request_name(
                bus.as_ptr(),
                COMPONENT_NAME.as_ptr(),
                IBUS_BUS_NAME_FLAG_ALLOW_REPLACEMENT | IBUS_BUS_NAME_FLAG_REPLACE_EXISTING,
            );
            if reply == 0 {
                bail!(
                    "ibus_bus_request_name({}) failed",
                    COMPONENT_NAME.to_string_lossy()
                );
            }
        } else {
            let component = OwnedGObject::from_floating(create_standalone_component())
                .context("ibus_component_new returned NULL")?;
            if ibus_bus_register_component(bus.as_ptr(), component.as_ptr()) == GFALSE {
                bail!("ibus_bus_register_component failed");
            }
            tracing::info!(
                "registered standalone IBus component `{}`",
                ENGINE_NAME.to_string_lossy()
            );
        }

        g_unix_signal_add(SIGINT, on_unix_signal, ptr::null_mut());
        g_unix_signal_add(SIGTERM, on_unix_signal, ptr::null_mut());

        // Warm up Wine + wetype-backend asynchronously after D-Bus registration
        // so ibus-daemon never waits on Wine startup while first-key latency stays low.
        let warmup_runtime = Arc::clone(&runtime);
        let _ = thread::Builder::new()
            .name("backend-warmup".into())
            .spawn(move || {
                if let Err(err) = warmup_runtime.ensure_connected() {
                    tracing::warn!(%err, "background wetype-backend warmup failed");
                }
            });

        ibus_main();
    }

    tracing::info!("shutting down ibus-engine-wetype");
    runtime.shutdown();
    Ok(())
}

unsafe fn create_standalone_component() -> *mut crate::ffi::IBusComponent {
    let version = to_cstring(env!("CARGO_PKG_VERSION"));
    let exe = env::current_exe()
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .map(|s| format!("{s} --ibus"))
        .unwrap_or_else(|| "ibus-engine-wetype --ibus".to_owned());
    let exe_c = to_cstring(&exe);

    unsafe {
        let component = ibus_component_new(
            COMPONENT_NAME.as_ptr(),
            c"WeType Input Method Component".as_ptr(),
            version.as_ptr(),
            c"MIT".as_ptr(),
            c"wetype-linux".as_ptr(),
            c"https://github.com/Aliorpse/wetype-linux".as_ptr(),
            exe_c.as_ptr(),
            c"wetype-linux".as_ptr(),
        );
        let desc = ibus_engine_desc_new_varargs(
            c"name".as_ptr(),
            ENGINE_NAME.as_ptr(),
            c"longname".as_ptr(),
            c"WeType".as_ptr(),
            c"description".as_ptr(),
            c"WeType Chinese Input Method".as_ptr(),
            c"language".as_ptr(),
            c"zh_CN".as_ptr(),
            c"license".as_ptr(),
            c"MIT".as_ptr(),
            c"author".as_ptr(),
            c"wetype-linux".as_ptr(),
            c"layout".as_ptr(),
            c"default".as_ptr(),
            c"symbol".as_ptr(),
            c"微".as_ptr(),
            c"icon-prop-key".as_ptr(),
            PROP_INPUT_MODE.as_ptr(),
            ptr::null::<c_char>(),
        );
        ibus_component_add_engine(component, desc);
        component
    }
}

fn with_ctx<R>(user_data: gpointer, default: R, f: impl FnOnce(&mut EngineContext) -> R) -> R {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        f(&mut *user_data.cast::<EngineContext>())
    }))
    .unwrap_or(default)
}

macro_rules! engine_ui_cb {
    ($fn_name:ident, $method:ident) => {
        unsafe extern "C" fn $fn_name(engine: *mut IBusEngine, user_data: gpointer) {
            with_ctx(user_data, (), |ctx| unsafe {
                let ui = ctx.controller.$method();
                ctx.apply_ui(engine, ui);
            });
        }
    };
}

engine_ui_cb!(on_focus_out, focus_out);
engine_ui_cb!(on_reset, reset);
engine_ui_cb!(on_page_up, page_up);
engine_ui_cb!(on_page_down, page_down);
engine_ui_cb!(on_cursor_up, cursor_up);
engine_ui_cb!(on_cursor_down, cursor_down);

unsafe extern "C" fn on_bus_disconnected(_bus: *mut c_void, _user_data: gpointer) {
    tracing::info!("IBus daemon disconnected; exiting");
    unsafe { ibus_quit() };
}

unsafe extern "C" fn on_unix_signal(_user_data: gpointer) -> gboolean {
    tracing::info!("received termination signal; exiting");
    unsafe { ibus_quit() };
    GFALSE
}

unsafe extern "C" fn on_create_engine(
    _factory: *mut IBusFactory,
    engine_name: *const c_char,
    user_data: gpointer,
) -> *mut IBusEngine {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let fctx = &*user_data.cast::<FactoryContext>();
        let name_ptr = if engine_name.is_null() {
            ENGINE_NAME.as_ptr()
        } else {
            engine_name
        };
        let id = fctx.next_id.fetch_add(1, Ordering::Relaxed);
        let obj_path = to_cstring(&format!("/org/freedesktop/IBus/WeType/Engine/{id}"));

        let engine = ibus_engine_new(name_ptr, obj_path.as_ptr(), fctx.connection);
        if engine.is_null() {
            tracing::error!("ibus_engine_new returned NULL");
            return ptr::null_mut();
        }

        let ectx = attach_object_data(
            engine.cast(),
            c"wetype-engine-ctx",
            Box::new(EngineContext::new(Arc::clone(&fctx.runtime))),
        )
        .cast();

        let signals: [(&CStr, *const ()); 13] = [
            (c"process-key-event", on_process_key_event as *const ()),
            (c"focus-in", on_focus_in as *const ()),
            (c"enable", on_focus_in as *const ()),
            (c"focus-out", on_focus_out as *const ()),
            (c"disable", on_focus_out as *const ()),
            (c"reset", on_reset as *const ()),
            (c"page-up", on_page_up as *const ()),
            (c"page-down", on_page_down as *const ()),
            (c"cursor-up", on_cursor_up as *const ()),
            (c"cursor-down", on_cursor_down as *const ()),
            (c"candidate-clicked", on_candidate_clicked as *const ()),
            (c"property-activate", on_property_activate as *const ()),
            (c"destroy", on_destroy as *const ()),
        ];
        for (sig, cb) in signals {
            connect_signal(engine.cast(), sig, cb, ectx);
        }

        tracing::debug!(
            engine_name = %CStr::from_ptr(name_ptr).to_string_lossy(),
            id,
            "created IBusEngine instance"
        );
        // Return the floating reference directly; IBusFactory sinks it.
        engine
    }))
    .unwrap_or(ptr::null_mut())
}

unsafe extern "C" fn on_process_key_event(
    engine: *mut IBusEngine,
    keyval: guint,
    _keycode: guint,
    state: guint,
    user_data: gpointer,
) -> gboolean {
    with_ctx(user_data, GFALSE, |ctx| unsafe {
        let outcome = ctx
            .controller
            .process_key(keys::translate_key_event(keyval, state));
        ctx.apply_ui(engine, outcome.ui);
        if outcome.handled { GTRUE } else { GFALSE }
    })
}

unsafe extern "C" fn on_focus_in(engine: *mut IBusEngine, user_data: gpointer) {
    with_ctx(user_data, (), |ctx| unsafe {
        let mut ui = ctx.controller.focus_in();
        // Sync property labels in-memory before RegisterProperties to avoid
        // sending stale labels followed immediately by 3 UpdateProperty calls.
        if let Some(status) = ui.status.take() {
            ctx.sync_properties(status, None);
        }
        ibus_engine_register_properties(engine, ctx.prop_list.as_ptr());
        ctx.apply_ui(engine, ui);
    });
}

unsafe extern "C" fn on_candidate_clicked(
    engine: *mut IBusEngine,
    index: guint,
    button: guint,
    _state: guint,
    user_data: gpointer,
) {
    if button != 1 {
        return;
    }
    with_ctx(user_data, (), |ctx| unsafe {
        let ui = ctx.controller.select_candidate_in_page(index as usize);
        ctx.apply_ui(engine, ui);
    });
}

unsafe extern "C" fn on_property_activate(
    engine: *mut IBusEngine,
    prop_name: *const c_char,
    _prop_state: guint,
    user_data: gpointer,
) {
    if prop_name.is_null() {
        return;
    }
    with_ctx(user_data, (), |ctx| unsafe {
        let name = CStr::from_ptr(prop_name);
        let ui = if name == PROP_INPUT_MODE {
            ctx.controller.toggle_ascii_mode()
        } else if name == PROP_PUNCTUATION {
            ctx.controller.toggle_punctuation()
        } else if name == PROP_TRADITIONAL {
            ctx.controller.toggle_traditional()
        } else {
            return;
        };
        ctx.apply_ui(engine, ui);
    });
}

unsafe extern "C" fn on_destroy(_engine: *mut IBusEngine, user_data: gpointer) {
    with_ctx(user_data, (), |ctx| ctx.controller.close());
}
