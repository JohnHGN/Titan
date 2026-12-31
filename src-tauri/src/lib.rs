mod asr;
mod audio;
mod config;
mod injector;
mod logger;
mod model_manager;
mod text_processor;
mod voice_commands;
mod wake_word;
#[cfg(target_os = "macos")]
mod window_mac;
#[cfg(windows)]
pub mod window_win;

use asr::{ActiveLangEvent, AsrEngine, OrbPhase};
use config::{is_portable_mode, AppConfig, DictationLang, ModelPack};
use model_manager::{ensure_models_ready, get_model_status, is_pack_cached, ModelStatus};
use serde::Serialize;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
#[cfg(not(windows))]
use tauri::PhysicalPosition;
use tauri::{AppHandle, Emitter, Manager, PhysicalSize, RunEvent, State, WebviewWindow};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartExt};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const TRAY_ID: &str = "titan-tray";
const IDLE_ICON_BYTES: &[u8] = include_bytes!("../icons/tray-idle.png");
const ACTIVE_ICON_BYTES: &[u8] = include_bytes!("../icons/tray-active.png");
const UPDATE_API_URL: &str = "https://api.github.com/repos/JohnHGN/Titan/releases/latest";

/// Only set to `true` when the user explicitly clicks Quit (Tray/Settings) so accidental
/// `Alt+F4`, window close, or WebView glitches can never silently exit Titan.
static ALLOW_EXIT: AtomicBool = AtomicBool::new(false);

struct TrayLangItems {
    fa: CheckMenuItem<tauri::Wry>,
    en: CheckMenuItem<tauri::Wry>,
    auto: CheckMenuItem<tauri::Wry>,
}

/// Managed BEFORE `.setup()` on `tauri::Builder::default()` so no WebView2 window can ever hit
/// `"state not managed for field state"` during parallel startup initialization.
struct AppState {
    config: Mutex<AppConfig>,
    engine: Mutex<Option<AsrEngine>>,
    active_hotkey: Mutex<Option<Shortcut>>,
    active_lang_hotkey: Mutex<Option<Shortcut>>,
    tray_lang_items: Mutex<Option<TrayLangItems>>,
    downloading: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Serialize)]
struct StatusPayload {
    version: String,
    listening: bool,
    standby_mic_active: bool,
    downloading: bool,
    portable: bool,
    config: AppConfig,
    models: ModelStatus,
}

#[derive(Debug, Clone, Serialize)]
struct UpdateCheckResult {
    status: String, // "up_to_date" | "update_available" | "error"
    current_version: String,
    latest_version: Option<String>,
    release_url: Option<String>,
    message: Option<String>,
}

fn apply_transparent_glass_window(win: &WebviewWindow) {
    // Windows transparency & pure frameless WS_POPUP setup are applied once inside
    // `window_win::apply_no_activate_orb` / `apply_tool_window` / `apply_click_through_pill`.
    let _ = win;
    #[cfg(target_os = "macos")]
    {
        let _ = window_vibrancy::apply_vibrancy(
            win,
            window_vibrancy::NSVisualEffectMaterial::HudWindow,
            None,
            Some(18.0),
        );
    }
}

fn configure_platform_windows(app: &AppHandle, cfg: &AppConfig) {
    let canvas = AppConfig::ORB_CANVAS_SIZE;

    if let Some(orb) = app.get_webview_window("orb") {
        let scale = orb.scale_factor().unwrap_or(1.0);
        let phys_size = (canvas as f64 * scale).round() as i32;
        let _ = orb.set_size(PhysicalSize::new(phys_size as u32, phys_size as u32));

        #[cfg(windows)]
        if let Ok(hwnd) = orb.hwnd() {
            let raw = hwnd.0 as isize;
            window_win::apply_no_activate_orb(raw);
            let (x, y) = match (cfg.orb_x, cfg.orb_y) {
                (Some(px), Some(py)) => window_win::clamp_to_monitor(px, py, phys_size, phys_size),
                _ => window_win::default_orb_position(phys_size),
            };
            window_win::move_no_activate(raw, x, y);
        }

        #[cfg(target_os = "macos")]
        if let Ok(ns) = orb.ns_window() {
            window_mac::apply_no_activate_orb(ns);
        }

        #[cfg(not(windows))]
        if let (Some(px), Some(py)) = (cfg.orb_x, cfg.orb_y) {
            let _ = orb.set_position(PhysicalPosition::new(px, py));
        }

        let _ = orb.show();
    }

    if let Some(settings) = app.get_webview_window("settings") {
        #[cfg(windows)]
        if let Ok(hwnd) = settings.hwnd() {
            window_win::apply_tool_window(hwnd.0 as isize);
        }
        apply_transparent_glass_window(&settings);
    }

    if let Some(about) = app.get_webview_window("about") {
        #[cfg(windows)]
        if let Ok(hwnd) = about.hwnd() {
            window_win::apply_tool_window(hwnd.0 as isize);
        }
        apply_transparent_glass_window(&about);
    }

    if let Some(pill) = app.get_webview_window("pill") {
        let _ = pill.set_ignore_cursor_events(true);
        #[cfg(windows)]
        if let Ok(hwnd) = pill.hwnd() {
            window_win::apply_click_through_pill(hwnd.0 as isize);
        }
        #[cfg(target_os = "macos")]
        if let Ok(ns) = pill.ns_window() {
            window_mac::apply_click_through_pill(ns);
        }
        apply_transparent_glass_window(&pill);
    }
}

