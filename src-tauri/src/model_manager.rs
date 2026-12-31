use crate::config::{is_portable_mode, models_dir, ModelPack};
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

const HF_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models";

#[derive(Clone, Copy)]
pub struct ModelSpec {
    pub remote_name: &'static str,
    pub local_name: &'static str,
    pub expected_bytes: u64,
    pub sha256: &'static str,
}

pub const VAD_SPEC: ModelSpec = ModelSpec {
    remote_name: "silero_vad.onnx.gz",
    local_name: "silero_vad.onnx",
    expected_bytes: 1_936_861,
    sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
};

/// Default unified bilingual Persian + English pack (`langs = ["en", "fa"]`).
/// Enables instant zero-reload `FA <-> EN` session switching inside RAM.
pub const EN_FA_PACK_SPEC: ModelSpec = ModelSpec {
    remote_name: "en-fa.tzf.gz",
    local_name: "en-fa.tzf",
    expected_bytes: 30_111_631,
    sha256: "026ec5da9f9eede7619f2c18e1fe2766a389dd6368f998572d2edc7cb9e36411",
};

/// Optional advanced pure Persian TZF7 Zapformer pack (`langs = ["fa"]`).
pub const PURE_FA_PACK_SPEC: ModelSpec = ModelSpec {
    remote_name: "fa.tzf.gz",
    local_name: "fa.tzf",
    expected_bytes: 35_815_690,
    sha256: "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f",
};

/// Telegram `tinylid` spoken language identifier (~3.7 MiB) for `Auto FA/EN` mode.
pub const LID_SPEC: ModelSpec = ModelSpec {
    remote_name: "tinylid.bin.gz",
    local_name: "tinylid.bin",
    expected_bytes: 3_877_996,
    sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
};

pub fn pack_spec(pack: ModelPack) -> ModelSpec {
    match pack {
        ModelPack::EnFa => EN_FA_PACK_SPEC,
        ModelPack::PureFa => PURE_FA_PACK_SPEC,
    }
}

pub fn vad_path() -> PathBuf {
    models_dir().join(VAD_SPEC.local_name)
}

pub fn pack_path(pack: ModelPack) -> PathBuf {
    models_dir().join(pack_spec(pack).local_name)
}

pub fn lid_path() -> PathBuf {
    models_dir().join(LID_SPEC.local_name)
}

pub fn is_pack_cached(pack: ModelPack, require_lid: bool) -> bool {
    let base_ok =
        file_looks_ready(&vad_path(), 100_000) && file_looks_ready(&pack_path(pack), 1_000_000);
    if require_lid {
        base_ok && file_looks_ready(&lid_path(), 500_000)
    } else {
        base_ok
    }
}

pub fn is_lid_cached() -> bool {
    file_looks_ready(&lid_path(), 500_000)
}

fn file_looks_ready(path: &Path, min_bytes: u64) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= min_bytes)
        .unwrap_or(false)
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub vad_ready: bool,
    pub en_fa_ready: bool,
    pub pure_fa_ready: bool,
    pub lid_ready: bool,
    pub portable: bool,
    pub models_dir: String,
}

