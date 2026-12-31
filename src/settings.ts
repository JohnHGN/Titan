import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import orbIconUrl from "./assets/titan-orb.png";
import { STRINGS } from "./i18n";
import type {
  AppConfig,
  DictationLang,
  ModelProgressEvent,
  ModelStatus,
  SpeakingPace,
  StatusPayload,
  TypingMode,
} from "./types";

const ORB_MIN_PX = 32;
const ORB_MAX_PX = 84;
const ORB_DEFAULT_PX = 48;

window.addEventListener("error", (e) => {
  void invoke("log_frontend_error", {
    source: "settings",
    message: e.message || String(e.error || "unknown error"),
  }).catch(() => undefined);
});
window.addEventListener("unhandledrejection", (e) => {
  void invoke("log_frontend_error", {
    source: "settings/promise",
    message: String(e.reason || "unhandled rejection"),
  }).catch(() => undefined);
});

const ICONS = {
  mic: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" y1="19" x2="12" y2="22"/></svg>`,
  globe: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a14 14 0 0 1 0 18 14 14 0 0 1 0-18"/></svg>`,
  type: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 7 4 4 20 4 20 7"/><line x1="9" y1="20" x2="15" y2="20"/><line x1="12" y1="4" x2="12" y2="20"/></svg>`,
  pace: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15.5 14"/></svg>`,
  spark: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l1.9 5.8L20 11l-6.1 2.2L12 19l-1.9-5.8L4 11l6.1-2.2L12 3z"/></svg>`,
  sound: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/></svg>`,
  book: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z"/></svg>`,
  keyboard: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="6" width="20" height="12" rx="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8"/></svg>`,
  reset: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><polyline points="3 3 3 8 8 8"/></svg>`,
  power: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2v10"/><path d="M18.4 6.6a9 9 0 1 1-12.8 0"/></svg>`,
  orb: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><circle cx="12" cy="12" r="8"/><path d="M7.5 12c1.5-2 3 2 4.5 0s3-2 4.5 0" stroke="#12D6B8" stroke-linecap="round"/></svg>`,
  info: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/></svg>`,
  close: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><line x1="6" y1="6" x2="18" y2="18"/><line x1="18" y1="6" x2="6" y2="18"/></svg>`,
  trash: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><polyline points="3 6 5 6 21 6"/><path d="M8 6V4h8v2M19 6l-1 14H6L5 6"/></svg>`,
};

const DEFAULT_CONFIG: AppConfig = {
  language: "fa",
  use_pure_persian_model: false,
  typing_mode: "instant",
  speaking_pace: "balanced",
  smart_normalizer: true,
  custom_dictionary: [{ from: "والهالا", to: "Valhalla" }],
  voice_commands_enabled: true,
  voice_stop_command_enabled: false,
  sound_cues_enabled: true,
  sound_cues_volume: 0.45,
  wake_word_enabled: true,
  wake_word_auto_stop_secs: 6,
  microphone: null,
  hotkey: "Alt+Space",
  lang_hotkey: "Alt+Shift+L",
  orb_size: ORB_DEFAULT_PX,
  ui_language: "fa",
  inter_char_delay_ms: 0,
  use_clipboard_for_long_bursts: false,
  clipboard_burst_threshold: 64,
  start_with_windows: false,
  orb_x: null,
  orb_y: null,
};

let appVersion = "1.0.1";
let config: AppConfig = { ...DEFAULT_CONFIG };
let models: ModelStatus = {
  vad_ready: false,
  en_fa_ready: false,
  pure_fa_ready: false,
  lid_ready: false,
  portable: false,
  models_dir: "",
};
let mics: string[] = [];
let lastMicsKey = "";
let lastDictKey = "";
let downloadingLang: string | null = null;
let downloadPct = 0;
let savingCount = 0;
let recordingSlot: "dictation" | "lang" | null = null;
let hotkeyError: string | null = null;

// Slider guards so backend events NEVER snap thumb, steal focus, or cause flicker
let isDraggingOrbSlider = false;
let orbDragGuardTimer: number | null = null;
let sizeSaveTimer: number | null = null;
let pendingOrbPreviewPx: number | null = null;
let orbPreviewRaf = false;

let isDraggingVolSlider = false;
let volDragGuardTimer: number | null = null;
let volSaveTimer: number | null = null;

function clampOrbPx(px: number): number {
  return Math.max(ORB_MIN_PX, Math.min(ORB_MAX_PX, Math.round(px)));
}