fn position_pill_near_orb(app: &AppHandle) {
    let (Some(orb), Some(pill)) = (app.get_webview_window("orb"), app.get_webview_window("pill"))
    else {
        return;
    };
    #[cfg(windows)]
    if let (Ok(oh), Ok(ph)) = (orb.hwnd(), pill.hwnd()) {
        if let (Some((ox, oy, ow, oh_px)), Some((_, _, pw, ph_px))) = (
            window_win::get_window_rect(oh.0 as isize),
            window_win::get_window_rect(ph.0 as isize),
        ) {
            let px = ox + (ow - pw) / 2;
            let mut py = oy - ph_px + 12;
            if let Some((_, top, _, _)) = window_win::monitor_work_area_for(ox, oy) {
                if py < top + 2 {
                    py = oy + oh_px - 12;
                }
            }
            let (cx, cy) = window_win::clamp_to_monitor(px, py, pw, ph_px);
            window_win::move_no_activate(ph.0 as isize, cx, cy);
        }
    }
    #[cfg(not(windows))]
    if let (Ok(opos), Ok(osize), Ok(psize)) =
        (orb.outer_position(), orb.outer_size(), pill.outer_size())
    {
        let px = opos.x + (osize.width as i32 - psize.width as i32) / 2;
        let py = (opos.y - psize.height as i32 + 12).max(8);
        let _ = pill.set_position(PhysicalPosition::new(px, py));
    }
}

fn position_settings_near_orb(app: &AppHandle) {
    let (Some(orb), Some(settings)) = (
        app.get_webview_window("orb"),
        app.get_webview_window("settings"),
    ) else {
        return;
    };
    #[cfg(windows)]
    if let (Ok(oh), Ok(sh)) = (orb.hwnd(), settings.hwnd()) {
        if let (Some((ox, oy, ow, oh_px)), Some((_, _, sw, sh_px))) = (
            window_win::get_window_rect(oh.0 as isize),
            window_win::get_window_rect(sh.0 as isize),
        ) {
            let mut sx = ox + (ow - sw) / 2;
            let mut sy = oy - sh_px + 8;
            if let Some((left, top, right, bottom)) =
                window_win::monitor_work_area_for(ox + ow / 2, oy + oh_px / 2)
            {
                if sy < top + 4 {
                    sy = oy + oh_px - 8;
                }
                if sy + sh_px > bottom - 4 {
                    sy = (bottom - sh_px - 4).max(top + 4);
                }
                sx = sx.clamp(left + 4, (right - sw - 4).max(left + 4));
            }
            // Move purely via Win32 SetWindowPos without calling tao::set_size (preserves WS_POPUP).
            window_win::move_no_activate(sh.0 as isize, sx, sy);
        }
    }
    #[cfg(not(windows))]
    if let (Ok(opos), Ok(osize), Ok(ssize)) =
        (orb.outer_position(), orb.outer_size(), settings.outer_size())
    {
        let sx = (opos.x + (osize.width as i32 - ssize.width as i32) / 2).max(8);
        let sy = (opos.y - ssize.height as i32 + 8).max(8);
        let _ = settings.set_position(PhysicalPosition::new(sx, sy));
    }
}

fn update_tray_checkmarks(app: &AppHandle, lang: DictationLang) {
    if let Ok(guard) = app.state::<AppState>().tray_lang_items.lock() {
        if let Some(items) = guard.as_ref() {
            let _ = items.fa.set_checked(lang == DictationLang::Fa);
            let _ = items.en.set_checked(lang == DictationLang::En);
            let _ = items.auto.set_checked(lang == DictationLang::Auto);
        }
    }
}

