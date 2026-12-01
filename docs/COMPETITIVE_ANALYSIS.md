# Competitive Analysis — Companion vs Capri & Astra

> Рабочий документ для ориентира при развитии **Companion**. Сравнение функционала, архитектурных подходов и продуктовых решений с двумя референсными проектами:
> - [Capri](https://github.com/lachydotmcg/capri-desktop) — фан-проект «оживления» аниме-персонажа, Windows-first.
> - [Astra](https://astra.minice.ai/) — коммерческий Windows-десктопный AI-ассистент с экосистемой плагинов.
>
> Дата составления: 28 ноября 2026. Источники — официальные README и сайты проектов (внешние, рекламные по своей природе данные).

---

## 1. Резюме

| | **Companion (наш)** | **Capri** | **Astra** |
|---|---|---|---|
| Позиционирование | Автономный AI-маскот + агент, Linux-first | Живой аниме-персонаж с голосом, звонками и играми, Windows-first | Расширяемый AI-ассистент с экосистемой плагинов, Windows |
| Бизнес-модель | Open source (GPL-3.0) | Fan-work, PolyForm Noncommercial 1.0.0 | Проприетарная, одноразовая Full-лицензия + подписка на облако |
| Главный упор | Агентность: brain facade, tool calling, vision, память | Персонаж: голос, звонки, эмоции, моды | Экосистема: плагины, MCP, маркетплейс, конструктор команд |

---

## 2. Референсные проекты

### 2.1 Capri — [lachydotmcg/capri-desktop](https://github.com/lachydotmcg/capri-desktop)

Фан-проект, возвращающий к жизни персонажа Capri. **Windows-first** (C#/.NET), с 0.8.3 появился Mac/Linux preview (Avalonia). Вокруг выстроена экосистема: сайт [capriai.app](https://capriai.app/), Discord, [каталог модов capri-mods](https://github.com/lachydotmcg/capri-mods), [Capri VR для Meta Quest](https://github.com/lachydotmcg/capri-desktop#capri-vr), AUR-пакет [capri-desktop](https://aur.archlinux.org/packages/capri-desktop). Архитектура описана на [gitdiagram.com/lachydotmcg/capri-desktop](https://gitdiagram.com/lachydotmcg/capri-desktop).

**Ключевые особенности (из README):**

- **Голос — ядро продукта**
  - Локальный бесплатный TTS: Kokoro-82M (дефолт) + HD-вариант Qwen3-TTS 1.7B.
  - Офлайн-распознавание речи: sherpa-onnx + NVIDIA Parakeet TDT 0.6B (25 европейских языков) / SenseVoice (ZH/JA/KO).
  - Wake-word «Hey Capri», настройка pitch/speed/robot/glitch.
  - Облачные голоса: Fish Audio, ElevenLabs, OpenAI; кастомные Piper/Kokoro/Fish Speech/Qwen3-TTS серверы.
- **Звонки** (Windows, beta): сама кликает «Join» в Discord/Zoom/Teams/WhatsApp/Telegram/Slack/Signal/Skype/TeamSpeak/Mumble/Steam/браузерные звонки, различает «кто что сказал», «её голос в твой микрофон», подтверждение действий друзей через SECURITY-переключатель.
- **Computer-use**: собственный курсор, клики/набор/скролл, многошаговые задачи, «Esc чтобы остановить», потоковые задачи, «свой курсор» по умолчанию.
- **Игры**: комментирует игровой процесс, «сама играет» (учится), клипы («clip that»), live-реакции поверх full-screen игр, «watch along».
- **Моды**: три типа — `.capri-mod` (настройки), `.capri-skin` (скины, стекаются слоями), `.capri-code` (код с системой разрешений и проверкой на malware). Каталог с превью/рейтингами/установкой в один клик.
- **Code/Husk Mode**: становится «телом» Claude Code / Codex / OpenCode — отыгрывает их работу на десктопе, сообщает про approval, создаёт клонов при subagent.
- **Capri Remote**: чат/звонки/просмотр экрана с телефона через браузер.
- **Память**: заметки `me.md`, память о чатах и увиденном на экране, чек-ины, редактирование заметок в Mainframe.
- **Провайдеры мозга**: бесплатный NVIDIA-ключ, Gemini, OpenRouter, OpenAI, Claude, DeepSeek, любой OpenAI-совместимый, локальный Ollama (`ollama pull gemma4:e4b`), три уровня интеллекта.
- **Приватность**: без телеметрии (opt-in), SHA256SUMS, SECURITY.md, чистит ключи/токены/пароли перед отправкой в облачный мозг.

### 2.2 Astra — [astra.minice.ai](https://astra.minice.ai/)

Коммерческий продукт от Minice. Windows-десктопный AI-ассистент с акцентом на расширяемость и экосистему. Страницы: [Features](https://astra.minice.ai/features), [Pricing](https://astra.minice.ai/pricing), [Workshop](https://astra.minice.ai/workshop).

**Ключевые особенности:**

- **Bring your own brain**: OpenAI / Claude / Gemini / Grok / OpenRouter (облако) + LM Studio / Ollama (локально) + Custom endpoint + собственная подписка Astra.
- **MCP-серверы** (без кода) и **плагины** (открытая система расширений: Doom внутри Astra, Companion Cat, Chess, Bad Apple, Telegram-бот, coding-agents «coming soon»).
- **Marketplace** готовых команд/автоматизаций от сообщества: focus mode, clipboard translator, PC shutdown timer, join meeting, open work setup, play YouTube by voice, force-close frozen app, pomodoro, rewrite selected text, fill repeated form rows, hydration reminder и т.д.
- **Визуальный Command Editor** — сборка workflows из блоков/узлов (триггеры → действия → условия вроде `process.running`), запуск по фразе, хоткею или из чата.
- **Голос + текст + хоткеи**; кастомизация внешности/голоса/имени/роли; 3D-модели и анимации.
- **Remote**: Telegram-бот сейчас, Astra Connect приложение «скоро».
- **PIM-набор**: заметки, календарь, напоминания, задачи, погода, курсы валют, музыкальный плеер.
- **Бизнес-модель**: локально-первым; одноразовая Full-лицензия на все локальные функции, подписка только за облачный AI и премиум-голоса.

---

## 3. Снимок текущего состояния Companion

Наш проект (Tauri v2 + Rust + React 19, Linux-first):

- **Окна**: `mascot` (прозрачный overlay), `dashboard` (настройки/память/логи), `overlay` (полноэкранные аннотации).
- **Мозг**: `UnifiedBrain` (фасад) → Gemini (`@google/genai`) + DeepSeek (OpenAI-совместимый SSE). Модели Gemini 3.5/3.8/3.1-flash-lite + thinking budget; DeepSeek V3/R1 + Base URL.
- **Vision**: Rust `xcap` + `image` — захват активного монитора, даунскейл до 1080p, JPEG q70, Base64; авто-детект визуальных запросов + ручной тумблер.
- **Tool calling**: 10 инструментов (open_url, launch_app, window_perch, capture_screen, set_timer, execute_shell, save_memory, hide_companion, draw_on_screen, clear_screen_annotations) + ReAct-цикл до 5 итераций.
- **Экранные аннотации**: SAO-HUD (circle/rect/arrow/freehand + label), нормализованные координаты 0–1000.
- **OS-контроллер**: трейт `OsController` (Linux/Windows/macOS), `AppIndexer` (XDG/.lnk/.app), терминал, URL-диспетчер.
- **Память**: SQLite (`rusqlite`) — memories/installed_apps; поиск по ключевым словам (Unicode, лёгкий стемминг) и инъекция в системный промпт как данных о пользователе.
- **Security**: режимы safe/ask/full, редиакция секретов (`sanitizer.ts`).
- **Husk IPC**: Unix-сокет `/tmp/mascot-husk.sock` / Windows pipe `\\.\pipe\mascot-husk`.
- **Хоткеи**: Ctrl+Shift+H/S/L/Q; системный трей.

---

## 4. Матрица сравнения

| Возможность | **Companion** | **Capri** | **Astra** |
|---|---|---|---|
| Платформа | Linux-first, Windows/macOS (заглушки) | Windows-first, Mac/Linux preview | Windows |
| Стек | Tauri v2 + Rust + React 19 | C#/.NET + Avalonia | нативный десктоп (не раскрыт) |
| AI-провайдеры | Gemini + DeepSeek | NVIDIA/Gemini/OpenRouter/OpenAI/Claude/DeepSeek/OpenAI-совместимый/Ollama | OpenAI/Claude/Gemini/Grok/OpenRouter/LM Studio/Ollama/custom |
| Локальная модель | ❌ | ✅ Ollama | ✅ Ollama, LM Studio |
| Vision (скрин + анализ) | ✅ xcap, кроссплатформенно | ✅ Windows; DeepSeek-vision в roadmap | частично (через AI tools) |
| Computer-use (клик/набор/скролл) | ❌ (был, откатили) | ✅ свой курсор, multi-step | ✅ actions/conditions |
| Tool calling | ✅ 10 инструментов | ✅ | ✅ |
| Голос TTS | ✅ Piper + голоса персонажей (RVC), локально | ✅ локальный + облачный | ✅ премиум-голоса |
| Голос STT / wake-word | ❌ | ✅ офлайн, «Hey Capri» | ✅ |
| Звонки (Discord и др.) | ❌ | ✅ (уникальная фишка) | ❌ |
| Игры (комментарии/игра) | ❌ | ✅ | ❌ |
| Экранные аннотации | ✅ SAO HUD | ✅ «draw me a cat / circle start» | частично |
| Долговременная память | ✅ SQLite + retrieval | ✅ notes/memories | ✅ заметки/календарь |
| Mods / плагины | ❌ (1 встроенный skill) | ✅ 3 типа модов + каталог | ✅ плагины |
| MCP | ❌ | ❌ | ✅ |
| Marketplace / комьюнити | ❌ | ✅ каталог модов | ✅ |
| Визуальный конструктор команд | ❌ | ❌ | ✅ Command Editor |
| Remote / мобильный | ❌ | ✅ Capri Remote | ✅ Telegram-бот / Connect |
| VR | ❌ | ✅ Capri Room (Quest) | ❌ |
| PIM (календарь/задачи/погода/плеер) | ❌ | частично (напоминания, мини-плеер) | ✅ полный набор |
| Модель разрешений | ✅ safe/ask/full | ✅ Lockdown/Guarded/Trusted/Blackwall + тумблеры | ✅ условия в конструкторе |
| Приватность / редиакция | ✅ sanitizer.ts | ✅ чистит ключи перед облаком | н/д |
| Лицензия | GPL-3.0 | PolyForm Noncommercial | проприетарная |
| Телеметрия | нет | нет (opt-in) | н/д |
| «Живость» персонажа | 8 состояний FSM, 2 аватара | богатая анимация, моды, 3D | 3D-модели, кастом персонажа |

---

## 5. Чего не хватает Companion (gap analysis)

По убыванию приоритета:

1. **Голос отсутствует полностью** — ни TTS, ни STT, ни wake-word. У обоих конкурентов это ядро.
2. **Нет computer-use** — был написан, откатили как нестабильный. Capri и Astra умеют кликать/печатать/скроллить.
3. **Нет экосистемы расширений** — ни плагинов, ни модов, ни MCP, ни маркетплейса.
4. **Нет визуального конструктора workflow** (как Astra Command Editor).
5. **Нет remote/мобильного доступа** (Capri Remote, Astra Telegram-бот).
6. **Только 2 провайдера, нет локальных моделей** — `deepseek.ts` уже OpenAI-совместимый, легко обобщить.
7. **Windows/macOS — заглушки**: контроллеры возвращают фейковую геометрию; реально работает Linux.
8. **Нет PIM-слоя** — напоминания только таймером (секунды), нет дат/календаря/заметок/погоды/плеера.
9. **Меньше «жизни» персонажа** — 2 аватара и 8 состояний против анимаций/модов/3D у конкурентов.

---

## 6. Плюсы и минусы нашего подхода

### Плюсы

- **Лёгкий современный стек** — Tauri v2 + Rust: маленький бинарь, низкий расход памяти (Capri для локального мозга просит 8 ГБ RAM).
- **Кроссплатформенность заложена с нуля** — трейт `OsController` + фабрика по ОС; CI собирает Windows/macOS. У Capri Mac/Linux — только preview с 0.8.3.
- **Кроссплатформенное зрение** через `xcap` (у Capri vision на Windows; DeepSeek-vision в roadmap).
- **Чистая архитектура**: `UnifiedBrain` / `OsController` / `MemoryStore` — легко добавлять провайдеров и платформы.
- **Простая модель разрешений** safe/ask/full — прозрачнее гранулярных тумблеров Capri.
- **Проактивная редиакция секретов** (`sanitizer.ts`).
- **SQLite-память с поиском по ключевым словам** (Unicode, стемминг, ранжирование) и скользящей выжимкой диалога. Это не семантический поиск: эмбеддингов нет, синонимы не находятся.
- **Открытый код GPL** — в отличие от проприетарной Astra и некоммерческой Capri.

### Минусы

- **Нет голоса и computer-use** — два главных продуктовых барьера.
- **Нет расширяемости** — «закрытый» монолит против плагинной Astra и модной Capri.
- **Узкий набор провайдеров** и отсутствие локальных моделей.
- **Linux-first при Windows-ориентированной аудитории** desktop-компаньонов.
- **Мало «персональности»** — меньше анимаций/эмоций/кастомизации.
- **Нет комьюнити/контента** (маркетплейс, каталог, рейтинги) — нет сетевого эффекта.

---

## 7. Приоритетный план развития

1. **P0 — голос**: локальный TTS (Piper/Kokoro) + STT (whisper.cpp или sherpa-onnx + wake-word). Закрывает главный разрыв без облака.
2. **P0/P1 — вернуть computer-use** (mouse/keyboard) с гейтингом через `safe/ask/full` и kill-switch (Esc).
3. **P1 — обобщить провайдеры**: сделать из `deepseek.ts` универсальный OpenAI-совместимый провайдер + добавить Ollama (локально).
4. **P1 — MCP-клиент или плагинная система** (Tauri + Rust), а не форк-подход.
5. **P2 — визуальный конструктор команд** (node/block редактор поверх наших инструментов).
6. **P2 — remote-доступ** (Telegram-бот или web-интерфейс поверх Rust-ядра).
7. **P3 — PIM-слой** (напоминания по датам, заметки, календарь) и **богаче аватары** (моды/анимации).

**Сохранять как фундамент:** лёгкий Tauri-стек, абстракция ОС (`OsController`), permission-модель, SQLite-память, редиакция секретов.

### Статус на текущий момент

| Пункт P0 «голос» | Статус |
| --- | --- |
| TTS: локальный нейронный **Piper** (естественный русский, офлайн, как у Capri) | ✅ реализовано |
| TTS: **каталог голосов** (188 голосов / 57 языков, поиск, сэмплы до скачивания, прогресс/отмена, выбор диктора) | ✅ реализовано |
| TTS: **библиотека голосов** — вкладка «Голоса», импорт файлов (drag&drop, диалог, ссылка, zip) | ✅ реализовано |
| TTS: **голоса персонажей** (Piper + RVC, поиск моделей на Hugging Face, опциональный рантайм на CPU) | ✅ реализовано |
| Озвучка по предложениям (конвейер), нативное воспроизведение, анимация синхронна со звуком | ✅ реализовано |
| TTS: системный офлайн (espeak-ng / spd-say / `say` / SAPI) — фолбэк | ✅ реализовано |
| TTS: Web Speech | ✅ реализовано |
| Настройки голоса в Dashboard (движок, голос, rate/pitch/volume, тест, автоустановка Piper) | ✅ реализовано |
| Интеграция в маскота (озвучка ответов, mute в чат-баре, Esc — стоп) | ✅ реализовано |
| STT: Web Speech (Windows/macOS WebView) | ✅ каркас + кнопка микрофона |
| STT: локальный офлайн (whisper.cpp / sherpa-onnx + wake-word) для Linux | ⏳ следующий шаг |

---

## 8. Источники

- [Capri — GitHub README](https://github.com/lachydotmcg/capri-desktop)
- [Capri — сайт](https://capriai.app/)
- [Capri — каталог модов](https://github.com/lachydotmcg/capri-mods)
- [Capri — AUR-пакет](https://aur.archlinux.org/packages/capri-desktop)
- [Capri — архитектура (gitdiagram)](https://gitdiagram.com/lachydotmcg/capri-desktop)
- [Astra — главная](https://astra.minice.ai/)
- [Astra — Features](https://astra.minice.ai/features)
- [Astra — Pricing](https://astra.minice.ai/pricing)
- [Astra — Workshop](https://astra.minice.ai/workshop)
