// GNU General Public License v3.0
//! Character voices: RVC (Retrieval-based Voice Conversion).
//!
//! Piper speaks the text; RVC re-voices that audio with a character model
//! (`.pth` + optional `.index`). RVC needs PyTorch, so it runs in an optional,
//! app-managed Python environment (the "voice runtime"):
//!
//! ```text
//! ~/.local/share/companion/voice-runtime/
//!   venv/            uv-managed Python 3.11 + torch (CPU) + infer-rvc-python
//!   hf/              Hugging Face cache (HuBERT feature extractor)
//!   rmvpe.pt         pitch estimator
//!   rvc_worker.py    long-lived worker (JSON lines over stdin/stdout)
//!   .ready           written when installation completed
//! ```

use super::download::{self, CANCELLED};
use super::{config_dir, piper};
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

const WORKER_SCRIPT: &str = include_str!("rvc_worker.py");

/// Versions verified together on CPU (Linux x86_64, Python 3.11): RTF ≈ 0.8 on a
/// 4-core laptop CPU with RMVPE. Bump deliberately.
const PYTHON_VERSION: &str = "3.11";
const TORCH_PACKAGES: &[&str] = &["torch==2.15.0", "torchaudio==2.11.1", "torchvision==0.29.2"];
const RVC_PACKAGE: &str = "infer-rvc-python==1.3.1";
const TORCH_CPU_INDEX: &str = "https://download.pytorch.org/whl/cpu";
const RMVPE_URL: &str = "https://huggingface.co/r3gm/sonitranslate_voice_models/resolve/main/rmvpe.pt";

pub fn runtime_dir() -> PathBuf {
    let data = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_else(std::env::temp_dir);
    data.join("companion").join("voice-runtime")
}

fn venv_python() -> PathBuf {
    let venv = runtime_dir().join("venv");
    if cfg!(windows) {
        venv.join("Scripts").join("python.exe")
    } else {
        venv.join("bin").join("python")
    }
}

fn ready_marker() -> PathBuf {
    runtime_dir().join(".ready")
}

pub fn runtime_ready() -> bool {
    ready_marker().is_file() && venv_python().is_file()
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if let Ok(meta) = std::fs::symlink_metadata(&p) {
                if meta.is_dir() {
                    total += dir_size(&p);
                } else {
                    total += meta.len();
                }
            }
        }
    }
    total
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    pub installed: bool,
    pub size_bytes: u64,
    pub path: String,
}

#[tauri::command]
pub async fn voice_runtime_status() -> RuntimeStatus {
    tauri::async_runtime::spawn_blocking(|| RuntimeStatus {
        installed: runtime_ready(),
        size_bytes: if runtime_dir().exists() { dir_size(&runtime_dir()) } else { 0 },
        path: runtime_dir().display().to_string(),
    })
    .await
    .unwrap_or(RuntimeStatus { installed: false, size_bytes: 0, path: String::new() })
}

#[tauri::command]
pub async fn voice_runtime_remove() -> Result<(), String> {
    stop_worker();
    tauri::async_runtime::spawn_blocking(|| {
        let dir = runtime_dir();
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("Не удалось удалить {}: {e}", dir.display()))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// Installation
// ---------------------------------------------------------------------------

/// Finds `uv` on PATH or in the app's bin dir.
fn find_uv() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    let bundled = config_dir().join("bin").join(exe);
    if bundled.is_file() {
        return Some(bundled);
    }
    let ok = Command::new("uv")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok.then(|| PathBuf::from("uv"))
}

fn uv_asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("uv-x86_64-unknown-linux-gnu.tar.gz"),
        ("linux", "aarch64") => Some("uv-aarch64-unknown-linux-gnu.tar.gz"),
        ("macos", "x86_64") => Some("uv-x86_64-apple-darwin.tar.gz"),
        ("macos", "aarch64") => Some("uv-aarch64-apple-darwin.tar.gz"),
        ("windows", "x86_64") => Some("uv-x86_64-pc-windows-msvc.zip"),
        _ => None,
    }
}

