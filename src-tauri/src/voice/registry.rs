// GNU General Public License v3.0
//! Voice library: every voice the user can pick, whatever engine produces it.
//!
//! * **Piper** voices are the `.onnx` models in the Piper models directory; each
//!   one appears automatically (no registration needed).
//! * **Character (RVC)** voices live in `voices/rvc/<id>/` and are stored in
//!   `voices/voices.json`: a Piper *base* voice speaks the text, then the RVC
//!   model converts it into the character's timbre.
//!
//! Stored profiles also hold user overrides for Piper voices (rename, speaker).

use super::download::{self, CANCELLED};
use super::{config_dir, piper, piper_models_dir, rvc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VoiceKind {
    Piper,
    Rvc,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RvcParams {
    /// `.pth` file name inside the voice's directory.
    pub model: String,
    /// Optional `.index` file name inside the voice's directory.
    #[serde(default)]
    pub index: Option<String>,
    /// Pitch shift in semitones applied by RVC (−24…24).
    #[serde(default)]
    pub pitch: i32,
    /// How strongly the retrieval index shapes the timbre (0…1).
    #[serde(default = "default_index_rate")]
    pub index_rate: f32,
    /// Protection of voiceless consonants/breaths (0…0.5).
    #[serde(default = "default_protect")]
    pub protect: f32,
}

fn default_index_rate() -> f32 {
    0.6
}
fn default_protect() -> f32 {
    0.33
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceProfile {
    pub id: String,
    pub name: String,
    pub kind: VoiceKind,
    /// Piper model stem. For RVC voices: the base voice that speaks the text.
    pub piper_model: String,
    #[serde(default)]
    pub speaker: Option<u32>,
    #[serde(default)]
    pub rvc: Option<RvcParams>,
    /// "catalog" | "huggingface" | "local" | "url"
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
}

/// What the UI needs to show a voice.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceInfo {
    #[serde(flatten)]
    pub profile: VoiceProfile,
    pub lang: String,
    pub lang_native: String,
    pub quality: String,
    /// Speakers of the (base) Piper model, for multi-speaker models.
    pub speakers: Vec<Speaker>,
    /// Ready to speak (all files present, base voice installed…).
    pub ready: bool,
    /// Why it isn't ready.
    pub issue: Option<String>,
    /// Bytes on disk owned by this voice.
    pub size_bytes: u64,
    /// Character voice ships an `.index` (can be toggled on/off).
    pub has_index: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Speaker {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    profiles: Vec<VoiceProfile>,
}

// ---------------------------------------------------------------------------
// Paths & helpers
// ---------------------------------------------------------------------------

pub fn voices_dir() -> PathBuf {
    config_dir().join("voices")
}

fn store_path() -> PathBuf {
    voices_dir().join("voices.json")
}

pub fn rvc_dir(id: &str) -> PathBuf {
    voices_dir().join("rvc").join(id)
}

/// Lowercase ASCII slug: `[a-z0-9-]`, no leading/trailing dashes.
pub fn slug(input: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in input.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out.truncate(48);
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// A voice id is safe to use as a directory name.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A Piper model stem is safe to use as a file name.
fn valid_model_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem.len() <= 128
        && !stem.contains("..")
        && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

pub fn piper_voice_id(stem: &str) -> String {
    format!("piper-{}", slug(stem))
}

/// "ru_RU-irina-medium" → "Irina".
fn pretty_piper_name(stem: &str) -> String {
    let mut parts = stem.split('-');
    let _lang = parts.next();
    let dataset = parts.next().unwrap_or(stem);
    let mut name = dataset.replace('_', " ");
    if let Some(first) = name.get(0..1) {
        name = first.to_uppercase() + &name[1..];
    }
    name
}

/// "added_IVF151_Flat_nprobe_1_miku_v2" / "MikuAI_e210_s6300" → "MikuAI".
pub fn pretty_rvc_name(stem: &str) -> String {
    let cleaned = stem
        .trim_start_matches("added_")
        .split(|c| c == '_' || c == ' ' || c == '-')
        .filter(|p| {
            let lower = p.to_ascii_lowercase();
            !(lower.is_empty()
                || lower.starts_with("ivf")
                || lower == "flat"
                || lower == "nprobe"
                || lower == "rvc"
                || lower == "v2"
                || lower == "v1"
                || lower.chars().all(|c| c.is_ascii_digit())
                || (lower.starts_with('e') && lower[1..].chars().all(|c| c.is_ascii_digit()))
                || (lower.starts_with('s') && lower.len() > 1 && lower[1..].chars().all(|c| c.is_ascii_digit())))
        })
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.trim().is_empty() {
        stem.to_string()
    } else {
        cleaned
    }
}

fn load_store() -> Store {
    std::fs::read_to_string(store_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_store(store: &Store) -> Result<(), String> {
    std::fs::create_dir_all(voices_dir()).map_err(|e| format!("Не удалось создать каталог голосов: {e}"))?;
    let tmp = store_path().with_extension("json.tmp");
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("Не удалось сохранить голоса: {e}"))?;
    std::fs::rename(&tmp, store_path()).map_err(|e| format!("Не удалось сохранить голоса: {e}"))
}

fn installed_piper_stems() -> Vec<String> {
    let mut stems: Vec<String> = std::fs::read_dir(piper_models_dir())
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let p = e.path();
                    (p.extension().and_then(|s| s.to_str()) == Some("onnx"))
                        .then(|| p.file_stem().and_then(|s| s.to_str()).map(String::from))
                        .flatten()
                })
                .collect()
        })
        .unwrap_or_default();
    stems.sort();
    stems
}

fn file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| file_size(&e.path())).sum())
        .unwrap_or(0)
}