fn update_tray_visual(app: &AppHandle, phase: &OrbPhase) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let active = matches!(phase, OrbPhase::Listening | OrbPhase::Finalizing);
    let bytes = if active {
        ACTIVE_ICON_BYTES
    } else {
        IDLE_ICON_BYTES
    };
    if let Ok(img) = Image::from_bytes(bytes) {
        let _ = tray.set_icon(Some(img));
    }
    let lang = app
        .state::<AppState>()
        .config
        .lock()
        .map(|c| c.language)
        .unwrap_or(DictationLang::Fa);
    let lang_badge = match lang {
        DictationLang::Fa => "FA",
        DictationLang::En => "EN",
        DictationLang::Auto => "AUTO",
    };
    let tip = match phase {
        OrbPhase::Idle => format!("Titan [{lang_badge}] — Ready"),
        OrbPhase::Downloading => "Titan — Downloading language pack...".to_string(),
        OrbPhase::Loading => "Titan — Preparing voice engine...".to_string(),
        OrbPhase::Listening => format!("Titan [{lang_badge}] — Listening..."),
        OrbPhase::Finalizing => "Titan — Finalizing...".to_string(),
        OrbPhase::Error => "Titan — Attention needed".to_string(),
    };
    let _ = tray.set_tooltip(Some(tip));
}

fn is_engine_listening(app: &AppHandle) -> bool {
    app.state::<AppState>()
        .engine
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|e| e.is_listening()))
        .unwrap_or(false)
}

fn spawn_model_download(
    app: AppHandle,
    state_downloading: Arc<AtomicBool>,
    pack: ModelPack,
    need_lid: bool,
    auto_preload: bool,
) {
    if state_downloading.swap(true, Ordering::SeqCst) {
        return;
    }
    let label = if need_lid { "auto" } else { pack.id() };
    let _ = app.emit(
        "orb-state",
        asr::StateEvent {
            phase: OrbPhase::Downloading,
            message: None,
            lang: label.to_string(),
        },
    );
    update_tray_visual(&app, &OrbPhase::Downloading);

    tauri::async_runtime::spawn(async move {
        let result = ensure_models_ready(&app, pack, need_lid).await;
        state_downloading.store(false, Ordering::SeqCst);
        match result {
            Ok(_) => {
                let _ = app.emit("model-status-changed", get_model_status());
                let _ = app.emit(
                    "orb-state",
                    asr::StateEvent {
                        phase: OrbPhase::Idle,
                        message: None,
                        lang: label.to_string(),
                    },
                );
                update_tray_visual(&app, &OrbPhase::Idle);
                if auto_preload {
                    if let Ok(guard) = app.state::<AppState>().engine.lock() {
                        if let Some(eng) = guard.as_ref() {
                            eng.preload(pack, need_lid);
                        }
                    }
                }
            }
            Err(err) => {
                log::error!("Model download failed: {err}");
                let _ = app.emit(
                    "model-progress",
                    model_manager::ModelProgressEvent {
                        lang: label.to_string(),
                        file: String::new(),
                        stage: "error".to_string(),
                        progress: 0.0,
                        downloaded: 0,
                        total: 0,
                        message: Some(err.clone()),
                    },
                );
                let _ = app.emit(
                    "orb-state",
                    asr::StateEvent {
                        phase: OrbPhase::Error,
                        message: Some(err),
                        lang: label.to_string(),
                    },
                );
                update_tray_visual(&app, &OrbPhase::Error);
            }
        }
    });
}

fn do_toggle_listening(app: &AppHandle) {
    let st = app.state::<AppState>();
    let cfg = st.config.lock().map(|c| c.clone()).unwrap_or_default();
    let active = is_engine_listening(app);

    if active {
        if let Ok(mut guard) = st.engine.lock() {
            if let Some(eng) = guard.as_mut() {
                eng.stop();
            }
        }
        return;
    }

    let pack = cfg.preferred_pack();
    let need_lid = cfg.needs_lid();
    if !is_pack_cached(pack, need_lid) {
        spawn_model_download(app.clone(), st.downloading.clone(), pack, need_lid, true);
        return;
    }

    position_pill_near_orb(app);
    if let Ok(mut guard) = st.engine.lock() {
        if let Some(eng) = guard.as_mut() {
            eng.start(cfg);
        }
    }
}

