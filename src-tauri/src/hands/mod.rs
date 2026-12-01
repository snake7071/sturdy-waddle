// GNU General Public License v3.0
// Trait-Based Cross-Platform OS Abstraction & Window Automation ("The Hands")

pub mod indexer;
pub mod system_info;
pub mod vision;

pub use indexer::{AppIndexer, InstalledApp};
pub use system_info::{get_system_profile, SystemProfile};

use crate::brain::MemoryStore;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionMode {
    Safe,
    Ask,
    Full,
}

impl Default for PermissionMode {
    fn default() -> Self {
        PermissionMode::Ask
    }
}

impl std::fmt::Display for PermissionMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PermissionMode::Safe => write!(f, "safe"),
            PermissionMode::Ask => write!(f, "ask"),
            PermissionMode::Full => write!(f, "full"),
        }
    }
}

impl std::str::FromStr for PermissionMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_lowercase().as_str() {
            "safe" => Ok(PermissionMode::Safe),
            "ask" => Ok(PermissionMode::Ask),
            "full" => Ok(PermissionMode::Full),
            other => Err(format!("Unknown permission mode: '{}'", other)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub id: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub workspace: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

// ============================================================================
// Security policy shared by every platform controller
// ============================================================================

/// Maximum wall-clock time a single `execute_shell` call may run.
pub const SHELL_TIMEOUT_SECS: u64 = 60;
/// Maximum bytes of stdout / stderr (each) returned to the caller (and thus to the LLM).
pub const SHELL_OUTPUT_LIMIT: usize = 16 * 1024;

const TERMINAL_ALIASES: &[&str] = &["terminal", "console", "терминал", "консоль"];
const BROWSER_ALIASES: &[&str] = &["browser", "браузер"];

pub fn is_terminal_alias(app_name: &str) -> bool {
    let lower = app_name.trim().to_lowercase();
    TERMINAL_ALIASES.contains(&lower.as_str())
}

pub fn is_browser_alias(app_name: &str) -> bool {
    let lower = app_name.trim().to_lowercase();
    BROWSER_ALIASES.contains(&lower.as_str())
}

/// Hard, backend-side gate for `launch_app`. The frontend asks the user for approval in
/// `ask` mode; this function guarantees that `safe` mode can never be bypassed by routing
/// a shell command through the terminal or by passing arbitrary arguments to a binary.
pub fn check_launch_policy(mode: PermissionMode, app_name: &str, args: &[String]) -> Result<(), String> {
    if mode != PermissionMode::Safe {
        return Ok(());
    }
    let has_args = args.iter().any(|a| !a.trim().is_empty());
    if has_args && is_terminal_alias(app_name) {
        return Err("Permission denied: running commands in a terminal is disabled in 'safe' permission mode.".into());
    }
    if has_args && !is_browser_alias(app_name) {
        return Err("Permission denied: launching applications with arguments is disabled in 'safe' permission mode.".into());
    }
    Ok(())
}

/// Whether launch_app may fall back to running an arbitrary binary that is not in the
/// desktop application index (e.g. something found only in $PATH such as `reboot`).
pub fn allows_unindexed_launch(mode: PermissionMode) -> bool {
    mode == PermissionMode::Full
}

/// Validates a URL for `open_url`. Web and mail links are always allowed; `file://` (which can
/// open/execute local files through the desktop handler) requires 'full' mode; anything else
/// (custom protocol handlers, `javascript:` …) is rejected. Scheme-less input gets `https://`.
pub fn normalize_url(url: &str, mode: PermissionMode) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Empty URL".into());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("Invalid URL (contains whitespace): '{}'", trimmed));
    }
    let lower = trimmed.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") {
        return Ok(trimmed.to_string());
    }
    if lower.starts_with("file://") {
        if mode == PermissionMode::Full {
            return Ok(trimmed.to_string());
        }
        return Err("Opening file:// URLs requires 'full' permission mode.".into());
    }
    // "scheme:" prefix that is not one of the above (but not "host:port")
    if let Some(idx) = lower.find(':') {
        let scheme = &lower[..idx];
        let after = &lower[idx + 1..];
        let looks_like_port = after.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false);
        if !looks_like_port && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return Err(format!("URL scheme '{}:' is not allowed", scheme));
        }
    }
    Ok(format!("https://{}", trimmed))
}

fn truncate_output(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= SHELL_OUTPUT_LIMIT {
        return text.into_owned();
    }
    let mut cut = SHELL_OUTPUT_LIMIT;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!(
        "{}\n… [output truncated: {} of {} bytes shown]",
        &text[..cut],
        cut,
        text.len()
    )
}