/// All voices: stored profiles + every installed Piper model not overridden.
pub fn all_profiles() -> Vec<VoiceProfile> {
    let store = load_store();
    let mut seen: HashSet<String> = store.profiles.iter().map(|p| p.id.clone()).collect();
    let mut out = store.profiles.clone();
    for stem in installed_piper_stems() {
        let id = piper_voice_id(&stem);
        if seen.insert(id.clone()) {
            out.push(VoiceProfile {
                id,
                name: pretty_piper_name(&stem),
                kind: VoiceKind::Piper,
                piper_model: stem,
                speaker: None,
                rvc: None,
                source: "catalog".into(),
                source_url: None,
                license: None,
            });
        }
    }
    // Stored Piper overrides whose model was deleted outside the app disappear.
    out.retain(|p| p.kind != VoiceKind::Piper || piper::model_path(&p.piper_model).is_some());
    out
}

pub fn find_profile(id: &str) -> Option<VoiceProfile> {
    all_profiles().into_iter().find(|p| p.id == id)
}

fn describe(profile: VoiceProfile) -> VoiceInfo {
    let base = piper::model_path(&profile.piper_model);
    let meta = base.as_deref().map(piper::read_meta).unwrap_or_default();
    let mut issue = None;
    let mut size_bytes = 0;

    match profile.kind {
        VoiceKind::Piper => {
            if let Some(p) = &base {
                size_bytes = file_size(p);
            }
        }
        VoiceKind::Rvc => {
            size_bytes = dir_size(&rvc_dir(&profile.id));
            let model_ok = profile
                .rvc
                .as_ref()
                .map(|r| rvc_dir(&profile.id).join(&r.model).is_file())
                .unwrap_or(false);
            if !model_ok {
                issue = Some("Файл модели персонажа (.pth) не найден.".into());
            } else if base.is_none() {
                issue = Some("Не выбран установленный базовый голос Piper.".into());
            } else if !rvc::runtime_ready() {
                issue = Some("Нужно установить дополнение «Голоса персонажей».".into());
            }
        }
    }
    if issue.is_none() && base.is_none() {
        issue = Some("Модель Piper не найдена.".into());
    }

    let has_index = profile.kind == VoiceKind::Rvc && rvc_dir(&profile.id).join("model.index").is_file();
    VoiceInfo {
        has_index,
        lang: meta.lang,
        lang_native: meta.lang_native,
        quality: meta.quality,
        speakers: meta.speakers.into_iter().map(|(id, name)| Speaker { id, name }).collect(),
        ready: issue.is_none(),
        issue,
        size_bytes,
        profile,
    }
}

fn unique_rvc_id(name: &str) -> String {
    let base = format!("rvc-{}", {
        let s = slug(name);
        if s.is_empty() { "voice".to_string() } else { s }
    });
    let taken: HashSet<String> = all_profiles().into_iter().map(|p| p.id).collect();
    if !taken.contains(&base) && !rvc_dir(&base).exists() {
        return base;
    }
    (2..1000)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken.contains(id) && !rvc_dir(id).exists())
        .unwrap_or_else(|| format!("{base}-{}", std::process::id()))
}