/// Non-blocking language switch: broadcasts immediately so UI never stalls, then persists
/// config and hot-switches/preloads the ASR engine on background threads.
fn apply_language_switch(app: &AppHandle, lang: DictationLang) {
    let st = app.state::<AppState>();
    let updated = {
        let Ok(mut cur) = st.config.lock() else {
            return;
        };
        cur.language = lang;
        cur.clone()
    };

    let pack = updated.preferred_pack();
    let need_lid = updated.needs_lid();
    let effective = match lang {
        DictationLang::En => "en",
        DictationLang::Fa => "fa",
        DictationLang::Auto => "fa",
    };

    let payload = ActiveLangEvent {
        mode: lang.id().to_string(),
        effective: effective.to_string(),
        flash: true,
    };

    let _ = app.emit("dictation-language-changed", payload.clone());
    let _ = app.emit("active-language-changed", payload);
    let _ = app.emit("config-changed", updated.clone());
    update_tray_checkmarks(app, lang);
    update_tray_visual(
        app,
        &if is_engine_listening(app) {
            OrbPhase::Listening
        } else {
            OrbPhase::Idle
        },
    );

    let cfg_to_save = updated.clone();
    let app_bg = app.clone();
    let dl_flag = st.downloading.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = cfg_to_save.save();
        if !is_pack_cached(pack, need_lid) {
            spawn_model_download(app_bg, dl_flag, pack, need_lid, true);
            return;
        }
        if let Ok(guard) = app_bg.state::<AppState>().engine.lock() {
            if let Some(eng) = guard.as_ref() {
                eng.set_wake_config(cfg_to_save.clone());
                if eng.is_listening() {
                    eng.switch_live(cfg_to_save);
                } else {
                    eng.preload(pack, need_lid);
                }
            }
        }
    });
}

fn do_flip_fa_en(app: &AppHandle) {
    let current = app
        .state::<AppState>()
        .config
        .lock()
        .map(|c| c.language)
        .unwrap_or(DictationLang::Fa);
    let next = match current {
        DictationLang::Fa => DictationLang::En,
        DictationLang::En => DictationLang::Fa,
        DictationLang::Auto => DictationLang::En,
    };
    apply_language_switch(app, next);
}

fn register_single_hotkey(
    app: &AppHandle,
    slot: &Mutex<Option<Shortcut>>,
    hotkey_str: &str,
) -> Result<Shortcut, String> {
    let shortcut = Shortcut::from_str(hotkey_str)
        .map_err(|e| format!("Invalid shortcut '{hotkey_str}': {e}"))?;
    let mgr = app.global_shortcut();
    let prev_opt = slot.lock().ok().and_then(|g| *g);
    if prev_opt == Some(shortcut) {
        return Ok(shortcut);
    }
    if let Some(old) = prev_opt {
        let _ = mgr.unregister(old);
    }
    if let Err(e) = mgr.register(shortcut) {
        if let Some(old) = prev_opt {
            let _ = mgr.register(old);
        }
        return Err(format!("Could not register shortcut '{hotkey_str}': {e}"));
    }
    if let Ok(mut prev) = slot.lock() {
        *prev = Some(shortcut);
    }
    log::info!("Registered global shortcut: {hotkey_str}");
    Ok(shortcut)
}

#[tauri::command]
fn get_status(app: AppHandle, state: State<'_, AppState>) -> StatusPayload {
    let config = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    let standby_mic_active = state
        .engine
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|e| e.is_standby_mic_active()))
        .unwrap_or(false);
    StatusPayload {
        version: app.package_info().version.to_string(),
        listening: is_engine_listening(&app),
        standby_mic_active,
        downloading: state.downloading.load(Ordering::SeqCst),
        portable: is_portable_mode(),
        config,
        models: get_model_status(),
    }
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config.lock().map(|c| c.clone()).unwrap_or_default()
}

/// Dedicated ultra-light persistence command for orb size:
/// - Updates ONLY `orb_size` in memory and writes JSON asynchronously on a background thread.
/// - NEVER calls `set_size()`, `SetWindowPos`, hotkey registration, TinyASR/VAD reload,
///   microphone rebinding, window vibrancy, or broadcasts a full `config-changed` event.
#[tauri::command]
async fn save_orb_size(app: AppHandle, size: u32) -> Result<u32, String> {
    let clamped = size.clamp(32, 84);
    let snapshot = {
        let st = app.state::<AppState>();
        let mut guard = st
            .config
            .lock()
            .map_err(|_| "Config lock poisoned".to_string())?;
        if guard.orb_size == clamped {
            return Ok(clamped);
        }
        guard.orb_size = clamped;
        guard.clone()
    };
    tauri::async_runtime::spawn_blocking(move || snapshot.save())
        .await
        .map_err(|e| format!("Orb size save task failed: {e}"))??;
    Ok(clamped)
}

#[tauri::command]
async fn set_dictation_language(app: AppHandle, lang: DictationLang) {
    apply_language_switch(&app, lang);
}

#[tauri::command]
async fn cycle_dictation_language(app: AppHandle) {
    do_flip_fa_en(&app);
}