function formatHotkeyEvent(e: KeyboardEvent): string | null {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Super");
  const k = e.key;
  if (["Control", "Alt", "Shift", "Meta"].includes(k)) return null;
  if (mods.length === 0) return null;
  let keyName = k;
  if (k === " ") keyName = "Space";
  else if (k.length === 1) keyName = k.toUpperCase();
  return [...mods, keyName].join("+");
}

function escapeHtml(raw: string): string {
  return raw
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function queueOrbPreview(px: number): void {
  pendingOrbPreviewPx = px;
  if (orbPreviewRaf) return;
  orbPreviewRaf = true;
  requestAnimationFrame(() => {
    orbPreviewRaf = false;
    if (pendingOrbPreviewPx !== null) {
      const target = pendingOrbPreviewPx;
      pendingOrbPreviewPx = null;
      void emitTo("orb", "orb-size-preview", { size: target });
    }
  });
}

function commitOrbSize(px: number): void {
  const clamped = clampOrbPx(px);
  config.orb_size = clamped;
  queueOrbPreview(clamped);
  savingCount++;
  syncBadges();
  void invoke<number>("save_orb_size", { size: clamped })
    .then((saved) => {
      if (!isDraggingOrbSlider) {
        config.orb_size = saved;
      }
    })
    .catch((err) => {
      console.error("Failed to save orb size:", err);
    })
    .finally(() => {
      savingCount = Math.max(0, savingCount - 1);
      syncBadges();
    });
}

/** Mounts the entire Settings DOM EXACTLY ONCE. Never called again — zero flicker or scroll resets! */
function mountSettingsUI(panel: HTMLElement): void {
  const t = STRINGS[config.ui_language];

  panel.innerHTML = `
    <header class="panel-header">
      <div class="brand">
        <img id="brand-icon-img" class="brand-icon-img" src="${orbIconUrl}" alt="Titan" width="34" height="34" draggable="false" />
        <div class="brand-meta">
          <div class="brand-title">
            <span id="i18n-title">${t.title}</span>
            <span id="ver-pill" class="version-pill mini">v${escapeHtml(appVersion)}</span>
            <span id="portable-chip" class="portable-chip hidden-el">${t.portableBadge}</span>
            <span id="dl-badge" class="badge downloading hidden-el">0%</span>
            <span id="saving-dot" class="saving-dot hidden-el" title="Saving..."></span>
          </div>
          <div id="i18n-subtitle" class="brand-sub">${t.subtitle}</div>
        </div>
      </div>
      <button id="btn-close" class="icon-btn" title="Close">${ICONS.close}</button>
    </header>

    <section id="lang-section" class="top-lang-switcher" aria-label="${t.dictationLang}">
      <button class="lang-pill-btn" data-lang="fa">
        <span class="flag-tag">IR</span>
        <span id="i18n-lang-fa">${t.langFa}</span>
      </button>
      <button class="lang-pill-btn" data-lang="en">
        <span class="flag-tag">EN</span>
        <span id="i18n-lang-en">${t.langEn}</span>
      </button>
      <button class="lang-pill-btn" data-lang="auto">
        <span id="i18n-lang-auto">${t.langAuto}</span>
      </button>
    </section>

    <div class="panel-scroll">
      <section class="section">
        <div class="section-label">${ICONS.type}<span id="i18n-typing-mode">${t.typingMode}</span></div>
        <div class="mode-stack">
          <button class="mode-btn" data-mode="instant">
            <span class="radio-dot"></span><span id="i18n-mode-instant">${t.modeInstant}</span>
          </button>
          <button class="mode-btn" data-mode="clean_commit">
            <span class="radio-dot"></span><span id="i18n-mode-clean">${t.modeCleanCommit}</span>
          </button>
        </div>
      </section>

      <section class="section">
        <div class="section-label">${ICONS.pace}<span id="i18n-pace">${t.speakingPace}</span></div>
        <div class="segmented three compact">
          <button id="i18n-pace-fast" class="seg-btn" data-pace="fast">${t.paceFast}</button>
          <button id="i18n-pace-balanced" class="seg-btn" data-pace="balanced">${t.paceBalanced}</button>
          <button id="i18n-pace-relaxed" class="seg-btn" data-pace="relaxed">${t.paceRelaxed}</button>
        </div>
      </section>

      <section class="section toggle-group">
        <div class="row-between">
          <label class="row-text with-icon" for="chk-norm">${ICONS.spark}<span id="i18n-norm">${t.smartNormalizer}</span></label>
          <label class="toggle"><input id="chk-norm" type="checkbox" /><span class="toggle-track"></span></label>
        </div>
        <div class="row-between">
          <label class="row-text with-icon" for="chk-cmd">${ICONS.spark}<span id="i18n-cmd">${t.voiceCommands}</span></label>
          <label class="toggle"><input id="chk-cmd" type="checkbox" /><span class="toggle-track"></span></label>
        </div>
        <div id="row-stop-cmd" class="row-between sub-row">
          <label id="i18n-stop-cmd" class="row-text muted" for="chk-stop-cmd">${t.voiceStopCmd}</label>
          <label class="toggle"><input id="chk-stop-cmd" type="checkbox" /><span class="toggle-track"></span></label>
        </div>
        <div class="row-between">
          <label class="row-text with-icon" for="chk-cues">${ICONS.sound}<span id="i18n-cues">${t.soundCues}</span></label>
          <label class="toggle"><input id="chk-cues" type="checkbox" /><span class="toggle-track"></span></label>
        </div>
        <div id="row-vol" class="row-between sub-row">
          <span id="i18n-vol" class="row-text muted">${t.volume}</span>
          <div class="vol-wrap">
            <input id="vol-slider" class="glass-slider small" type="range" min="0" max="100" step="5" value="45" />
            <span id="vol-readout" class="size-value">45%</span>
          </div>
        </div>
        <div class="row-between wake-row">
          <label class="row-text with-icon wake-label-wrap" for="chk-wake">
            ${ICONS.mic}
            <span class="wake-text-col">
              <span id="i18n-wake">${t.wakeWord}</span>
              <small id="i18n-wake-sub" class="row-sub">${t.wakeWordSub}</small>
            </span>
          </label>
          <label class="toggle"><input id="chk-wake" type="checkbox" /><span class="toggle-track"></span></label>
        </div>
        <div id="row-wake-auto" class="row-between sub-row hidden-el">
          <span id="i18n-wake-auto" class="row-text muted">${t.wakeAutoStop}</span>
          <div class="mini-seg">
            <button id="i18n-wake-off" class="mini-btn" data-wake-auto="0">${t.wakeAutoOff}</button>
            <button class="mini-btn" data-wake-auto="5">5s</button>
            <button class="mini-btn" data-wake-auto="6">6s</button>
            <button class="mini-btn" data-wake-auto="8">8s</button>
          </div>
        </div>
        <div class="row-between">
          <label class="row-text with-icon" for="chk-pure-fa">${ICONS.globe}<span id="i18n-pure-fa">${t.pureFaPack}</span></label>
          <label class="toggle"><input id="chk-pure-fa" type="checkbox" /><span class="toggle-track"></span></label>
        </div>
      </section>

      <section class="section">
        <div class="section-label">${ICONS.book}<span id="i18n-dict">${t.customDict}</span></div>
        <div id="dict-list" class="dict-list"></div>
        <div class="dict-add-row">
          <input id="dict-from" class="glass-input" type="text" placeholder="${t.dictFrom}" />
          <input id="dict-to" class="glass-input" type="text" placeholder="${t.dictTo}" />
          <button id="btn-dict-add" class="add-btn">${t.dictAdd}</button>
        </div>
      </section>

      <section class="section">
        <div class="section-label">${ICONS.mic}<span id="i18n-mic">${t.microphone}</span></div>
        <select id="mic-select" class="glass-select"></select>
      </section>

      <section class="section row-between">
        <div class="section-label inline">${ICONS.keyboard}<span id="i18n-hotkey">${t.hotkey}</span></div>
        <button id="btn-hotkey" class="hotkey-btn"></button>
      </section>
      <section class="section row-between">
        <div class="section-label inline">${ICONS.globe}<span id="i18n-lang-hotkey">${t.langHotkey}</span></div>
        <button id="btn-lang-hotkey" class="hotkey-btn"></button>
      </section>
      <div id="hotkey-error" class="inline-error hidden-el"></div>

      <section class="section">
        <div class="row-between">
          <div class="section-label inline">${ICONS.orb}<span id="i18n-orb-size">${t.orbSize}</span></div>
          <span id="size-readout" class="size-value" title="Double-click to reset to 48px">${ORB_DEFAULT_PX}px</span>
        </div>
        <input id="size-slider" class="glass-slider" type="range" min="${ORB_MIN_PX}" max="${ORB_MAX_PX}" step="1" value="${ORB_DEFAULT_PX}" />
      </section>

      <section class="section row-between">
        <span id="i18n-ui-lang" class="row-text">${t.uiLanguage}</span>
        <div class="mini-seg">
          <button class="mini-btn" data-ui="fa">فارسی</button>
          <button class="mini-btn" data-ui="en">EN</button>
        </div>
      </section>

      <section class="section row-between">
        <label id="i18n-autostart" class="row-text" for="chk-autostart">${t.startWithWindows}</label>
        <label class="toggle">
          <input id="chk-autostart" type="checkbox" />
          <span class="toggle-track"></span>
        </label>
      </section>
    </div>

    <div class="actions three-col">
      <button id="btn-about" class="action-btn">${ICONS.info}<span id="i18n-about">${t.about}</span></button>
      <button id="btn-reset" class="action-btn" title="${t.resetPosition}">${ICONS.reset}</button>
      <button id="btn-quit" class="action-btn danger" title="${t.quit}">${ICONS.power}<span id="i18n-quit">${t.quit}</span></button>
    </div>

    <footer id="i18n-footer" class="panel-footer">${t.footer}</footer>
  `;

  bindEventsOnce(panel);
  syncControlsFromState(panel);
}

function setText(panel: HTMLElement, id: string, value: string): void {
  const el = panel.querySelector(`#${id}`);
  if (el && el.textContent !== value) el.textContent = value;
}

function syncBadges(): void {
  const panel = document.getElementById("settings-panel");
  if (!panel) return;
  const dlBadge = panel.querySelector("#dl-badge");
  const savingDot = panel.querySelector("#saving-dot");
  if (downloadingLang !== null) {
    dlBadge?.classList.remove("hidden-el");
    if (dlBadge) dlBadge.textContent = `${Math.round(downloadPct * 100)}%`;
    savingDot?.classList.add("hidden-el");
  } else {
    dlBadge?.classList.add("hidden-el");
    savingDot?.classList.toggle("hidden-el", savingCount === 0);
  }
}

/** Mutates ONLY individual control properties in place — zero DOM destruction, zero scroll reset! */
function syncControlsFromState(panel: HTMLElement): void {
  const ui = config.ui_language;
  const t = STRINGS[ui];
  if (document.documentElement.lang !== ui) document.documentElement.lang = ui;
  const dir = ui === "fa" ? "rtl" : "ltr";
  if (document.documentElement.dir !== dir) document.documentElement.dir = dir;

  // Header & i18n labels
  setText(panel, "i18n-title", t.title);
  setText(panel, "ver-pill", `v${appVersion}`);
  setText(panel, "i18n-subtitle", t.subtitle);
  setText(panel, "i18n-lang-fa", t.langFa);
  setText(panel, "i18n-lang-en", t.langEn);
  setText(panel, "i18n-lang-auto", t.langAuto);
  setText(panel, "i18n-typing-mode", t.typingMode);
  setText(panel, "i18n-mode-instant", t.modeInstant);
  setText(panel, "i18n-mode-clean", t.modeCleanCommit);
  setText(panel, "i18n-pace", t.speakingPace);
  setText(panel, "i18n-pace-fast", t.paceFast);
  setText(panel, "i18n-pace-balanced", t.paceBalanced);
  setText(panel, "i18n-pace-relaxed", t.paceRelaxed);
  setText(panel, "i18n-norm", t.smartNormalizer);
  setText(panel, "i18n-cmd", t.voiceCommands);
  setText(panel, "i18n-stop-cmd", t.voiceStopCmd);
  setText(panel, "i18n-cues", t.soundCues);
  setText(panel, "i18n-vol", t.volume);
  setText(panel, "i18n-wake", t.wakeWord);
  setText(panel, "i18n-wake-sub", t.wakeWordSub);
  setText(panel, "i18n-wake-auto", t.wakeAutoStop);
  setText(panel, "i18n-wake-off", t.wakeAutoOff);
  setText(panel, "i18n-pure-fa", t.pureFaPack);
  setText(panel, "i18n-dict", t.customDict);
  setText(panel, "btn-dict-add", t.dictAdd);
  setText(panel, "i18n-mic", t.microphone);
  setText(panel, "i18n-hotkey", t.hotkey);
  setText(panel, "i18n-lang-hotkey", t.langHotkey);
  setText(panel, "i18n-orb-size", t.orbSize);
  setText(panel, "i18n-ui-lang", t.uiLanguage);
  setText(panel, "i18n-autostart", t.startWithWindows);
  setText(panel, "i18n-about", t.about);
  setText(panel, "i18n-quit", t.quit);
  setText(panel, "i18n-footer", t.footer);

  panel.querySelector("#lang-section")?.setAttribute("aria-label", t.dictationLang);
  panel.querySelector("#dict-from")?.setAttribute("placeholder", t.dictFrom);
  panel.querySelector("#dict-to")?.setAttribute("placeholder", t.dictTo);
  panel.querySelector("#btn-reset")?.setAttribute("title", t.resetPosition);
  panel.querySelector("#btn-quit")?.setAttribute("title", t.quit);
  panel.querySelector("#size-readout")?.setAttribute(
    "title",
    ui === "fa" ? "دوبار کلیک برای بازنشانی به 48px" : "Double-click to reset to 48px"
  );

  panel.querySelector("#brand-icon-img")?.classList.toggle("is-en", config.language === "en");
  const portableChip = panel.querySelector("#portable-chip");
  if (portableChip) {
    portableChip.textContent = t.portableBadge;
    portableChip.classList.toggle("hidden-el", !models.portable);
  }
  syncBadges();

  // Language switcher buttons
  panel.querySelectorAll<HTMLButtonElement>("[data-lang]").forEach((btn) => {
    const lang = btn.dataset.lang;
    btn.classList.toggle("active", lang === config.language);
    btn.classList.toggle("fa", lang === "fa" && lang === config.language);
    btn.classList.toggle("en", lang === "en" && lang === config.language);
    btn.classList.toggle("auto", lang === "auto" && lang === config.language);
  });

  // Typing mode & pace
  panel.querySelectorAll<HTMLButtonElement>("[data-mode]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.mode === config.typing_mode);
  });
  panel.querySelectorAll<HTMLButtonElement>("[data-pace]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.pace === config.speaking_pace);
  });

  // Checkboxes
  const setChk = (id: string, val: boolean) => {
    const el = panel.querySelector<HTMLInputElement>(`#${id}`);
    if (el && el.checked !== val) el.checked = val;
  };
  setChk("chk-norm", config.smart_normalizer);
  setChk("chk-cmd", config.voice_commands_enabled);
  setChk("chk-stop-cmd", config.voice_stop_command_enabled);
  setChk("chk-cues", config.sound_cues_enabled);
  setChk("chk-wake", config.wake_word_enabled);
  setChk("chk-pure-fa", config.use_pure_persian_model);
  setChk("chk-autostart", config.start_with_windows);

  panel.querySelector("#row-stop-cmd")?.classList.toggle("hidden-el", !config.voice_commands_enabled);
  panel.querySelector("#row-vol")?.classList.toggle("hidden-el", !config.sound_cues_enabled);
  panel.querySelector("#row-wake-auto")?.classList.toggle("hidden-el", !config.wake_word_enabled);
  panel.querySelectorAll<HTMLButtonElement>("[data-wake-auto]").forEach((btn) => {
    btn.classList.toggle("active", Number(btn.dataset.wakeAuto) === config.wake_word_auto_stop_secs);
  });

  // Volume slider (never fight active drag or identical value!)
  const volPct = Math.round(config.sound_cues_volume * 100);
  const volSlider = panel.querySelector<HTMLInputElement>("#vol-slider");
  if (volSlider && !isDraggingVolSlider && Number(volSlider.value) !== volPct) {
    volSlider.value = String(volPct);
    setText(panel, "vol-readout", `${volPct}%`);
  } else if (volSlider && !isDraggingVolSlider) {
    setText(panel, "vol-readout", `${volPct}%`);
  }

  // Orb size slider (never fight active drag or identical value!)
  const clampedSize = clampOrbPx(config.orb_size);
  const sizeSlider = panel.querySelector<HTMLInputElement>("#size-slider");
  if (sizeSlider && !isDraggingOrbSlider && Number(sizeSlider.value) !== clampedSize) {
    sizeSlider.value = String(clampedSize);
    setText(panel, "size-readout", `${clampedSize}px`);
  } else if (sizeSlider && !isDraggingOrbSlider) {
    setText(panel, "size-readout", `${clampedSize}px`);
  }

  // UI lang mini-seg
  panel.querySelectorAll<HTMLButtonElement>("[data-ui]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.ui === config.ui_language);
  });

  // Hotkey buttons & error
  const hkBtn = panel.querySelector("#btn-hotkey");
  if (hkBtn) {
    hkBtn.classList.toggle("recording", recordingSlot === "dictation");
    hkBtn.textContent = recordingSlot === "dictation" ? t.pressKeys : config.hotkey;
  }
  const lhkBtn = panel.querySelector("#btn-lang-hotkey");
  if (lhkBtn) {
    lhkBtn.classList.toggle("recording", recordingSlot === "lang");
    lhkBtn.textContent = recordingSlot === "lang" ? t.pressKeys : config.lang_hotkey;
  }
  const errEl = panel.querySelector("#hotkey-error");
  if (errEl) {
    errEl.classList.toggle("hidden-el", !hotkeyError);
    if (hotkeyError) errEl.textContent = hotkeyError;
  }

  // Update dynamic dict list ONLY when entries changed
  const dictKey = JSON.stringify(config.custom_dictionary);
  const dictList = panel.querySelector<HTMLElement>("#dict-list");
  if (dictList && dictKey !== lastDictKey) {
    lastDictKey = dictKey;
    dictList.innerHTML = config.custom_dictionary
      .map(
        (entry, idx) => `
        <div class="dict-row">
          <span class="dict-pair"><b>${escapeHtml(entry.from)}</b> → <em>${escapeHtml(entry.to)}</em></span>
          <button class="dict-del" data-del="${idx}" title="Remove">${ICONS.trash}</button>
        </div>`
      )
      .join("");
  }

  // Update mic options ONLY when mic list or default label changed
  const micsKey = `${ui}|${mics.join("\0")}`;
  const micSel = panel.querySelector<HTMLSelectElement>("#mic-select");
  if (micSel && micsKey !== lastMicsKey) {
    lastMicsKey = micsKey;
    micSel.innerHTML = [
      `<option value="">${t.defaultMic}</option>`,
      ...mics.map((name) => `<option value="${escapeHtml(name)}">${escapeHtml(name)}</option>`),
    ].join("");
  }
  if (micSel) {
    const desired = config.microphone ?? "";
    if (micSel.value !== desired) micSel.value = desired;
  }
}