/// Default base voice for a new character: Russian female if present.
fn default_base_voice() -> String {
    let stems = installed_piper_stems();
    for preferred in ["ru_RU-irina-medium", "ru_RU-irina"] {
        if let Some(s) = stems.iter().find(|s| s.starts_with(preferred)) {
            return s.clone();
        }
    }
    stems.into_iter().next().unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Commands: list / update / delete / synthesize
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn voice_list() -> Vec<VoiceInfo> {
    all_profiles().into_iter().map(describe).collect()
}

/// Saves user-editable fields of a voice (name, speaker, base voice, RVC params).
#[tauri::command]
pub fn voice_update(profile: VoiceProfile) -> Result<VoiceInfo, String> {
    let current = find_profile(&profile.id).ok_or("Голос не найден.")?;
    if !valid_model_stem(&profile.piper_model) {
        return Err("Некорректное имя базовой модели.".into());
    }
    let mut next = current.clone();
    next.name = profile.name.trim().chars().take(80).collect();
    if next.name.is_empty() {
        next.name = current.name.clone();
    }
    next.speaker = profile.speaker;
    if current.kind == VoiceKind::Rvc {
        next.piper_model = profile.piper_model.clone();
        if let (Some(cur), Some(new)) = (current.rvc.as_ref(), profile.rvc.as_ref()) {
            next.rvc = Some(RvcParams {
                model: cur.model.clone(),
                // The index can be switched off/on, but never pointed at an arbitrary path.
                index: (new.index.is_some() && rvc_dir(&current.id).join("model.index").is_file())
                    .then(|| "model.index".to_string()),
                pitch: new.pitch.clamp(-24, 24),
                index_rate: new.index_rate.clamp(0.0, 1.0),
                protect: new.protect.clamp(0.0, 0.5),
            });
        }
    }

    let mut store = load_store();
    store.profiles.retain(|p| p.id != next.id);
    store.profiles.push(next.clone());
    save_store(&store)?;
    Ok(describe(next))
}

#[tauri::command]
pub fn voice_delete(id: String) -> Result<(), String> {
    let profile = find_profile(&id).ok_or("Голос не найден.")?;
    let mut store = load_store();

    match profile.kind {
        VoiceKind::Piper => {
            let dependents: Vec<String> = all_profiles()
                .into_iter()
                .filter(|p| p.kind == VoiceKind::Rvc && p.piper_model == profile.piper_model)
                .map(|p| p.name)
                .collect();
            if !dependents.is_empty() {
                return Err(format!(
                    "Этот голос — база для персонажей: {}. Сначала смените им базовый голос.",
                    dependents.join(", ")
                ));
            }
            if let Some(onnx) = piper::model_path(&profile.piper_model) {
                let _ = std::fs::remove_file(PathBuf::from(format!("{}.json", onnx.display())));
                std::fs::remove_file(&onnx).map_err(|e| format!("Не удалось удалить модель: {e}"))?;
            }
        }
        VoiceKind::Rvc => {
            if !valid_id(&profile.id) {
                return Err("Некорректный id голоса.".into());
            }
            let dir = rvc_dir(&profile.id);
            if dir.exists() {
                std::fs::remove_dir_all(&dir).map_err(|e| format!("Не удалось удалить файлы голоса: {e}"))?;
            }
        }
    }

    store.profiles.retain(|p| p.id != id);
    save_store(&store)
}

/// Synthesises `text` with voice `id` and returns a clip token for `voice_play`.
/// Synthesis and playback are separate so the next sentence can be prepared
/// while the current one plays.
#[tauri::command]
pub async fn voice_synthesize(id: String, text: String, rate: Option<f64>) -> Result<String, String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Пустой текст.".into());
    }
    let profile = find_profile(&id).ok_or_else(|| format!("Голос «{id}» не найден."))?;
    let rate = rate.unwrap_or(1.0);

    let bytes = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let base = piper::model_path(&profile.piper_model)
            .ok_or_else(|| format!("Базовая модель Piper «{}» не установлена.", profile.piper_model))?;
        let spoken = piper::synth_to_file(&text, &base, profile.speaker, rate)?;

        let final_wav = match (&profile.kind, &profile.rvc) {
            (VoiceKind::Rvc, Some(params)) => {
                let dir = rvc_dir(&profile.id);
                let res = rvc::convert(
                    &spoken,
                    &dir.join(&params.model),
                    params.index.as_ref().map(|i| dir.join(i)).as_deref(),
                    params.pitch,
                    params.index_rate,
                    params.protect,
                );
                let _ = std::fs::remove_file(&spoken);
                res?
            }
            _ => spoken,
        };

        let bytes = std::fs::read(&final_wav).map_err(|e| format!("Не удалось прочитать аудио: {e}"))?;
        let _ = std::fs::remove_file(&final_wav);
        Ok(bytes)
    })
    .await
    .map_err(|e| format!("Синтез прерван: {e}"))??;

    Ok(super::audio::store(bytes))
}