/// Runs a prepared shell command asynchronously with a timeout and bounded output.
pub async fn run_shell_with_limits(mut cmd: tokio::process::Command) -> Result<ExecutionResult, String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let child = cmd.spawn().map_err(|e| format!("Failed to execute shell: {}", e))?;
    match tokio::time::timeout(
        std::time::Duration::from_secs(SHELL_TIMEOUT_SECS),
        child.wait_with_output(),
    )
    .await
    {
        Ok(Ok(output)) => Ok(ExecutionResult {
            success: output.status.success(),
            stdout: truncate_output(&output.stdout),
            stderr: truncate_output(&output.stderr),
        }),
        Ok(Err(e)) => Err(format!("Failed to execute shell: {}", e)),
        Err(_) => Ok(ExecutionResult {
            success: false,
            stdout: String::new(),
            stderr: format!("Command timed out after {}s and was killed.", SHELL_TIMEOUT_SECS),
        }),
    }
}

fn safe_mode_shell_denied() -> ExecutionResult {
    ExecutionResult {
        success: false,
        stdout: String::new(),
        stderr: "Permission denied: Shell execution is disabled in 'safe' permission mode.".to_string(),
    }
}

/// Unified Cross-Platform Operating System Controller ("The Hands")
///
/// Implements high-level desktop control across Linux (XDG / Wayland / X11),
/// Windows (Win32 / ShellExecute / Windows Terminal), and macOS (Cocoa / AppleScript / Terminal.app).
///
/// Note on Separation of Concerns:
/// - Semantic understanding of slang, abbreviations ("телега", "тг", "хром", "терминал")
///   is handled by the LLM (Gemini Brain) via prompt normalization into canonical entity names.
/// - The Rust Platform Controller performs low-level OS operations, standard system lookup,
///   and SQLite indexed queries without maintaining hardcoded dictionaries of colloquial synonyms.
#[async_trait]
pub trait OsController: Send + Sync {
    /// Queries the active/focused desktop window geometry (for perching mechanic)
    async fn get_active_window(&self) -> Result<WindowGeometry, String>;

    /// Launches an application safely and asynchronously via SQLite fuzzy resolver or system PATH
    async fn launch_app(&self, app_name: &str, args: &[String]) -> Result<(), String>;

    /// Opens an interactive terminal with an optional command that remains open for further actions
    async fn open_terminal(&self, command: Option<&str>) -> Result<(), String>;

    /// Opens a web URL in the user's default browser
    async fn open_url(&self, url: &str) -> Result<(), String>;

    /// Executes shell command in a sandboxed/audited environment
    async fn execute_shell(&self, command: &str, cwd: Option<&str>) -> Result<ExecutionResult, String>;

    /// Updates the active security permission mode (safe, ask, full)
    fn set_permission_mode(&self, mode: PermissionMode);

    /// Retrieves the current security permission mode
    fn get_permission_mode(&self) -> PermissionMode;
}

/// Type alias reflecting the clean platform abstraction architecture
pub type PlatformAdapter = dyn OsController;

/// Factory function creating the native OsController for the active target OS
pub fn create_os_controller(memory_store: Arc<MemoryStore>) -> Arc<dyn OsController> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(LinuxOsController::new(memory_store))
    }
    #[cfg(target_os = "windows")]
    {
        Arc::new(WindowsOsController::new(memory_store))
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(MacOsController::new(memory_store))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Arc::new(LinuxOsController::new(memory_store))
    }
}

// ============================================================================
// Linux Implementation (XDG Standards, $TERMINAL / Wayland / X11)
// ============================================================================

#[cfg(any(target_os = "linux", not(any(target_os = "windows", target_os = "macos"))))]
pub struct LinuxOsController {
    pub memory_store: Arc<MemoryStore>,
    pub permission_mode: Arc<RwLock<PermissionMode>>,
}

#[cfg(any(target_os = "linux", not(any(target_os = "windows", target_os = "macos"))))]
impl LinuxOsController {
    pub fn new(memory_store: Arc<MemoryStore>) -> Self {
        Self {
            memory_store,
            permission_mode: Arc::new(RwLock::new(PermissionMode::default())),
        }
    }

