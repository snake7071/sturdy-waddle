// GNU General Public License v3.0
//! Native audio playback for synthesized speech (rodio → ALSA/PipeWire,
//! WASAPI, CoreAudio).
//!
//! Playing in the WebView isn't reliable on Linux: WebKitGTK decodes audio with
//! the system's GStreamer plugins, and minimal installs lack the WAV/MP3
//! demuxers and `autoaudiosink` (gst-plugins-good). rodio decodes WAV/MP3 itself
//! and talks to the sound server directly — no external player, real volume
//! control, and we know exactly when a line ends.
//!
//! Synthesis returns a *token*; the audio stays here until `voice_play(token)`.

use rodio::mixer::Mixer;
use rodio::{Decoder, OutputStreamBuilder, Sink};
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Synthesized clips waiting to be played (prefetched lines of a reply).
const MAX_PENDING: usize = 16;

fn pending() -> &'static Mutex<VecDeque<(String, Vec<u8>)>> {
    static PENDING: OnceLock<Mutex<VecDeque<(String, Vec<u8>)>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Stores a clip and returns its token.
pub fn store(bytes: Vec<u8>) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let token = format!("clip-{}", NEXT.fetch_add(1, Ordering::SeqCst));
    let mut q = pending().lock().unwrap_or_else(|e| e.into_inner());
    q.push_back((token.clone(), bytes));
    while q.len() > MAX_PENDING {
        q.pop_front();
    }
    token
}

fn take(token: &str) -> Option<Vec<u8>> {
    let mut q = pending().lock().unwrap_or_else(|e| e.into_inner());
    let pos = q.iter().position(|(t, _)| t == token)?;
    q.remove(pos).map(|(_, b)| b)
}

/// Close the output device after this much silence, so the app doesn't show
/// up as "playing" in the sound server and the device can power down.
const IDLE_CLOSE: Duration = Duration::from_secs(30);

struct Output {
    mixer: Option<Mixer>,
    /// Clips currently using the mixer.
    active: usize,
    last_used: Instant,
}

fn output() -> &'static Mutex<Output> {
    static OUTPUT: OnceLock<Mutex<Output>> = OnceLock::new();
    OUTPUT.get_or_init(|| Mutex::new(Output { mixer: None, active: 0, last_used: Instant::now() }))
}

/// Keeps the output open while a clip plays.
struct PlayGuard;

impl Drop for PlayGuard {
    fn drop(&mut self) {
        let mut out = output().lock().unwrap_or_else(|e| e.into_inner());
        out.active = out.active.saturating_sub(1);
        out.last_used = Instant::now();
    }
}

/// Returns the mixer of the (lazily opened) output stream. The stream lives on
/// its own thread, which closes it after `IDLE_CLOSE` without playback. Taking
/// the mixer and the idle check share one lock, so a clip never starts on a
/// stream that is being closed.
fn acquire_mixer() -> Result<(Mixer, PlayGuard), String> {
    let mut out = output().lock().unwrap_or_else(|e| e.into_inner());
    if out.mixer.is_none() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("voice-audio".into())
            .spawn(move || {
                let mut stream = match OutputStreamBuilder::open_default_stream() {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx.send(Err(format!("Нет аудиовыхода: {e}")));
                        return;
                    }
                };
                stream.log_on_drop(false);
                let _ = tx.send(Ok(stream.mixer().clone()));
                loop {
                    std::thread::park_timeout(Duration::from_secs(5));
                    let mut out = output().lock().unwrap_or_else(|e| e.into_inner());
                    if out.active == 0 && out.last_used.elapsed() >= IDLE_CLOSE {
                        out.mixer = None;
                        break; // drops `stream` → device released
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let mixer = rx.recv().map_err(|_| "Аудиопоток не запустился".to_string())??;
        out.mixer = Some(mixer);
    }
    out.active += 1;
    out.last_used = Instant::now();
    Ok((out.mixer.clone().expect("mixer just set"), PlayGuard))
}

fn current() -> &'static Mutex<Option<Arc<Sink>>> {
    static CURRENT: OnceLock<Mutex<Option<Arc<Sink>>>> = OnceLock::new();
    CURRENT.get_or_init(|| Mutex::new(None))
}

pub fn stop() {
    if let Some(sink) = current().lock().unwrap_or_else(|e| e.into_inner()).take() {
        sink.stop();
    }
}

/// Plays WAV/MP3 bytes and blocks until the clip ends or `stop()` is called.
fn play_bytes(bytes: Vec<u8>, volume: f32) -> Result<(), String> {
    let decoder = Decoder::new(Cursor::new(bytes)).map_err(|e| format!("Не удалось декодировать звук: {e}"))?;
    let (mixer, _guard) = acquire_mixer()?;
    let sink = Arc::new(Sink::connect_new(&mixer));
    sink.set_volume(volume.clamp(0.0, 1.0));
    sink.append(decoder);
    {
        let mut slot = current().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = slot.replace(sink.clone()) {
            prev.stop();
        }
    }
    sink.sleep_until_end();
    let mut slot = current().lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().map(|s| Arc::ptr_eq(s, &sink)).unwrap_or(false) {
        *slot = None;
    }
    Ok(())
}

/// Plays a synthesized clip; resolves when it has finished (or was stopped).
#[tauri::command]
pub async fn voice_play(token: String, volume: Option<f32>) -> Result<(), String> {
    let bytes = take(&token).ok_or("Аудио уже воспроизведено или устарело.")?;
    tauri::async_runtime::spawn_blocking(move || play_bytes(bytes, volume.unwrap_or(1.0)))
        .await
        .map_err(|e| e.to_string())?
}

/// Plays a short remote sample (voice catalog previews, Hugging Face only).
#[tauri::command]
pub async fn voice_play_url(url: String, volume: Option<f32>) -> Result<(), String> {
    if !url.starts_with("https://huggingface.co/") {
        return Err("Сэмплы загружаются только с huggingface.co.".into());
    }
    let resp = super::download::client()?
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Сеть: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Сэмпл недоступен: {e}"))?;
    if resp.content_length().unwrap_or(0) > 20 * 1024 * 1024 {
        return Err("Сэмпл слишком большой.".into());
    }
    let bytes = resp.bytes().await.map_err(|e| format!("Сеть: {e}"))?.to_vec();
    tauri::async_runtime::spawn_blocking(move || play_bytes(bytes, volume.unwrap_or(1.0)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn voice_stop() {
    stop();
}

/// Drops prefetched clips that will never be played (reply interrupted).
#[tauri::command]
pub fn voice_discard(tokens: Vec<String>) {
    for t in tokens {
        let _ = take(&t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_are_taken_once_and_capped() {
        let a = store(vec![1]);
        assert_eq!(take(&a), Some(vec![1]));
        assert_eq!(take(&a), None);
        let tokens: Vec<String> = (0..MAX_PENDING + 3).map(|i| store(vec![i as u8])).collect();
        assert!(take(&tokens[0]).is_none(), "oldest evicted");
        assert!(take(tokens.last().unwrap()).is_some());
    }
}
