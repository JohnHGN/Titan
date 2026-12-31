import type { UiLang } from "./types";

export interface Strings {
  title: string;
  subtitle: string;
  portableBadge: string;
  dictationLang: string;
  langFa: string;
  langEn: string;
  langAuto: string;
  pureFaPack: string;
  typingMode: string;
  modeInstant: string;
  modeCleanCommit: string;
  speakingPace: string;
  paceFast: string;
  paceBalanced: string;
  paceRelaxed: string;
  smartNormalizer: string;
  voiceCommands: string;
  voiceStopCmd: string;
  soundCues: string;
  volume: string;
  wakeWord: string;
  wakeWordSub: string;
  wakeAutoStop: string;
  wakeAutoOff: string;
  customDict: string;
  dictFrom: string;
  dictTo: string;
  dictAdd: string;
  microphone: string;
  defaultMic: string;
  hotkey: string;
  langHotkey: string;
  pressKeys: string;
  orbSize: string;
  uiLanguage: string;
  startWithWindows: string;
  resetPosition: string;
  about: string;
  quit: string;
  footer: string;
}

export const STRINGS: Record<UiLang, Strings> = {
  fa: {
    title: "Titan",
    subtitle: "گفتار زنده، نوشتار آنی",
    portableBadge: "پرتابل",
    dictationLang: "زبان تایپ لحظه‌ای",
    langFa: "فارسی (FA)",
    langEn: "English (EN)",
    langAuto: "✨ Auto",
    pureFaPack: "مدل خالص فارسی",
    typingMode: "حالت تایپ",
    modeInstant: "تایپ لحظه‌ای مستقیم",
    modeCleanCommit: "تایپ هوشمند پس از تثبیت",
    speakingPace: "تحمل مکث (سرعت گفتار)",
    paceFast: "سریع",
    paceBalanced: "متعادل",
    paceRelaxed: "آرام",
    smartNormalizer: "اصلاح هوشمند فارسی و نیم‌فاصله",
    voiceCommands: "دستورات صوتی هوشمند",
    voiceStopCmd: "توقف با «توقف شنیدار»",
    soundCues: "افکت صوتی شروع و پایان",
    volume: "بلندی صدا",
    wakeWord: "فعال‌سازی صوتی با گفتن «تایتان»",
    wakeWordSub: "شنیدار خودکار آفلاین با کمترین مصرف پردازنده",
    wakeAutoStop: "توقف خودکار پس از سکوت",
    wakeAutoOff: "دستی",
    customDict: "واژه‌نامه شخصی",
    dictFrom: "گفتار (مثلاً والهالا)",
    dictTo: "خروجی (Valhalla)",
    dictAdd: "افزودن",
    microphone: "میکروفون",
    defaultMic: "پیش‌فرض سیستم",
    hotkey: "کلید دیکته",
    langHotkey: "کلید تعویض زبان",
    pressKeys: "کلیدها را بفشارید…",
    orbSize: "اندازه گوی",
    uiLanguage: "زبان رابط",
    startWithWindows: "اجرا همراه ویندوز",
    resetPosition: "بازنشانی موقعیت",
    about: "درباره Titan",
    quit: "خروج",
    footer: "Titan • Valhalla / AstroMHGN",
  },
  en: {
    title: "Titan",
    subtitle: "Live Voice, Instant Text",
    portableBadge: "Portable",
    dictationLang: "Dictation Language",
    langFa: "فارسی (FA)",
    langEn: "English (EN)",
    langAuto: "✨ Auto",
    pureFaPack: "Pure Persian Model",
    typingMode: "Typing Mode",
    modeInstant: "Instant Live Stream",
    modeCleanCommit: "Clean Commit + Pill",
    speakingPace: "Speaking Pace (Pause)",
    paceFast: "Fast",
    paceBalanced: "Balanced",
    paceRelaxed: "Relaxed",
    smartNormalizer: "Persian Normalizer & ZWNJ",
    voiceCommands: "Smart Voice Commands",
    voiceStopCmd: 'Voice stop ("توقف شنیدار")',
    soundCues: "Start / Stop Glass Cues",
    volume: "Cue Volume",
    wakeWord: 'Voice Wake Word ("Titan")',
    wakeWordSub: "Hands-free offline activation via low-CPU VAD",
    wakeAutoStop: "Auto-stop after silence",
    wakeAutoOff: "Off",
    customDict: "Custom Dictionary",
    dictFrom: "Heard (e.g. والهالا)",
    dictTo: "Output (Valhalla)",
    dictAdd: "Add",
    microphone: "Microphone",
    defaultMic: "System Default",
    hotkey: "Dictation Hotkey",
    langHotkey: "Switch FA/EN Hotkey",
    pressKeys: "Press shortcut…",
    orbSize: "Orb Size",
    uiLanguage: "Interface",
    startWithWindows: "Start with Windows",
    resetPosition: "Reset Orb Position",
    about: "About Titan",
    quit: "Quit",
    footer: "Titan • Valhalla / AstroMHGN",
  },
};