/// Async non-blocking config save: runs hotkey registration, Windows Registry autostart,
/// disk I/O, and engine reconfiguration off the UI thread so Settings never freezes.
#[tauri::command]
async fn save_config(app: AppHandle, mut next: AppConfig) -> Result<AppConfig, String> {
    next.sanitize();
    let app_bg = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<AppConfig, String> {
        let st = app_bg.state::<AppState>();
        let prev = st.config.lock().map(|c| c.clone()).unwrap_or_default();

        if next.hotkey != prev.hotkey {
            register_single_hotkey(&app_bg, &st.active_hotkey, &next.hotkey)?;
        }
        if next.lang_hotkey != prev.lang_hotkey {
            register_single_hotkey(&app_bg, &st.active_lang_hotkey, &next.lang_hotkey)?;
        }

        if next.start_with_windows != prev.start_with_windows {
            let al = app_bg.autolaunch();
            let res = if next.start_with_windows {
                al.enable()
            } else {
                al.disable()
            };
            if let Err(e) = res {
                log::warn!("Autostart update warning: {e}");
            }
        }

        next.save()?;
        if let Ok(mut cur) = st.config.lock() {
            *cur = next.clone();
        }

        if next.language != prev.language
            || next.use_pure_persian_model != prev.use_pure_persian_model
        {
            apply_language_switch(&app_bg, next.language);
        } else {
            if next.wake_word_enabled != prev.wake_word_enabled
                || next.wake_word_auto_stop_secs != prev.wake_word_auto_stop_secs
                || next.microphone != prev.microphone
            {
                if let Ok(guard) = app_bg.state::<AppState>().engine.lock() {
                    if let Some(eng) = guard.as_ref() {
                        eng.set_wake_config(next.clone());
                    }
                }
            }
            let _ = app_bg.emit("config-changed", next.clone());
        }

        Ok(next)
    })
    .await
    .map_err(|e| format!("Config task panicked: {e}"))?
}

/// Async microphone enumeration so WASAPI never blocks Settings rendering.
#[tauri::command]
async fn list_microphones() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(audio::list_input_devices)
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn toggle_listening(app: AppHandle) {
    do_toggle_listening(&app);
}

#[tauri::command]
fn stop_listening(state: State<'_, AppState>) {
    if let Ok(mut guard) = state.engine.lock() {
        if let Some(eng) = guard.as_mut() {
            eng.stop();
        }
    }
}

#[tauri::command]
async fn get_model_status_cmd() -> ModelStatus {
    tauri::async_runtime::spawn_blocking(get_model_status)
        .await
        .unwrap_or_else(|_| get_model_status())
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let is_vis = win.is_visible().unwrap_or(false);
        if is_vis {
            let _ = win.hide();
            return;
        }
        position_settings_near_orb(&app);
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
fn close_settings(app: AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn update_pill_visibility(app: AppHandle, visible: bool) {
    if let Some(pill) = app.get_webview_window("pill") {
        if visible {
            position_pill_near_orb(&app);
            #[cfg(windows)]
            if let Ok(hwnd) = pill.hwnd() {
                window_win::keep_topmost_no_activate(hwnd.0 as isize);
            }
            let _ = pill.show();
        } else {
            let _ = pill.hide();
        }
    }
}

#[tauri::command]
fn begin_orb_drag(window: WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        window_win::begin_drag(hwnd.0 as isize);
    }
    #[cfg(not(windows))]
    let _ = window;
}

#[tauri::command]
fn update_orb_drag(app: AppHandle, window: WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        let _ = window_win::update_drag(hwnd.0 as isize);
        position_pill_near_orb(&app);
    }
    #[cfg(not(windows))]
    let _ = (app, window);
}

#[tauri::command]
fn end_orb_drag(app: AppHandle, window: WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        if let Some((x, y)) = window_win::end_drag(hwnd.0 as isize) {
            let app_bg = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Ok(mut cfg) = app_bg.state::<AppState>().config.lock() {
                    cfg.orb_x = Some(x);
                    cfg.orb_y = Some(y);
                    let _ = cfg.save();
                }
            });
        }
        position_pill_near_orb(&app);
    }
    #[cfg(not(windows))]
    let _ = (app, window);
}

#[tauri::command]
fn reset_orb_position(app: AppHandle) {
    let phys_size = if let Some(orb) = app.get_webview_window("orb") {
        let scale = orb.scale_factor().unwrap_or(1.0);
        (AppConfig::ORB_CANVAS_SIZE as f64 * scale).round() as i32
    } else {
        AppConfig::ORB_CANVAS_SIZE
    };
    if let Some(orb) = app.get_webview_window("orb") {
        #[cfg(windows)]
        if let Ok(hwnd) = orb.hwnd() {
            let (x, y) = window_win::default_orb_position(phys_size);
            window_win::move_no_activate(hwnd.0 as isize, x, y);
            let app_bg = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Ok(mut cfg) = app_bg.state::<AppState>().config.lock() {
                    cfg.orb_x = Some(x);
                    cfg.orb_y = Some(y);
                    let _ = cfg.save();
                }
            });
        }
        #[cfg(not(windows))]
        {
            let _ = phys_size;
            let _ = orb.set_position(PhysicalPosition::new(120, 120));
        }
    }
    position_pill_near_orb(&app);
}

