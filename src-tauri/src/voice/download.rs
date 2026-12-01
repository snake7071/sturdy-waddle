// GNU General Public License v3.0
//! HTTP downloads for voice models and runtimes, with progress events and
//! cancellation.
//!
//! Every download belongs to a *job* (an id chosen by the frontend). Progress is
//! broadcast as `voice-download-progress` events so any window can render it, and
//! `voice_download_cancel(job)` aborts all transfers of that job.

use futures_util::StreamExt;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// Hard ceiling for a single file (RVC indexes can reach ~700 MB).
const MAX_FILE_BYTES: u64 = 3 * 1024 * 1024 * 1024;

pub const PROGRESS_EVENT: &str = "voice-download-progress";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub job: String,
    /// Human-readable step ("Скачиваю model.pth", "Устанавливаю PyTorch"…).
    pub stage: String,
    pub received: u64,
    /// 0 when unknown.
    pub total: u64,
    pub done: bool,
    pub error: Option<String>,
}

pub fn emit(app: &AppHandle, job: &str, stage: &str, received: u64, total: u64) {
    let _ = app.emit(
        PROGRESS_EVENT,
        Progress { job: job.into(), stage: stage.into(), received, total, done: false, error: None },
    );
}

pub fn emit_done(app: &AppHandle, job: &str, error: Option<String>) {
    let _ = app.emit(
        PROGRESS_EVENT,
        Progress { job: job.into(), stage: String::new(), received: 0, total: 0, done: true, error },
    );
}

fn cancels() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static CANCELS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    CANCELS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Cancellation flag of a job (created on first use).
pub fn cancel_flag(job: &str) -> Arc<AtomicBool> {
    let mut map = cancels().lock().unwrap_or_else(|e| e.into_inner());
    map.entry(job.to_string()).or_insert_with(|| Arc::new(AtomicBool::new(false))).clone()
}

pub fn is_cancelled(job: &str) -> bool {
    cancel_flag(job).load(Ordering::SeqCst)
}

/// Forgets a finished job so its id can be reused.
pub fn finish_job(job: &str) {
    if let Ok(mut map) = cancels().lock() {
        map.remove(job);
    }
}

#[tauri::command]
pub fn voice_download_cancel(job: String) {
    cancel_flag(&job).store(true, Ordering::SeqCst);
}

pub const CANCELLED: &str = "Отменено.";

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("companion-desktop")
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("HTTP-клиент: {e}"))
}

/// Downloads `url` into `dest`, reporting progress under `job` with `stage`.
/// Writes to `dest.part` first and renames on success, so a cancelled or failed
/// transfer never leaves a truncated file behind.
pub async fn download(app: &AppHandle, job: &str, stage: &str, url: &str, dest: &Path) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Разрешены только HTTPS-ссылки.".into());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать {}: {e}", parent.display()))?;
    }
    let part = dest.with_extension(format!(
        "{}part",
        dest.extension().and_then(|e| e.to_str()).map(|e| format!("{e}.")).unwrap_or_default()
    ));

    let resp = client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Сеть: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Сервер ответил {} для {url}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    if total > MAX_FILE_BYTES {
        return Err(format!("Файл слишком большой ({} МБ).", total / 1_000_000));
    }

    let flag = cancel_flag(job);
    let result = async {
        let mut file = tokio::fs::File::create(&part)
            .await
            .map_err(|e| format!("Не удалось создать файл: {e}"))?;
        let mut stream = resp.bytes_stream();
        let mut received: u64 = 0;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        emit(app, job, stage, 0, total);
        while let Some(chunk) = stream.next().await {
            if flag.load(Ordering::SeqCst) {
                return Err(CANCELLED.to_string());
            }
            let chunk = chunk.map_err(|e| format!("Обрыв загрузки: {e}"))?;
            received += chunk.len() as u64;
            if received > MAX_FILE_BYTES {
                return Err("Файл слишком большой.".into());
            }
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(|e| format!("Запись на диск: {e}"))?;
            if last_emit.elapsed() >= Duration::from_millis(150) {
                emit(app, job, stage, received, total);
                last_emit = Instant::now();
            }
        }
        tokio::io::AsyncWriteExt::flush(&mut file).await.map_err(|e| e.to_string())?;
        emit(app, job, stage, received, total.max(received));
        Ok::<(), String>(())
    }
    .await;

    match result {
        Ok(()) => tokio::fs::rename(&part, dest)
            .await
            .map_err(|e| format!("Не удалось сохранить {}: {e}", dest.display())),
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            Err(e)
        }
    }
}
