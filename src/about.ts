import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import orbIconUrl from "./assets/titan-orb.png";
import type { AppConfig, UiLang } from "./types";

interface AboutInfo {
  version: string;
  os_version: string;
  active_model: string;
  active_language: string;
  microphone: string;
  portable: boolean;
  hotkey: string;
  lang_hotkey: string;
  ui_language: UiLang;
  diagnostics_text: string;
}

interface UpdateCheckResult {
  status: "up_to_date" | "update_available" | "error";
  current_version: string;
  latest_version: string | null;
  release_url: string | null;
  message: string | null;
}

const ICONS = {
  close: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><line x1="6" y1="6" x2="18" y2="18"/><line x1="18" y1="6" x2="6" y2="18"/></svg>`,
  globe: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a14 14 0 0 1 0 18 14 14 0 0 1 0-18"/></svg>`,
  send: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M22 2L11 13"/><path d="M22 2l-7 20-4-9-9-4 20-7z"/></svg>`,
  shield: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/></svg>`,
  copy: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>`,
  check: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>`,
  refresh: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/></svg>`,
};

const TEXT = {
  fa: {
    titleBar: "درباره Titan",
    tagline: "تایپ صوتی زنده و آفلاین • الهام‌گرفته از قمر زحل",
    modelLabel: "مدل فعال",
    modeLabel: "حالت اجرا",
    modeInstalled: "نصب‌شده",
    modePortable: "پرتابل",
    checkUpdate: "بررسی بروزرسانی",
    checking: "در حال بررسی…",
    upToDate: "بروز هستید",
    updateAvail: "نسخهٔ جدید:",
    updateError: "خطا در ارتباط",
    scToggle: "شروع / توقف دیکته",
    scToggleVal: "کلیک چپ گوی",
    scLang: "تغییر زبان (FA / EN)",
    scLangVal: "کلیک وسط / راست",
    scMove: "جابه‌جایی گوی",
    scMoveVal: "بکشید و رها کنید",
    web: "وب‌سایت Valhalla",
    channel: "کانال تلگرام",
    support: "پشتیبانی و بازخورد",
    copyDiag: "کپی اطلاعات سیستم",
    copied: "کپی شد!",
    footer: "Built by Valhalla (AstroMHGN) • Offline Neural Speech Engine",
  },
  en: {
    titleBar: "About Titan",
    tagline: "Live Offline Voice Typing • Inspired by Saturn's Moon",
    modelLabel: "Model",
    modeLabel: "Mode",
    modeInstalled: "Installed",
    modePortable: "Portable",
    checkUpdate: "Check for Updates",
    checking: "Checking…",
    upToDate: "Up to date",
    updateAvail: "New version:",
    updateError: "Offline / Unavailable",
    scToggle: "Toggle Listening",
    scToggleVal: "Left-Click Orb",
    scLang: "Switch Language (FA / EN)",
    scLangVal: "Middle / Right-Click",
    scMove: "Move Orb",
    scMoveVal: "Click & Drag anywhere",
    web: "Valhalla Website",
    channel: "Telegram Channel",
    support: "Support & Feedback",
    copyDiag: "Copy Diagnostics",
    copied: "Copied!",
    footer: "Built by Valhalla (AstroMHGN) • Offline Neural Speech Engine",
  },
};

const DEFAULT_INFO: AboutInfo = {
  version: "1.0.1",
  os_version: "Windows",
  active_model: "en-fa",
  active_language: "FA",
  microphone: "System Default",
  portable: false,
  hotkey: "Alt+Space",
  lang_hotkey: "Alt+Shift+L",
  ui_language: "fa",
  diagnostics_text: "Titan v1.0.1",
};

let info: AboutInfo = { ...DEFAULT_INFO };
let copiedState = false;
let copyTimer: number | null = null;
let updateState: "idle" | "checking" | "up_to_date" | "update_available" | "error" = "idle";
let updateResult: UpdateCheckResult | null = null;