#[derive(Debug, Clone, Serialize)]
struct AboutInfoPayload {
    version: String,
    os_version: String,
    active_model: String,
    active_language: String,
    microphone: String,
    portable: bool,
    hotkey: String,
    lang_hotkey: String,
    ui_language: String,
    diagnostics_text: String,
}

fn build_about_info(app: &AppHandle) -> AboutInfoPayload {
    let version = app.package_info().version.to_string();
    let cfg = app
        .state::<AppState>()
        .config
        .lock()
        .map(|c| c.clone())
        .unwrap_or_default();
    let portable = is_portable_mode();
    let active_model = cfg.preferred_pack().id().to_string();
    let active_language = cfg.language.id().to_uppercase();
    let microphone = cfg
        .microphone
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "System Default".to_string());
    #[cfg(windows)]
    let os_version = window_win::os_version_string();
    #[cfg(not(windows))]
    let os_version = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);

    let mode_label = if portable { "Portable" } else { "Installed" };
    let wake_diag = app
        .state::<AppState>()
        .engine
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|e| e.wake_diagnostics(cfg.wake_word_enabled)))
        .unwrap_or(asr::WakeDiagnostics {
            enabled: cfg.wake_word_enabled,
            standby_mic_active: false,
            last_heard_wake_sample: String::new(),
        });
    let last_wake_str = if wake_diag.last_heard_wake_sample.is_empty() {
        "(none)".to_string()
    } else {
        wake_diag.last_heard_wake_sample.clone()
    };
    let log_path = logger::log_file_path().to_string_lossy().to_string();
    let health = if logger::has_recent_errors() {
        "Warnings/Errors found in log"
    } else {
        "Healthy (0 recent errors)"
    };
    let tail = logger::tail_lines(10);
    let tail_block = if tail.is_empty() {
        String::new()
    } else {
        format!("\n--- Recent Log ---\n{}", tail.join("\n"))
    };
    // Never mention internal engine crate name in user-facing UI or diagnostics.
    let diagnostics_text = format!(
        "Titan v{version} ({mode_label})\nOS: {os_version}\nModel: {active_model}\nDictation Language: {active_language}\nMicrophone: {microphone}\nWake Word: enabled={}, standby_mic_active={}, last_heard=\"{last_wake_str}\"\nHealth: {health}\nLog File: {log_path}{tail_block}",
        wake_diag.enabled, wake_diag.standby_mic_active
    );

    AboutInfoPayload {
        version,
        os_version,
        active_model,
        active_language,
        microphone,
        portable,
        hotkey: cfg.hotkey,
        lang_hotkey: cfg.lang_hotkey,
        ui_language: match cfg.ui_language {
            config::UiLang::Fa => "fa".to_string(),
            config::UiLang::En => "en".to_string(),
        },
        diagnostics_text,
    }
}

#[tauri::command]
fn get_about_info(app: AppHandle) -> AboutInfoPayload {
    build_about_info(&app)
}

fn parse_semver(s: &str) -> (u64, u64, u64) {
    let clean = s.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split(['.', '-', '+']);
    let major = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

/// Interactive update checker for the About Titan window (checks latest release metadata).
#[tauri::command]
async fn check_for_updates(app: AppHandle) -> UpdateCheckResult {
    let current = app.package_info().version.to_string();
    let client = match reqwest::Client::builder()
        .user_agent(format!("Titan/{current} (Valhalla)"))
        .timeout(std::time::Duration::from_secs(6))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return UpdateCheckResult {
                status: "error".to_string(),
                current_version: current,
                latest_version: None,
                release_url: None,
                message: Some(e.to_string()),
            };
        }
    };

    match client.get(UPDATE_API_URL).send().await {
        Ok(resp) if resp.status().is_success() => match resp.text().await {
            Ok(body) => match serde_json::from_str::<serde_json::Value>(&body) {
                Ok(json) => {
                    let tag = json
                        .get("tag_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim_start_matches(['v', 'V'])
                        .to_string();
                    let html_url = json
                        .get("html_url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    if !tag.is_empty() && parse_semver(&tag) > parse_semver(&current) {
                        UpdateCheckResult {
                            status: "update_available".to_string(),
                            current_version: current,
                            latest_version: Some(tag),
                            release_url: html_url,
                            message: None,
                        }
                    } else {
                        UpdateCheckResult {
                            status: "up_to_date".to_string(),
                            current_version: current.clone(),
                            latest_version: Some(if tag.is_empty() { current } else { tag }),
                            release_url: None,
                            message: None,
                        }
                    }
                }
                Err(e) => UpdateCheckResult {
                    status: "error".to_string(),
                    current_version: current,
                    latest_version: None,
                    release_url: None,
                    message: Some(format!("Invalid response: {e}")),
                },
            },
            Err(e) => UpdateCheckResult {
                status: "error".to_string(),
                current_version: current,
                latest_version: None,
                release_url: None,
                message: Some(e.to_string()),
            },
        },
        Ok(resp) if resp.status().as_u16() == 404 => UpdateCheckResult {
            status: "up_to_date".to_string(),
            current_version: current.clone(),
            latest_version: Some(current),
            release_url: None,
            message: None,
        },
        Ok(resp) => UpdateCheckResult {
            status: "error".to_string(),
            current_version: current,
            latest_version: None,
            release_url: None,
            message: Some(format!("HTTP {}", resp.status())),
        },
        Err(e) => UpdateCheckResult {
            status: "error".to_string(),
            current_version: current,
            latest_version: None,
            release_url: None,
            message: Some(e.to_string()),
        },
    }
}