    /// Discovers the system's default terminal emulator using standard specifications:
    /// 1. $TERMINAL environment variable (POSIX/Freedesktop standard)
    /// 2. xdg-terminal-exec (Freedesktop specification)
    /// 3. x-terminal-emulator (Debian/Ubuntu/Standard alternatives system)
    /// 4. Common installed terminals in system PATH
    fn detect_default_terminal() -> Option<String> {
        // 1. User/Window Manager explicit $TERMINAL preference
        if let Ok(term) = std::env::var("TERMINAL") {
            let trimmed = term.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }

        // 2. xdg-terminal-exec (modern Freedesktop specification)
        if let Ok(out) = Command::new("which").arg("xdg-terminal-exec").output() {
            if out.status.success() {
                return Some("xdg-terminal-exec".to_string());
            }
        }

        // 3. x-terminal-emulator (standard alternatives system)
        if let Ok(out) = Command::new("which").arg("x-terminal-emulator").output() {
            if out.status.success() {
                return Some("x-terminal-emulator".to_string());
            }
        }

        // 4. Fallback search across installed standard terminals
        let fallbacks = [
            "kitty", "alacritty", "foot", "wezterm", "konsole",
            "gnome-terminal", "xfce4-terminal", "mate-terminal", "xterm",
        ];
        for candidate in fallbacks {
            if let Ok(out) = Command::new("which").arg(candidate).output() {
                if out.status.success() {
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !path.is_empty() {
                        return Some(candidate.to_string());
                    }
                }
            }
        }

        None
    }

    /// Spawns an executable completely detached from the companion process
    fn spawn_detached(binary: &str, args: &[String]) -> Result<(), String> {
        Command::new(binary)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to spawn '{}': {}", binary, e))?;
        Ok(())
    }

    /// Fallback desktop file search when app was newly installed and not yet in SQLite
    fn find_and_index_on_the_fly(&self, name: &str) -> Option<InstalledApp> {
        let clean = name.trim().to_lowercase();
        let search_dirs: Vec<PathBuf> = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        ];

        for dir in search_dirs {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("desktop") {
                        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        if stem.to_lowercase().contains(&clean) {
                            if let Some(app) = AppIndexer::parse_desktop_file(&path, stem) {
                                let _ = self.memory_store.insert_installed_app(&app);
                                return Some(app);
                            }
                        }
                    }
                }
            }
        }
        None
    }
}

#[cfg(any(target_os = "linux", not(any(target_os = "windows", target_os = "macos"))))]
#[async_trait]
impl OsController for LinuxOsController {
    async fn get_active_window(&self) -> Result<WindowGeometry, String> {
        // 1. Hyprland IPC query (Wayland)
        if std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok() {
            if let Ok(output) = Command::new("hyprctl").args(["activewindow", "-j"]).output() {
                if output.status.success() {
                    let text = String::from_utf8_lossy(&output.stdout);
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                        let title = val["title"].as_str().unwrap_or("Active Window").to_string();
                        let at = val["at"].as_array();
                        let size = val["size"].as_array();

                        if let (Some(at), Some(size)) = (at, size) {
                            let x = at.get(0).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                            let y = at.get(1).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                            let width = size.get(0).and_then(|v| v.as_u64()).unwrap_or(800) as u32;
                            let height = size.get(1).and_then(|v| v.as_u64()).unwrap_or(600) as u32;

                            return Ok(WindowGeometry {
                                id: val["address"].as_str().unwrap_or("hypr-focused").to_string(),
                                title,
                                x,
                                y,
                                width,
                                height,
                                workspace: val["workspace"]["name"].as_str().map(|s| s.to_string()),
                            });
                        }
                    }
                }
            }
        }

        // 2. Fallback to X11 via xdotool
        if let Ok(id_out) = Command::new("xdotool").args(["getactivewindow"]).output() {
            if id_out.status.success() {
                let win_id = String::from_utf8_lossy(&id_out.stdout).trim().to_string();
                if let Ok(geom_out) = Command::new("xdotool").args(["getwindowgeometry", "--shell", &win_id]).output() {
                    let geom_str = String::from_utf8_lossy(&geom_out.stdout);
                    let mut x = 0;
                    let mut y = 0;
                    let mut width = 800;
                    let mut height = 600;

                    for line in geom_str.lines() {
                        if let Some(val) = line.strip_prefix("X=") {
                            x = val.parse().unwrap_or(0);
                        } else if let Some(val) = line.strip_prefix("Y=") {
                            y = val.parse().unwrap_or(0);
                        } else if let Some(val) = line.strip_prefix("WIDTH=") {
                            width = val.parse().unwrap_or(800);
                        } else if let Some(val) = line.strip_prefix("HEIGHT=") {
                            height = val.parse().unwrap_or(600);
                        }
                    }

                    return Ok(WindowGeometry {
                        id: win_id,
                        title: "X11 Active Window".into(),
                        x,
                        y,
                        width,
                        height,
                        workspace: None,
                    });
                }
            }
        }

