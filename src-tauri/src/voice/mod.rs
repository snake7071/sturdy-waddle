// GNU General Public License v3.0
// Local text-to-speech.
//
//   - Voice library (`registry`): Piper neural voices and character voices
//     (Piper + RVC). Synthesis returns WAV bytes; the frontend plays them.
//   - Offline OS engines (`tts_speak`): espeak-ng/espeak/spd-say (Linux),
//     `say` (macOS), PowerShell + SAPI (Windows). Robotic last-resort fallback,
//     played in a child process so `tts_stop` can interrupt it.

pub mod audio;
pub mod download;
pub mod piper;
pub mod registry;
pub mod rvc;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::State;

/// Holds the currently playing child process and a request generation token.
pub struct VoiceState {
    pub child: Mutex<Option<Child>>,
    pub generation: AtomicU64,
}

impl Default for VoiceState {
    fn default() -> Self {
        Self {
            child: Mutex::new(None),
            generation: AtomicU64::new(0),
        }
    }
}

impl VoiceState {
    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }
}

fn kill_current(state: &VoiceState) {
    if let Ok(mut guard) = state.child.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_with(bin: &str, args: &[&str]) -> Result<Child, std::io::Error> {
    Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// True when `name --version` runs successfully (cross-platform, no PATH parsing).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn command_exists(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Looks up an executable on `PATH` without spawning it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn binary_in_path(name: &str) -> bool {
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            if dir.is_empty() {
                continue;
            }
            if Path::new(dir).join(name).is_file() {
                return true;
            }
        }
    }
    false
}

pub(crate) fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("companion");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("companion");
    }
    std::env::temp_dir().join("companion")
}

pub(crate) fn piper_models_dir() -> PathBuf {
    config_dir().join("piper")
}

/// Locates the `piper` CLI: `$PATH` first, then the bundled copy.
pub(crate) fn find_piper_bin() -> Option<PathBuf> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        if binary_in_path("piper") {
            if let Ok(path) = std::env::var("PATH") {
                for dir in path.split(':') {
                    if dir.is_empty() {
                        continue;
                    }
                    let candidate = Path::new(dir).join("piper");
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if command_exists("piper") {
            return Some(PathBuf::from("piper"));
        }
    }

    let bundled = config_dir().join("bin").join("piper");
    if bundled.is_file() {
        return Some(bundled);
    }

    None
}

// ---------------------------------------------------------------------------
// Offline OS engines
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn spawn_system_tts(text: &str, rate: f64, pitch: f64, volume: f64) -> Result<Child, String> {
    // espeak-ng treats a leading '-' as an option, so guard the text.
    let safe_text = if text.starts_with('-') {
        format!(" {}", text)
    } else {
        text.to_string()
    };

    let wpm = (rate * 175.0).round().clamp(80.0, 450.0) as i32;
    let pitch_i = (pitch / 2.0 * 99.0).round().clamp(0.0, 99.0) as i32;
    let amplitude = (volume * 200.0).round().clamp(0.0, 200.0) as i32;

    let wpm_s = wpm.to_string();
    let pitch_s = pitch_i.to_string();
    let amp_s = amplitude.to_string();

    let engine_args: [&str; 6] = ["-s", &wpm_s, "-p", &pitch_s, "-a", &amp_s];
    let mut with_text: Vec<&str> = engine_args.to_vec();
    with_text.push(&safe_text);

    if let Ok(child) = spawn_with("espeak-ng", &with_text) {
        return Ok(child);
    }
    if let Ok(child) = spawn_with("espeak", &with_text) {
        return Ok(child);
    }

    let spd_rate = (rate * 50.0).round().clamp(-100.0, 100.0) as i32;
    let spd_rate_s = spd_rate.to_string();
    if let Ok(child) = spawn_with("spd-say", &["-r", &spd_rate_s, &safe_text]) {
        return Ok(child);
    }

    Err("Не найден системный движок TTS. Установите espeak-ng или speech-dispatcher (spd-say).".into())
}

#[cfg(target_os = "macos")]
fn spawn_system_tts(text: &str, rate: f64, _pitch: f64, _volume: f64) -> Result<Child, String> {
    let wpm = (rate * 175.0).round().clamp(90.0, 400.0) as i32;
    let wpm_s = wpm.to_string();
    spawn_with("say", &["-r", &wpm_s, text])
        .map_err(|e| format!("Не удалось запустить системный `say`: {}", e))
}

#[cfg(target_os = "windows")]
fn spawn_system_tts(text: &str, rate: f64, _pitch: f64, volume: f64) -> Result<Child, String> {
    use std::os::windows::process::CommandExt;

    let path = std::env::temp_dir().join(format!("companion_tts_{}.txt", std::process::id()));
    std::fs::write(&path, text).map_err(|e| format!("Не удалось записать TTS-текст: {}", e))?;

    let rate_adj = ((rate - 1.0) * 5.0).round().clamp(-10.0, 10.0) as i32;
    let volume_pct = (volume * 100.0).round().clamp(0.0, 100.0) as i32;
    let escaped_path = path.to_string_lossy().replace('\'', "''");

    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $t = Get-Content -Raw -LiteralPath '{}'; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.Rate = {}; $s.Volume = {}; $s.Speak($t); \
         Remove-Item -LiteralPath '{}' -Force -ErrorAction SilentlyContinue",
        escaped_path, rate_adj, volume_pct, escaped_path
    );

    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|e| format!("Не удалось запустить PowerShell SAPI: {}", e))
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn spawn_system_tts(_text: &str, _rate: f64, _pitch: f64, _volume: f64) -> Result<Child, String> {
    Err("Нативная озвучка не поддерживается на этой платформе.".into())
}