#[tauri::command]
fn open_about(app: AppHandle) {
    if let Some(settings) = app.get_webview_window("settings") {
        let _ = settings.hide();
    }
    if let Some(win) = app.get_webview_window("about") {
        let already_visible = win.is_visible().unwrap_or(false);
        if !already_visible {
            #[cfg(windows)]
            if let (Some(orb), Ok(ah)) = (app.get_webview_window("orb"), win.hwnd()) {
                if let Ok(oh) = orb.hwnd() {
                    if let Some((ox, oy, ow, oh_px)) = window_win::get_window_rect(oh.0 as isize) {
                        window_win::center_on_monitor_for(ah.0 as isize, ox + ow / 2, oy + oh_px / 2);
                    }
                }
            }
            #[cfg(not(windows))]
            let _ = win.center();
        }
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
fn close_about(app: AppHandle) {
    if let Some(win) = app.get_webview_window("about") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn open_external_link(url: String) -> Result<(), String> {
    let allowed = url == "https://www.valhallahq.ir"
        || url == "https://t.me/valhalla_hq"
        || url == "https://t.me/Valhalla_Guard"
        || url.starts_with("https://github.com/JohnHGN/Titan/releases")
        || url.starts_with("https://github.com/AstroMHGN/Titan/releases");
    if !allowed {
        return Err("Blocked disallowed external URL".to_string());
    }
    #[cfg(windows)]
    {
        window_win::open_external_url(&url)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&url)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&url)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[tauri::command]
fn log_frontend_error(source: String, message: String) {
    logger::log_error(&format!("[Frontend/{source}] {message}"));
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    ALLOW_EXIT.store(true, Ordering::SeqCst);
    logger::log_info("User requested Quit from UI");
    app.exit(0);
}

fn setup_tray(app: &AppHandle, initial_lang: DictationLang) -> tauri::Result<()> {
    let toggle_item = MenuItem::with_id(app, "toggle", "Toggle Listening", true, None::<&str>)?;
    let sep_lang = PredefinedMenuItem::separator(app)?;
    let lang_fa = CheckMenuItem::with_id(
        app,
        "lang_fa",
        "Language: فارسی (FA)",
        true,
        initial_lang == DictationLang::Fa,
        None::<&str>,
    )?;
    let lang_en = CheckMenuItem::with_id(
        app,
        "lang_en",
        "Language: English (EN)",
        true,
        initial_lang == DictationLang::En,
        None::<&str>,
    )?;
    let lang_auto = CheckMenuItem::with_id(
        app,
        "lang_auto",
        "Language: Auto (FA/EN)",
        true,
        initial_lang == DictationLang::Auto,
        None::<&str>,
    )?;
    let sep_mid = PredefinedMenuItem::separator(app)?;
    let settings_item = MenuItem::with_id(app, "settings", "Settings...", true, None::<&str>)?;
    let about_item = MenuItem::with_id(app, "about", "About Titan...", true, None::<&str>)?;
    let reset_item = MenuItem::with_id(app, "reset_pos", "Reset Orb Position", true, None::<&str>)?;
    let sep_end = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Titan", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle_item,
            &sep_lang,
            &lang_fa,
            &lang_en,
            &lang_auto,
            &sep_mid,
            &settings_item,
            &about_item,
            &reset_item,
            &sep_end,
            &quit_item,
        ],
    )?;

    if let Ok(mut guard) = app.state::<AppState>().tray_lang_items.lock() {
        *guard = Some(TrayLangItems {
            fa: lang_fa.clone(),
            en: lang_en.clone(),
            auto: lang_auto.clone(),
        });
    }

    let icon = Image::from_bytes(IDLE_ICON_BYTES)?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Titan — Ready")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "toggle" => do_toggle_listening(app),
            "lang_fa" => apply_language_switch(app, DictationLang::Fa),
            "lang_en" => apply_language_switch(app, DictationLang::En),
            "lang_auto" => apply_language_switch(app, DictationLang::Auto),
            "settings" => open_settings(app.clone()),
            "about" => open_about(app.clone()),
            "reset_pos" => reset_orb_position(app.clone()),
            "quit" => {
                ALLOW_EXIT.store(true, Ordering::SeqCst);
                logger::log_info("User requested Quit from System Tray");
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                do_toggle_listening(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init();
    logger::install_panic_hook();

    logger::log_info(&format!(
        "Starting Titan v{} (portable={}, log={})",
        env!("CARGO_PKG_VERSION"),
        is_portable_mode(),
        logger::log_file_path().display()
    ));

    let cfg = AppConfig::load();
    let initial_lang = cfg.language;
    let initial_pack = cfg.preferred_pack();
    let initial_need_lid = cfg.needs_lid();
    let initial_hotkey = cfg.hotkey.clone();
    let initial_lang_hotkey = cfg.lang_hotkey.clone();
    let downloading = Arc::new(AtomicBool::new(false));
    let downloading_setup = downloading.clone();
    let cfg_setup = cfg.clone();

    let app = tauri::Builder::default()
        .manage(AppState {
            config: Mutex::new(cfg),
            engine: Mutex::new(None),
            active_hotkey: Mutex::new(None),
            active_lang_hotkey: Mutex::new(None),
            tray_lang_items: Mutex::new(None),
            downloading,
        })
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![]),
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    let st = app.state::<AppState>();
                    let is_lang_sc = st
                        .active_lang_hotkey
                        .lock()
                        .ok()
                        .and_then(|g| *g)
                        .is_some_and(|s| s == *shortcut);
                    if is_lang_sc {
                        do_flip_fa_en(app);
                    } else {
                        do_toggle_listening(app);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let handle = app.handle().clone();
            let tray_handle = handle.clone();
            let pill_handle = handle.clone();
            let engine = AsrEngine::spawn(
                handle.clone(),
                cfg_setup.clone(),
                move |phase| {
                    update_tray_visual(&tray_handle, &phase);
                },
                move || {
                    position_pill_near_orb(&pill_handle);
                },
            );
            if let Ok(mut guard) = handle.state::<AppState>().engine.lock() {
                *guard = Some(engine);
            }

            configure_platform_windows(&handle, &cfg_setup);
            if let Err(e) = setup_tray(&handle, initial_lang) {
                log::warn!("Tray setup warning: {e}");
            }

            {
                let st = handle.state::<AppState>();
                if let Err(e) = register_single_hotkey(&handle, &st.active_hotkey, &initial_hotkey) {
                    log::warn!("Dictation hotkey error: {e}");
                }
                if let Err(e) =
                    register_single_hotkey(&handle, &st.active_lang_hotkey, &initial_lang_hotkey)
                {
                    log::warn!("Language hotkey error: {e}");
                }
            }

            if is_pack_cached(initial_pack, initial_need_lid) {
                if let Ok(guard) = handle.state::<AppState>().engine.lock() {
                    if let Some(eng) = guard.as_ref() {
                        eng.preload(initial_pack, initial_need_lid);
                    }
                }
            } else {
                spawn_model_download(
                    handle.clone(),
                    downloading_setup,
                    initial_pack,
                    initial_need_lid,
                    true,
                );
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            get_config,
            save_config,
            save_orb_size,
            set_dictation_language,
            cycle_dictation_language,
            list_microphones,
            toggle_listening,
            stop_listening,
            get_model_status_cmd,
            open_settings,
            close_settings,
            get_about_info,
            open_about,
            close_about,
            check_for_updates,
            open_external_link,
            update_pill_visibility,
            begin_orb_drag,
            update_orb_drag,
            end_orb_drag,
            reset_orb_position,
            log_frontend_error,
            quit_app,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                match window.label() {
                    "settings" | "about" => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    "orb" | "pill" => {
                        if !ALLOW_EXIT.load(Ordering::SeqCst) {
                            api.prevent_close();
                            logger::log_info(&format!(
                                "Prevented accidental close on '{}' window (use Quit to exit)",
                                window.label()
                            ));
                        }
                    }
                    _ => {}
                }
            }
        })
        .build(tauri::generate_context!());

    let app = match app {
        Ok(a) => a,
        Err(e) => {
            logger::log_error(&format!("Fatal error building Titan: {e}"));
            return;
        }
    };

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            if !ALLOW_EXIT.load(Ordering::SeqCst) {
                api.prevent_exit();
                logger::log_info("Prevented unexpected ExitRequested (staying alive in tray)");
            }
        }
        RunEvent::Exit => {
            logger::log_info("Titan shutting down cleanly");
            if let Some(mut eng) = app_handle
                .state::<AppState>()
                .engine
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                eng.shutdown();
            }
        }
        _ => {}
    });
}