        // Default screen anchor fallback
        Ok(WindowGeometry {
            id: "screen-root".into(),
            title: "Desktop Screen".into(),
            x: 100,
            y: 100,
            width: 1920,
            height: 1080,
            workspace: None,
        })
    }

    async fn open_url(&self, url: &str) -> Result<(), String> {
        let target = normalize_url(url, self.get_permission_mode())?;

        // Try gio open (GNOME / modern Linux standard) then xdg-open
        if Command::new("gio")
            .args(["open", &target])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            return Ok(());
        }

        Command::new("xdg-open")
            .arg(&target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to open URL '{}' via xdg-open: {}", target, e))?;

        Ok(())
    }

    async fn open_terminal(&self, command: Option<&str>) -> Result<(), String> {
        let term_bin = Self::detect_default_terminal()
            .ok_or_else(|| "No supported terminal emulator found on system ($TERMINAL / xdg-terminal-exec / kitty / etc.)".to_string())?;

        let args: Vec<String> = match command {
            Some(cmd) if !cmd.trim().is_empty() => {
                // Command wrapper ensuring the interactive shell remains open after command completion
                let wrapped = format!(
                    "{}; echo ''; echo '=== [Команда завершена. Консоль остаётся открытой для дальнейших действий] ==='; exec ${{SHELL:-bash}}",
                    cmd.trim()
                );
                let bin_lower = term_bin.to_lowercase();
                if bin_lower.contains("kitty") || bin_lower.contains("foot") || bin_lower == "xdg-terminal-exec" {
                    vec!["sh".into(), "-c".into(), wrapped]
                } else if bin_lower.contains("konsole") {
                    vec!["--noclose".into(), "-e".into(), "sh".into(), "-c".into(), wrapped]
                } else if bin_lower.contains("wezterm") {
                    vec!["start".into(), "--".into(), "sh".into(), "-c".into(), wrapped]
                } else if bin_lower.contains("xterm") {
                    vec!["-hold".into(), "-e".into(), "sh".into(), "-c".into(), wrapped]
                } else {
                    vec!["-e".into(), "sh".into(), "-c".into(), wrapped]
                }
            }
            _ => Vec::new(),
        };

        Self::spawn_detached(&term_bin, &args)
    }

    async fn launch_app(&self, app_name: &str, args: &[String]) -> Result<(), String> {
        let clean = app_name.trim();
        let mode = self.get_permission_mode();
        check_launch_policy(mode, clean, args)?;

        // 1. Abstract System Entities handled through OS defaults
        if is_terminal_alias(clean) {
            let cmd = if args.is_empty() {
                None
            } else {
                Some(args.join(" "))
            };
            return self.open_terminal(cmd.as_deref()).await;
        }

        if is_browser_alias(clean) {
            let url = args.first().map(|s| s.as_str()).unwrap_or("https://duckduckgo.com");
            return self.open_url(url).await;
        }

        // 2. Query SQLite Index (contains display_name, keywords, localized names from XDG)
        if let Ok(matches) = self.memory_store.search_installed_apps(clean) {
            if let Some(matched_app) = matches.first() {
                // Priority A: Direct detached execution of the desktop file Exec binary
                let exec_parts: Vec<&str> = matched_app.exec_cmd.split_whitespace().collect();
                if let Some(bin) = exec_parts.first() {
                    let mut combined_args: Vec<String> = exec_parts[1..].iter().map(|s| s.to_string()).collect();
                    combined_args.extend_from_slice(args);
                    if Self::spawn_detached(bin, &combined_args).is_ok() {
                        return Ok(());
                    }
                }

                // Priority B: System gtk-launch using desktop file ID
                if Command::new("gtk-launch")
                    .arg(&matched_app.id)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .is_ok()
                {
                    return Ok(());
                }
            }
        }

        // 3. Fallback: on-the-fly desktop scan if application was newly installed
        if let Some(app) = self.find_and_index_on_the_fly(clean) {
            let exec_parts: Vec<&str> = app.exec_cmd.split_whitespace().collect();
            if let Some(bin) = exec_parts.first() {
                let mut combined_args: Vec<String> = exec_parts[1..].iter().map(|s| s.to_string()).collect();
                combined_args.extend_from_slice(args);
                if Self::spawn_detached(bin, &combined_args).is_ok() {
                    return Ok(());
                }
            }
            if Command::new("gtk-launch")
                .arg(&app.id)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
            {
                return Ok(());
            }
        }

        // 4. Fallback: binary found only in $PATH. Such a binary is not a desktop application
        //    (it could be `reboot`, `rm`, an interpreter…), so it is only allowed in 'full' mode.
        //    There is deliberately no `sh -c` fallback: app names and args are never shell-parsed.
        if !allows_unindexed_launch(mode) {
            return Err(format!(
                "'{}' was not found among installed desktop applications. Running arbitrary binaries requires 'full' permission mode (use execute_shell instead, which asks the user).",
                clean
            ));
        }
        if let Ok(out) = Command::new("which").arg(clean).output() {
            if out.status.success() {
                let bin_path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !bin_path.is_empty() {
                    return Self::spawn_detached(&bin_path, args);
                }
            }
        }

        Err(format!("Application '{}' not found", clean))
    }

    fn set_permission_mode(&self, mode: PermissionMode) {
        if let Ok(mut lock) = self.permission_mode.write() {
            *lock = mode;
        }
    }

    fn get_permission_mode(&self) -> PermissionMode {
        self.permission_mode
            .read()
            .map(|l| *l)
            .unwrap_or(PermissionMode::Ask)
    }

    async fn execute_shell(&self, command_str: &str, cwd: Option<&str>) -> Result<ExecutionResult, String> {
        if self.get_permission_mode() == PermissionMode::Safe {
            return Ok(safe_mode_shell_denied());
        }

        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(command_str);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        run_shell_with_limits(cmd).await
    }
}