async fn ensure_uv(app: &AppHandle, job: &str) -> Result<PathBuf, String> {
    if let Some(uv) = find_uv() {
        return Ok(uv);
    }
    let asset = uv_asset().ok_or("uv недоступен для этой платформы — установите uv вручную.")?;
    let url = format!("https://github.com/astral-sh/uv/releases/latest/download/{asset}");
    let tmp = std::env::temp_dir().join(format!("companion_uv_{}", std::process::id()));
    let archive = tmp.join(asset);
    download::download(app, job, "Загрузка uv", &url, &archive).await?;

    let bin_dir = config_dir().join("bin");
    tauri::async_runtime::spawn_blocking(move || -> Result<PathBuf, String> {
        std::fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
        if asset.ends_with(".zip") {
            let file = std::fs::File::open(&archive).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
                let name = entry.enclosed_name().and_then(|p| p.file_name().map(|n| n.to_owned()));
                if let Some(name) = name.filter(|n| n == "uv.exe") {
                    let mut out = std::fs::File::create(bin_dir.join(name)).map_err(|e| e.to_string())?;
                    std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                }
            }
        } else {
            let status = Command::new("tar")
                .arg("-xzf")
                .arg(&archive)
                .arg("-C")
                .arg(&tmp)
                .status()
                .map_err(|e| format!("tar: {e}"))?;
            if !status.success() {
                return Err("Не удалось распаковать uv.".into());
            }
            let dir_name = asset.trim_end_matches(".tar.gz");
            std::fs::copy(tmp.join(dir_name).join("uv"), bin_dir.join("uv")).map_err(|e| format!("uv: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(bin_dir.join("uv"), std::fs::Permissions::from_mode(0o755));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
        find_uv().ok_or("uv не установился.".into())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Runs a step of the installer, forwarding its output lines as progress and
/// killing it if the job is cancelled.
async fn run_step(app: &AppHandle, job: &str, stage: &str, mut cmd: Command) -> Result<(), String> {
    let app = app.clone();
    let job = job.to_string();
    let stage = stage.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        download::emit(&app, &job, &stage, 0, 0);
        let mut child = cmd
            .env("HF_HOME", runtime_dir().join("hf"))
            .env("UV_PYTHON_PREFERENCE", "managed")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{stage}: не удалось запустить: {e}"))?;

        // Merge stdout+stderr into progress lines (uv and pip report on stderr).
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>)]
            .into_iter()
            .flatten()
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    let _ = tx.send(line);
                }
            });
        }
        drop(tx);

        let mut tail: Vec<String> = Vec::new();
        loop {
            if download::is_cancelled(&job) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CANCELLED.to_string());
            }
            while let Ok(line) = rx.try_recv() {
                let clean = line.trim().to_string();
                if !clean.is_empty() {
                    download::emit(&app, &job, &format!("{stage}: {}", clean.chars().take(90).collect::<String>()), 0, 0);
                    tail.push(clean);
                    if tail.len() > 8 {
                        tail.remove(0);
                    }
                }
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    // Drain what's left.
                    while let Ok(line) = rx.recv_timeout(Duration::from_millis(50)) {
                        tail.push(line);
                        if tail.len() > 8 {
                            tail.remove(0);
                        }
                    }
                    if status.success() {
                        return Ok(());
                    }
                    return Err(format!("{stage}: ошибка.\n{}", tail.join("\n")));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(120)),
                Err(e) => return Err(format!("{stage}: {e}")),
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// One-click installer for the character-voice runtime (~1–1.5 GB).
#[tauri::command]
pub async fn voice_runtime_install(app: AppHandle, job: String) -> Result<(), String> {
    let result = install(&app, &job).await;
    if result.is_err() {
        let _ = std::fs::remove_file(ready_marker());
    }
    download::emit_done(&app, &job, result.as_ref().err().cloned());
    download::finish_job(&job);
    result
}