/** Optimistic UI update: mutates controls in place immediately, saves async, reverts only on error. */
function persistOptimistic(patch: Partial<AppConfig>): void {
  const panel = document.getElementById("settings-panel");
  hotkeyError = null;
  const prev = { ...config };
  config = { ...config, ...patch };
  savingCount++;
  if (panel) syncControlsFromState(panel);

  void invoke<AppConfig>("save_config", { next: config })
    .then((saved) => {
      // Preserve active slider positions while saving unrelated fields
      if (isDraggingOrbSlider) saved.orb_size = config.orb_size;
      if (isDraggingVolSlider) saved.sound_cues_volume = config.sound_cues_volume;
      config = saved;
    })
    .catch((err) => {
      hotkeyError = String(err);
      config = prev;
    })
    .finally(() => {
      savingCount = Math.max(0, savingCount - 1);
      if (panel) syncControlsFromState(panel);
    });
}

function bindEventsOnce(panel: HTMLElement): void {
  panel.querySelector("#btn-close")?.addEventListener("click", () => void invoke("close_settings"));

  panel.querySelectorAll<HTMLButtonElement>("[data-lang]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const lang = btn.dataset.lang as DictationLang;
      config = { ...config, language: lang };
      syncControlsFromState(panel);
      void invoke("set_dictation_language", { lang });
    });
  });

  panel.querySelectorAll<HTMLButtonElement>("[data-mode]").forEach((btn) => {
    btn.addEventListener("click", () =>
      persistOptimistic({ typing_mode: btn.dataset.mode as TypingMode })
    );
  });

  panel.querySelectorAll<HTMLButtonElement>("[data-pace]").forEach((btn) => {
    btn.addEventListener("click", () =>
      persistOptimistic({ speaking_pace: btn.dataset.pace as SpeakingPace })
    );
  });

  panel.querySelector<HTMLInputElement>("#chk-norm")?.addEventListener("change", (e) => {
    persistOptimistic({ smart_normalizer: (e.target as HTMLInputElement).checked });
  });

  panel.querySelector<HTMLInputElement>("#chk-cmd")?.addEventListener("change", (e) => {
    persistOptimistic({ voice_commands_enabled: (e.target as HTMLInputElement).checked });
  });

  panel.querySelector<HTMLInputElement>("#chk-stop-cmd")?.addEventListener("change", (e) => {
    persistOptimistic({ voice_stop_command_enabled: (e.target as HTMLInputElement).checked });
  });

  panel.querySelector<HTMLInputElement>("#chk-cues")?.addEventListener("change", (e) => {
    persistOptimistic({ sound_cues_enabled: (e.target as HTMLInputElement).checked });
  });

  panel.querySelector<HTMLInputElement>("#chk-wake")?.addEventListener("change", (e) => {
    persistOptimistic({ wake_word_enabled: (e.target as HTMLInputElement).checked });
  });

  panel.querySelectorAll<HTMLButtonElement>("[data-wake-auto]").forEach((btn) => {
    btn.addEventListener("click", () => {
      persistOptimistic({ wake_word_auto_stop_secs: Number(btn.dataset.wakeAuto) });
    });
  });

  panel.querySelector<HTMLInputElement>("#chk-pure-fa")?.addEventListener("change", (e) => {
    persistOptimistic({ use_pure_persian_model: (e.target as HTMLInputElement).checked });
  });

  // Event delegation for dynamic dictionary delete buttons (never needs re-binding!)
  panel.querySelector("#dict-list")?.addEventListener("click", (e) => {
    const btn = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-del]");
    if (!btn) return;
    const idx = Number(btn.dataset.del);
    persistOptimistic({
      custom_dictionary: config.custom_dictionary.filter((_, i) => i !== idx),
    });
  });

  panel.querySelector("#btn-dict-add")?.addEventListener("click", () => {
    const fromEl = panel.querySelector<HTMLInputElement>("#dict-from");
    const toEl = panel.querySelector<HTMLInputElement>("#dict-to");
    const from = fromEl?.value.trim() ?? "";
    const to = toEl?.value.trim() ?? "";
    if (!from || !to) return;
    if (fromEl) fromEl.value = "";
    if (toEl) toEl.value = "";
    persistOptimistic({
      custom_dictionary: [...config.custom_dictionary, { from, to }],
    });
  });

  panel.querySelector<HTMLSelectElement>("#mic-select")?.addEventListener("change", (e) => {
    const val = (e.target as HTMLSelectElement).value;
    persistOptimistic({ microphone: val || null });
  });

  panel.querySelector("#btn-hotkey")?.addEventListener("click", () => {
    recordingSlot = recordingSlot === "dictation" ? null : "dictation";
    hotkeyError = null;
    syncControlsFromState(panel);
  });

  panel.querySelector("#btn-lang-hotkey")?.addEventListener("click", () => {
    recordingSlot = recordingSlot === "lang" ? null : "lang";
    hotkeyError = null;
    syncControlsFromState(panel);
  });

  // Smooth volume slider (zero DOM rebuild, guarded during drag!)
  const volSlider = panel.querySelector<HTMLInputElement>("#vol-slider");
  if (volSlider) {
    const releaseVolGuard = () => {
      if (volDragGuardTimer !== null) window.clearTimeout(volDragGuardTimer);
      volDragGuardTimer = window.setTimeout(() => {
        volDragGuardTimer = null;
        isDraggingVolSlider = false;
      }, 350);
    };
    volSlider.addEventListener("pointerdown", () => {
      isDraggingVolSlider = true;
    });
    volSlider.addEventListener("input", () => {
      isDraggingVolSlider = true;
      const pct = Number(volSlider.value);
      config.sound_cues_volume = pct / 100;
      setText(panel, "vol-readout", `${pct}%`);
      if (volSaveTimer !== null) window.clearTimeout(volSaveTimer);
      volSaveTimer = window.setTimeout(() => {
        volSaveTimer = null;
        persistOptimistic({ sound_cues_volume: pct / 100 });
      }, 300);
      releaseVolGuard();
    });
    volSlider.addEventListener("change", () => {
      if (volSaveTimer !== null) {
        window.clearTimeout(volSaveTimer);
        volSaveTimer = null;
      }
      persistOptimistic({ sound_cues_volume: Number(volSlider.value) / 100 });
      releaseVolGuard();
    });
    volSlider.addEventListener("pointerup", releaseVolGuard);
    volSlider.addEventListener("pointercancel", releaseVolGuard);
  }

  // ULTRA-LIGHT CONTINUOUS ORB SIZE SLIDER (32..84px, default 48px):
  // - Live drag (`input`): rAF-throttled `emitTo("orb", ...)` (ZERO Rust disk/window/ASR work!)
  // - Release (`change` / 300ms debounce): dedicated `save_orb_size` (ONLY writes `orb_size`!)
  // - Double-click readout: resets cleanly to 48px!
  const sizeSlider = panel.querySelector<HTMLInputElement>("#size-slider");
  const sizeReadout = panel.querySelector<HTMLElement>("#size-readout");
  if (sizeSlider) {
    const releaseOrbGuard = () => {
      if (orbDragGuardTimer !== null) window.clearTimeout(orbDragGuardTimer);
      orbDragGuardTimer = window.setTimeout(() => {
        orbDragGuardTimer = null;
        isDraggingOrbSlider = false;
      }, 350);
    };

    sizeSlider.addEventListener("pointerdown", () => {
      isDraggingOrbSlider = true;
    });

    sizeSlider.addEventListener("input", () => {
      isDraggingOrbSlider = true;
      const px = clampOrbPx(Number(sizeSlider.value));
      config.orb_size = px;
      if (sizeReadout) sizeReadout.textContent = `${px}px`;
      queueOrbPreview(px);

      if (sizeSaveTimer !== null) window.clearTimeout(sizeSaveTimer);
      sizeSaveTimer = window.setTimeout(() => {
        sizeSaveTimer = null;
        commitOrbSize(px);
      }, 300);
      releaseOrbGuard();
    });

    sizeSlider.addEventListener("change", () => {
      const px = clampOrbPx(Number(sizeSlider.value));
      if (sizeSaveTimer !== null) {
        window.clearTimeout(sizeSaveTimer);
        sizeSaveTimer = null;
      }
      commitOrbSize(px);
      releaseOrbGuard();
    });

    sizeSlider.addEventListener("pointerup", releaseOrbGuard);
    sizeSlider.addEventListener("pointercancel", releaseOrbGuard);

    sizeReadout?.addEventListener("dblclick", () => {
      sizeSlider.value = String(ORB_DEFAULT_PX);
      sizeReadout.textContent = `${ORB_DEFAULT_PX}px`;
      if (sizeSaveTimer !== null) {
        window.clearTimeout(sizeSaveTimer);
        sizeSaveTimer = null;
      }
      commitOrbSize(ORB_DEFAULT_PX);
    });
  }

  panel.querySelectorAll<HTMLButtonElement>("[data-ui]").forEach((btn) => {
    btn.addEventListener("click", () =>
      persistOptimistic({ ui_language: btn.dataset.ui as "fa" | "en" })
    );
  });

  panel.querySelector<HTMLInputElement>("#chk-autostart")?.addEventListener("change", (e) => {
    persistOptimistic({ start_with_windows: (e.target as HTMLInputElement).checked });
  });

  panel.querySelector("#btn-about")?.addEventListener("click", () => void invoke("open_about"));
  panel.querySelector("#btn-reset")?.addEventListener("click", () => void invoke("reset_orb_position"));
  panel.querySelector("#btn-quit")?.addEventListener("click", () => void invoke("quit_app"));
}

