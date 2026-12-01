// GNU General Public License v3.0
//! Piper (local neural TTS): synthesis and model metadata.

use super::{find_piper_bin, piper_models_dir};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

/// A unique temp WAV path (several syntheses can run at once with the pipeline).
pub fn temp_wav(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!("companion_{tag}_{}_{n}.wav", std::process::id()))
}

/// Resolves a model reference (file stem, `stem.onnx` or absolute path) to an
/// installed `.onnx` file.
pub fn model_path(model: &str) -> Option<PathBuf> {
    let direct = Path::new(model);
    if direct.is_absolute() {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    if model.contains('/') || model.contains('\\') || model.contains("..") {
        return None;
    }
    let stem = model.strip_suffix(".onnx").unwrap_or(model);
    let p = piper_models_dir().join(format!("{stem}.onnx"));
    p.is_file().then_some(p)
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PiperMeta {
    /// e.g. "ru_RU".
    pub lang: String,
    /// e.g. "Русский".
    pub lang_native: String,
    pub quality: String,
    /// (id, name) of each speaker; empty for single-speaker models.
    pub speakers: Vec<(u32, String)>,
    pub sample_rate: u32,
}

/// Reads `<model>.onnx.json` (Piper's config) for language and speakers.
pub fn read_meta(onnx: &Path) -> PiperMeta {
    let json_path = PathBuf::from(format!("{}.json", onnx.display()));
    let Ok(text) = std::fs::read_to_string(&json_path) else {
        return PiperMeta::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return PiperMeta::default();
    };
    let mut speakers: Vec<(u32, String)> = v["speaker_id_map"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(name, id)| id.as_u64().map(|id| (id as u32, name.clone())))
                .collect()
        })
        .unwrap_or_default();
    speakers.sort_by_key(|(id, _)| *id);
    if speakers.len() <= 1 {
        speakers.clear();
    }
    PiperMeta {
        lang: v["language"]["code"].as_str().unwrap_or("").to_string(),
        lang_native: v["language"]["name_native"].as_str().unwrap_or("").to_string(),
        quality: v["audio"]["quality"].as_str().unwrap_or("").to_string(),
        speakers,
        sample_rate: v["audio"]["sample_rate"].as_u64().unwrap_or(22050) as u32,
    }
}

/// Synthesises `text` with the given Piper model into a new temp WAV file.
pub fn synth_to_file(text: &str, onnx: &Path, speaker: Option<u32>, rate: f64) -> Result<PathBuf, String> {
    let bin = find_piper_bin().ok_or_else(|| {
        "Piper не установлен. Откройте «Голоса» и нажмите «Установить Piper».".to_string()
    })?;
    if !onnx.is_file() {
        return Err(format!("Модель Piper не найдена: {}", onnx.display()));
    }

    let out = temp_wav("piper");
    let length_scale = (1.0 / rate.max(0.1)).clamp(0.5, 2.0);

    let mut cmd = Command::new(&bin);
    cmd.arg("--model")
        .arg(onnx)
        .arg("--output_file")
        .arg(&out)
        .arg("--length_scale")
        .arg(format!("{length_scale:.2}"));
    if let Some(sp) = speaker {
        cmd.arg("--speaker").arg(sp.to_string());
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Не удалось запустить piper: {e}"))?;

    {
        let stdin = child.stdin.as_mut().ok_or("piper stdin недоступен")?;
        // One utterance per call: newlines would make Piper emit several sentences
        // anyway, but keep the input a single line for predictable output.
        let line = text.replace(['\n', '\r'], " ");
        stdin.write_all(line.as_bytes()).map_err(|e| format!("piper stdin: {e}"))?;
    }
    drop(child.stdin.take());

    let output = child.wait_with_output().map_err(|e| format!("piper: {e}"))?;
    if !output.status.success() || !out.is_file() {
        let _ = std::fs::remove_file(&out);
        let err = String::from_utf8_lossy(&output.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("неизвестная ошибка");
        return Err(format!("Ошибка синтеза Piper: {last}"));
    }
    Ok(out)
}
