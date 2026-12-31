# Third-Party Notices

Titan includes and builds upon the following open-source software components:

## Telegram TinyASR (`src-tauri/vendor/tinyasr`)
- **Upstream:** https://github.com/dkaraush/tinyasr (commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`)
- **Models:** https://huggingface.co/TelegramMessenger/TinyASR (`en-fa.tzf.gz`, `fa.tzf.gz`, `tinylid.bin.gz`)
- **License:** Apache License 2.0
- Local modification: Added `Options::pause_ms: u32` (default `850`) wired to adaptive VAD end-of-utterance pause tolerance in `session.rs`.

## Silero VAD
- **Upstream:** https://github.com/snakers4/silero-vad (`silero_vad.onnx`)
- **License:** MIT License

## Tauri v2 & Rust Ecosystem
- **Tauri (`tauri`, `tauri-plugin-global-shortcut`, `tauri-plugin-autostart`):** Apache-2.0 / MIT
- **cpal, serde, serde_json, tokio, reqwest, flate2, sha2, hex, dirs, log, env_logger, window-vibrancy, windows:** Apache-2.0 / MIT

## Fonts
- UI font stack falls back gracefully across `B Elm`, `B Esfahan`, `Vazirmatn` (SIL OFL 1.1), `Montserrat`, and system `Segoe UI`.
