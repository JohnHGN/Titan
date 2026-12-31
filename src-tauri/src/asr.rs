use crate::audio::{AudioLevel, CaptureHandle};
use crate::config::{AppConfig, DictationLang, ModelPack, TypingMode};
use crate::injector::LiveInjector;
use crate::model_manager::{is_lid_cached, is_pack_cached, lid_path, pack_path, vad_path};
use crate::text_processor::process_text;
use crate::voice_commands::{parse_trailing_command, VoiceAction};
use crate::wake_word::{match_wake_word, PcmRingBuffer, WAKE_HARD_CAP_SAMPLES, WAKE_RING_CAPACITY};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tinyasr::lid::Model as LidModel;
use tinyasr::{Event, Models, Options, Session, Transcription, Vad, VadState, Word};

/// ~0.8 s of 16 kHz mono audio for `tinylid` auto language detection.
const LID_DETECT_SAMPLES: usize = 12_800;
const LID_MAX_SAMPLES: usize = 25_600; // 1.6 s fallback ceiling

/// Responsive Silero VAD wake-word standby tuning (~0-1% idle CPU).
const VAD_CHUNK_SAMPLES: usize = 512; // 32 ms @ 16 kHz
const VAD_SPEECH_PROB: f32 = 0.38; // responsive (0.35-0.45) for normal desktop mics
const WAKE_PRE_ROLL_SAMPLES: usize = 6_400; // 400 ms before onset so "تای..." / "Ti..." never clips
const WAKE_MIN_SPEECH_SAMPLES: usize = 3_200; // 200 ms minimum voiced speech
const WAKE_END_SILENCE_CHUNKS: usize = 12; // 384 ms silence ends isolated wake word
const WAKE_MAX_SPEECH_SAMPLES: usize = 28_800; // 1.8 s max wake window
const WAKE_ZERO_PAD_SAMPLES: usize = 6_400; // 400 ms trailing zero silence forces full ASR flush
const WAKE_PARTIAL_CHECK_INTERVAL: usize = 5; // check live partial every ~160 ms of speech
const WAKE_COOLDOWN: Duration = Duration::from_millis(1200); // 1.2 s post-stop cooldown

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbPhase {
    Idle,
    Downloading,
    Loading,
    Listening,
    Finalizing,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct StateEvent {
    pub phase: OrbPhase,
    pub message: Option<String>,
    pub lang: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActiveLangEvent {
    pub mode: String,
    pub effective: String,
    pub flash: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PillEvent {
    pub visible: bool,
    pub text: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceCommandEvent {
    pub action: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WakeDiagnostics {
    pub enabled: bool,
    pub standby_mic_active: bool,
    pub last_heard_wake_sample: String,
}

enum EngineCmd {
    Preload {
        pack: ModelPack,
        load_lid: bool,
    },
    Start {
        config: AppConfig,
        stop_flag: Arc<AtomicBool>,
    },
    SetWakeConfig {
        config: AppConfig,
    },
    Shutdown,
}

pub struct AsrEngine {
    cmd_tx: Sender<EngineCmd>,
    active_stop: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    pending_switch: Arc<Mutex<Option<AppConfig>>>,
    listening: Arc<AtomicBool>,
    standby_mic_active: Arc<AtomicBool>,
    last_heard_wake: Arc<Mutex<String>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl AsrEngine {
    pub fn spawn(
        app: AppHandle,
        initial_cfg: AppConfig,
        on_state_change: impl Fn(OrbPhase) + Send + Sync + 'static,
        on_before_listen: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCmd>();
        let active_stop = Arc::new(Mutex::new(None));
        let listening = Arc::new(AtomicBool::new(false));
        let standby_mic_active = Arc::new(AtomicBool::new(false));
        let last_heard_wake = Arc::new(Mutex::new(String::new()));
        let pending_switch = Arc::new(Mutex::new(None));

        let active_stop_w = active_stop.clone();
        let listening_w = listening.clone();
        let standby_w = standby_mic_active.clone();
        let last_heard_w = last_heard_wake.clone();
        let switch_w = pending_switch.clone();
        let state_cb = Arc::new(on_state_change);
        let before_listen_cb = Arc::new(on_before_listen);

        let worker = std::thread::Builder::new()
            .name("titan-asr-engine".to_string())
            .spawn(move || {
                // Supervisor loop: if an unexpected panic ever hits the ASR worker,
                // log to titan.log, wait 1s, and cleanly restart without killing Titan.
                let rx_arc = Arc::new(Mutex::new(cmd_rx));
                let cfg_slot = Arc::new(Mutex::new(initial_cfg));
                loop {
                    let app_i = app.clone();
                    let rx_i = rx_arc.clone();
                    let cfg_i = cfg_slot.clone();
                    let stop_i = active_stop_w.clone();
                    let list_i = listening_w.clone();
                    let stby_i = standby_w.clone();
                    let heard_i = last_heard_w.clone();
                    let sw_i = switch_w.clone();
                    let scb_i = state_cb.clone();
                    let blcb_i = before_listen_cb.clone();

                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                        let start_cfg = cfg_i.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        let rx_guard = rx_i.lock().unwrap_or_else(|e| e.into_inner());
                        engine_loop(
                            app_i,
                            start_cfg,
                            &rx_guard,
                            stop_i,
                            list_i,
                            stby_i,
                            heard_i,
                            sw_i,
                            scb_i,
                            blcb_i,
                        );
                    }));
                    match res {
                        Ok(()) => break,
                        Err(_) => {
                            listening_w.store(false, Ordering::SeqCst);
                            standby_w.store(false, Ordering::SeqCst);
                            *active_stop_w.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            crate::logger::log_error(
                                "ASR engine worker panicked; restarting supervisor in 1s",
                            );
                            std::thread::sleep(Duration::from_secs(1));
                        }
                    }
                }
            })
            .ok();

        Self {
            cmd_tx,
            active_stop,
            pending_switch,
            listening,
            standby_mic_active,
            last_heard_wake,
            worker,
        }
    }

    pub fn is_listening(&self) -> bool {
        self.listening.load(Ordering::SeqCst)
    }

    pub fn is_standby_mic_active(&self) -> bool {
        self.standby_mic_active.load(Ordering::SeqCst)
    }

    pub fn wake_diagnostics(&self, enabled: bool) -> WakeDiagnostics {
        let last = self
            .last_heard_wake
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        WakeDiagnostics {
            enabled,
            standby_mic_active: self.standby_mic_active.load(Ordering::SeqCst),
            last_heard_wake_sample: last,
        }
    }

    pub fn preload(&self, pack: ModelPack, load_lid: bool) {
        let _ = self.cmd_tx.send(EngineCmd::Preload { pack, load_lid });
    }

    pub fn set_wake_config(&self, config: AppConfig) {
        let _ = self.cmd_tx.send(EngineCmd::SetWakeConfig { config });
    }

    pub fn start(&mut self, config: AppConfig) -> bool {
        if self.is_listening() {
            return false;
        }
        let stop_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = self.active_stop.lock() {
            *g = Some(stop_flag.clone());
        }
        if let Ok(mut g) = self.pending_switch.lock() {
            *g = None;
        }
        self.listening.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.send(EngineCmd::Start { config, stop_flag });
        true
    }

    pub fn switch_live(&self, config: AppConfig) {
        if self.is_listening() {
            if let Ok(mut g) = self.pending_switch.lock() {
                *g = Some(config);
            }
        }
    }

    pub fn stop(&mut self) {
        if let Ok(mut g) = self.active_stop.lock() {
            if let Some(flag) = g.take() {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    pub fn shutdown(&mut self) {
        self.stop();
        let _ = self.cmd_tx.send(EngineCmd::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AsrEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn emit_state(
    app: &AppHandle,
    cb: &Arc<dyn Fn(OrbPhase) + Send + Sync + 'static>,
    phase: OrbPhase,
    lang_label: &str,
    message: Option<String>,
) {
    cb(phase.clone());
    let _ = app.emit(
        "orb-state",
        StateEvent {
            phase,
            message,
            lang: lang_label.to_string(),
        },
    );
}

fn emit_active_lang(app: &AppHandle, mode: DictationLang, effective: &str, flash: bool) {
    let payload = ActiveLangEvent {
        mode: mode.id().to_string(),
        effective: effective.to_string(),
        flash,
    };
    let _ = app.emit("dictation-language-changed", payload.clone());
    let _ = app.emit("active-language-changed", payload);
}

fn emit_pill(app: &AppHandle, visible: bool, text: impl Into<String>, kind: &str) {
    let _ = app.emit(
        "transcript-pill",
        PillEvent {
            visible,
            text: text.into(),
            kind: kind.to_string(),
        },
    );
}

fn load_asr_pack(pack: ModelPack) -> Result<Models, String> {
    let asr = pack_path(pack);
    let vad = vad_path();
    let t0 = Instant::now();
    log::info!(
        "Loading speech pack ({}) from {} + VAD {}",
        pack.id(),
        asr.display(),
        vad.display()
    );
    let mut models = Models::load_file(&asr, &vad)
        .map_err(|e| format!("Failed to load speech model ({}): {e}", pack.id()))?;
    let threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 4))
        .unwrap_or(2);
    models.set_threads(threads);
    log::info!(
        "Speech pack loaded ({}) langs={:?} threads={} chunk={}ms in {:.0}ms",
        pack.id(),
        models.langs(),
        threads,
        models.chunk_ms(),
        t0.elapsed().as_secs_f32() * 1000.0
    );
    Ok(models)
}

fn load_standby_vad() -> Option<Vad> {
    let bytes = std::fs::read(vad_path()).ok()?;
    match Vad::from_onnx(&bytes) {
        Ok(v) => {
            log::info!("[WakeWord] Silero VAD standby loaded (threshold={VAD_SPEECH_PROB})");
            Some(v)
        }
        Err(e) => {
            log::warn!("[WakeWord] Silero VAD standby load failed: {e}");
            None
        }
    }
}

fn load_lid_model() -> Result<LidModel, String> {
    let path = lid_path();
    let vad_file = vad_path();
    let t0 = Instant::now();
    let mut lid = LidModel::from_file(&path)
        .map_err(|e| format!("Failed to load tinylid from {}: {e}", path.display()))?;
    if let Ok(vad_bytes) = std::fs::read(&vad_file) {
        if let Err(e) = lid.set_vad(&vad_bytes) {
            log::warn!("tinylid set_vad warning: {e}");
        }
    }
    lid.set_threads(2);
    log::info!(
        "tinylid loaded ({} langs, vad={}) in {:.0}ms",
        lid.languages().len(),
        lid.has_vad(),
        t0.elapsed().as_secs_f32() * 1000.0
    );
    Ok(lid)
}

fn model_supports_lang(models: &Models, code: &str) -> bool {
    models
        .langs()
        .iter()
        .any(|c| c.eq_ignore_ascii_case(code))
}

fn ensure_loaded_pack<'a>(
    loaded_asr: &'a mut Option<(ModelPack, Models)>,
    loaded_lid: &mut Option<LidModel>,
    config: &AppConfig,
    app: &AppHandle,
    state_cb: &Arc<dyn Fn(OrbPhase) + Send + Sync + 'static>,
    show_loading: bool,
) -> Result<&'a Models, String> {
    let desired_pack = config.preferred_pack();
    let need_en = matches!(config.language, DictationLang::En | DictationLang::Auto);

    let pack_to_load = if need_en {
        ModelPack::EnFa
    } else {
        desired_pack
    };

    let already_ok = loaded_asr.as_ref().is_some_and(|(p, m)| {
        *p == pack_to_load
            && (!need_en || model_supports_lang(m, "en"))
            && model_supports_lang(m, "fa")
    });

    if !already_ok {
        if !is_pack_cached(pack_to_load, false) {
            return Err(format!("Model pack '{}' not downloaded yet", pack_to_load.id()));
        }
        if show_loading {
            emit_state(app, state_cb, OrbPhase::Loading, config.language.id(), None);
        }
        let m = load_asr_pack(pack_to_load)?;
        *loaded_asr = Some((pack_to_load, m));
    }

    if config.needs_lid() && loaded_lid.is_none() && is_lid_cached() {
        match load_lid_model() {
            Ok(l) => *loaded_lid = Some(l),
            Err(e) => log::warn!("tinylid unavailable ({e}); Auto will default to FA"),
        }
    }

    loaded_asr
        .as_ref()
        .map(|(_, m)| m)
        .ok_or_else(|| "Speech model failed to stay loaded".to_string())
}

fn format_words(words: &[Word], strip_transient_ellipsis: bool) -> String {
    let mut out = String::new();
    for w in words {
        if w.text.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    if strip_transient_ellipsis && out.ends_with("...") {
        out.truncate(out.len() - 3);
    }
    out
}

fn wake_phrases_for(lang: &str) -> &'static [&'static str] {
    if lang == "fa" {
        &["تایتان", "تیتان", "تایتن", "تایتون", "هی تایتان", "سلام تایتان"]
    } else {
        &["Titan", "titon", "tighten", "Hey Titan", "Hi Titan", "OK Titan"]
    }
}

fn wake_langs_order(mode: DictationLang) -> &'static [&'static str] {
    match mode {
        DictationLang::En => &["en", "fa"],
        DictationLang::Fa | DictationLang::Auto => &["fa", "en"],
    }
}

/// Inspects `Event::Partial` & `Event::Commit` returned by a wake `Session`.
/// Returns `(matched_opt, last_heard_text)`.
fn inspect_wake_events(events: Vec<Event>) -> (Option<String>, String) {
    let mut last_heard = String::new();
    for evt in events {
        let candidate = match evt {
            Event::Commit(words) => format_words(&words, false),
            Event::Partial { open, tail } => {
                let mut combined = open;
                combined.extend(tail);
                format_words(&combined, true)
            }
            _ => continue,
        };
        if candidate.trim().is_empty() {
            continue;
        }
        last_heard = candidate.clone();
        if let Some(m) = match_wake_word(&candidate) {
            return (Some(m.remainder), last_heard);
        }
    }
    (None, last_heard)
}

/// Flushes `[pre_roll + speech + 400ms zero silence padding]` with `beam=2` + hotword biasing
/// so isolated single-word wake phrases (`"تایتان"` / `"Titan"`) always produce a transcript.
fn check_padded_clip_for_wake(
    models: &Models,
    padded_clip: &[f32],
    speech_dur_s: f32,
    mode: DictationLang,
    last_heard_slot: &Arc<Mutex<String>>,
) -> Option<(String, String)> {
    let mut heard_summary = String::new();
    for &lang in wake_langs_order(mode) {
        if !model_supports_lang(models, lang) {
            continue;
        }
        // 1) Beam-2 Transcription with hotword biasing over zero-padded clip.
        if let Ok(mut tr) = Transcription::new(models, lang, 2) {
            tr.set_context_phrases(wake_phrases_for(lang), 2.8);
            tr.push(padded_clip);
            tr.finish();
            let mut joined = String::new();
            for piece in tr {
                let txt = format_words(&piece, false);
                if !txt.is_empty() {
                    if !joined.is_empty() {
                        joined.push(' ');
                    }
                    joined.push_str(&txt);
                }
            }
            if !joined.is_empty() {
                heard_summary = joined.clone();
                if let Ok(mut g) = last_heard_slot.lock() {
                    *g = format!("[{lang}] {joined}");
                }
                if let Some(m) = match_wake_word(&joined) {
                    log::info!(
                        "[WakeWord] speech_detected ({speech_dur_s:.2}s) -> heard: \"{joined}\" [{lang}] -> TRIGGERED"
                    );
                    return Some((lang.to_string(), m.remainder));
                }
            }
        }

        // 2) Streaming Session fallback (explicitly flushed) for ultra-short single words.
        let opt = Options {
            clock: None,
            decode_rtf: 0.0,
            beam: 2,
            low_cpu: false,
            pause_ms: 350,
        };
        if let Ok(mut sess) = Session::new(models, lang, opt) {
            sess.set_context_phrases(wake_phrases_for(lang), 2.8);
            let mut evs = sess.push(padded_clip);
            evs.extend(sess.finish());
            let (matched, heard) = inspect_wake_events(evs);
            if !heard.is_empty() {
                heard_summary = heard.clone();
                if let Ok(mut g) = last_heard_slot.lock() {
                    *g = format!("[{lang}] {heard}");
                }
            }
            if let Some(rem) = matched {
                log::info!(
                    "[WakeWord] speech_detected ({speech_dur_s:.2}s) -> heard: \"{heard}\" [{lang}/flush] -> TRIGGERED"
                );
                return Some((lang.to_string(), rem));
            }
        }
    }

    if !heard_summary.is_empty() {
        log::info!(
            "[WakeWord] speech_detected ({speech_dur_s:.2}s) -> heard: \"{heard_summary}\" -> ignored"
        );
    } else {
        log::info!("[WakeWord] speech_detected ({speech_dur_s:.2}s) -> heard: \"\" -> ignored");
    }
    None
}

struct StandbyMic {
    capture: CaptureHandle,
    rx: Receiver<Vec<f32>>,
    mic_name: Option<String>,
    vad_state: VadState,
    vad_pending: Vec<f32>,
    ring: PcmRingBuffer,
    in_speech: bool,
    speech_buf: Vec<f32>,
    silence_chunks: usize,
    chunks_since_partial: usize,
    live_wake_buf_sent: usize,
}

impl StandbyMic {
    fn open(mic_name: Option<String>) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(128);
        let label = mic_name
            .clone()
            .unwrap_or_else(|| "System Default".to_string());
        let capture = CaptureHandle::start(
            mic_name.clone(),
            tx,
            false, // zero 60Hz IPC while idle!
            |_| {},
            |err| crate::logger::log_warn(&format!("[WakeWord] standby mic warning: {err}")),
        )?;
        log::info!("[WakeWord] standby mic ACTIVE (device={label})");
        Ok(Self {
            capture,
            rx,
            mic_name,
            vad_state: VadState::new(),
            vad_pending: Vec::with_capacity(VAD_CHUNK_SAMPLES * 2),
            ring: PcmRingBuffer::new(WAKE_RING_CAPACITY),
            in_speech: false,
            speech_buf: Vec::with_capacity(WAKE_MAX_SPEECH_SAMPLES + WAKE_PRE_ROLL_SAMPLES),
            silence_chunks: 0,
            chunks_since_partial: 0,
            live_wake_buf_sent: 0,
        })
    }

    fn reset_speech(&mut self) {
        self.in_speech = false;
        self.speech_buf.clear();
        self.silence_chunks = 0;
        self.chunks_since_partial = 0;
        self.live_wake_buf_sent = 0;
        self.vad_state = VadState::new();
    }

    fn stop(mut self) {
        self.capture.stop();
        log::info!("[WakeWord] standby mic STOPPED");
    }
}

#[allow(clippy::too_many_arguments)]
fn engine_loop(
    app: AppHandle,
    initial_cfg: AppConfig,
    cmd_rx: &Receiver<EngineCmd>,
    active_stop: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    listening: Arc<AtomicBool>,
    standby_mic_active: Arc<AtomicBool>,
    last_heard_wake: Arc<Mutex<String>>,
    pending_switch: Arc<Mutex<Option<AppConfig>>>,
    state_cb: Arc<dyn Fn(OrbPhase) + Send + Sync + 'static>,
    before_listen_cb: Arc<dyn Fn() + Send + Sync + 'static>,
) {
    let mut loaded_asr: Option<(ModelPack, Models)> = None;
    let mut loaded_lid: Option<LidModel> = None;
    let mut standby_vad: Option<Vad> = None;
    let mut wake_cfg: AppConfig = initial_cfg;
    let mut standby_mic: Option<StandbyMic> = None;
    let mut cooldown_until: Option<Instant> = None;
    let mut standby_announced = false;

    let set_standby_state = |app: &AppHandle, announced: &mut bool, active: bool| {
        standby_mic_active.store(active, Ordering::SeqCst);
        if *announced != active {
            *announced = active;
            let _ = app.emit("wake-standby-changed", active);
        }
    };

    // Keep live partial wake session for instant ~200-400ms detection during active speech.
    let mut partial_sess: Option<Session<'_>> = None;
    let _ = &mut partial_sess;

    loop {
        let want_standby = wake_cfg.wake_word_enabled
            && is_pack_cached(wake_cfg.preferred_pack(), false)
            && !listening.load(Ordering::SeqCst);

        let in_cooldown = cooldown_until.is_some_and(|t| Instant::now() < t);

        if want_standby {
            if standby_vad.is_none() {
                standby_vad = load_standby_vad();
            }
            let need_reopen = standby_mic
                .as_ref()
                .is_none_or(|sm| sm.mic_name != wake_cfg.microphone);
            if need_reopen {
                if let Some(old) = standby_mic.take() {
                    old.stop();
                }
                match StandbyMic::open(wake_cfg.microphone.clone()) {
                    Ok(sm) => {
                        standby_mic = Some(sm);
                    }
                    Err(e) => {
                        log::warn!("[WakeWord] could not open standby mic: {e}");
                        set_standby_state(&app, &mut standby_announced, false);
                        cooldown_until = Some(Instant::now() + Duration::from_secs(3));
                    }
                }
            }
            // Report TRUE runtime standby mic status!
            set_standby_state(&app, &mut standby_announced, standby_mic.is_some());

            if in_cooldown {
                // Keep mic actively open & drained during the 1.2s cooldown so echo never triggers.
                if let Some(sm) = standby_mic.as_mut() {
                    while sm.rx.try_recv().is_ok() {}
                    sm.ring.clear();
                    sm.reset_speech();
                }
            }
        } else {
            if let Some(old) = standby_mic.take() {
                old.stop();
            }
            set_standby_state(&app, &mut standby_announced, false);
        }

        // Poll commands fast in standby, block indefinitely (0% CPU) when wake word is OFF.
        let next_cmd = if want_standby && standby_mic.is_some() && !in_cooldown {
            match cmd_rx.try_recv() {
                Ok(c) => Some(c),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        } else {
            let wait_dur = if in_cooldown {
                Duration::from_millis(60)
            } else {
                Duration::from_secs(60)
            };
            match cmd_rx.recv_timeout(wait_dur) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };

        if let Some(cmd) = next_cmd {
            match cmd {
                EngineCmd::Preload { pack, load_lid } => {
                    if !loaded_asr.as_ref().is_some_and(|(p, _)| *p == pack)
                        && is_pack_cached(pack, false)
                    {
                        emit_state(&app, &state_cb, OrbPhase::Loading, pack.id(), None);
                        match load_asr_pack(pack) {
                            Ok(m) => {
                                loaded_asr = Some((pack, m));
                                emit_state(&app, &state_cb, OrbPhase::Idle, pack.id(), None);
                            }
                            Err(e) => {
                                log::error!("{e}");
                                emit_state(&app, &state_cb, OrbPhase::Error, pack.id(), Some(e.clone()));
                                emit_pill(&app, true, e, "error");
                                std::thread::sleep(Duration::from_millis(1800));
                                emit_pill(&app, false, "", "info");
                                emit_state(&app, &state_cb, OrbPhase::Idle, pack.id(), None);
                            }
                        }
                    }
                    if load_lid && loaded_lid.is_none() && is_lid_cached() {
                        if let Ok(lid) = load_lid_model() {
                            loaded_lid = Some(lid);
                        }
                    }
                }
                EngineCmd::SetWakeConfig { config } => {
                    let prev_en = wake_cfg.wake_word_enabled;
                    let prev_mic = wake_cfg.microphone.clone();
                    wake_cfg = config;
                    if prev_en != wake_cfg.wake_word_enabled {
                        log::info!(
                            "[WakeWord] config toggled -> enabled={} (mic={:?})",
                            wake_cfg.wake_word_enabled,
                            wake_cfg.microphone
                        );
                    } else if prev_mic != wake_cfg.microphone && wake_cfg.wake_word_enabled {
                        log::info!(
                            "[WakeWord] rebinding standby mic -> {:?}",
                            wake_cfg.microphone
                        );
                    }
                    continue;
                }
                EngineCmd::Start { config, stop_flag } => {
                    if let Some(old) = standby_mic.take() {
                        old.stop();
                    }
                    set_standby_state(&app, &mut standby_announced, false);
                    if stop_flag.load(Ordering::SeqCst) {
                        listening.store(false, Ordering::SeqCst);
                        continue;
                    }
                    wake_cfg = config.clone();
                    run_dictation_session(
                        &app,
                        config,
                        stop_flag,
                        &active_stop,
                        &listening,
                        &pending_switch,
                        &state_cb,
                        &mut loaded_asr,
                        &mut loaded_lid,
                        None,
                        false,
                    );
                    cooldown_until = Some(Instant::now() + WAKE_COOLDOWN);
                }
                EngineCmd::Shutdown => break,
            }
            continue;
        }

        // Process one standby Silero VAD tick (~0-1% CPU during silence).
        if want_standby && !in_cooldown {
            let mut wake_hit: Option<(String, String, CaptureHandle, Receiver<Vec<f32>>)> = None;
            if let (Some(sm), Some(vad)) = (standby_mic.as_mut(), standby_vad.as_ref()) {
                match sm.rx.recv_timeout(Duration::from_millis(32)) {
                    Ok(samples) => {
                        sm.ring.push_slice(&samples);
                        sm.vad_pending.extend_from_slice(&samples);

                        let mut finished_clip: Option<Vec<f32>> = None;
                        let mut check_partial_now = false;

                        while sm.vad_pending.len() >= VAD_CHUNK_SAMPLES {
                            let chunk: Vec<f32> =
                                sm.vad_pending.drain(..VAD_CHUNK_SAMPLES).collect();
                            let p = vad.chunk(&mut sm.vad_state, &chunk);
                            if p >= VAD_SPEECH_PROB {
                                if !sm.in_speech {
                                    sm.in_speech = true;
                                    sm.silence_chunks = 0;
                                    sm.chunks_since_partial = 0;
                                    sm.live_wake_buf_sent = 0;
                                    sm.speech_buf = sm.ring.tail(WAKE_PRE_ROLL_SAMPLES);
                                }
                                sm.speech_buf.extend_from_slice(&chunk);
                                sm.silence_chunks = 0;
                                sm.chunks_since_partial += 1;
                                if sm.chunks_since_partial >= WAKE_PARTIAL_CHECK_INTERVAL
                                    && sm.speech_buf.len() >= WAKE_PRE_ROLL_SAMPLES + WAKE_MIN_SPEECH_SAMPLES
                                {
                                    sm.chunks_since_partial = 0;
                                    check_partial_now = true;
                                }
                            } else if sm.in_speech {
                                sm.speech_buf.extend_from_slice(&chunk);
                                sm.silence_chunks += 1;
                                if sm.silence_chunks >= WAKE_END_SILENCE_CHUNKS {
                                    finished_clip = Some(std::mem::take(&mut sm.speech_buf));
                                    sm.in_speech = false;
                                    sm.silence_chunks = 0;
                                    sm.chunks_since_partial = 0;
                                    sm.live_wake_buf_sent = 0;
                                    break;
                                }
                            }
                            if sm.in_speech
                                && sm.speech_buf.len()
                                    >= (WAKE_MAX_SPEECH_SAMPLES + WAKE_PRE_ROLL_SAMPLES)
                                        .min(WAKE_HARD_CAP_SAMPLES)
                            {
                                finished_clip = Some(std::mem::take(&mut sm.speech_buf));
                                sm.in_speech = false;
                                sm.silence_chunks = 0;
                                sm.chunks_since_partial = 0;
                                sm.live_wake_buf_sent = 0;
                                break;
                            }
                            // Hard safety cap so continuous background noise can never grow RAM.
                            if sm.speech_buf.len() > WAKE_HARD_CAP_SAMPLES {
                                sm.speech_buf.truncate(WAKE_HARD_CAP_SAMPLES);
                            }
                        }

                        // Instant mid-speech partial check (with trailing 400ms zero pad) for <0.5s activation!
                        if finished_clip.is_none() && check_partial_now {
                            if let Ok(models) = ensure_loaded_pack(
                                &mut loaded_asr,
                                &mut loaded_lid,
                                &wake_cfg,
                                &app,
                                &state_cb,
                                false,
                            ) {
                                let primary = wake_langs_order(wake_cfg.language)[0];
                                if model_supports_lang(models, primary) {
                                    let opt = Options {
                                        clock: None,
                                        decode_rtf: 0.0,
                                        beam: 1,
                                        low_cpu: false,
                                        pause_ms: 350,
                                    };
                                    if let Ok(mut s) = Session::new(models, primary, opt) {
                                        s.set_context_phrases(wake_phrases_for(primary), 2.8);
                                        let mut padded = sm.speech_buf.clone();
                                        padded.resize(padded.len() + WAKE_ZERO_PAD_SAMPLES, 0.0);
                                        let mut evs = s.push(&padded);
                                        evs.extend(s.finish());
                                        let (matched, heard) = inspect_wake_events(evs);
                                        if let Some(rem) = matched {
                                            let dur_s = sm.speech_buf.len() as f32 / 16_000.0;
                                            if let Ok(mut g) = last_heard_wake.lock() {
                                                *g = format!("[{primary}] {heard}");
                                            }
                                            log::info!(
                                                "[WakeWord] speech_detected ({dur_s:.2}s, partial) -> heard: \"{heard}\" [{primary}] -> TRIGGERED"
                                            );
                                            sm.reset_speech();
                                            if let Some(old) = standby_mic.take() {
                                                wake_hit = Some((primary.to_string(), rem, old.capture, old.rx));
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // End-of-speech full padded check (`pre_roll + speech + 400ms zero silence`)!
                        if wake_hit.is_none() {
                            if let Some(mut clip) = finished_clip {
                                let speech_len = clip.len().saturating_sub(WAKE_PRE_ROLL_SAMPLES);
                                if speech_len >= WAKE_MIN_SPEECH_SAMPLES {
                                    let speech_dur_s = clip.len() as f32 / 16_000.0;
                                    // Append 400ms trailing zero-silence so ASR ALWAYS flushes isolated single words.
                                    clip.resize(clip.len() + WAKE_ZERO_PAD_SAMPLES, 0.0);
                                    if let Ok(models) = ensure_loaded_pack(
                                        &mut loaded_asr,
                                        &mut loaded_lid,
                                        &wake_cfg,
                                        &app,
                                        &state_cb,
                                        false,
                                    ) {
                                        if let Some((lang, rem)) = check_padded_clip_for_wake(
                                            models,
                                            &clip,
                                            speech_dur_s,
                                            wake_cfg.language,
                                            &last_heard_wake,
                                        ) {
                                            if let Some(old) = standby_mic.take() {
                                                wake_hit = Some((lang, rem, old.capture, old.rx));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        if let Some(old) = standby_mic.take() {
                            old.stop();
                        }
                        set_standby_state(&app, &mut standby_announced, false);
                        cooldown_until = Some(Instant::now() + Duration::from_secs(2));
                    }
                }
            }

            if let Some((_lang, remainder, cap, rx)) = wake_hit {
                // Release standby flag and route straight into the exact same start-listening pipeline!
                set_standby_state(&app, &mut standby_announced, false);
                before_listen_cb();
                let stop_flag = Arc::new(AtomicBool::new(false));
                if let Ok(mut g) = active_stop.lock() {
                    *g = Some(stop_flag.clone());
                }
                listening.store(true, Ordering::SeqCst);
                let _ = app.emit("wake-word-triggered", true);
                run_dictation_session(
                    &app,
                    wake_cfg.clone(),
                    stop_flag,
                    &active_stop,
                    &listening,
                    &pending_switch,
                    &state_cb,
                    &mut loaded_asr,
                    &mut loaded_lid,
                    Some((cap, rx, remainder)),
                    true,
                );
                cooldown_until = Some(Instant::now() + WAKE_COOLDOWN);
            }
        }
    }

    if let Some(old) = standby_mic.take() {
        old.stop();
    }
    set_standby_state(&app, &mut standby_announced, false);
}

#[allow(clippy::too_many_arguments)]
fn run_dictation_session(
    app: &AppHandle,
    config: AppConfig,
    stop_flag: Arc<AtomicBool>,
    active_stop: &Arc<Mutex<Option<Arc<AtomicBool>>>>,
    listening: &Arc<AtomicBool>,
    pending_switch: &Arc<Mutex<Option<AppConfig>>>,
    state_cb: &Arc<dyn Fn(OrbPhase) + Send + Sync + 'static>,
    loaded_asr: &mut Option<(ModelPack, Models)>,
    loaded_lid: &mut Option<LidModel>,
    wake_handoff: Option<(CaptureHandle, Receiver<Vec<f32>>, String)>,
    triggered_by_wake: bool,
) {
    let (mut capture, audio_rx, initial_remainder) = if let Some((cap, rx, rem)) = wake_handoff {
        (cap, rx, rem)
    } else {
        let (audio_tx, audio_rx) = mpsc::sync_channel::<Vec<f32>>(256);
        let app_lvl = app.clone();
        let app_err = app.clone();
        match CaptureHandle::start(
            config.microphone.clone(),
            audio_tx,
            true,
            move |lvl: AudioLevel| {
                let _ = app_lvl.emit("audio-level", lvl);
            },
            move |err_msg: String| {
                crate::logger::log_error(&format!("Mic error: {err_msg}"));
                emit_pill(&app_err, true, err_msg, "error");
            },
        ) {
            Ok(c) => (c, audio_rx, String::new()),
            Err(e) => {
                log::error!("Failed to start microphone capture: {e}");
                if let Ok(mut g) = active_stop.lock() {
                    *g = None;
                }
                listening.store(false, Ordering::SeqCst);
                emit_state(app, state_cb, OrbPhase::Error, config.language.id(), Some(e.clone()));
                emit_pill(app, true, e, "error");
                std::thread::sleep(Duration::from_millis(2400));
                emit_pill(app, false, "", "info");
                emit_state(app, state_cb, OrbPhase::Idle, config.language.id(), None);
                return;
            }
        }
    };

    let mut active_cfg = config;
    let mut injector = LiveInjector::new(
        active_cfg.inter_char_delay_ms,
        active_cfg.use_clipboard_for_long_bursts,
        active_cfg.clipboard_burst_threshold,
    );
    injector.reset_session();

    let mut initial_injected = false;
    let auto_stop_limit = if triggered_by_wake && active_cfg.wake_word_auto_stop_secs > 0 {
        Some(Duration::from_secs(active_cfg.wake_word_auto_stop_secs as u64))
    } else {
        None
    };

    'session_loop: loop {
        if stop_flag.load(Ordering::SeqCst) {
            break 'session_loop;
        }

        let models = match ensure_loaded_pack(
            loaded_asr,
            loaded_lid,
            &active_cfg,
            app,
            state_cb,
            true,
        ) {
            Ok(m) => m,
            Err(e) => {
                log::error!("{e}");
                emit_state(app, state_cb, OrbPhase::Error, active_cfg.language.id(), Some(e.clone()));
                emit_pill(app, true, e, "error");
                std::thread::sleep(Duration::from_millis(2000));
                emit_pill(app, false, "", "info");
                break 'session_loop;
            }
        };

        emit_state(app, state_cb, OrbPhase::Listening, active_cfg.language.id(), None);

        let mut pre_buffered: Vec<f32> = Vec::new();
        let effective_code: String = if active_cfg.language == DictationLang::Auto {
            if let Some(lid) = loaded_lid.as_ref() {
                match detect_language_with_buffer(
                    lid,
                    &audio_rx,
                    &stop_flag,
                    pending_switch,
                    &mut pre_buffered,
                ) {
                    DetectOutcome::Detected(code) => {
                        emit_active_lang(app, DictationLang::Auto, &code, true);
                        code
                    }
                    DetectOutcome::Switched(next_cfg) => {
                        active_cfg = next_cfg;
                        continue 'session_loop;
                    }
                    DetectOutcome::Stopped => break 'session_loop,
                }
            } else {
                emit_active_lang(app, DictationLang::Auto, "fa", false);
                "fa".to_string()
            }
        } else {
            let code = active_cfg.language.id().to_string();
            emit_active_lang(app, active_cfg.language, &code, false);
            code
        };

        if !model_supports_lang(models, &effective_code) {
            log::error!(
                "Model pack lacks requested language '{effective_code}' (has {:?})",
                models.langs()
            );
            emit_pill(
                app,
                true,
                format!("Active model lacks '{effective_code}' — download en-fa"),
                "error",
            );
            std::thread::sleep(Duration::from_millis(2200));
            emit_pill(app, false, "", "info");
            break 'session_loop;
        }

        let english_mode = effective_code.eq_ignore_ascii_case("en");

        if !initial_injected && !initial_remainder.is_empty() {
            initial_injected = true;
            let processed = if english_mode {
                initial_remainder.clone()
            } else {
                process_text(
                    &initial_remainder,
                    active_cfg.smart_normalizer,
                    &active_cfg.custom_dictionary,
                )
            };
            if !processed.is_empty() {
                match active_cfg.typing_mode {
                    TypingMode::Instant => injector.apply_commit(&processed),
                    TypingMode::CleanCommit => {
                        injector.insert_commit_only(&processed);
                        emit_pill(app, true, &processed, "commit");
                    }
                }
            }
        }

        let opt = Options {
            clock: None,
            decode_rtf: 0.1,
            beam: tinyasr::DEFAULT_BEAM,
            low_cpu: false,
            pause_ms: active_cfg.speaking_pace.pause_ms(),
        };

        let mut session = match Session::new(models, &effective_code, opt) {
            Ok(s) => s,
            Err(e) => {
                log::error!("Session::new('{effective_code}') failed: {e}");
                emit_state(app, state_cb, OrbPhase::Error, &effective_code, Some(e.clone()));
                emit_pill(app, true, e, "error");
                std::thread::sleep(Duration::from_millis(2000));
                emit_pill(app, false, "", "info");
                break 'session_loop;
            }
        };
        log::info!(
            "Started speech session: mode={} effective='{}' (english_bypass={}, wake={})",
            active_cfg.language.id(),
            session.lang(),
            english_mode,
            triggered_by_wake
        );

        let mut last_partial_display = String::new();
        let mut last_speech_at = Instant::now();

        if !pre_buffered.is_empty() {
            let events = session.push(&pre_buffered);
            if handle_events(
                app,
                &active_cfg,
                english_mode,
                &mut injector,
                &mut last_partial_display,
                events,
                false,
            ) {
                break 'session_loop;
            }
        }

        let mut switched_cfg: Option<AppConfig> = None;
        let mut voice_stopped = false;
        let mut last_level_emit = Instant::now();

        while !stop_flag.load(Ordering::SeqCst) && !voice_stopped {
            if let Ok(mut g) = pending_switch.lock() {
                if let Some(next_cfg) = g.take() {
                    log::info!("Hot-switching live session to '{}'", next_cfg.language.id());
                    switched_cfg = Some(next_cfg);
                    break;
                }
            }

            if let Some(limit) = auto_stop_limit {
                if last_speech_at.elapsed() >= limit {
                    log::info!("[WakeWord] auto-stop after {}s silence", limit.as_secs());
                    break;
                }
            }

            match audio_rx.recv_timeout(Duration::from_millis(20)) {
                Ok(samples) => {
                    if triggered_by_wake && last_level_emit.elapsed() >= Duration::from_millis(20) {
                        last_level_emit = Instant::now();
                        let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
                        let rms = ((sum_sq / samples.len().max(1) as f32).sqrt() * 5.6).min(1.0);
                        let _ = app.emit(
                            "audio-level",
                            AudioLevel {
                                rms,
                                low: rms * 0.9,
                                mid: rms,
                                high: rms * 0.65,
                            },
                        );
                    }
                    let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
                    if peak > 0.045 {
                        last_speech_at = Instant::now();
                    }

                    let events = session.push(&samples);
                    if !events.is_empty() {
                        last_speech_at = Instant::now();
                    }
                    if handle_events(
                        app,
                        &active_cfg,
                        english_mode,
                        &mut injector,
                        &mut last_partial_display,
                        events,
                        false,
                    ) {
                        voice_stopped = true;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    voice_stopped = true;
                }
            }
        }

        let final_events = session.finish();
        let _ = handle_events(
            app,
            &active_cfg,
            english_mode,
            &mut injector,
            &mut last_partial_display,
            final_events,
            true,
        );

        if let Some(next_cfg) = switched_cfg {
            active_cfg = next_cfg;
            continue 'session_loop;
        }

        break 'session_loop;
    }

    emit_state(app, state_cb, OrbPhase::Finalizing, active_cfg.language.id(), None);
    capture.stop();
    let _ = app.emit("audio-level", AudioLevel::ZERO);
    emit_pill(app, false, "", "info");
    std::thread::sleep(Duration::from_millis(200));
    emit_state(app, state_cb, OrbPhase::Idle, active_cfg.language.id(), None);
    if let Ok(mut g) = active_stop.lock() {
        *g = None;
    }
    listening.store(false, Ordering::SeqCst);
}

enum DetectOutcome {
    Detected(String),
    Switched(AppConfig),
    Stopped,
}

fn detect_language_with_buffer(
    lid: &LidModel,
    audio_rx: &Receiver<Vec<f32>>,
    stop_flag: &Arc<AtomicBool>,
    pending_switch: &Arc<Mutex<Option<AppConfig>>>,
    buf: &mut Vec<f32>,
) -> DetectOutcome {
    let mut heard_speech = false;
    loop {
        if stop_flag.load(Ordering::SeqCst) {
            return DetectOutcome::Stopped;
        }
        if let Ok(mut g) = pending_switch.lock() {
            if let Some(next_cfg) = g.take() {
                return DetectOutcome::Switched(next_cfg);
            }
        }
        match audio_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(samples) => {
                if !heard_speech {
                    let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
                    if peak > 0.035 {
                        heard_speech = true;
                    }
                }
                buf.extend_from_slice(&samples);
                if heard_speech && buf.len() >= LID_DETECT_SAMPLES {
                    if let Some((lang, prob)) = lid.detect(buf, &["fa", "en"]) {
                        let chosen = if lang.eq_ignore_ascii_case("en") {
                            "en"
                        } else {
                            "fa"
                        };
                        log::info!("tinylid auto-detected '{chosen}' (raw='{lang}', p={prob:.2})");
                        return DetectOutcome::Detected(chosen.to_string());
                    }
                }
                if buf.len() >= LID_MAX_SAMPLES {
                    log::info!("tinylid inconclusive after 1.6s; defaulting utterance to 'fa'");
                    return DetectOutcome::Detected("fa".to_string());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return DetectOutcome::Stopped,
        }
    }
}

fn handle_events(
    app: &AppHandle,
    config: &AppConfig,
    english_mode: bool,
    injector: &mut LiveInjector,
    last_partial_display: &mut String,
    events: Vec<Event>,
    is_final: bool,
) -> bool {
    let mode = config.typing_mode;
    let mut should_stop = false;

    for evt in events {
        match evt {
            Event::Commit(words) => {
                let raw_text = format_words(&words, false);
                if raw_text.is_empty() {
                    continue;
                }

                if config.voice_commands_enabled {
                    if let Some(cmd) = parse_trailing_command(
                        &raw_text,
                        config.voice_stop_command_enabled && !english_mode,
                        english_mode,
                    ) {
                        log::info!(
                            "VOICE CMD ({}): {:?} (prefix={:?})",
                            if english_mode { "en" } else { "fa" },
                            cmd.action,
                            cmd.prefix_text
                        );
                        let processed_prefix = if english_mode {
                            cmd.prefix_text
                        } else {
                            process_text(
                                &cmd.prefix_text,
                                config.smart_normalizer,
                                &config.custom_dictionary,
                            )
                        };

                        match mode {
                            TypingMode::Instant => {
                                if processed_prefix.is_empty() {
                                    injector.clear_uncommitted();
                                } else {
                                    injector.apply_commit(&processed_prefix);
                                }
                            }
                            TypingMode::CleanCommit => {
                                if !processed_prefix.is_empty() {
                                    injector.insert_commit_only(&processed_prefix);
                                }
                            }
                        }

                        if cmd.action == VoiceAction::StopListening {
                            should_stop = true;
                        } else {
                            injector.execute_voice_action(cmd.action, english_mode);
                        }

                        let _ = app.emit(
                            "voice-command",
                            VoiceCommandEvent {
                                action: cmd.action.id().to_string(),
                            },
                        );
                        last_partial_display.clear();
                        continue;
                    }
                }

                let text = if english_mode {
                    raw_text
                } else {
                    process_text(
                        &raw_text,
                        config.smart_normalizer,
                        &config.custom_dictionary,
                    )
                };
                if text.is_empty() {
                    continue;
                }
                log::info!(
                    "ASR [COMMIT/{}]: {text}",
                    if english_mode { "en" } else { "fa" }
                );
                match mode {
                    TypingMode::Instant => injector.apply_commit(&text),
                    TypingMode::CleanCommit => {
                        injector.insert_commit_only(&text);
                        emit_pill(app, true, &text, "commit");
                    }
                }
                last_partial_display.clear();
            }
            Event::Partial { open, tail } => {
                let mut combined = open;
                combined.extend(tail);
                let raw = format_words(&combined, !is_final);
                let text = if raw.is_empty() || english_mode {
                    raw
                } else {
                    process_text(&raw, config.smart_normalizer, &config.custom_dictionary)
                };
                if text == *last_partial_display {
                    continue;
                }
                *last_partial_display = text.clone();
                if !text.is_empty() {
                    log::debug!(
                        "ASR [PARTIAL/{}]: {text}",
                        if english_mode { "en" } else { "fa" }
                    );
                }
                match mode {
                    TypingMode::Instant => {
                        if is_final && !text.is_empty() {
                            injector.apply_commit(&text);
                        } else {
                            injector.apply_partial(&text);
                        }
                    }
                    TypingMode::CleanCommit => {
                        if is_final && !text.is_empty() {
                            injector.insert_commit_only(&text);
                            emit_pill(app, true, &text, "commit");
                        } else if !text.is_empty() {
                            emit_pill(app, true, &text, "partial");
                        } else {
                            emit_pill(app, false, "", "partial");
                        }
                    }
                }
            }
            Event::Replace(words) => {
                log::debug!("ASR [REPLACE]: {} words", words.len());
            }
            Event::Eou { at, p } => {
                log::debug!("ASR [EOU]: at={at:.2}s p={p:.2}");
            }
        }
    }

    should_stop
}