async function hydrateStatus(): Promise<void> {
  const panel = document.getElementById("settings-panel");
  try {
    const status = await invoke<StatusPayload>("get_status");
    appVersion = status.version || appVersion;
    const merged = { ...status.config };
    if (isDraggingOrbSlider) merged.orb_size = config.orb_size;
    if (isDraggingVolSlider) merged.sound_cues_volume = config.sound_cues_volume;
    config = merged;
    models = status.models;
    if (panel) syncControlsFromState(panel);
  } catch (err) {
    console.error("Failed to fetch initial status:", err);
  }
  try {
    mics = await invoke<string[]>("list_microphones");
    if (panel) syncControlsFromState(panel);
  } catch {
    mics = [];
  }
}

async function init(): Promise<void> {
  const panel = document.getElementById("settings-panel");
  if (!panel) return;

  mountSettingsUI(panel);
  void hydrateStatus();

  try {
    const win = getCurrentWindow();
    await win.onFocusChanged(({ payload: focused }) => {
      if (focused) {
        void hydrateStatus();
      } else if (!recordingSlot) {
        void invoke("close_settings");
      }
    });
  } catch (err) {
    console.error("onFocusChanged hook failed:", err);
  }

  window.addEventListener("keydown", (e) => {
    if (recordingSlot) {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        recordingSlot = null;
        syncControlsFromState(panel);
        return;
      }
      const combo = formatHotkeyEvent(e);
      if (combo) {
        const slot = recordingSlot;
        recordingSlot = null;
        if (slot === "dictation") {
          persistOptimistic({ hotkey: combo });
        } else {
          persistOptimistic({ lang_hotkey: combo });
        }
      }
      return;
    }
    if (e.key === "Escape") {
      void invoke("close_settings");
    }
  });

  try {
    await listen<{ mode: DictationLang; effective: "fa" | "en"; flash: boolean }>(
      "dictation-language-changed",
      (event) => {
        config = { ...config, language: event.payload.mode };
        syncControlsFromState(panel);
      }
    );

    await listen<AppConfig>("config-changed", (event) => {
      const next = { ...event.payload };
      if (isDraggingOrbSlider || Number(panel.querySelector<HTMLInputElement>("#size-slider")?.value) === clampOrbPx(next.orb_size)) {
        next.orb_size = config.orb_size;
      }
      if (isDraggingVolSlider || Number(panel.querySelector<HTMLInputElement>("#vol-slider")?.value) === Math.round(next.sound_cues_volume * 100)) {
        next.sound_cues_volume = config.sound_cues_volume;
      }
      config = next;
      syncControlsFromState(panel);
    });

    await listen<ModelStatus>("model-status-changed", (event) => {
      models = event.payload;
      syncControlsFromState(panel);
    });

    await listen<ModelProgressEvent>("model-progress", (event) => {
      const p = event.payload;
      if (p.stage === "downloading" || p.stage === "verifying" || p.stage === "extracting") {
        downloadingLang = p.lang;
        downloadPct = p.progress;
      } else {
        downloadingLang = null;
        downloadPct = 0;
      }
      syncBadges();
    });
  } catch (err) {
    console.error("Event listener registration failed:", err);
  }
}

void init();
