export type DictationLang = "fa" | "en" | "auto";
export type TypingMode = "instant" | "clean_commit";
export type SpeakingPace = "fast" | "balanced" | "relaxed";
export type UiLang = "fa" | "en";
export type OrbPhase =
  | "idle"
  | "downloading"
  | "loading"
  | "listening"
  | "finalizing"
  | "error";

export interface DictionaryEntry {
  from: string;
  to: string;
}

export interface AppConfig {
  language: DictationLang;
  use_pure_persian_model: boolean;
  typing_mode: TypingMode;
  speaking_pace: SpeakingPace;
  smart_normalizer: boolean;
  custom_dictionary: DictionaryEntry[];
  voice_commands_enabled: boolean;
  voice_stop_command_enabled: boolean;
  sound_cues_enabled: boolean;
  sound_cues_volume: number;
  wake_word_enabled: boolean;
  wake_word_auto_stop_secs: number;
  microphone: string | null;
  hotkey: string;
  lang_hotkey: string;
  orb_size: number;
  ui_language: UiLang;
  inter_char_delay_ms: number;
  use_clipboard_for_long_bursts: boolean;
  clipboard_burst_threshold: number;
  start_with_windows: boolean;
  orb_x: number | null;
  orb_y: number | null;
}

export interface ModelStatus {
  vad_ready: boolean;
  en_fa_ready: boolean;
  pure_fa_ready: boolean;
  lid_ready: boolean;
  portable: boolean;
  models_dir: string;
}

export interface StatusPayload {
  version: string;
  listening: boolean;
  standby_mic_active: boolean;
  downloading: boolean;
  portable: boolean;
  config: AppConfig;
  models: ModelStatus;
}

export interface AudioLevel {
  rms: number;
  low: number;
  mid: number;
  high: number;
}

export interface StateEvent {
  phase: OrbPhase;
  message: string | null;
  lang: string;
}

export interface ActiveLangEvent {
  mode: DictationLang;
  effective: "fa" | "en";
  flash: boolean;
}

export interface VoiceCommandEvent {
  action: string;
}

export interface ModelProgressEvent {
  lang: string;
  file: string;
  stage: "downloading" | "verifying" | "extracting" | "ready" | "error";
  progress: number;
  downloaded: number;
  total: number;
  message: string | null;
}

export interface PillEvent {
  visible: boolean;
  text: string;
  kind: "partial" | "commit" | "command" | "error" | "info";
}