pub fn get_model_status() -> ModelStatus {
    ModelStatus {
        vad_ready: file_looks_ready(&vad_path(), 100_000),
        en_fa_ready: file_looks_ready(&pack_path(ModelPack::EnFa), 1_000_000),
        pure_fa_ready: file_looks_ready(&pack_path(ModelPack::PureFa), 1_000_000),
        lid_ready: file_looks_ready(&lid_path(), 500_000),
        portable: is_portable_mode(),
        models_dir: models_dir().to_string_lossy().to_string(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelProgressEvent {
    pub lang: String,
    pub file: String,
    pub stage: String, // "downloading" | "verifying" | "extracting" | "ready" | "error"
    pub progress: f32,
    pub downloaded: u64,
    pub total: u64,
    pub message: Option<String>,
}

fn emit_progress(app: &AppHandle, evt: ModelProgressEvent) {
    let _ = app.emit("model-progress", evt);
}

/// Ensures Silero VAD, the requested ASR pack, and optionally `tinylid.bin` are cached on disk.
/// Performs zero network calls when already present.
pub async fn ensure_models_ready(
    app: &AppHandle,
    pack: ModelPack,
    need_lid: bool,
) -> Result<(PathBuf, PathBuf), String> {
    let dir = models_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Cannot create models directory: {e}"))?;

    let spec = pack_spec(pack);
    let dl_vad = !file_looks_ready(&vad_path(), 100_000);
    let dl_asr = !file_looks_ready(&pack_path(pack), 1_000_000);
    let dl_lid = need_lid && !file_looks_ready(&lid_path(), 500_000);

    if !dl_vad && !dl_asr && !dl_lid {
        return Ok((pack_path(pack), vad_path()));
    }

    let total_bytes = (if dl_vad { VAD_SPEC.expected_bytes } else { 0 })
        + (if dl_asr { spec.expected_bytes } else { 0 })
        + (if dl_lid { LID_SPEC.expected_bytes } else { 0 });
    let mut completed_bytes: u64 = 0;

    let client = reqwest::Client::builder()
        .user_agent("Titan/0.3 (Valhalla / AstroMHGN)")
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    if dl_vad {
        download_verify_extract(app, &client, pack.id(), &VAD_SPEC, &dir, completed_bytes, total_bytes).await?;
        completed_bytes += VAD_SPEC.expected_bytes;
    }

    if dl_asr {
        download_verify_extract(app, &client, pack.id(), &spec, &dir, completed_bytes, total_bytes).await?;
        completed_bytes += spec.expected_bytes;
    }

    if dl_lid {
        download_verify_extract(app, &client, "auto", &LID_SPEC, &dir, completed_bytes, total_bytes).await?;
    }

    emit_progress(
        app,
        ModelProgressEvent {
            lang: if need_lid { "auto" } else { pack.id() }.to_string(),
            file: spec.local_name.to_string(),
            stage: "ready".to_string(),
            progress: 1.0,
            downloaded: total_bytes,
            total: total_bytes,
            message: None,
        },
    );

    Ok((pack_path(pack), vad_path()))
}

async fn download_verify_extract(
    app: &AppHandle,
    client: &reqwest::Client,
    lang_id: &str,
    spec: &ModelSpec,
    dir: &Path,
    base_bytes: u64,
    total_bytes: u64,
) -> Result<(), String> {
    let url = format!("{HF_BASE}/{}", spec.remote_name);
    let gz_part = dir.join(format!("{}.part", spec.remote_name));
    let dest = dir.join(spec.local_name);
    let dest_tmp = dir.join(format!("{}.tmp", spec.local_name));

    log::info!("Downloading model {url}");
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Network error downloading {}: {e}", spec.remote_name))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Failed to download {}: HTTP {}",
            spec.remote_name,
            resp.status()
        ));
    }

    let remote_total = resp.content_length().unwrap_or(spec.expected_bytes);
    let mut file =
        File::create(&gz_part).map_err(|e| format!("Cannot create {}: {e}", gz_part.display()))?;
    let mut hasher = Sha256::new();
    let mut downloaded_file: u64 = 0;
    let mut last_emit_bytes: u64 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res
            .map_err(|e| format!("Download interrupted for {}: {e}", spec.remote_name))?;
        file.write_all(&chunk)
            .map_err(|e| format!("Disk write error for {}: {e}", spec.remote_name))?;
        hasher.update(&chunk);
        downloaded_file += chunk.len() as u64;

        if downloaded_file - last_emit_bytes >= 131_072 || downloaded_file >= remote_total {
            last_emit_bytes = downloaded_file;
            let overall = base_bytes.saturating_add(downloaded_file.min(spec.expected_bytes));
            let frac = if total_bytes > 0 {
                (overall as f32 / total_bytes as f32).clamp(0.0, 0.96)
            } else {
                0.5
            };
            emit_progress(
                app,
                ModelProgressEvent {
                    lang: lang_id.to_string(),
                    file: spec.remote_name.to_string(),
                    stage: "downloading".to_string(),
                    progress: frac,
                    downloaded: overall,
                    total: total_bytes,
                    message: None,
                },
            );
        }
    }

    file.flush()
        .map_err(|e| format!("Flush error for {}: {e}", spec.remote_name))?;
    drop(file);

    emit_progress(
        app,
        ModelProgressEvent {
            lang: lang_id.to_string(),
            file: spec.remote_name.to_string(),
            stage: "verifying".to_string(),
            progress: ((base_bytes + spec.expected_bytes) as f32 / total_bytes.max(1) as f32)
                .clamp(0.0, 0.97),
            downloaded: base_bytes + downloaded_file,
            total: total_bytes,
            message: None,
        },
    );

    let actual_hex = hex::encode(hasher.finalize());
    if actual_hex != spec.sha256 {
        let _ = fs::remove_file(&gz_part);
        return Err(format!(
            "SHA-256 mismatch for {}: expected {}, got {}",
            spec.remote_name, spec.sha256, actual_hex
        ));
    }

    emit_progress(
        app,
        ModelProgressEvent {
            lang: lang_id.to_string(),
            file: spec.local_name.to_string(),
            stage: "extracting".to_string(),
            progress: 0.98,
            downloaded: total_bytes,
            total: total_bytes,
            message: None,
        },
    );

    let gz_part_clone = gz_part.clone();
    let dest_tmp_clone = dest_tmp.clone();
    let dest_clone = dest.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let src = File::open(&gz_part_clone)
            .map_err(|e| format!("Cannot open {}: {e}", gz_part_clone.display()))?;
        let mut decoder = GzDecoder::new(src);
        let mut out = File::create(&dest_tmp_clone)
            .map_err(|e| format!("Cannot create {}: {e}", dest_tmp_clone.display()))?;
        io::copy(&mut decoder, &mut out).map_err(|e| format!("Decompression error: {e}"))?;
        out.flush().map_err(|e| format!("Flush error: {e}"))?;
        drop(out);
        fs::rename(&dest_tmp_clone, &dest_clone)
            .map_err(|e| format!("Failed to finalize {}: {e}", dest_clone.display()))?;
        let _ = fs::remove_file(&gz_part_clone);
        Ok(())
    })
    .await
    .map_err(|e| format!("Extract task panicked: {e}"))??;

    log::info!("Installed model {}", dest.display());
    Ok(())
}
