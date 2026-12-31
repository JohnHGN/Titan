use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Active dictation language selected by the user.
/// - `Fa`: strictly locks TinyASR session to `"fa"` (Persian).
/// - `En`: strictly locks TinyASR session to `"en"` (English Latin script, Persian normalizer bypassed).
/// - `Auto`: uses `tinylid` (~3.8 MB) on the first ~0.8s of speech to auto-pick `"fa"` or `"en"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DictationLang {
    Fa,
    En,
    Auto,
}

impl DictationLang {
    pub fn id(self) -> &'static str {
        match self {
            DictationLang::Fa => "fa",
            DictationLang::En => "en",
            DictationLang::Auto => "auto",
        }
    }
}

/// Which on-disk TinyASR model pack is loaded into RAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPack {
    /// Unified bilingual `en-fa.tzf` (default: instant zero-reload `fa <-> en` switching in RAM).
    EnFa,
    /// Optional pure Persian Zapformer TZF7 `fa.tzf` (advanced setting for pure formal Persian).
    PureFa,
}

impl ModelPack {
    pub fn id(self) -> &'static str {
        match self {
            ModelPack::EnFa => "en-fa",
            ModelPack::PureFa => "fa",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypingMode {
    Instant,
    CleanCommit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeakingPace {
    Fast,
    Balanced,
    Relaxed,
}

impl SpeakingPace {
    pub fn pause_ms(self) -> u32 {
        match self {
            SpeakingPace::Fast => 450,
            SpeakingPace::Balanced => 850,
            SpeakingPace::Relaxed => 1500,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLang {
    Fa,
    En,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionaryEntry {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub language: DictationLang,
    /// Optional advanced override: use dedicated pure Persian TZF7 (`fa.tzf`) when `language == Fa`.
    /// When `false` (default), `en-fa.tzf` stays loaded for instant zero-reload `FA <-> EN` switching.
    pub use_pure_persian_model: bool,
    pub typing_mode: TypingMode,
    pub speaking_pace: SpeakingPace,
    pub smart_normalizer: bool,
    pub custom_dictionary: Vec<DictionaryEntry>,
    pub voice_commands_enabled: bool,
    pub voice_stop_command_enabled: bool,
    pub sound_cues_enabled: bool,
    pub sound_cues_volume: f32,
    /// Offline low-CPU Silero VAD wake word standby ("تایتان" / "Titan").
    pub wake_word_enabled: bool,
    /// Auto-stop seconds after silence when dictation was triggered by wake word (0 = manual, 5, 6, 8).
    pub wake_word_auto_stop_secs: u32,
    pub microphone: Option<String>,
    pub hotkey: String,
    pub lang_hotkey: String,
    pub orb_size: u32,
    pub ui_language: UiLang,
    pub inter_char_delay_ms: u64,
    pub use_clipboard_for_long_bursts: bool,
    pub clipboard_burst_threshold: usize,
    pub start_with_windows: bool,
    pub orb_x: Option<i32>,
    pub orb_y: Option<i32>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: DictationLang::Fa,
            use_pure_persian_model: false,
            typing_mode: TypingMode::Instant,
            speaking_pace: SpeakingPace::Balanced,
            smart_normalizer: true,
            custom_dictionary: vec![DictionaryEntry {
                from: "والهالا".to_string(),
                to: "Valhalla".to_string(),
            }],
            voice_commands_enabled: true,
            voice_stop_command_enabled: false,
            sound_cues_enabled: true,
            sound_cues_volume: 0.45,
            wake_word_enabled: false,
            wake_word_auto_stop_secs: 6,
            microphone: None,
            hotkey: "Alt+Space".to_string(),
            lang_hotkey: "Alt+Shift+L".to_string(),
            orb_size: 48,
            ui_language: UiLang::Fa,
            inter_char_delay_ms: 0,
            use_clipboard_for_long_bursts: false,
            clipboard_burst_threshold: 64,
            start_with_windows: false,
            orb_x: None,
            orb_y: None,
        }
    }
}

impl AppConfig {
    pub fn preferred_pack(&self) -> ModelPack {
        match self.language {
            DictationLang::Fa if self.use_pure_persian_model => ModelPack::PureFa,
            _ => ModelPack::EnFa,
        }
    }

    pub fn needs_lid(&self) -> bool {
        self.language == DictationLang::Auto
    }

    pub fn sanitize(&mut self) {
        // Continuous smooth compact orb diameter range: 32px .. 84px (default 48px).
        self.orb_size = self.orb_size.clamp(32, 84);
        self.inter_char_delay_ms = self.inter_char_delay_ms.min(2);
        self.sound_cues_volume = self.sound_cues_volume.clamp(0.0, 1.0);
        if !matches!(self.wake_word_auto_stop_secs, 0 | 5 | 6 | 8) {
            self.wake_word_auto_stop_secs = 6;
        }
        if self.clipboard_burst_threshold < 16 {
            self.clipboard_burst_threshold = 16;
        }
        if self.hotkey.trim().is_empty() {
            self.hotkey = "Alt+Space".to_string();
        }
        if self.lang_hotkey.trim().is_empty() {
            self.lang_hotkey = "Alt+Shift+L".to_string();
        }
        self.custom_dictionary.retain(|e| !e.from.trim().is_empty());
    }

    /// Fixed transparent host canvas dimension (128x128 logical px) accommodating max 84px orb
    /// + listening pulse + outer atmospheric glow with zero OS window resizing or clipping.
    pub const ORB_CANVAS_SIZE: i32 = 128;

    pub fn load() -> Self {
        let path = config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                cfg.sanitize();
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = app_data_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
        let path = config_path();
        let tmp = dir.join("config.json.tmp");
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;
        fs::write(&tmp, data).map_err(|e| format!("Failed to write temp config: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("Failed to replace config file: {e}"))?;
        Ok(())
    }
}

/// True when `portable.flag` exists next to `Titan.exe`, enabling Portable Mode (`./data/`).
pub fn is_portable_mode() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("portable.flag").exists()))
        .unwrap_or(false)
}

/// Returns `<exe_dir>/data` in Portable Mode, otherwise `%LOCALAPPDATA%/Titan` on Windows
/// or `~/Library/Application Support/Titan` on macOS.
pub fn app_data_dir() -> PathBuf {
    if is_portable_mode() {
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("data")))
        {
            return dir;
        }
    }
    if let Some(base) = dirs::data_local_dir() {
        return base.join("Titan");
    }
    PathBuf::from(".").join("Titan")
}

pub fn models_dir() -> PathBuf {
    app_data_dir().join("models")
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

#[cfg(test)]
mod tests {
    use super::AppConfig;

    #[test]
    fn orb_size_default_and_clamp() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.orb_size, 48);
        assert_eq!(AppConfig::ORB_CANVAS_SIZE, 128);
        cfg.orb_size = 10;
        cfg.sanitize();
        assert_eq!(cfg.orb_size, 32);
        cfg.orb_size = 150;
        cfg.sanitize();
        assert_eq!(cfg.orb_size, 84);
    }
}