/// Preloads a character voice in the background (no-op for Piper voices).
#[tauri::command]
pub async fn voice_warmup(id: String) -> Result<(), String> {
    let Some(profile) = find_profile(&id) else { return Ok(()) };
    let (VoiceKind::Rvc, Some(params)) = (profile.kind, profile.rvc.clone()) else { return Ok(()) };
    if !rvc::runtime_ready() {
        return Ok(());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let dir = rvc_dir(&profile.id);
        rvc::warmup(
            &dir.join(&params.model),
            params.index.as_ref().map(|i| dir.join(i)).as_deref(),
            params.pitch,
            params.index_rate,
            params.protect,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// Installing: Piper catalog, local files, URLs, Hugging Face
// ---------------------------------------------------------------------------

const PIPER_VOICES_BASE: &str = "https://huggingface.co/rhasspy/piper-voices/resolve/main";

/// Installs a voice from the bundled Piper catalog. Returns the new voice id.
#[tauri::command]
pub async fn voice_install_piper(app: AppHandle, key: String, onnx_path: String, job: String) -> Result<String, String> {
    let result = async {
        let path_ok = onnx_path.ends_with(".onnx")
            && !onnx_path.contains("..")
            && !onnx_path.starts_with('/')
            && onnx_path.chars().all(|c| c.is_ascii_alphanumeric() || "/_-.".contains(c));
        if !valid_model_stem(&key) || !path_ok {
            return Err("Некорректная запись каталога.".to_string());
        }
        let dir = piper_models_dir();
        let url = format!("{PIPER_VOICES_BASE}/{onnx_path}");
        download::download(&app, &job, "Конфиг голоса", &format!("{url}.json"), &dir.join(format!("{key}.onnx.json"))).await?;
        if let Err(e) = download::download(&app, &job, "Модель голоса", &url, &dir.join(format!("{key}.onnx"))).await {
            let _ = std::fs::remove_file(dir.join(format!("{key}.onnx.json")));
            return Err(e);
        }
        Ok(piper_voice_id(&key))
    }
    .await;
    download::emit_done(&app, &job, result.as_ref().err().cloned());
    download::finish_job(&job);
    result
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOutcome {
    pub voice: VoiceInfo,
    /// True for character voices: the UI should open the setup step (base voice, pitch).
    pub needs_setup: bool,
}

/// Extracts a zip into `dest`, refusing entries that escape it ("zip slip").
fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|e| format!("Не удалось открыть архив: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Повреждённый архив: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("Архив: {e}"))?;
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        // Only what a voice can contain — skip everything else.
        let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !matches!(ext.as_str(), "pth" | "index" | "onnx" | "json") {
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut f = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut f).map_err(|e| format!("Распаковка: {e}"))?;
    }
    Ok(())
}

fn collect_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect_files(&p, depth + 1, out);
            } else {
                out.push(p);
            }
        }
    }
}

fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Picks the RVC index that belongs to `pth`: same directory first, the
/// "added_*" index (the one RVC uses for inference) over "trained_*".
fn matching_index(pth: &Path, files: &[PathBuf]) -> Option<PathBuf> {
    let mut candidates: Vec<&PathBuf> = files.iter().filter(|f| ext_of(f) == "index").collect();
    candidates.sort_by_key(|f| {
        let same_dir = f.parent() == pth.parent();
        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        (!same_dir, name.starts_with("trained"), std::cmp::Reverse(file_size(f)))
    });
    let best = candidates.first()?;
    // An index from another folder only counts when there's a single model.
    let pth_count = files.iter().filter(|f| ext_of(f) == "pth").count();
    (best.parent() == pth.parent() || pth_count == 1).then(|| (*best).clone())
}

