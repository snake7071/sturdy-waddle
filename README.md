# Companion

> **Autonomous AI Desktop Companion** — a transparent, always-on-top desktop mascot with a multi-provider AI brain, on-demand screen vision, dynamic tool calling, local SQLite long-term memory, an extensible cross-platform OS controller, and an SAO-style screen annotation overlay. Built on **Tauri v2**, **React 19**, and **Rust**.

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB.svg?logo=tauri&logoColor=white)](https://tauri.app)
[![React 19](https://img.shields.io/badge/React-19-61DAFB.svg?logo=react&logoColor=black)](https://react.dev)
[![TypeScript](https://img.shields.io/badge/TypeScript-6.0-3178C6.svg?logo=typescript&logoColor=white)](https://www.typescriptlang.org)
[![Rust](https://img.shields.io/badge/Rust-2024_Edition-DEA584.svg?logo=rust&logoColor=black)](https://www.rust-lang.org)
[![SQLite](https://img.shields.io/badge/Database-SQLite-003B57.svg?logo=sqlite&logoColor=white)](https://sqlite.org)
[![Tailwind CSS](https://img.shields.io/badge/Tailwind_CSS-4-38BDF8.svg?logo=tailwindcss&logoColor=white)](https://tailwindcss.com)
[![Vite](https://img.shields.io/badge/Vite-8-646CFF.svg?logo=vite&logoColor=white)](https://vite.dev)

---

## Table of Contents

- [Overview](#overview)
- [Key Features](#key-features)
  - [Desktop Mascot & Avatars](#1-desktop-mascot--avatars)
  - [Multi-Provider AI Brain & On-Demand Vision](#2-multi-provider-ai-brain--on-demand-vision)
  - [Tool / Function Calling](#3-tool--function-calling)
  - [Screen Annotation Overlay](#4-screen-annotation-overlay)
  - [Native OS Controller (`Hands`)](#5-native-os-controller-hands)
  - [Long-Term Memory](#6-long-term-memory)
  - [Dashboard](#7-dashboard)
  - [Husk Mode IPC](#8-husk-mode-ipc)
  - [Security, Permissions & Privacy](#9-security-permissions--privacy)
  - [Voice (TTS & Dictation)](#10-voice-tts--dictation)
- [System Architecture](#system-architecture)
- [Application Windows](#application-windows)
- [Repository Structure](#repository-structure)
- [Prerequisites & System Dependencies](#prerequisites--system-dependencies)
- [Getting Started](#getting-started)
- [AI Provider Configuration](#ai-provider-configuration)
- [Permission Modes](#permission-modes)
- [Screen Annotations Reference](#screen-annotations-reference)
- [Husk Mode IPC Protocol](#husk-mode-ipc-protocol)
- [Hotkeys & System Tray](#hotkeys--system-tray)
- [Long-Term Memory Schema](#long-term-memory-schema)
- [Configuration Storage](#configuration-storage)
- [Testing & Verification](#testing--verification)
- [CI / CD](#ci--cd)
- [License](#license)

---

## Overview

Companion is a single Tauri application that runs **three webview windows** on top of one Rust core:

| Window label | URL query | Purpose |
| --- | --- | --- |
| `mascot` | `?window=mascot` | Transparent, frameless, always-on-top desktop pet with chat, history, and the action rail. |
| `dashboard` | `?window=dashboard` | Settings, avatars, memory explorer, and Husk log stream. Hidden on startup. |
| `overlay` | `?window=overlay` | Fullscreen, click-through screen used to render SAO-style vector annotations. Hidden until needed. |

The mascot accepts natural-language commands (Russian and English are both handled by the LLM), streams replies into a speech bubble, and can act on the desktop — open apps and URLs, run terminal commands, take and analyze screenshots, and draw visual highlights directly on the screen.

---

## Key Features

### 1. Desktop Mascot & Avatars

- **Transparent overlay window**: borderless, frameless, always-on-top, clicks pass through everything except the visible UI. The UI is laid out once at base size on a fixed 380×620 "stage" and scaled as a whole; visible elements are marked `data-hitbox`, and `useHitRegion` turns them (with the sprite's alpha silhouette) into the window's input region (`set_hit_region`).
  - **Hyprland**: the mascot is a **wlr-layer-shell surface** (`layer.rs`, namespace `companion-mascot`, layer *top*). Hyprland hit-tests layer surfaces by their input region, so the surface keeps a fixed size and never moves while the bubble, rail or chat appear — no jumps or blinks. It is positioned with bottom/right margins (saved to `~/.config/companion/mascot_position.json`), and dragging follows the global cursor over Hyprland's IPC socket while keeping the grabbed point under it. Set `COMPANION_NO_LAYER=1` to fall back to a regular window.
  - **Other platforms**: compositors that honour input regions use them directly; elsewhere the window is fitted to the bounding box of the visible elements (`set_mascot_viewport`) and grows/shrinks with them, keeping the character anchored.
- **Physics & window interactions**: native drag via `startDragging`, window perching on the active/focused window, and animated sprite states.
- **Sprite state machine** (`AvatarStateMachine`): `idle`, `talking`, `working`, `error`, `needs_approval`, `glitch`, `perched`, and `dragging`, with a subscription API that drives the UI.
- **Speech bubble**: typewriter-style streaming tokens, an adaptive "talking" animation duration, a close button, and inline `Allow` / `Deny` approval actions.
- **Control rail**: a right-click on the mascot toggles the vertical action rail (chat, history, perch, size, dashboard, minimize-to-tray), which hugs the character's visible right edge. It auto-hides while idle. The speech bubble, history and approval panels sit above the character, the chat bar under its feet.
- **Mascot size** (50%–250%): everything (sprite, buttons, bubble, chat) scales together and the character's feet stay put on screen. Adjust with **Ctrl + mouse wheel** over the character, **Ctrl + = / Ctrl + − / Ctrl + 0**, the rail's **Size** popover (slider, −/+, reset), or the dashboard slider — all kept in sync and persisted in `companion_mascot_scale`.
- **Avatars** (`AvatarManager`):
  - Two built-in avatars: an animated GIF mascot and a procedural SVG "Aoi" anime companion with per-state expressions (idle/talking/working/error/needs_approval/glitch).
  - Custom avatars: upload a single image/GIF or a 4-sprite set (`idle`, `talking`, `working`, `error`) with automatic slot detection from filenames.
  - Large assets are persisted in **IndexedDB** (`companion_avatars_db`); lightweight metadata is cached in `localStorage`.

### 2. Multi-Provider AI Brain & On-Demand Vision

- **Unified brain facade** (`UnifiedBrain`): hot-swaps between providers at runtime across all windows via the Tauri event bus (`ai-settings-changed`, `permission-mode-changed`) and `localStorage`.
  - **Google Gemini** (`@google/genai`): `gemini-3.5-flash` (default), `gemini-3.8-flash`, and `gemini-3.1-flash-lite`, with a configurable thinking budget (`0` / `1024` / `2048`) and automatic fallback to the lite model on primary-model errors.
  - **DeepSeek** (OpenAI-compatible SSE streaming against a configurable Base URL, default `https://api.deepseek.com`): `deepseek-chat` (DeepSeek-V3, tools + vision) and `deepseek-reasoner` (DeepSeek-R1, streaming `reasoning_content` surfaced as "thinking").
- **On-demand vision (screen capture)**:
  - Native Rust capture using `xcap` and `image`: picks the monitor of the focused window, falling back to the primary then the first monitor; downscales the longest edge to 1080p, encodes JPEG (~70% quality), and returns Base64.
  - Vision Mode toggle in the mascot chat bar, plus **automatic vision detection** when the user explicitly talks about the screen (e.g. "что на экране", "видишь", "скрин", "обведи"). For vaguer questions the model calls `capture_screen` itself only if it needs to look.
  - Drag-and-drop an image onto the mascot to analyze it.

### 3. Tool / Function Calling

Both providers declare the same logical toolset (Gemini `functionDeclarations` and OpenAI/DeepSeek `tools`). A multi-turn **ReAct loop** (up to 5 tool iterations) feeds tool results back into the model so it can evaluate output and retry with alternative commands.

| Tool | Description |
| --- | --- |
| `open_url` | Open a URL in the default browser. Only `http(s)` and `mailto` are allowed; `file://` needs `full` mode; other schemes are rejected. |
| `launch_app` | Launch an installed app, or the abstract `browser` / `terminal` entities. `terminal` runs the command in a persistent, non-closing console. Terminal commands and program arguments need approval (see [Permission Modes](#permission-modes)). |
| `window_perch` | Move the mascot to perch on the focused window. |
| `capture_screen` | Take a live screenshot and attach it to the next model turn. |
| `set_timer` | Schedule a desktop reminder spoken by the mascot. |
| `execute_shell` | Run a shell command on the host and return stdout/stderr (gated by permission mode). |
| `save_memory` | Persist a fact, preference, rule, or project note into SQLite. |
| `hide_companion` | Hide the mascot into the system tray. |
| `draw_on_screen` | Draw SAO-HUD vector annotations on the transparent overlay. |
| `clear_screen_annotations` | Dismiss all active on-screen annotations. |

Every tool call gets exactly one result back (unknown tools get an error result), so the conversation stays valid for both APIs. Tool output is redacted and truncated (8 000 chars) before it reaches the model; shell commands time out after 60 s and their output is capped at 16 KB each for stdout/stderr.

In `safe` mode the `execute_shell` tool is removed from the declarations entirely; in `ask` mode it triggers an inline approval prompt in the mascot bubble.

### 4. Screen Annotation Overlay

- A fullscreen, transparent, click-through webview (`overlay` window) renders **SAO (Sword Art Online) HUD-style** vector annotations with glow and drop-shadow filters.
- **Primitives**: `circle` (targeting reticle), `rect`/`square` (framing boxes), `arrow`, and `freehand` (smooth quadratic-Bézier paths), plus optional callout `label`s.
- **Normalized coordinates** `0–1000`: `(0,0)` is top-left, `(1000,1000)` bottom-right, `(500,500)` center. Sizes use the same horizontal scale so circles stay round.
- Annotations fade out after a configurable duration (default 6 s) and can be cleared with `Esc` or a `CLEAR DRAW` pill.

### 5. Native OS Controller (`Hands`)

- **`PlatformAdapter` architecture**: an `OsController` trait implemented for Linux, Windows, and macOS, selected at compile time by a factory.
- **Dynamic application indexer** (`AppIndexer`):
  - Linux: scans XDG desktop entry paths (`/usr/share/applications`, `~/.local/share/applications`, Flatpak, `XDG_DATA_DIRS`), parses localized names, keywords, and cleaned `Exec` strings.
  - Windows: walks Start Menu `.lnk` shortcuts.
  - macOS: scans `.app` bundles and reads `CFBundleIdentifier` / `CFBundleDisplayName`.
  - Results are upserted into SQLite for fast fuzzy lookup, with on-the-fly re-indexing for newly installed apps.
- **Persistent terminal execution**: detects `$TERMINAL`, `xdg-terminal-exec`, `x-terminal-emulator`, or a known terminal (`kitty`, `alacritty`, `foot`, `wezterm`, `konsole`, `gnome-terminal`, `xfce4-terminal`, `mate-terminal`, `xterm`), and keeps the session open after the command finishes.
- **URL dispatch**: `gio open` / `xdg-open` (Linux), `rundll32 url.dll,FileProtocolHandler` (Windows, no `cmd.exe` parsing), `open` (macOS).
- **No shell fallback for app launches**: app names and arguments are never passed through `sh -c`. Binaries that are not in the desktop-app index (found only in `$PATH`) can be launched only in `full` mode.

### 6. Long-Term Memory

- Local embedded **SQLite** (`rusqlite`, bundled) at `companion_memory.db` in the app data directory.
- Stores user preferences, facts, project notes, dialog summaries, and the installed-app index (see [schema](#long-term-memory-schema)).
- The model saves memories with `save_memory`, only for things the user said directly. The store accepts only the `preference` / `profile` / `fact` / `project` / `summary` categories and caps content at 500 characters (2 000 for summaries).
- On each request the brain fetches relevant context via `get_relevant_memory_context`: up to 20 preferences/profile entries, plus up to 8 facts/projects/summaries ranked by keyword match. Matching uses Unicode lowercasing and light prefix stemming, so "Проекта" matches "проект". The block goes into the system prompt inside `<long_term_memory>` and is framed as data about the user, not instructions. It cannot grant permissions or change the security mode.
- The short-term window (20 turns for DeepSeek, 25 for Gemini) is compacted **after** a reply is delivered. Older turns are folded into one rolling summary that is kept in the system prompt and *updated* on each compaction. The last 30 summaries are also stored in SQLite.
- The brain processes one request at a time, so concurrent prompts (e.g. typing while an image is analyzed) can't corrupt history. Switching provider mid-conversation rebuilds the new provider's history from the chat log.

### 7. Dashboard

- **AI Providers** tab: provider toggle, masked API keys with show/hide, model dropdowns, Gemini thinking budget, DeepSeek Base URL, connection ping (latency in ms), user handle, and persona.
- **Security & permissions**: `safe` / `ask` / `full` mode selector.
- **Hotkeys**: per-action keyboard capture.
- **Mascot size**: 50%–250% slider and presets, synced live with the on-mascot controls.
- **System context & app indexer**: OS profile and manual index refresh.
- **Advanced settings**: temperature and max output tokens (collapsible).
- **Avatars** tab: inventory grid, equipping, and custom sprite/GIF import.
- **Memory** tab: search, filter by category, add/edit/delete entries.
- **Husk IPC** tab: live event log from the local socket/pipe.

### 8. Husk Mode IPC

A background async listener exposes a local IPC channel that external tools (build watchers, test runners, other scripts) can write status events to, which the mascot then reacts to:

- **Linux/macOS**: Unix domain socket at `/tmp/mascot-husk.sock`.
- **Windows**: named pipe at `\\.\pipe\mascot-husk`.

See [Husk Mode IPC Protocol](#husk-mode-ipc-protocol) for the JSON payload.

### 9. Security, Permissions & Privacy

- **Permission modes** gate shell execution and destructive actions (see [Permission Modes](#permission-modes)).
- **Privacy redaction** (`sanitizer.ts`): it scrubs API keys (Google, OpenAI-style `sk-…` including DeepSeek, Anthropic, Groq, GitHub, AWS), bearer tokens, JWTs, sensitive environment-variable assignments, passwords stated in text ("пароль: …"), database connection strings, SSH private keys, and user home directory paths. It applies to every text that leaves the machine: the prompt, the restored chat history, tool output and recalled memory. Screenshots are not redacted.
- API keys live in the OS credential store, not in plain-text `localStorage`, and are never broadcast between windows (the `ai-settings-changed` event carries only the provider).
- The DeepSeek base URL must be `https://` (plain `http://` is allowed only for localhost), because the API key is sent to it.
- The Husk socket is created with `0600` permissions.
- **Hyprland integration** (`ensure_hyprland_rules`): on Linux Wayland/Hyprland, the app auto-appends floating/pinned/no-shadow window rules for the mascot, dashboard, and overlay windows, and reloads the config.

### 10. Voice (TTS & Dictation)

The dashboard's **Голоса** tab is a voice library: installed voices, a narrator catalog, character voices and import.

- **Piper narrators** (default engine) — local neural TTS, fully offline. The bundled catalog lists **188 voices in 57 languages** (`rhasspy/piper-voices`); every entry has a **▶ sample you can hear before downloading**, multi-speaker models let you pick the speaker, downloads show progress and can be cancelled.
- **Character voices (Piper + RVC)** — Piper speaks the text (any language it supports, e.g. Russian), then an **RVC** model re-voices it with a character's timbre (Hatsune Miku, anime characters…). Search community RVC models on **Hugging Face** right from the tab (a repo with several voices shows each variant; the `.index` is optional because it can be hundreds of MB), paste a repo/zip link, or drop your own `.pth` + `.index`. A setup step picks the base voice and pitch shift (with presets) and previews the result.
  - RVC needs PyTorch, so it lives in an **optional add-on** installed with one click: an app-managed `uv` environment with Python 3.11, CPU-only torch and `infer-rvc-python` (~2 GB on disk, in `~/.local/share/companion/voice-runtime`). A long-lived worker keeps the model loaded; it is warmed up when a character voice is selected and unloaded after 10 idle minutes (it holds ~1.5–2 GB RAM while loaded).
  - Speed on a 4-core laptop CPU: roughly real time (RTF ≈ 0.8). Replies are synthesized **sentence by sentence while the previous sentence plays**, so the first words come after ~1.5–2 s.
- **Import anything**: drag & drop or pick files — Piper `.onnx` + `.onnx.json`, RVC `.pth` [+ `.index`], or a `.zip` with either (as distributed on weights.gg / voice-models.com) — or paste a direct link.
- **Playback** happens natively in Rust (`rodio`: ALSA/PipeWire, WASAPI, CoreAudio) — no external player and no dependency on WebKitGTK's GStreamer plugins. The mascot's *talking* animation lasts exactly as long as the audio; `Esc` or the speaker toggle stops it. The audio device is released after 30 s of silence.
- **Fallbacks**: the offline OS voice (`espeak-ng`/`spd-say`, `say`, SAPI) and the WebView's Web Speech voice are used when the library can't produce audio.
- **Dictation (STT)**: a `SpeechRecognizer` wrapper around the WebView's `SpeechRecognition` API, exposed as a mic button that fills the chat input. Availability is platform-dependent (Chromium-based WebViews such as Windows WebView2 support it; WebKitGTK on Linux generally does not). Native offline recognition (whisper.cpp / sherpa-onnx + wake-word) is the planned next step.

> **Quick start:** Dashboard → **Голоса** → **Установить Piper** (engine + Russian voice «Ирина», ~85 MB).
> For a character: **Персонажи** → **Установить** the add-on → search e.g. `Hatsune Miku` → install a variant →
> pick the base voice and pitch → **Сохранить и выбрать**.
>
> Character voice models are made by third parties — respect their licenses, and only clone real people's voices
> with their consent. Set `COMPANION_VOICE_DEBUG=1` to log RVC conversion times.

---

## System Architecture

```mermaid
flowchart TD
    subgraph Frontend["Frontend (React 19 + TypeScript + Vite + Tailwind)"]
        MW["MascotWindow (Overlay Mascot)"]
        DW["DashboardWindow (Settings & Control)"]
        OW["OverlayWindow (Screen Annotation Overlay)"]
        UB["UnifiedBrain (Provider Router)"]
        GB["GeminiBrain (@google/genai)"]
        DSB["DeepSeekBrain (OpenAI-compatible SSE)"]
        SM["AvatarStateMachine + MascotSpriteRenderer"]

        MW --> SM
        MW --> UB
        OW -->|Tauri events: draw-on-screen / clear-screen-annotations| MW
        DW -->|Tauri events: ai-settings-changed / permission-mode-changed| UB
        UB --> GB
        UB --> DSB
    end

    subgraph RustCore["Backend Core (Tauri v2 + Rust)"]
        IPC["Tauri IPC Commands (lib.rs / ipc)"]
        HANDS["OsController (Hands: Linux / Windows / macOS)"]
        VIS["Vision Module (xcap + image)"]
        IDX["AppIndexer (XDG / .lnk / .app)"]
        MEM["MemoryStore (rusqlite / SQLite)"]
        HUSK["Husk Listener (Unix socket / named pipe)"]

        UB -->|invoke: launch_app / execute_shell / capture_screen / save_memory| IPC
        MW -->|invoke: capture_screen_snapshot / draw_on_screen| IPC
        IPC --> HANDS
        IPC --> VIS
        IPC --> MEM
        IPC --> HUSK
        HANDS --> IDX
    end

    subgraph OS["Operating System"]
        TERM["Terminal Emulator (kitty, alacritty, wt, Terminal.app...)"]
        APPS["Target Apps (browser, editors, games...)"]
        DB[("companion_memory.db")]
        SOCK["/tmp/mascot-husk.sock or \\.\pipe\mascot-husk"]

        HANDS -->|spawn detached process| TERM
        HANDS -->|gtk-launch / start / open| APPS
        MEM --> DB
        HUSK --> SOCK
    end
```

### Data flow

1. The user types into the mascot chat bar (or speaks a command).
2. `UnifiedBrain` routes to the active provider; the prompt is redacted, memory context is fetched from SQLite, and tool declarations are attached according to the permission mode.
3. The provider streams the response (and thinking tokens) back; `MascotWindow` drives the sprite state machine and speech bubble.
4. If the model requests a tool call, `MascotWindow` executes it through Tauri IPC into the Rust `OsController`, `Vision`, or `MemoryStore`, then feeds the result back for the next ReAct iteration.
5. `draw_on_screen` emits an event to the overlay window, which renders and auto-fades the annotation.

---

## Application Windows

The three webviews are configured in `src-tauri/tauri.conf.json`:

- **`mascot`** — `transparent`, `decorations: false`, `alwaysOnTop: true`, `skipTaskbar: true`, resizable (380×520 default, 260×360 min, 800×1000 max).
- **`dashboard`** — a normal decorated window (1000×720), `visible: false` on startup; closing it hides instead of destroying it.
- **`overlay`** — `transparent`, `decorations: false`, `alwaysOnTop: true`, `skipTaskbar: true`, `focusable: false`, `visible: false`; shown fullscreen on demand.

The entry router `src/App.tsx` selects the component from the `?window=` query parameter.

---

## Repository Structure

```
companion/
├── public/                     # Static assets (tauri.svg, vite.svg)
├── skills/
│   └── system/run-workflow/
│       └── SKILL.md            # Bundled run-workflow skill
├── src/                        # Frontend (React 19 + TypeScript)
│   ├── brain/                  # AI brain & providers
│   │   ├── index.ts            # UnifiedBrain facade & dynamic provider router
│   │   ├── provider.ts         # BrainProvider interface & command contracts
│   │   ├── gemini.ts           # Google Gemini SDK integration
│   │   ├── deepseek.ts         # DeepSeek API integration (SSE, CoT, tools, vision)
│   │   ├── tools.ts            # Gemini + OpenAI tool declarations & filtering
│   │   ├── settings.ts         # Shared advanced generation settings (temperature, tokens)
│   │   └── sanitizer.ts        # Pre-flight secret/privacy redaction
│   ├── dashboard/
│   │   └── DashboardWindow.tsx # Settings, avatars, memory explorer, Husk logs
│   ├── engine/
│   │   ├── AvatarStateMachine.ts   # FSM + speech/perch/glitch/error transitions
│   │   ├── AvatarManager.ts        # Avatar storage (IndexedDB + localStorage)
│   │   ├── MascotSpriteRenderer.tsx# Sprite/GIF renderer
│   │   └── MascotCanvas2D.tsx      # Legacy canvas renderer (unused)
│   ├── mascot/
│   │   └── MascotWindow.tsx    # Transparent overlay mascot window
│   ├── overlay/
│   │   └── OverlayWindow.tsx   # Fullscreen click-through annotation overlay
│   ├── types/
│   │   ├── commands.ts         # CompanionCommand union & command contracts
│   │   ├── annotations.ts      # Annotation shapes & normalization
│   │   └── avatar.ts           # AvatarManifest schema
│   ├── voice/                  # Speech subsystem
│   │   ├── settings.ts         # Voice settings (localStorage)
│   │   ├── tts.ts              # Voice library / system / Web Speech providers
│   │   ├── registry.ts         # Voice library API (Piper, RVC, Hugging Face, downloads)
│   │   ├── player.ts           # Native playback bridge (voice_play / voice_stop)
│   │   ├── stt.ts              # SpeechRecognition dictation wrapper
│   │   ├── engine.ts           # VoiceEngine (chunking, fallback, state)
│   │   ├── piper-catalog.json  # Embedded Piper voice catalog (188 voices)
│   │   └── index.ts            # Public exports
│   ├── App.tsx                 # Multi-window entry router
│   ├── App.css
│   ├── main.tsx                # React entrypoint
│   └── vite-env.d.ts
├── src-tauri/                  # Backend (Tauri v2 + Rust)
│   ├── capabilities/
│   │   └── default.json        # Window/permission capabilities
│   ├── icons/                  # Application icons
│   ├── src/
│   │   ├── brain/mod.rs        # MemoryStore (SQLite) + installed-app index
│   │   ├── hands/
│   │   │   ├── mod.rs          # OsController trait + Linux/Windows/macOS impls
│   │   │   ├── indexer.rs      # AppIndexer (XDG/.lnk/.app scanning)
│   │   │   ├── system_info.rs  # SystemProfile fingerprint
│   │   │   └── vision.rs       # Screen capture (xcap + image)
│   │   ├── husk/mod.rs         # Husk IPC listener (socket/pipe)
│   │   ├── ipc/mod.rs          # Tauri command handlers & AppState
│   │   ├── voice/              # Voice: Piper, RVC worker, library, downloads, native audio
│   │   │   ├── mod.rs          #   OS TTS fallback (espeak/say/SAPI), Piper setup
│   │   │   ├── registry.rs     #   Voice library, import, Hugging Face search/install
│   │   │   ├── piper.rs        #   Piper synthesis + model metadata
│   │   │   ├── rvc.rs          #   Character-voice runtime (uv + torch CPU) and worker
│   │   │   ├── rvc_worker.py   #   RVC inference worker (JSON lines)
│   │   │   ├── audio.rs        #   Native playback (rodio)
│   │   │   └── download.rs     #   Downloads with progress/cancel
│   │   ├── lib.rs              # Bootstrap, tray, shortcuts, overlay, Hyprland rules
│   │   └── main.rs             # Binary entry point
│   ├── build.rs
│   ├── Cargo.toml              # Rust dependencies
│   └── tauri.conf.json         # Multi-window & bundle configuration
├── .github/workflows/ci.yml    # Cross-platform CI & release build
├── package.json
├── vite.config.ts
├── tsconfig.json
└── README.md
```

---

## Prerequisites & System Dependencies

- **Operating system**: Linux (primary, tested on Arch/Ubuntu/Fedora; Wayland & X11), Windows, and macOS are all supported and built in CI.
- **Node.js**: `>= 18.0.0` (CI uses 20).
- **npm**: `>= 9.0.0`.
- **Rust**: a current stable toolchain with `edition = "2024"` support (Rust 1.85+).

### Linux system libraries

The authoritative list comes from `.github/workflows/ci.yml` (Ubuntu 24.04):

```bash
sudo apt-get update && sudo apt-get install -y \
  libwebkit2gtk-4.1-dev \
  build-essential \
  curl \
  wget \
  file \
  libxdo-dev \
  libssl-dev \
  libayatana-appindicator3-dev \
  librsvg2-dev \
  libpipewire-0.3-dev \
  libspa-0.2-dev \
  libclang-dev \
  libxcb1-dev \
  libxrandr-dev \
  libdbus-1-dev \
  libwayland-dev \
  libegl-dev \
  libgbm-dev \
  libdrm-dev
```

`libpipewire-0.3-dev` / `libspa-0.2-dev` are required by the `xcap` screen-capture crate; `libxdo-dev` is used for X11 active-window geometry.

#### Arch Linux

```bash
sudo pacman -S --needed \
  webkit2gtk-4.1 \
  base-devel \
  curl \
  wget \
  file \
  openssl
```

---

## Getting Started

### 1. Install Node dependencies

```bash
npm install
```

### 2. Run in development mode

```bash
npm run tauri dev
```

This starts the Vite dev server on `http://localhost:1420` and compiles the Rust core. The transparent mascot appears on your desktop; open the dashboard via the tray icon, the mascot's action rail, or `Ctrl+Shift+S`.

### 3. Build for production

```bash
npm run tauri build
```

Bundles (`.deb`, `.AppImage`, `.msi`, `.exe`, `.dmg`, `.app`) are produced in `src-tauri/target/release/bundle/`.

---

## AI Provider Configuration

### Option A: Dashboard (recommended)

1. Open the dashboard (tray icon → **Настройки**, the gear icon in the mascot rail, or `Ctrl+Shift+S`).
2. Choose the provider: **Google Gemini** or **DeepSeek**.
3. Enter the API key:
   - [Google AI Studio](https://aistudio.google.com/app/apikey) for Gemini.
   - [DeepSeek Platform](https://platform.deepseek.com/api_keys) for DeepSeek.
4. Pick a model (and, for Gemini, a thinking budget; for DeepSeek, optionally a Base URL for a reverse proxy/gateway).
5. Click **PING AI SERVER** to measure latency, then **SAVE & APPLY CHANGES** — settings apply immediately without restarting.

API keys are stored in the **OS credential store**: Secret Service (gnome-keyring / KWallet) on Linux, Keychain on macOS, Credential Manager on Windows. They are stored under the service name `com.opensource.companion`. Keys saved by older versions in `localStorage` are moved there automatically on first use. If no credential store is available (e.g. a bare window manager without a keyring daemon), keys fall back to `localStorage` and the Dashboard says so when you save.

### Option B: Environment variables (development only)

In `npm run dev` / `npm run tauri dev`, a key from `.env` is used when none is saved in the Dashboard. Release builds ignore `.env`, so keys are never compiled into the bundle:

```env
# Google Gemini API Key (fallback)
VITE_GEMINI_API_KEY=

# DeepSeek API Key (fallback)
VITE_DEEPSEEK_API_KEY=
```

`.env` is git-ignored.

---

## Permission Modes

| Mode | Behavior |
| --- | --- |
| `safe` | Harmless tools (`launch_app` **without arguments**, `open_url`, `save_memory`, `window_perch`, `set_timer`, `capture_screen`, `draw_on_screen`, `hide_companion`) run automatically. `execute_shell` is removed from the tool declarations. Shell execution, terminal commands and launching programs with arguments are blocked in both the frontend and Rust (`check_launch_policy`). |
| `ask` (default) | Harmless tools run automatically. `execute_shell`, terminal commands and `launch_app` with arguments show an `Allow` / `Deny` prompt. The prompt displays the **exact command**; the model's explanation is shown separately. |
| `full` | Everything — including shell commands — runs autonomously without confirmation. The dashboard flags this mode as high-risk. |

The mode is stored in `localStorage` (`companion_permission_mode`), synced to the Rust backend via `set_permission_mode`, and broadcast to all windows via the `permission-mode-changed` event.

---

## Screen Annotations Reference

The `draw_on_screen` tool accepts a `shapes` array with normalized `0–1000` coordinates, where `(0,0)` is the top-left corner and `(1000,1000)` is the bottom-right. Sizes use the same horizontal scale as `x`, so circles render round regardless of aspect ratio.

| Primitive | Key fields |
| --- | --- |
| `circle` | `x`, `y` (center), `radius` |
| `rect` | `x`, `y` (top-left), `width`, `height` |
| `square` / `box` | `x`, `y` (center), `size` (single side) |
| `arrow` | `startX`, `startY`, `endX`, `endY` |
| `freehand` | `points: [{ x, y }, ...]` |

All shapes accept optional `color` (presets: `#EBA821` amber, `#D94848` crimson, `#2E9E6B` emerald, `#00D2FF` cyan) and `label`. A batch fades out after `durationSeconds` (default 6).

Inputs from the LLM are normalized defensively (`normalizeDrawOnScreenPayload`): synonym types (`square`/`box` → square, `pointer`/`line` → arrow, `path`/`doodle` → freehand), flat single-shape arguments, double-wrapped payloads, and JSON-stringified shapes are all handled.

---

## Husk Mode IPC Protocol

External processes write newline-delimited JSON to the socket/pipe. Each line is parsed as:

```json
{
  "state": "busy | error | needs_approval | done | idle",
  "action": "building",
  "message": "Running cargo test...",
  "source": "cargo",
  "timestamp": 1700000000
}
```

The mascot maps `busy` → working, `error` → error, `needs_approval` → approval, and `done`/`idle` → idle. A raw non-JSON line is treated as a fallback and classified by simple keyword matching (`fail`/`error`, `confirm`/`approve`, `done`/`pass`).

Example (Linux):

```bash
echo '{"state":"busy","action":"building","message":"Compiling...","source":"cargo","timestamp":1700000000}' \
  | socat - UNIX-CONNECT:/tmp/mascot-husk.sock
```

---

## Hotkeys & System Tray

Default global shortcuts (editable in the dashboard):

| Action | Default shortcut |
| --- | --- |
| Toggle mascot | `Ctrl+Shift+H` |
| Open dashboard | `Ctrl+Shift+S` |
| Toggle history | `Ctrl+Shift+L` |
| Quit | `Ctrl+Shift+Q` |

The system tray provides **Показать / Скрыть компаньона**, **Настройки**, and **Выход**; a left-click on the tray icon toggles the mascot.

---

## Long-Term Memory Schema

SQLite database `companion_memory.db` (app data directory), created by `MemoryStore::new`:

| Table | Purpose |
| --- | --- |
| `memories` | Single store for all memories (`key` unique, `category`, `content`, `tags` JSON, `updated_at`). |
| `installed_apps` | XDG/`.lnk`/`.app` index (`id`, `display_name`, `exec_cmd`, `keywords`, `icon`, `desktop_file_path`). |

Categories in use: `preference`, `profile`, `fact`, `project`, `summary` (compaction output), and the internal `system` (index timestamp, hidden from the Dashboard). The old `user_profile` / `facts` / `project_notes` tables only held copies of `memories` and are dropped on startup.

---

## Configuration Storage

Runtime settings live in `localStorage` (the Rust core stores only the memory database and app index):

| Key | Meaning |
| --- | --- |
| `ai_provider` | `gemini` \| `deepseek` |
| `gemini_api_key` / `deepseek_api_key` | Only a fallback when no OS credential store exists; normally keys live in the OS store (see [AI Provider Configuration](#ai-provider-configuration)) |
| `gemini_model_name` / `deepseek_model_name` | Selected model |
| `gemini_thinking_budget` | Gemini CoT thinking budget |
| `deepseek_base_url` | DeepSeek API base URL |
| `companion_user_name` | How the companion addresses the user (empty = OS account name) |
| `companion_persona` | Custom character/persona (unset = built-in default, empty = memory-driven) |
| `companion_permission_mode` | `safe` \| `ask` \| `full` |
| `companion_shortcuts` | JSON map of global shortcuts |
| `companion_mascot_scale` | Mascot scale (0.5–3.0) |
| `companion_temperature` / `companion_max_output_tokens` | Advanced generation settings |
| `companion_voice_enabled` | Master voice switch (`true`/`false`) |
| `companion_voice_autospeak` | Speak replies automatically |
| `companion_voice_provider` | `piper` \| `web-speech` \| `system` |
| `companion_voice_uri` | Selected voice id (`piper-…` / `rvc-…` from the voice library, or a Web Speech voice URI) |
| `companion_voice_rate` / `companion_voice_pitch` / `companion_voice_volume` | Speech rate, pitch, volume |
| `companion_chat_history` | Recent chat turns (sliding window) |
| `installed_avatars` / `active_avatar_id` | Avatar metadata cache (full assets in IndexedDB) |

---

## Testing & Verification

Run the frontend unit tests (redaction, approval rules, tool mapping, history and compaction, system prompt):

```bash
npm test
```

Type-check and build the frontend:

```bash
npm run build
```

Run the Rust core unit tests (memory store, OS controllers, permission modes, indexer, system profile, shortcut parsing):

```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

---

## CI / CD

`.github/workflows/ci.yml` builds on push/PR to `main`, tags `v*`, and manual dispatch, across a matrix of `ubuntu-24.04` (x86_64), `windows-latest` (x86_64), and `macos-latest` (aarch64). It installs Linux system dependencies, builds the frontend, runs Rust tests (non-fatal), builds the Tauri bundle via `tauri-action`, and uploads artifacts and a draft release.

---

## License

Companion is distributed under the **GNU General Public License v3.0 (GPL-3.0)**. See [LICENSE](LICENSE) for details.