async fn install(app: &AppHandle, job: &str) -> Result<(), String> {
    stop_worker();
    let dir = runtime_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать {}: {e}", dir.display()))?;
    let _ = std::fs::remove_file(ready_marker());

    let uv = ensure_uv(app, job).await?;

    if !venv_python().is_file() {
        let mut cmd = Command::new(&uv);
        cmd.args(["venv", "--python", PYTHON_VERSION]).arg(dir.join("venv"));
        run_step(app, job, "Python", cmd).await?;
    }

    let python = venv_python();
    let mut cmd = Command::new(&uv);
    cmd.args(["pip", "install", "--python"]).arg(&python);
    if !cfg!(target_os = "macos") {
        // CPU wheels only (~0.9 GB instead of ~5 GB for CUDA). Deliberately NO
        // `--extra-index-url pypi`: uv prefers extra indexes over the main one and
        // would pull the CUDA build from PyPI. The PyTorch index mirrors torch's deps.
        cmd.args(["--index-url", TORCH_CPU_INDEX]);
    }
    cmd.args(TORCH_PACKAGES);
    run_step(app, job, "PyTorch", cmd).await?;

    let mut cmd = Command::new(&uv);
    cmd.args(["pip", "install", "--python"]).arg(&python).arg(RVC_PACKAGE);
    run_step(app, job, "RVC", cmd).await?;

    let rmvpe = dir.join("rmvpe.pt");
    if !rmvpe.is_file() {
        download::download(app, job, "Модель высоты тона (RMVPE)", RMVPE_URL, &rmvpe).await?;
    }

    let script = dir.join("rvc_worker.py");
    std::fs::write(&script, WORKER_SCRIPT).map_err(|e| format!("Не удалось записать воркер: {e}"))?;
    let mut cmd = Command::new(&python);
    cmd.arg(&script).arg("prefetch").current_dir(&dir);
    run_step(app, job, "HuBERT", cmd).await?;

    std::fs::write(ready_marker(), RVC_PACKAGE).map_err(|e| e.to_string())?;
    download::emit(app, job, "Готово", 1, 1);
    Ok(())
}

// ---------------------------------------------------------------------------
// Worker
// ---------------------------------------------------------------------------

struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    last_used: Instant,
}

/// A warm worker holds ~1.5–2 GB of RAM (torch + HuBERT + the character model);
/// release it after this long without use. The next line cold-starts again.
const WORKER_IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Background reaper: stops the worker once it has been idle for too long.
fn ensure_reaper() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new().name("rvc-reaper".into()).spawn(|| loop {
            std::thread::sleep(Duration::from_secs(30));
            // try_lock: never wait behind a conversion in progress.
            if let Ok(mut slot) = worker_slot().try_lock() {
                let idle = slot.as_ref().map(|w| w.last_used.elapsed() >= WORKER_IDLE_TIMEOUT).unwrap_or(false);
                if idle {
                    if let Some(mut w) = slot.take() {
                        let _ = w.child.kill();
                        let _ = w.child.wait();
                    }
                }
            }
        });
    });
}

fn worker_slot() -> &'static Mutex<Option<Worker>> {
    static SLOT: OnceLock<Mutex<Option<Worker>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub fn stop_worker() {
    if let Ok(mut slot) = worker_slot().lock() {
        if let Some(mut w) = slot.take() {
            let _ = w.child.kill();
            let _ = w.child.wait();
        }
    }
}

fn spawn_worker() -> Result<Worker, String> {
    let dir = runtime_dir();
    let script = dir.join("rvc_worker.py");
    // Always refresh the script: the app may have been updated since install.
    std::fs::write(&script, WORKER_SCRIPT).map_err(|e| format!("Воркер: {e}"))?;

    let mut child = Command::new(venv_python())
        .arg(&script)
        .current_dir(&dir)
        .env("HF_HOME", dir.join("hf"))
        .env("HF_HUB_OFFLINE", "1")
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Не удалось запустить RVC: {e}"))?;
    let stdin = child.stdin.take().ok_or("RVC stdin")?;
    let mut stdout = BufReader::new(child.stdout.take().ok_or("RVC stdout")?);

    // First line = ready (torch import + model warmup can take a while).
    let mut line = String::new();
    stdout.read_line(&mut line).map_err(|e| format!("RVC: {e}"))?;
    if !line.contains("\"ready\": true") && !line.contains("\"ready\":true") {
        let _ = child.kill();
        return Err("RVC-воркер не запустился. Переустановите «Голоса персонажей».".into());
    }
    ensure_reaper();
    Ok(Worker { child, stdin, stdout, next_id: 1, last_used: Instant::now() })
}