/// Imports voice files (Piper `.onnx` + `.onnx.json`, RVC `.pth` [+ `.index`], or
/// a `.zip` with either). `name_hint`/`source` describe where they came from.
fn import_files(
    paths: &[PathBuf],
    name_hint: Option<&str>,
    source: &str,
    source_url: Option<String>,
    license: Option<String>,
) -> Result<ImportOutcome, String> {
    static IMPORTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = IMPORTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let work = std::env::temp_dir().join(format!("companion_voice_import_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;

    let result = (|| {
        let mut files: Vec<PathBuf> = Vec::new();
        for p in paths {
            if !p.is_file() {
                return Err(format!("Файл не найден: {}", p.display()));
            }
            if ext_of(p) == "zip" {
                let dest = work.join(format!("zip{}", files.len()));
                extract_zip(p, &dest)?;
                collect_files(&dest, 0, &mut files);
            } else {
                files.push(p.clone());
            }
        }

        // --- Piper ---------------------------------------------------------
        if let Some(onnx) = files.iter().find(|f| ext_of(f) == "onnx") {
            let stem = onnx.file_stem().and_then(|s| s.to_str()).unwrap_or("voice").to_string();
            let config = files
                .iter()
                .find(|f| f.file_name().and_then(|n| n.to_str()) == Some(&format!("{stem}.onnx.json")))
                .or_else(|| {
                    let jsons: Vec<&PathBuf> = files.iter().filter(|f| ext_of(f) == "json").collect();
                    (jsons.len() == 1).then(|| jsons[0])
                })
                .ok_or("Для голоса Piper нужен файл настроек «<имя>.onnx.json» рядом с .onnx.")?;
            let safe_stem: String = stem
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
                .collect();
            let dir = piper_models_dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::copy(onnx, dir.join(format!("{safe_stem}.onnx"))).map_err(|e| format!("Копирование модели: {e}"))?;
            std::fs::copy(config, dir.join(format!("{safe_stem}.onnx.json"))).map_err(|e| format!("Копирование настроек: {e}"))?;

            let id = piper_voice_id(&safe_stem);
            let mut profile = find_profile(&id).ok_or("Голос не появился после импорта.")?;
            profile.source = source.into();
            profile.source_url = source_url.clone();
            profile.license = license.clone();
            if let Some(name) = name_hint.filter(|n| !n.trim().is_empty()) {
                profile.name = name.trim().into();
            }
            let mut store = load_store();
            store.profiles.retain(|p| p.id != id);
            store.profiles.push(profile.clone());
            save_store(&store)?;
            return Ok(ImportOutcome { voice: describe(profile), needs_setup: false });
        }

        // --- RVC -----------------------------------------------------------
        let mut pths: Vec<&PathBuf> = files.iter().filter(|f| ext_of(f) == "pth").collect();
        if pths.is_empty() {
            return Err("Не нашёл файлов голоса: нужен .onnx + .onnx.json (Piper) или .pth (RVC), можно в .zip.".into());
        }
        // Several models in one archive: take the biggest (usually the final checkpoint).
        pths.sort_by_key(|f| std::cmp::Reverse(file_size(f)));
        let pth = pths[0].clone();
        let index = matching_index(&pth, &files);

        let model_stem = pth.file_stem().and_then(|s| s.to_str()).unwrap_or("voice");
        let name = name_hint
            .filter(|n| !n.trim().is_empty())
            .map(|n| n.trim().to_string())
            .unwrap_or_else(|| pretty_rvc_name(model_stem));
        let id = unique_rvc_id(&name);
        let dir = rvc_dir(&id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let copy = || -> Result<(), String> {
            std::fs::copy(&pth, dir.join("model.pth")).map_err(|e| format!("Копирование модели: {e}"))?;
            if let Some(idx) = &index {
                std::fs::copy(idx, dir.join("model.index")).map_err(|e| format!("Копирование индекса: {e}"))?;
            }
            Ok(())
        };
        if let Err(e) = copy() {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }

        let profile = VoiceProfile {
            id: id.clone(),
            name,
            kind: VoiceKind::Rvc,
            piper_model: default_base_voice(),
            speaker: None,
            rvc: Some(RvcParams {
                model: "model.pth".into(),
                index: index.map(|_| "model.index".into()),
                pitch: 0,
                index_rate: default_index_rate(),
                protect: default_protect(),
            }),
            source: source.into(),
            source_url,
            license,
        };
        let mut store = load_store();
        store.profiles.push(profile.clone());
        save_store(&store)?;
        Ok(ImportOutcome { voice: describe(profile), needs_setup: true })
    })();

    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Imports local files picked or dropped by the user.
#[tauri::command]
pub async fn voice_import(paths: Vec<String>) -> Result<ImportOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        import_files(&paths, None, "local", None, None)
    })
    .await
    .map_err(|e| format!("Импорт прерван: {e}"))?
}

/// Downloads a direct file link (.zip / .pth / .onnx) and imports it.
#[tauri::command]
pub async fn voice_import_url(app: AppHandle, url: String, name: Option<String>, job: String) -> Result<ImportOutcome, String> {
    let result = async {
        let url = url.trim().to_string();
        let file_name = url
            .split(['?', '#'])
            .next()
            .and_then(|u| u.rsplit('/').next())
            .map(percent_decode)
            .unwrap_or_default();
        let ext = ext_of(Path::new(&file_name));
        if !matches!(ext.as_str(), "zip" | "pth" | "onnx") {
            return Err("Ссылка должна вести на файл .zip, .pth или .onnx (или на репозиторий Hugging Face).".to_string());
        }
        let tmp = std::env::temp_dir().join(format!("companion_voice_dl_{}", slug(&job)));
        let _ = std::fs::remove_dir_all(&tmp);
        let dest = tmp.join(format!("download.{ext}"));
        download::download(&app, &job, &file_name, &url, &dest).await?;
        let mut paths = vec![dest];
        if ext == "onnx" {
            // Piper needs its config next to the model.
            let cfg = tmp.join("download.onnx.json");
            download::download(&app, &job, "Конфиг голоса", &format!("{url}.json"), &cfg).await?;
            paths.push(cfg);
        }
        let stem = Path::new(&file_name).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let hint = name.or_else(|| (ext != "onnx").then(|| pretty_rvc_name(&stem)));
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            let r = import_files(&paths, hint.as_deref(), "url", Some(url), None);
            let _ = std::fs::remove_dir_all(&tmp);
            r
        })
        .await
        .map_err(|e| e.to_string())??;
        Ok(outcome)
    }
    .await;
    download::emit_done(&app, &job, result.as_ref().err().cloned());
    download::finish_job(&job);
    result
}

