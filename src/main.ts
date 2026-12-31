import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { GlassAudioCues } from "./audioCues";
import { TitanOrbRenderer } from "./orbShader";
import type {
  ActiveLangEvent,
  AppConfig,
  AudioLevel,
  DictationLang,
  ModelProgressEvent,
  OrbPhase,
  StateEvent,
  StatusPayload,
  VoiceCommandEvent,
} from "./types";

const DRAG_THRESHOLD_PX = 5;
const ORB_CANVAS_FIXED = 128;

// Global crash-proof error forwarding to Rust's rotating titan.log
window.addEventListener("error", (e) => {
  void invoke("log_frontend_error", {
    source: "orb",
    message: e.message || String(e.error || "unknown error"),
  }).catch(() => undefined);
});
window.addEventListener("unhandledrejection", (e) => {
  void invoke("log_frontend_error", {
    source: "orb/promise",
    message: String(e.reason || "unhandled rejection"),
  }).catch(() => undefined);
});

async function init() {
  const canvas = document.getElementById("orb-canvas") as HTMLCanvasElement | null;
  const root = document.getElementById("orb-root");
  const microPill = document.getElementById("lang-micro-pill");
  if (!canvas || !root) return;

  const renderer = new TitanOrbRenderer(canvas);
  const cues = new GlassAudioCues();
  let currentPhase: OrbPhase = "idle";
  let effectiveLang: "fa" | "en" = "fa";
  let configuredMode: DictationLang = "fa";
  let pillFadeTimer: number | null = null;
  let hovered = false;

  const updateMicroPill = (flash: boolean) => {
    if (!microPill) return;
    const isEn = effectiveLang === "en";
    microPill.textContent =
      configuredMode === "auto"
        ? `AUTO·${effectiveLang.toUpperCase()}`
        : effectiveLang.toUpperCase();
    microPill.classList.toggle("is-en", isEn);

    if (flash) {
      microPill.classList.add("show");
      if (pillFadeTimer !== null) window.clearTimeout(pillFadeTimer);
      pillFadeTimer = window.setTimeout(() => {
        pillFadeTimer = null;
        if (!hovered) microPill.classList.remove("show");
      }, 1250);
    } else if (hovered) {
      microPill.classList.add("show");
    } else if (pillFadeTimer === null) {
      microPill.classList.remove("show");
    }
  };

  renderer.setSizes(48, ORB_CANVAS_FIXED);
  renderer.start();
  cues.warmUp();

  try {
    const status = await invoke<StatusPayload>("get_status");
    cues.configure(status.config.sound_cues_enabled, status.config.sound_cues_volume);
    configuredMode = status.config.language;
    effectiveLang = status.config.language === "en" ? "en" : "fa";
    renderer.setEnglishMode(effectiveLang === "en");
    renderer.setWakeStandby(status.standby_mic_active);
    renderer.setSizes(status.config.orb_size, ORB_CANVAS_FIXED);
    currentPhase = status.downloading ? "downloading" : status.listening ? "listening" : "idle";
    renderer.setPhase(currentPhase);
    updateMicroPill(false);
  } catch (err) {
    console.error("Failed to fetch initial status:", err);
  }

  window.addEventListener("resize", () => renderer.resize());

  await listen<AudioLevel>("audio-level", (event) => {
    renderer.setAudio(event.payload);
  });

  // Zero-lag GPU-only continuous scaling directly from Settings `emitTo("orb", ...)`
  await listen<number | { size: number }>("orb-size-preview", (event) => {
    const px = typeof event.payload === "number" ? event.payload : event.payload?.size;
    if (typeof px === "number" && Number.isFinite(px)) {
      renderer.setSizes(px, ORB_CANVAS_FIXED);
    }
  });

  await listen<StateEvent>("orb-state", (event) => {
    const next = event.payload.phase;
    if (next === "listening" && currentPhase !== "listening") {
      cues.playStart();
    } else if (next === "finalizing" && currentPhase === "listening") {
      cues.playStop();
    }
    currentPhase = next;
    renderer.setPhase(next);
    if (next === "idle") {
      renderer.setAudio({ rms: 0, low: 0, mid: 0, high: 0 });
    }
  });

  await listen<ActiveLangEvent>("dictation-language-changed", (event) => {
    const changed =
      event.payload.effective !== effectiveLang || event.payload.mode !== configuredMode;
    configuredMode = event.payload.mode;
    effectiveLang = event.payload.effective;
    renderer.setEnglishMode(effectiveLang === "en");
    if (event.payload.flash && changed) {
      renderer.triggerCommandPulse();
      cues.playCommandTick();
    }
    updateMicroPill(event.payload.flash);
  });

  await listen<boolean>("wake-standby-changed", (event) => {
    renderer.setWakeStandby(event.payload);
  });

  await listen<VoiceCommandEvent>("voice-command", () => {
    renderer.triggerCommandPulse();
    cues.playCommandTick();
  });

  await listen<ModelProgressEvent>("model-progress", (event) => {
    const p = event.payload;
    if (p.stage === "downloading" || p.stage === "verifying" || p.stage === "extracting") {
      currentPhase = "downloading";
      renderer.setPhase("downloading");
      renderer.setDownloadProgress(p.progress);
    } else if (p.stage === "ready") {
      renderer.setDownloadProgress(1);
    } else if (p.stage === "error") {
      currentPhase = "error";
      renderer.setPhase("error");
    }
  });

  await listen<AppConfig>("config-changed", (event) => {
    const cfg = event.payload;
    renderer.setSizes(cfg.orb_size, ORB_CANVAS_FIXED);
    cues.configure(cfg.sound_cues_enabled, cfg.sound_cues_volume);
    configuredMode = cfg.language;
    if (cfg.language === "en" || cfg.language === "fa") {
      effectiveLang = cfg.language;
      renderer.setEnglishMode(effectiveLang === "en");
    }
    updateMicroPill(false);
  });

  root.addEventListener("pointerenter", () => {
    hovered = true;
    renderer.setHover(true);
    updateMicroPill(false);
  });
  root.addEventListener("pointerleave", () => {
    hovered = false;
    renderer.setHover(false);
    updateMicroPill(false);
  });

  root.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    void invoke("open_settings");
  });

  root.addEventListener("auxclick", (e) => {
    if (e.button === 1) {
      e.preventDefault();
      void invoke("cycle_dictation_language");
    }
  });

  let pointerDown = false;
  let pointerId = -1;
  let startScreenX = 0;
  let startScreenY = 0;
  let dragging = false;
  let dragRafPending = false;

  root.addEventListener("pointerdown", (e) => {
    if (e.button === 1) {
      e.preventDefault();
      return;
    }
    if (e.button !== 0) return;
    e.preventDefault();
    pointerDown = true;
    dragging = false;
    pointerId = e.pointerId;
    startScreenX = e.screenX;
    startScreenY = e.screenY;
    root.setPointerCapture(e.pointerId);
    void invoke("begin_orb_drag");
  });

  root.addEventListener("pointermove", (e) => {
    if (!pointerDown || e.pointerId !== pointerId) return;
    const dx = e.screenX - startScreenX;
    const dy = e.screenY - startScreenY;
    if (!dragging && Math.hypot(dx, dy) >= DRAG_THRESHOLD_PX) {
      dragging = true;
      root.classList.add("dragging");
    }
    if (dragging && !dragRafPending) {
      dragRafPending = true;
      requestAnimationFrame(() => {
        dragRafPending = false;
        if (pointerDown && dragging) {
          void invoke("update_orb_drag");
        }
      });
    }
  });

  const finishPointer = (e: PointerEvent) => {
    if (!pointerDown || e.pointerId !== pointerId) return;
    pointerDown = false;
    try {
      root.releasePointerCapture(e.pointerId);
    } catch {
      // ignore if already released
    }
    root.classList.remove("dragging");

    if (dragging) {
      dragging = false;
      void invoke("end_orb_drag");
    } else {
      void invoke("toggle_listening");
    }
  };

  root.addEventListener("pointerup", finishPointer);
  root.addEventListener("pointercancel", finishPointer);
}

void init();