// ============================================================================
// Windows Implementation (Win32 ShellExecute, Windows Terminal / PowerShell)
// ============================================================================

#[allow(dead_code)]
pub struct WindowsOsController {
    pub memory_store: Arc<MemoryStore>,
    pub permission_mode: Arc<RwLock<PermissionMode>>,
}

#[allow(dead_code)]
impl WindowsOsController {
    pub fn new(memory_store: Arc<MemoryStore>) -> Self {
        Self {
            memory_store,
            permission_mode: Arc::new(RwLock::new(PermissionMode::default())),
        }
    }
}

#[async_trait]
impl OsController for WindowsOsController {
    fn set_permission_mode(&self, mode: PermissionMode) {
        if let Ok(mut lock) = self.permission_mode.write() {
            *lock = mode;
        }
    }

    fn get_permission_mode(&self) -> PermissionMode {
        self.permission_mode
            .read()
            .map(|l| *l)
            .unwrap_or(PermissionMode::Ask)
    }
    async fn get_active_window(&self) -> Result<WindowGeometry, String> {
        Ok(WindowGeometry {
            id: "win-focused".into(),
            title: "Active Window".into(),
            x: 100,
            y: 100,
            width: 1920,
            height: 1080,
            workspace: None,
        })
    }

    async fn open_url(&self, url: &str) -> Result<(), String> {
        // rundll32 hands the URL to the default protocol handler without cmd.exe parsing,
        // so characters such as `&` or `|` in the URL cannot inject commands.
        let target = normalize_url(url, self.get_permission_mode())?;
        let mut cmd = Command::new("rundll32");
        cmd.args(["url.dll,FileProtocolHandler", &target]);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.spawn()
            .map_err(|e| format!("Failed to open URL on Windows: {}", e))?;
        Ok(())
    }

    async fn open_terminal(&self, command: Option<&str>) -> Result<(), String> {
        // Preference: Windows Terminal (wt.exe) -> PowerShell -> CMD
        let has_wt = Command::new("where").arg("wt.exe").output().map(|o| o.status.success()).unwrap_or(false);

        match command {
            Some(cmd) if !cmd.trim().is_empty() => {
                let trimmed = cmd.trim();
                let wrapped = format!(
                    "{}; Write-Host '`n=== [Command completed. Console remains open for further actions] ===' -ForegroundColor Cyan",
                    trimmed
                );
                if has_wt {
                    Command::new("wt.exe")
                        .args(["powershell.exe", "-NoExit", "-Command", &wrapped])
                        .spawn()
                        .map_err(|e| format!("Failed to launch Windows Terminal: {}", e))?;
                } else {
                    Command::new("powershell.exe")
                        .args(["-NoExit", "-Command", &wrapped])
                        .spawn()
                        .map_err(|e| format!("Failed to launch PowerShell: {}", e))?;
                }
            }
            _ => {
                if has_wt {
                    Command::new("wt.exe")
                        .spawn()
                        .map_err(|e| format!("Failed to launch Windows Terminal: {}", e))?;
                } else {
                    Command::new("powershell.exe")
                        .spawn()
                        .map_err(|e| format!("Failed to launch PowerShell: {}", e))?;
                }
            }
        }

        Ok(())
    }