fn request(worker: &mut Worker, payload: &serde_json::Value) -> Result<serde_json::Value, String> {
    let mut line = payload.to_string();
    line.push('\n');
    worker.stdin.write_all(line.as_bytes()).map_err(|e| format!("RVC: {e}"))?;
    worker.stdin.flush().map_err(|e| format!("RVC: {e}"))?;
    let mut resp = String::new();
    let n = worker.stdout.read_line(&mut resp).map_err(|e| format!("RVC: {e}"))?;
    if n == 0 {
        return Err("RVC-воркер завершился.".into());
    }
    serde_json::from_str(&resp).map_err(|e| format!("RVC: некорректный ответ: {e}"))
}

/// Writes 0.5 s of near-silence (16 kHz mono WAV) used to warm the worker up.
fn warmup_wav() -> Result<PathBuf, String> {
    let rate: u32 = 16_000;
    let samples = rate / 2;
    let mut data = Vec::with_capacity(44 + samples as usize * 2);
    let data_len = samples * 2;
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + data_len).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes()); // PCM
    data.extend_from_slice(&1u16.to_le_bytes()); // mono
    data.extend_from_slice(&rate.to_le_bytes());
    data.extend_from_slice(&(rate * 2).to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..samples {
        // A faint tone rather than digital silence keeps the pitch estimator happy.
        let v = ((i as f32 * 0.07).sin() * 300.0) as i16;
        data.extend_from_slice(&v.to_le_bytes());
    }
    let path = piper::temp_wav("rvc_warmup");
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Starts the worker and loads the model so the first real line is fast
/// (cold start: ~9 s Python/torch import + ~2–3 s model load on a laptop CPU).
pub fn warmup(model: &Path, index: Option<&Path>, pitch: i32, index_rate: f32, protect: f32) -> Result<(), String> {
    let input = warmup_wav()?;
    let result = convert(&input, model, index, pitch, index_rate, protect);
    let _ = std::fs::remove_file(&input);
    if let Ok(out) = &result {
        let _ = std::fs::remove_file(out);
    }
    result.map(|_| ())
}

/// Converts `input` (WAV) into the character voice and returns the new WAV path.
pub fn convert(
    input: &Path,
    model: &Path,
    index: Option<&Path>,
    pitch: i32,
    index_rate: f32,
    protect: f32,
) -> Result<PathBuf, String> {
    if !runtime_ready() {
        return Err("Для голосов персонажей установите дополнение «Голоса персонажей» во вкладке «Голоса».".into());
    }
    if !model.is_file() {
        return Err(format!("Модель персонажа не найдена: {}", model.display()));
    }
    let output = piper::temp_wav("rvc");
    let mut slot = worker_slot().lock().map_err(|_| "RVC занят")?;

    for attempt in 0..2 {
        if slot.is_none() {
            *slot = Some(spawn_worker()?);
        }
        let worker = slot.as_mut().expect("worker present");
        worker.last_used = Instant::now();
        let id = worker.next_id;
        worker.next_id += 1;
        let payload = serde_json::json!({
            "id": id,
            "cmd": "convert",
            "input": input,
            "output": output,
            "model": model,
            "index": index.filter(|p| p.is_file()),
            "pitch": pitch,
            "index_rate": index_rate,
            "protect": protect,
        });
        let started = Instant::now();
        match request(worker, &payload) {
            Ok(resp) if resp["ok"].as_bool() == Some(true) && output.is_file() => {
                if std::env::var_os("COMPANION_VOICE_DEBUG").is_some() {
                    eprintln!("[rvc] converted in {:?} (worker {} ms)", started.elapsed(), resp["ms"]);
                }
                return Ok(output);
            }
            Ok(resp) => {
                return Err(format!(
                    "RVC: {}",
                    resp["error"].as_str().unwrap_or("конвертация не удалась")
                ));
            }
            Err(e) => {
                // Worker crashed/exited: restart it once.
                if let Some(mut dead) = slot.take() {
                    let _ = dead.child.kill();
                    let _ = dead.child.wait();
                }
                if attempt == 1 {
                    return Err(e);
                }
            }
        }
    }
    Err("RVC недоступен.".into())
}