// ---------------------------------------------------------------------------
// Piper installation (binary + default Russian voice)
// ---------------------------------------------------------------------------

/// Recursively copies the contents of `src` into `dst`.
fn copy_dir_contents(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_contents(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn piper_asset() -> Result<&'static str, String> {
    #[cfg(target_os = "linux")]
    return Ok(match std::env::consts::ARCH {
        "aarch64" => "piper_linux_aarch64.tar.gz",
        "arm" => "piper_linux_armv7l.tar.gz",
        _ => "piper_linux_x86_64.tar.gz",
    });
    #[cfg(target_os = "macos")]
    return Ok(match std::env::consts::ARCH {
        "aarch64" => "piper_macos_aarch64.tar.gz",
        _ => "piper_macos_x64.tar.gz",
    });
    #[cfg(target_os = "windows")]
    return Ok("piper_windows_amd64.zip");
    #[allow(unreachable_code)]
    Err("Piper недоступен для этой платформы.".into())
}

/// Unpacks a downloaded Piper release archive into the app's bin dir.
fn extract_piper(archive: &Path) -> Result<(), String> {
    let bin_dir = config_dir().join("bin");
    std::fs::create_dir_all(&bin_dir).map_err(|e| format!("Не удалось создать bin: {}", e))?;
    let extract_dir = std::env::temp_dir().join(format!("companion_piper_extract_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&extract_dir);
    std::fs::create_dir_all(&extract_dir).map_err(|e| format!("Распаковка: {}", e))?;

    if archive.extension().and_then(|e| e.to_str()) == Some("zip") {
        let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("Архив Piper: {}", e))?;
        zip.extract(&extract_dir).map_err(|e| format!("Не удалось распаковать Piper: {}", e))?;
    } else {
        let status = Command::new("tar")
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(&extract_dir)
            .status()
            .map_err(|e| format!("tar не запустился: {}", e))?;
        if !status.success() {
            return Err("Не удалось распаковать Piper.".into());
        }
    }

    let result = copy_dir_contents(&extract_dir.join("piper"), &bin_dir)
        .map_err(|e| format!("Не удалось установить Piper: {}", e));
    let _ = std::fs::remove_dir_all(&extract_dir);
    result
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

/// Reports whether a native offline speech engine (espeak/spd-say/say/SAPI) is installed.
#[tauri::command]
pub fn tts_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        binary_in_path("espeak-ng") || binary_in_path("espeak") || binary_in_path("spd-say")
    }
    #[cfg(target_os = "macos")]
    {
        binary_in_path("say")
    }
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

/// True when the `piper` CLI is available.
#[tauri::command]
pub fn tts_piper_available() -> bool {
    find_piper_bin().is_some()
}

/// One-click setup: installs the Piper CLI (if missing) and the default Russian
/// voice, reporting progress under `job`. Returns the voice id.
#[tauri::command]
pub async fn tts_piper_setup(app: tauri::AppHandle, job: String) -> Result<String, String> {
    let result = async {
        if find_piper_bin().is_none() {
            let asset = piper_asset()?;
            let url = format!("https://github.com/rhasspy/piper/releases/download/2023.11.14-2/{}", asset);
            let archive = std::env::temp_dir().join(format!("companion_{}", asset));
            download::download(&app, &job, "Движок Piper", &url, &archive).await?;
            let a = archive.clone();
            tauri::async_runtime::spawn_blocking(move || extract_piper(&a))
                .await
                .map_err(|e| e.to_string())??;
            let _ = std::fs::remove_file(&archive);
        }
        const KEY: &str = "ru_RU-irina-medium";
        if piper::model_path(KEY).is_none() {
            const BASE: &str =
                "https://huggingface.co/rhasspy/piper-voices/resolve/main/ru/ru_RU/irina/medium/ru_RU-irina-medium";
            let dir = piper_models_dir();
            download::download(&app, &job, "Конфиг голоса", &format!("{}.onnx.json", BASE), &dir.join(format!("{}.onnx.json", KEY))).await?;
            download::download(&app, &job, "Русский голос Ирина", &format!("{}.onnx", BASE), &dir.join(format!("{}.onnx", KEY))).await?;
        }
        Ok(registry::piper_voice_id(KEY))
    }
    .await;
    download::emit_done(&app, &job, result.as_ref().err().cloned());
    download::finish_job(&job);
    result
}

/// Speaks `text` with the offline OS voice, interrupting any previous line.
#[tauri::command]
pub fn tts_speak(
    state: State<'_, VoiceState>,
    text: String,
    rate: Option<f64>,
    pitch: Option<f64>,
    volume: Option<f64>,
) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }

    state.next_generation();
    kill_current(&state);

    let child = spawn_system_tts(
        trimmed,
        rate.unwrap_or(1.0),
        pitch.unwrap_or(1.0),
        volume.unwrap_or(1.0),
    )?;

    if let Ok(mut guard) = state.child.lock() {
        *guard = Some(child);
    }

    Ok(())
}

/// Stops the current utterance, if any.
#[tauri::command]
pub fn tts_stop(state: State<'_, VoiceState>) -> Result<(), String> {
    state.next_generation();
    kill_current(&state);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_voice_state_starts_empty() {
        let state = VoiceState::default();
        assert!(state.child.lock().unwrap().is_none());
        assert_eq!(state.generation.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn test_generation_monotonic() {
        let state = VoiceState::default();
        let a = state.next_generation();
        let b = state.next_generation();
        assert!(b > a);
        assert!(!state.is_current(a));
        assert!(state.is_current(b));
    }

    #[test]
    fn test_config_dir_resolves() {
        let dir = config_dir();
        assert!(!dir.as_os_str().is_empty());
        assert!(piper_models_dir().ends_with("piper"));
    }
}