    async fn launch_app(&self, app_name: &str, args: &[String]) -> Result<(), String> {
        let clean = app_name.trim();
        let mode = self.get_permission_mode();
        check_launch_policy(mode, clean, args)?;

        // 1. Abstract System Entities handled through OS defaults
        if is_terminal_alias(clean) {
            let cmd = if args.is_empty() { None } else { Some(args.join(" ")) };
            return self.open_terminal(cmd.as_deref()).await;
        }

        if is_browser_alias(clean) {
            let url = args.first().map(|s| s.as_str()).unwrap_or("https://duckduckgo.com");
            return self.open_url(url).await;
        }

        // 2. Query SQLite Index (Start Menu shortcuts / App Paths indexed)
        if let Ok(matches) = self.memory_store.search_installed_apps(clean) {
            if let Some(matched_app) = matches.first() {
                let target = matched_app.desktop_file_path.as_deref().unwrap_or(&matched_app.exec_cmd);
                let mut cmd = Command::new("cmd");
                cmd.args(["/c", "start", "", target]);
                cmd.args(args);
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x08000000);
                }
                if cmd.spawn().is_ok() {
                    return Ok(());
                }
            }
        }

        // 3. Fallback: direct start command with application name/executable.
        //    `cmd /c start` is shell-parsed, so it is only allowed in 'full' mode.
        if !allows_unindexed_launch(mode) {
            return Err(format!(
                "'{}' was not found among installed applications. Running arbitrary programs requires 'full' permission mode.",
                clean
            ));
        }
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "start", "", clean]);
        cmd.args(args);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.spawn().map_err(|e| format!("Failed to start '{}' on Windows: {}", clean, e))?;
        Ok(())
    }

    async fn execute_shell(&self, command_str: &str, cwd: Option<&str>) -> Result<ExecutionResult, String> {
        if self.get_permission_mode() == PermissionMode::Safe {
            return Ok(safe_mode_shell_denied());
        }

        let mut cmd = tokio::process::Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-Command", command_str]);
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        run_shell_with_limits(cmd).await
    }
}

// ============================================================================
// macOS Implementation (open -a, Terminal.app / AppleScript)
// ============================================================================

#[allow(dead_code)]
pub struct MacOsController {
    pub memory_store: Arc<MemoryStore>,
    pub permission_mode: Arc<RwLock<PermissionMode>>,
}

#[allow(dead_code)]
impl MacOsController {
    pub fn new(memory_store: Arc<MemoryStore>) -> Self {
        Self {
            memory_store,
            permission_mode: Arc::new(RwLock::new(PermissionMode::default())),
        }
    }
}

#[async_trait]
impl OsController for MacOsController {
    fn set_permission_mode(&self, mode: PermissionMode) {
        if let Ok(mut lock) = self.permission_mode.write() {
            *lock = mode;
        }
    }