// ---------------------------------------------------------------------------
// Hugging Face
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HfVariant {
    /// Display label (folder or file name).
    pub label: String,
    /// "rvc" | "piper" | "zip"
    pub kind: String,
    /// Main file (.pth / .onnx / .zip), repo-relative.
    pub file: String,
    pub size: u64,
    /// Optional companion file (.index for RVC, .onnx.json for Piper).
    pub extra: Option<String>,
    pub extra_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HfModel {
    pub id: String,
    pub author: String,
    pub downloads: u64,
    pub likes: u64,
    pub license: Option<String>,
    pub tags: Vec<String>,
    pub variants: Vec<HfVariant>,
}

fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    [a, b].iter().all(|p| {
        !p.is_empty() && p.len() <= 96 && *p != "." && *p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    })
}

fn percent_encode_path(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            seg.bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Turns a repo file listing into installable variants.
pub fn variants_from_files(files: &[(String, u64)]) -> Vec<HfVariant> {
    let parent = |f: &str| f.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let base = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();
    let lower_ext = |f: &str| f.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let mut out = Vec::new();

    let pth_count = files.iter().filter(|(f, _)| lower_ext(f) == "pth").count();
    for (f, size) in files.iter().filter(|(f, _)| lower_ext(f) == "pth") {
        let dir = parent(f);
        let mut idx: Vec<&(String, u64)> = files
            .iter()
            .filter(|(g, _)| lower_ext(g) == "index" && (parent(g) == dir || pth_count == 1))
            .collect();
        idx.sort_by_key(|(g, s)| (base(g).to_ascii_lowercase().starts_with("trained"), std::cmp::Reverse(*s)));
        let stem = base(f).trim_end_matches(".pth").to_string();
        let label = if dir.is_empty() { pretty_rvc_name(&stem) } else { dir.rsplit('/').next().unwrap_or(&dir).to_string() };
        out.push(HfVariant {
            label,
            kind: "rvc".into(),
            file: f.clone(),
            size: *size,
            extra: idx.first().map(|(g, _)| g.clone()),
            extra_size: idx.first().map(|(_, s)| *s).unwrap_or(0),
        });
    }
    for (f, size) in files.iter().filter(|(f, _)| lower_ext(f) == "onnx") {
        let cfg = format!("{f}.json");
        if let Some((_, cs)) = files.iter().find(|(g, _)| *g == cfg) {
            out.push(HfVariant {
                label: base(f).trim_end_matches(".onnx").to_string(),
                kind: "piper".into(),
                file: f.clone(),
                size: *size,
                extra: Some(cfg),
                extra_size: *cs,
            });
        }
    }
    // Zips only when the repo has no loose model files (they usually duplicate them).
    if out.is_empty() {
        for (f, size) in files.iter().filter(|(f, _)| lower_ext(f) == "zip") {
            out.push(HfVariant {
                label: base(f).trim_end_matches(".zip").to_string(),
                kind: "zip".into(),
                file: f.clone(),
                size: *size,
                extra: None,
                extra_size: 0,
            });
        }
    }
    out
}

async fn hf_model_details(client: &reqwest::Client, repo: &str) -> Result<HfModel, String> {
    if !valid_repo(repo) {
        return Err("Некорректное имя репозитория.".into());
    }
    let url = format!("https://huggingface.co/api/models/{repo}?blobs=true");
    let v: serde_json::Value = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Hugging Face недоступен: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Hugging Face: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Hugging Face: {e}"))?;
    if v["gated"].as_bool() == Some(true) || v["gated"].is_string() {
        return Err("Репозиторий закрыт (gated) — скачать без входа нельзя.".into());
    }
    let files: Vec<(String, u64)> = v["siblings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| Some((s["rfilename"].as_str()?.to_string(), s["size"].as_u64().unwrap_or(0))))
                .collect()
        })
        .unwrap_or_default();
    let tags: Vec<String> = v["tags"]
        .as_array()
        .map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let license = v["cardData"]["license"]
        .as_str()
        .map(String::from)
        .or_else(|| tags.iter().find_map(|t| t.strip_prefix("license:").map(String::from)));
    Ok(HfModel {
        id: repo.to_string(),
        author: v["author"].as_str().unwrap_or_else(|| repo.split('/').next().unwrap_or("")).to_string(),
        downloads: v["downloads"].as_u64().unwrap_or(0),
        likes: v["likes"].as_u64().unwrap_or(0),
        license,
        tags: tags.into_iter().filter(|t| !t.contains(':')).take(8).collect(),
        variants: variants_from_files(&files),
    })
}