function escapeHtml(raw: string): string {
  return raw
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function render(): void {
  const panel = document.getElementById("about-panel");
  if (!panel) return;

  const ui: UiLang = info.ui_language === "en" ? "en" : "fa";
  const t = TEXT[ui];
  document.documentElement.lang = ui;
  document.documentElement.dir = ui === "fa" ? "rtl" : "ltr";
  panel.classList.toggle("is-en-ui", ui === "en");

  let updateLabel = t.checkUpdate;
  let updateClass = "";
  if (updateState === "checking") {
    updateLabel = t.checking;
    updateClass = "checking";
  } else if (updateState === "up_to_date") {
    updateLabel = `${t.upToDate} (v${escapeHtml(info.version)})`;
    updateClass = "ok";
  } else if (updateState === "update_available" && updateResult?.latest_version) {
    updateLabel = `${t.updateAvail} v${escapeHtml(updateResult.latest_version)}`;
    updateClass = "available";
  } else if (updateState === "error") {
    updateLabel = t.updateError;
    updateClass = "err";
  }

  panel.innerHTML = `
    <div class="about-titlebar" data-tauri-drag-region>
      <span class="about-win-label" data-tauri-drag-region>${t.titleBar}</span>
      <button id="about-close" class="icon-btn" title="Close">${ICONS.close}</button>
    </div>

    <div class="about-scroll">
      <div class="about-hero">
        <div class="about-orb-wrap">
          <span class="about-orb-aura"></span>
          <img class="about-orb-img" src="${orbIconUrl}" alt="Titan" width="76" height="76" draggable="false" />
        </div>
        <div class="about-title-row">
          <h1 class="about-title">Titan</h1>
          <span class="version-pill">v${escapeHtml(info.version)}</span>
        </div>
        <p class="about-tagline">${t.tagline}</p>
      </div>

      <div class="status-mini-card two-col">
        <div class="status-col">
          <span class="status-k">${t.modelLabel}</span>
          <span class="status-v mono">${escapeHtml(info.active_model)} · ${escapeHtml(info.active_language)}</span>
        </div>
        <div class="status-div"></div>
        <div class="status-col">
          <span class="status-k">${t.modeLabel}</span>
          <span class="status-v accent">${info.portable ? t.modePortable : t.modeInstalled}</span>
        </div>
      </div>

      <button id="btn-check-update" class="update-btn ${updateClass}" ${updateState === "checking" ? "disabled" : ""}>
        <span class="update-icon ${updateState === "checking" ? "spin" : ""}">
          ${updateState === "up_to_date" ? ICONS.check : ICONS.refresh}
        </span>
        <span>${updateLabel}</span>
      </button>

      <div class="shortcut-grid">
        <div class="sc-row">
          <span class="sc-label">${t.scToggle}</span>
          <span class="sc-pills">
            <span class="sc-pill">${t.scToggleVal}</span>
            <span class="sc-pill mono">${escapeHtml(info.hotkey)}</span>
          </span>
        </div>
        <div class="sc-row">
          <span class="sc-label">${t.scLang}</span>
          <span class="sc-pills">
            <span class="sc-pill">${t.scLangVal}</span>
            <span class="sc-pill mono">${escapeHtml(info.lang_hotkey)}</span>
          </span>
        </div>
        <div class="sc-row">
          <span class="sc-label">${t.scMove}</span>
          <span class="sc-pills">
            <span class="sc-pill">${t.scMoveVal}</span>
          </span>
        </div>
      </div>

      <div class="about-links">
        <button class="about-link-btn" data-url="https://www.valhallahq.ir">
          <span class="link-left">${ICONS.globe}<span>${t.web}</span></span>
          <span class="link-handle mono">valhallahq.ir</span>
        </button>
        <button class="about-link-btn" data-url="https://t.me/valhalla_hq">
          <span class="link-left">${ICONS.send}<span>${t.channel}</span></span>
          <span class="link-handle mono">@valhalla_hq</span>
        </button>
        <button class="about-link-btn" data-url="https://t.me/Valhalla_Guard">
          <span class="link-left">${ICONS.shield}<span>${t.support}</span></span>
          <span class="link-handle mono">@Valhalla_Guard</span>
        </button>
      </div>

      <div class="about-footer">
        <button id="btn-copy-diag" class="diag-btn ${copiedState ? "copied" : ""}">
          ${copiedState ? ICONS.check : ICONS.copy}
          <span>${copiedState ? t.copied : t.copyDiag}</span>
        </button>
        <p class="about-attrib" dir="ltr">${t.footer}</p>
      </div>
    </div>
  `;

  panel.querySelector("#about-close")?.addEventListener("click", () => {
    void invoke("close_about");
  });

  panel.querySelector("#btn-check-update")?.addEventListener("click", async () => {
    if (updateState === "update_available" && updateResult?.release_url) {
      void invoke("open_external_link", { url: updateResult.release_url });
      return;
    }
    updateState = "checking";
    render();
    try {
      const res = await invoke<UpdateCheckResult>("check_for_updates");
      updateResult = res;
      updateState = res.status;
    } catch {
      updateState = "error";
    }
    render();
  });

  panel.querySelectorAll<HTMLButtonElement>("[data-url]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const url = btn.dataset.url;
      if (url) void invoke("open_external_link", { url });
    });
  });

  panel.querySelector("#btn-copy-diag")?.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(info.diagnostics_text);
    } catch {
      const ta = document.createElement("textarea");
      ta.value = info.diagnostics_text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      document.body.removeChild(ta);
    }
    copiedState = true;
    render();
    if (copyTimer !== null) window.clearTimeout(copyTimer);
    copyTimer = window.setTimeout(() => {
      copyTimer = null;
      copiedState = false;
      render();
    }, 1800);
  });
}

async function refresh(): Promise<void> {
  try {
    info = await invoke<AboutInfo>("get_about_info");
  } catch (err) {
    console.error("Failed to fetch about info:", err);
  }
  render();
}

async function init(): Promise<void> {
  render();
  void refresh();

  try {
    const win = getCurrentWindow();
    await win.onFocusChanged(({ payload: focused }) => {
      if (focused) void refresh();
    });
  } catch (err) {
    console.error("onFocusChanged hook failed:", err);
  }

  try {
    await listen<AppConfig>("config-changed", () => void refresh());
    await listen("dictation-language-changed", () => void refresh());
  } catch (err) {
    console.error("Event listener registration failed:", err);
  }

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") void invoke("close_about");
  });
}

void init();