    fn get_permission_mode(&self) -> PermissionMode {
        self.permission_mode
            .read()
            .map(|l| *l)
            .unwrap_or(PermissionMode::Ask)
    }
    async fn get_active_window(&self) -> Result<WindowGeometry, String> {
        let script = r#"
            tell application "System Events"
                set frontApp to first application process whose frontmost is true
                set frontAppName to name of frontApp
                tell frontApp
                    set windowPos to position of front window
                    set windowSize to size of front window
                    return (item 1 of windowPos as text) & "," & (item 2 of windowPos as text) & "," & (item 1 of windowSize as text) & "," & (item 2 of windowSize as text) & "," & frontAppName
                end tell
            end tell
        "#;
        if let Ok(out) = Command::new("osascript").args(["-e", script]).output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let parts: Vec<&str> = text.split(',').collect();
                if parts.len() >= 5 {
                    let x = parts[0].trim().parse::<i32>().unwrap_or(100);
                    let y = parts[1].trim().parse::<i32>().unwrap_or(100);
                    let w = parts[2].trim().parse::<u32>().unwrap_or(1200);
                    let h = parts[3].trim().parse::<u32>().unwrap_or(800);
                    let title = parts[4].trim().to_string();
                    return Ok(WindowGeometry {
                        id: "mac-front-window".into(),
                        title,
                        x,
                        y,
                        width: w,
                        height: h,
                        workspace: None,
                    });
                }
            }
        }

        Ok(WindowGeometry {
            id: "mac-focused".into(),
            title: "Active Window".into(),
            x: 100,
            y: 100,
            width: 1920,
            height: 1080,
            workspace: None,
        })
    }

    async fn open_url(&self, url: &str) -> Result<(), String> {
        let target = normalize_url(url, self.get_permission_mode())?;
        Command::new("open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Failed to open URL via open: {}", e))?;
        Ok(())
    }

    async fn open_terminal(&self, command: Option<&str>) -> Result<(), String> {
        match command {
            Some(cmd) if !cmd.trim().is_empty() => {
                let wrapped = format!(
                    "{}; echo ''; echo '=== [Command completed. Console remains open for further actions] ==='; exec $SHELL",
                    cmd.trim().replace('"', "\\\"")
                );
                let script = format!(
                    "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
                    wrapped
                );
                Command::new("osascript")
                    .args(["-e", &script])
                    .spawn()
                    .map_err(|e| format!("Failed to run terminal command via AppleScript: {}", e))?;
            }
            _ => {
                Command::new("open")
                    .args(["-a", "Terminal"])
                    .spawn()
                    .map_err(|e| format!("Failed to open Terminal.app: {}", e))?;
            }
        }
        Ok(())
    }

    async fn launch_app(&self, app_name: &str, args: &[String]) -> Result<(), String> {
        let clean = app_name.trim();
        check_launch_policy(self.get_permission_mode(), clean, args)?;

        if is_terminal_alias(clean) {
            let cmd = if args.is_empty() { None } else { Some(args.join(" ")) };
            return self.open_terminal(cmd.as_deref()).await;
        }

        if is_browser_alias(clean) {
            let url = args.first().map(|s| s.as_str()).unwrap_or("https://duckduckgo.com");
            return self.open_url(url).await;
        }

        // 1. Query SQLite Index (Info.plist CFBundleIdentifier or app bundle path)
        if let Ok(matches) = self.memory_store.search_installed_apps(clean) {
            if let Some(matched_app) = matches.first() {
                if matched_app.id.contains('.') {
                    let mut cmd = Command::new("open");
                    cmd.args(["-b", &matched_app.id]);
                    if !args.is_empty() {
                        cmd.arg("--args");
                        cmd.args(args);
                    }
                    if cmd.spawn().is_ok() {
                        return Ok(());
                    }
                }

                if let Some(ref path) = matched_app.desktop_file_path {
                    let mut cmd = Command::new("open");
                    cmd.arg(path);
                    if !args.is_empty() {
                        cmd.arg("--args");
                        cmd.args(args);
                    }
                    if cmd.spawn().is_ok() {
                        return Ok(());
                    }
                }
            }
        }

        // 2. Fallback: open -a <clean>
        let mut cmd = Command::new("open");
        cmd.args(["-a", clean]);
        if !args.is_empty() {
            cmd.arg("--args");
            cmd.args(args);
        }
        cmd.spawn().map_err(|e| format!("Failed to open app '{}': {}", clean, e))?;
        Ok(())
    }

    async fn execute_shell(&self, command_str: &str, cwd: Option<&str>) -> Result<ExecutionResult, String> {
        if self.get_permission_mode() == PermissionMode::Safe {
            return Ok(safe_mode_shell_denied());
        }

        let mut cmd = tokio::process::Command::new("zsh");
        cmd.arg("-c").arg(command_str);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        run_shell_with_limits(cmd).await
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn test_default_terminal_detection() {
        let term = LinuxOsController::detect_default_terminal();
        println!("Detected system default terminal: {:?}", term);
    }

    #[test]
    fn test_windows_controller_instantiation() {
        let store = Arc::new(MemoryStore::new(":memory:").expect("sqlite in-memory"));
        let win_ctrl = WindowsOsController::new(store);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let geom = rt.block_on(win_ctrl.get_active_window()).unwrap();
        assert_eq!(geom.id, "win-focused");
    }

    #[test]
    fn test_macos_controller_instantiation() {
        let store = Arc::new(MemoryStore::new(":memory:").expect("sqlite in-memory"));
        let mac_ctrl = MacOsController::new(store);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let geom = rt.block_on(mac_ctrl.get_active_window()).unwrap();
        assert!(!geom.id.is_empty());
    }

    #[tokio::test]
    async fn test_permission_mode_safe_blocks_execute_shell() {
        // Uses the native controller of the current OS (sh / PowerShell / zsh).
        let store = Arc::new(MemoryStore::new(":memory:").expect("sqlite in-memory"));
        let ctrl = create_os_controller(store);

        // Default is Ask
        assert_eq!(ctrl.get_permission_mode(), PermissionMode::Ask);

        // Switch to Safe
        ctrl.set_permission_mode(PermissionMode::Safe);
        assert_eq!(ctrl.get_permission_mode(), PermissionMode::Safe);

        // execute_shell should be rejected immediately with structured error
        let res = ctrl.execute_shell("echo 'hello'", None).await.unwrap();
        assert!(!res.success);
        assert!(res.stderr.contains("Permission denied"));
        assert!(res.stderr.contains("safe"));

        // Switch to Full
        ctrl.set_permission_mode(PermissionMode::Full);
        assert_eq!(ctrl.get_permission_mode(), PermissionMode::Full);
        let res_full = ctrl.execute_shell("echo 'hello world'", None).await.unwrap();
        assert!(res_full.success);
        assert_eq!(res_full.stdout.trim(), "hello world");
    }

    #[test]
    fn test_normalize_url() {
        assert_eq!(normalize_url("youtube.com", PermissionMode::Ask).unwrap(), "https://youtube.com");
        assert_eq!(normalize_url("localhost:3000", PermissionMode::Ask).unwrap(), "https://localhost:3000");
        assert!(normalize_url("https://a.com/?x=1&y=2", PermissionMode::Safe).is_ok());
        assert!(normalize_url("file:///etc/passwd", PermissionMode::Ask).is_err());
        assert!(normalize_url("file:///tmp/x", PermissionMode::Full).is_ok());
        assert!(normalize_url("javascript:alert(1)", PermissionMode::Full).is_err());
        assert!(normalize_url("https://a.com & calc", PermissionMode::Full).is_err());
    }

    #[test]
    fn test_launch_policy_blocks_terminal_commands_in_safe_mode() {
        let cmd = vec!["rm -rf ~".to_string()];
        assert!(check_launch_policy(PermissionMode::Safe, "terminal", &cmd).is_err());
        assert!(check_launch_policy(PermissionMode::Safe, "Терминал", &cmd).is_err());
        assert!(check_launch_policy(PermissionMode::Safe, "bash", &["-c".into(), "id".into()]).is_err());
        // Plain launches and browser URLs remain allowed in safe mode
        assert!(check_launch_policy(PermissionMode::Safe, "terminal", &[]).is_ok());
        assert!(check_launch_policy(PermissionMode::Safe, "firefox", &[]).is_ok());
        assert!(check_launch_policy(PermissionMode::Safe, "browser", &["https://example.com".into()]).is_ok());
        // Ask / Full defer to the frontend approval flow
        assert!(check_launch_policy(PermissionMode::Ask, "terminal", &cmd).is_ok());
        assert!(check_launch_policy(PermissionMode::Full, "terminal", &cmd).is_ok());
        assert!(!allows_unindexed_launch(PermissionMode::Ask));
        assert!(allows_unindexed_launch(PermissionMode::Full));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn test_linux_launch_app_has_no_shell_fallback() {
        let store = Arc::new(MemoryStore::new(":memory:").expect("sqlite in-memory"));
        let ctrl = LinuxOsController::new(store);
        ctrl.set_permission_mode(PermissionMode::Ask);
        let marker = std::env::temp_dir().join("companion_launch_injection_marker");
        let _ = std::fs::remove_file(&marker);
        let res = ctrl
            .launch_app(&format!("definitely-not-an-app; touch {}", marker.display()), &[])
            .await;
        assert!(res.is_err());
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(!marker.exists(), "app name must never be interpreted by a shell");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn test_shell_output_is_truncated() {
        let store = Arc::new(MemoryStore::new(":memory:").expect("sqlite in-memory"));
        let ctrl = LinuxOsController::new(store);
        ctrl.set_permission_mode(PermissionMode::Full);
        let res = ctrl.execute_shell("head -c 100000 /dev/zero | tr '\\0' a", None).await.unwrap();
        assert!(res.success);
        assert!(res.stdout.len() < 20_000);
        assert!(res.stdout.contains("output truncated"));
    }

    #[test]
    fn test_permission_mode_serde_and_parsing() {
        use std::str::FromStr;
        assert_eq!(PermissionMode::from_str("safe").unwrap(), PermissionMode::Safe);
        assert_eq!(PermissionMode::from_str("ask").unwrap(), PermissionMode::Ask);
        assert_eq!(PermissionMode::from_str("full").unwrap(), PermissionMode::Full);
        assert!(PermissionMode::from_str("invalid").is_err());

        let json = serde_json::to_string(&PermissionMode::Safe).unwrap();
        assert_eq!(json, "\"safe\"");
        let parsed: PermissionMode = serde_json::from_str("\"full\"").unwrap();
        assert_eq!(parsed, PermissionMode::Full);
    }
}