/// Searches Hugging Face for character voice models (RVC or Piper).
#[tauri::command]
pub async fn voice_search_hf(query: String) -> Result<Vec<HfModel>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let client = download::client()?;
    let enc = |s: &str| percent_encode_path(s).replace('/', "%2F");

    // Tagged RVC repos + plain "<query> rvc" (many authors don't tag).
    let urls = [
        format!("https://huggingface.co/api/models?search={}&filter=rvc&sort=downloads&limit=30", enc(q)),
        format!("https://huggingface.co/api/models?search={}&sort=downloads&limit=30", enc(&format!("{q} rvc"))),
        format!("https://huggingface.co/api/models?search={}&filter=text-to-speech&sort=downloads&limit=15", enc(q)),
    ];
    let mut ids: Vec<String> = Vec::new();
    for url in &urls {
        let Ok(resp) = client.get(url).send().await else { continue };
        let Ok(list) = resp.json::<serde_json::Value>().await else { continue };
        for m in list.as_array().into_iter().flatten() {
            if let Some(id) = m["id"].as_str() {
                if !ids.iter().any(|x| x == id) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    if ids.is_empty() && client.get("https://huggingface.co/api/models?limit=1").send().await.is_err() {
        return Err("Hugging Face недоступен — проверьте интернет.".into());
    }
    ids.truncate(16);

    let details = futures_util::future::join_all(ids.iter().map(|id| hf_model_details(&client, id))).await;
    Ok(details.into_iter().filter_map(Result::ok).filter(|m| !m.variants.is_empty()).collect())
}

/// Details of one Hugging Face repo (for a pasted link).
#[tauri::command]
pub async fn voice_hf_model(repo: String) -> Result<HfModel, String> {
    let client = download::client()?;
    let m = hf_model_details(&client, repo.trim().trim_matches('/')).await?;
    if m.variants.is_empty() {
        return Err("В репозитории нет файлов голоса (.pth, .onnx + .onnx.json или .zip).".into());
    }
    Ok(m)
}

/// Downloads one variant of a Hugging Face repo and imports it.
#[tauri::command]
pub async fn voice_install_hf(
    app: AppHandle,
    repo: String,
    file: String,
    extra: Option<String>,
    name: Option<String>,
    license: Option<String>,
    job: String,
) -> Result<ImportOutcome, String> {
    let result = async {
        if !valid_repo(&repo) {
            return Err("Некорректное имя репозитория.".to_string());
        }
        let bad = |f: &str| f.is_empty() || f.contains("..") || f.starts_with('/');
        if bad(&file) || extra.as_deref().map(bad).unwrap_or(false) {
            return Err("Некорректный путь файла.".into());
        }
        let tmp = std::env::temp_dir().join(format!("companion_voice_dl_{}", slug(&job)));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut paths = Vec::new();
        for f in std::iter::once(&file).chain(extra.iter()) {
            let fname = f.rsplit('/').next().unwrap_or(f);
            // Keep "<stem>.onnx.json" naming for Piper configs.
            let dest = tmp.join(fname);
            let url = format!("https://huggingface.co/{repo}/resolve/main/{}", percent_encode_path(f));
            if let Err(e) = download::download(&app, &job, fname, &url, &dest).await {
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(e);
            }
            paths.push(dest);
        }
        let source_url = Some(format!("https://huggingface.co/{repo}"));
        let hint = name.or_else(|| {
            let dir = file.rsplit_once('/').map(|(d, _)| d.rsplit('/').next().unwrap_or(d).to_string());
            dir.or_else(|| Some(repo.rsplit('/').next().unwrap_or(&repo).replace(['_', '-'], " ")))
        });
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            let r = import_files(&paths, hint.as_deref(), "huggingface", source_url, license);
            let _ = std::fs::remove_dir_all(&tmp);
            r
        })
        .await
        .map_err(|e| e.to_string())??;
        Ok(outcome)
    }
    .await;
    let cancelled = result.as_ref().err().map(|e| e == CANCELLED).unwrap_or(false);
    download::emit_done(&app, &job, if cancelled { Some(CANCELLED.into()) } else { result.as_ref().err().cloned() });
    download::finish_job(&job);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_is_safe() {
        assert_eq!(slug("Hatsune Miku V2 - VOCALOID (RVC)"), "hatsune-miku-v2-vocaloid-rvc");
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert_eq!(slug("ru_RU-irina-medium"), "ru-ru-irina-medium");
        assert_eq!(slug("Мику"), "", "non-ASCII names fall back to a generic id");
    }

    #[test]
    fn rvc_names_are_cleaned() {
        assert_eq!(pretty_rvc_name("MikuAI_e210_s6300"), "MikuAI");
        // Nothing meaningful left → keep the original stem.
        assert_eq!(pretty_rvc_name("added_IVF151_Flat_nprobe_1_v2"), "added_IVF151_Flat_nprobe_1_v2");
        assert_eq!(pretty_rvc_name("hatsune-miku"), "hatsune miku");
    }

    #[test]
    fn repo_validation() {
        assert!(valid_repo("NoCrypt/miku_RVC"));
        assert!(!valid_repo("../etc"));
        assert!(!valid_repo("a/b/c"));
        assert!(!valid_repo("a/.."));
    }

    #[test]
    fn variants_group_models_with_their_index() {
        let files = vec![
            ("README.md".to_string(), 1),
            ("HATSUNE MIKU/miku.pth".to_string(), 55),
            ("HATSUNE MIKU/added_IVF151_Flat_nprobe_1_v2.index".to_string(), 18),
            ("MikuAI/MikuAI.pth".to_string(), 55),
            ("MikuAI/added_IVF3010_Flat_nprobe_1_v2.index".to_string(), 370),
            ("MikuAI/trained_IVF3010_Flat_nprobe_1_v2.index".to_string(), 371),
            ("Lonely/solo.pth".to_string(), 50),
            ("voices.zip".to_string(), 200),
        ];
        let v = variants_from_files(&files);
        assert_eq!(v.len(), 3, "zip is skipped when loose models exist");
        let miku = v.iter().find(|x| x.file == "HATSUNE MIKU/miku.pth").unwrap();
        assert_eq!(miku.label, "HATSUNE MIKU");
        assert_eq!(miku.extra.as_deref(), Some("HATSUNE MIKU/added_IVF151_Flat_nprobe_1_v2.index"));
        let ai = v.iter().find(|x| x.file == "MikuAI/MikuAI.pth").unwrap();
        assert!(ai.extra.as_deref().unwrap().contains("added_"), "added_* index preferred over trained_*");
        let solo = v.iter().find(|x| x.file == "Lonely/solo.pth").unwrap();
        assert!(solo.extra.is_none(), "no index borrowed from another folder");
    }

    #[test]
    fn piper_variant_needs_config() {
        let files = vec![
            ("a/voice.onnx".to_string(), 60),
            ("a/voice.onnx.json".to_string(), 1),
            ("b/orphan.onnx".to_string(), 60),
        ];
        let v = variants_from_files(&files);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].kind, "piper");
        assert_eq!(v[0].extra.as_deref(), Some("a/voice.onnx.json"));
    }

    #[test]
    fn percent_roundtrip() {
        let p = "HATSUNE MIKU/miku (v2).pth";
        let e = percent_encode_path(p);
        assert_eq!(e, "HATSUNE%20MIKU/miku%20%28v2%29.pth");
        assert_eq!(percent_decode(&e), p);
    }
}
