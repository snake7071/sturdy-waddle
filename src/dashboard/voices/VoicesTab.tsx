/**
 * GNU General Public License v3.0
 * Dashboard tab "Голоса": the voice library (installed voices, Piper catalog,
 * character voices, import) and speech settings.
 */

import React, { useCallback, useEffect, useState } from "react";
import { emit } from "@tauri-apps/api/event";
import {
  getVoiceSettings,
  saveVoiceSettings,
  getVoiceEngine,
  listWebSpeechVoices,
  voiceApi,
  newJobId,
  errorText,
  DEFAULT_VOICE_ID,
  type VoiceSettings,
  type VoiceInfo,
  type RuntimeStatus,
  type ImportOutcome,
  type TTSVoice,
} from "../../voice";
import { Btn, Badge, JobProgress, Notice, SectionTitle, useDownloads } from "./ui";
import { MyVoices } from "./MyVoices";
import { PiperCatalog } from "./PiperCatalog";
import { CharacterVoices } from "./CharacterVoices";
import { AddVoice } from "./AddVoice";
import { VoiceEditor } from "./VoiceEditor";

type SubTab = "mine" | "catalog" | "characters" | "add";

export const VoicesTab: React.FC = () => {
  const [settings, setSettings] = useState<VoiceSettings>(() => getVoiceSettings());
  const [voices, setVoices] = useState<VoiceInfo[]>([]);
  const [piperReady, setPiperReady] = useState<boolean | null>(null);
  const [runtime, setRuntime] = useState<RuntimeStatus | null>(null);
  const [webVoices, setWebVoices] = useState<TTSVoice[]>([]);
  const [tab, setTab] = useState<SubTab>("mine");
  const [editing, setEditing] = useState<{ voice: VoiceInfo; setup: boolean } | null>(null);
  const [setupJob, setSetupJob] = useState<string | null>(null);
  const [status, setStatus] = useState<{ tone: "info" | "ok" | "error" | "warn"; text: string } | null>(null);
  const { jobs, cancel } = useDownloads();

  const refresh = useCallback(async () => {
    const [list, ready, rt] = await Promise.all([
      voiceApi.list().catch(() => [] as VoiceInfo[]),
      voiceApi.piperAvailable().catch(() => false),
      voiceApi.runtimeStatus().catch(() => null),
    ]);
    setVoices(list);
    setPiperReady(ready);
    setRuntime(rt);
    if (list.length === 0) setTab((t) => (t === "mine" ? "catalog" : t));
    return list;
  }, []);

  useEffect(() => {
    void refresh();
    listWebSpeechVoices()
      .then(setWebVoices)
      .catch(() => setWebVoices([]));
  }, [refresh]);

  const changeSettings = (patch: Partial<VoiceSettings>) => {
    const next = saveVoiceSettings(patch);
    setSettings(next);
    emit("voice-settings-changed", next).catch(() => {});
    window.dispatchEvent(new CustomEvent("voice-settings-changed", { detail: next }));
  };

  const selectVoice = (id: string) => {
    changeSettings({ provider: "piper", voiceURI: id });
    const v = voices.find((x) => x.id === id);
    setStatus({ tone: "ok", text: `Выбран голос «${v?.name ?? id}».` });
  };

  const activeId = settings.provider === "piper" ? settings.voiceURI ?? DEFAULT_VOICE_ID : null;
  const activeVoice = voices.find((v) => v.id === activeId);

  const handleImported = async (outcome: ImportOutcome) => {
    const list = await refresh();
    const fresh = list.find((v) => v.id === outcome.voice.id) ?? outcome.voice;
    if (outcome.needsSetup) {
      setEditing({ voice: fresh, setup: true });
    } else {
      selectVoice(fresh.id);
      setTab("mine");
    }
  };

  const setupPiper = async () => {
    const job = newJobId("setup");
    setSetupJob(job);
    setStatus(null);
    try {
      const id = await voiceApi.setupPiper(job);
      await refresh();
      changeSettings({ provider: "piper", voiceURI: id });
      setStatus({ tone: "ok", text: "Piper установлен, выбран русский голос «Ирина»." });
    } catch (err) {
      const msg = errorText(err);
      if (msg !== "Отменено.") setStatus({ tone: "error", text: `Не удалось установить Piper: ${msg}` });
    } finally {
      setSetupJob(null);
    }
  };

  const testVoice = async () => {
    const engine = getVoiceEngine();
    engine.stop();
    setStatus({ tone: "info", text: "Говорю…" });
    const ok = await engine.speakPreview("Привет! Это мой голос. Я живу на твоём рабочем столе.");
    const err = engine.getLastError();
    if (!ok) setStatus({ tone: "error", text: err ?? "Нет доступного голоса." });
    else if (err) setStatus({ tone: "warn", text: `Сработал резервный голос — основной недоступен: ${err}` });
    else setStatus(null);
  };

  const tabs: { id: SubTab; label: string; count?: number }[] = [
    { id: "mine", label: "Мои голоса", count: voices.length },
    { id: "catalog", label: "Дикторы" },
    { id: "characters", label: "Персонажи" },
    { id: "add", label: "Добавить" },
  ];

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
        <div>
          <h3 className="text-xs font-mono font-bold tracking-widest uppercase text-neutral-400">// ГОЛОСА</h3>
          <p className="text-xs text-neutral-400 mt-0.5">
            Сейчас говорит:{" "}
            <span className="text-neutral-100 font-semibold">
              {settings.provider === "piper"
                ? activeVoice?.name ?? "голос не установлен"
                : settings.provider === "system"
                ? "системный голос (espeak / SAPI)"
                : "голос браузера (Web Speech)"}
            </span>
            {activeVoice?.kind === "rvc" && (
              <span className="ml-1.5">
                <Badge tone="purple">персонаж</Badge>
              </span>
            )}
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Btn onClick={testVoice} disabled={!settings.enabled}>
            ▶ Проверить
          </Btn>
          <button
            type="button"
            onClick={() => changeSettings({ enabled: !settings.enabled })}
            className={`text-[10px] font-mono font-bold px-2.5 py-1.5 rounded border transition-colors ${
              settings.enabled
                ? "bg-[#EBA821] text-[#12141A] border-transparent"
                : "bg-black/20 text-neutral-400 border-white/10 hover:text-white"
            }`}
          >
            {settings.enabled ? "ГОЛОС ВКЛ" : "ГОЛОС ВЫКЛ"}
          </button>
        </div>
      </div>

      {status && <Notice tone={status.tone}>{status.text}</Notice>}

      {piperReady === false && (
        <div className="rounded-md border border-[#EBA821]/40 bg-[#EBA821]/[0.07] p-3 space-y-2">
          <div className="flex items-center justify-between gap-3">
            <div className="text-[11px] text-neutral-200 leading-relaxed">
              <b>Нужен движок Piper</b> — локальный нейросинтез речи (≈ 25 МБ + русский голос ≈ 60 МБ). Без облака и без
              Python.
            </div>
            {!setupJob && (
              <Btn variant="primary" onClick={setupPiper}>
                Установить Piper
              </Btn>
            )}
          </div>
          {setupJob && <JobProgress progress={jobs[setupJob]} onCancel={() => cancel(setupJob)} />}
        </div>
      )}

      {/* Sub-tabs */}
      <div className="flex flex-wrap gap-1 border-b border-white/10">
        {tabs.map((t) => (
          <button
            key={t.id}
            type="button"
            onClick={() => setTab(t.id)}
            className={`px-3 py-2 text-xs font-mono -mb-px border-b-2 transition-colors ${
              tab === t.id ? "border-[#EBA821] text-[#EBA821]" : "border-transparent text-neutral-400 hover:text-neutral-200"
            }`}
          >
            {t.label}
            {t.count !== undefined && t.count > 0 && <span className="ml-1 text-neutral-500">{t.count}</span>}
          </button>
        ))}
      </div>

      {tab === "mine" && (
        <MyVoices
          voices={voices}
          activeId={activeId}
          onSelect={selectVoice}
          onEdit={(voice) => setEditing({ voice, setup: false })}
          onChanged={() => void refresh()}
          onBrowse={setTab}
        />
      )}
      {tab === "catalog" && (
        <PiperCatalog
          voices={voices}
          activeId={activeId}
          jobs={jobs}
          onCancel={cancel}
          volume={settings.volume}
          onSelect={selectVoice}
          onInstalled={async (id) => {
            await refresh();
            selectVoice(id);
          }}
        />
      )}
      {tab === "characters" && (
        <CharacterVoices
          runtime={runtime}
          jobs={jobs}
          onCancel={cancel}
          onRuntimeChanged={() => void refresh()}
          onImported={handleImported}
        />
      )}
      {tab === "add" && <AddVoice jobs={jobs} onCancel={cancel} onImported={handleImported} />}

      {/* Speech settings */}
      <div className="space-y-3 pt-2">
        <SectionTitle>Параметры озвучки</SectionTitle>
        <div className="divide-y divide-white/10 border-t border-b border-white/10">
          <div className="py-3 flex items-center justify-between gap-3">
            <div>
              <div className="text-xs font-semibold text-neutral-200">Озвучивать ответы</div>
              <div className="text-[10px] text-neutral-500">Автоматически проговаривать реплики компаньона</div>
            </div>
            <button
              type="button"
              onClick={() => changeSettings({ autoSpeak: !settings.autoSpeak })}
              className={`px-3 py-1 rounded text-xs font-mono border transition-colors ${
                settings.autoSpeak ? "bg-[#EBA821] text-[#12141A] border-transparent font-bold" : "bg-black/20 text-neutral-400 border-white/10"
              }`}
            >
              {settings.autoSpeak ? "АВТО" : "ВЫКЛ"}
            </button>
          </div>

          <div className="py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
            <div className="sm:w-1/3">
              <div className="text-xs font-semibold text-neutral-200">Движок</div>
              <div className="text-[10px] text-neutral-500">Если основной недоступен — включится следующий</div>
            </div>
            <select
              value={settings.provider}
              onChange={(e) => {
                const provider = e.target.value as VoiceSettings["provider"];
                changeSettings({ provider, voiceURI: provider === "piper" ? activeId ?? DEFAULT_VOICE_ID : null });
              }}
              className="sm:w-2/3 bg-black/30 border border-white/10 rounded px-2 py-1.5 text-xs text-neutral-100 outline-none"
            >
              <option value="piper">Библиотека голосов (Piper / персонажи)</option>
              <option value="system">Системный (espeak-ng / SAPI / say) — роботизированный</option>
              <option value="web-speech">Голос WebView (Web Speech)</option>
            </select>
          </div>

          {settings.provider === "web-speech" && (
            <div className="py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
              <div className="sm:w-1/3 text-xs font-semibold text-neutral-200">Голос WebView</div>
              <select
                value={settings.voiceURI ?? ""}
                onChange={(e) => changeSettings({ voiceURI: e.target.value || null })}
                className="sm:w-2/3 bg-black/30 border border-white/10 rounded px-2 py-1.5 text-xs text-neutral-100 outline-none"
              >
                <option value="">По умолчанию</option>
                {webVoices.map((v) => (
                  <option key={v.uri} value={v.uri}>
                    {v.name} ({v.lang})
                  </option>
                ))}
              </select>
            </div>
          )}

          {(
            [
              { key: "rate", label: "Скорость", min: 0.5, max: 2, step: 0.05, show: true },
              { key: "volume", label: "Громкость", min: 0, max: 1, step: 0.05, show: true },
              { key: "pitch", label: "Высота (системный / WebView)", min: 0, max: 2, step: 0.05, show: settings.provider !== "piper" },
            ] as const
          )
            .filter((r) => r.show)
            .map((r) => (
              <div key={r.key} className="py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
                <div className="sm:w-1/3 text-xs font-semibold text-neutral-200">{r.label}</div>
                <div className="sm:w-2/3 flex items-center gap-3">
                  <input
                    type="range"
                    min={r.min}
                    max={r.max}
                    step={r.step}
                    value={settings[r.key]}
                    onChange={(e) => changeSettings({ [r.key]: Number(e.target.value) } as Partial<VoiceSettings>)}
                    className="flex-1 accent-[#EBA821]"
                  />
                  <span className="w-12 text-right text-xs font-mono text-neutral-300">
                    {r.key === "volume" ? `${Math.round(settings[r.key] * 100)}%` : `${settings[r.key].toFixed(2)}×`}
                  </span>
                </div>
              </div>
            ))}
        </div>
        <div className="text-[10px] text-neutral-500">
          Высоту голоса персонажа меняйте в его настройках («Настроить»). Голосовой ввод на Linux появится с локальным
          распознаванием (whisper / sherpa-onnx).
        </div>
      </div>

      {editing && (
        <VoiceEditor
          voice={editing.voice}
          allVoices={voices}
          setup={editing.setup}
          onClose={() => {
            setEditing(null);
            void refresh();
          }}
          onSaved={async (saved, activate) => {
            setEditing(null);
            await refresh();
            if (activate) selectVoice(saved.id);
            setTab("mine");
          }}
        />
      )}
    </div>
  );
};
