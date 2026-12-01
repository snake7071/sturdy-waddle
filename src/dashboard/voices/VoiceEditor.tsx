/**
 * GNU General Public License v3.0
 * Voice editor / character-voice setup: name, speaker, base voice, pitch…
 */

import React, { useMemo, useState } from "react";
import {
  voiceApi,
  playClip,
  stopPlayback,
  errorText,
  getVoiceSettings,
  type VoiceInfo,
  type VoiceProfile,
} from "../../voice";
import { Btn, Badge, Notice } from "./ui";

export function previewPhrase(lang: string): string {
  if (lang.startsWith("ru")) return "Привет! Теперь я говорю этим голосом. Как тебе?";
  if (lang.startsWith("ja")) return "こんにちは！この声で話しますね。どうですか？";
  if (lang.startsWith("uk")) return "Привіт! Тепер я говорю цим голосом.";
  if (lang.startsWith("de")) return "Hallo! So klingt jetzt meine Stimme.";
  return "Hi! This is how I sound now. Do you like it?";
}

/** Synthesizes with a saved voice and plays it. */
export async function previewVoice(id: string, lang: string): Promise<void> {
  const settings = getVoiceSettings();
  const clip = await voiceApi.synthesize(id, previewPhrase(lang), settings.rate);
  await playClip(clip, settings.volume);
}

const PITCH_HINTS = [
  { label: "Женский перс. на женской базе", value: 2 },
  { label: "Женский перс. на мужской базе", value: 12 },
  { label: "Мужской перс. на женской базе", value: -12 },
  { label: "Без сдвига", value: 0 },
];

export const VoiceEditor: React.FC<{
  voice: VoiceInfo;
  allVoices: VoiceInfo[];
  /** First-time setup right after installing a character voice. */
  setup?: boolean;
  onClose: () => void;
  onSaved: (voice: VoiceInfo, activate: boolean) => void;
}> = ({ voice, allVoices, setup, onClose, onSaved }) => {
  const [draft, setDraft] = useState<VoiceProfile>(() => ({ ...voice, rvc: voice.rvc ? { ...voice.rvc } : null }));
  const [busy, setBusy] = useState<"" | "save" | "preview">("");
  const [error, setError] = useState("");
  const [info, setInfo] = useState(voice);

  const baseVoices = useMemo(() => allVoices.filter((v) => v.kind === "piper"), [allVoices]);
  const base = baseVoices.find((v) => v.piperModel === draft.piperModel);
  const speakers = voice.kind === "rvc" ? base?.speakers ?? [] : voice.speakers;
  const isRvc = voice.kind === "rvc" && draft.rvc;

  const save = async (): Promise<VoiceInfo | null> => {
    setError("");
    try {
      const saved = await voiceApi.update(draft);
      setInfo(saved);
      return saved;
    } catch (err) {
      setError(errorText(err));
      return null;
    }
  };

  const handlePreview = async () => {
    setBusy("preview");
    const saved = await save();
    if (saved) {
      try {
        await previewVoice(saved.id, saved.lang);
      } catch (err) {
        setError(errorText(err));
      }
    }
    setBusy("");
  };

  const handleSave = async (activate: boolean) => {
    setBusy("save");
    const saved = await save();
    setBusy("");
    if (saved) {
      stopPlayback();
      onSaved(saved, activate);
    }
  };

  const patchRvc = (patch: Partial<NonNullable<VoiceProfile["rvc"]>>) =>
    setDraft((d) => (d.rvc ? { ...d, rvc: { ...d.rvc, ...patch } } : d));

  return (
    <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-sm flex items-center justify-center p-4" onMouseDown={onClose}>
      <div
        className="w-full max-w-lg max-h-[90vh] overflow-y-auto bg-[#141722] border border-white/15 border-t-2 border-t-[#EBA821] rounded-md shadow-2xl p-5 space-y-4"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-start justify-between gap-3">
          <div>
            <div className="text-[11px] font-mono font-bold tracking-widest uppercase text-neutral-400">
              // {setup ? "Настройка голоса персонажа" : "Настройки голоса"}
            </div>
            <div className="flex items-center gap-2 mt-1">
              <Badge tone={voice.kind === "rvc" ? "purple" : "accent"}>{voice.kind === "rvc" ? "Персонаж · RVC" : "Piper"}</Badge>
              {voice.license && <Badge>{voice.license}</Badge>}
            </div>
          </div>
          <button type="button" onClick={onClose} className="text-neutral-500 hover:text-neutral-200 text-sm">
            ✕
          </button>
        </div>

        <label className="block space-y-1">
          <span className="text-xs font-semibold text-neutral-200">Название</span>
          <input
            value={draft.name}
            onChange={(e) => setDraft({ ...draft, name: e.target.value })}
            className="w-full bg-black/30 border border-white/10 rounded px-2.5 py-1.5 text-xs text-neutral-100 outline-none focus:border-[#EBA821]/60"
          />
        </label>

        {isRvc && (
          <label className="block space-y-1">
            <span className="text-xs font-semibold text-neutral-200">Базовый голос</span>
            <span className="block text-[10px] text-neutral-500">
              Он произносит текст (язык и интонации), а модель персонажа меняет тембр. Для русской речи — русский голос.
            </span>
            {baseVoices.length === 0 ? (
              <Notice tone="warn">Нет установленных голосов Piper — установите любой во вкладке «Дикторы».</Notice>
            ) : (
              <select
                value={draft.piperModel}
                onChange={(e) => setDraft({ ...draft, piperModel: e.target.value, speaker: null })}
                className="w-full bg-black/30 border border-white/10 rounded px-2 py-1.5 text-xs text-neutral-100 outline-none"
              >
                {!base && <option value={draft.piperModel}>— выберите —</option>}
                {baseVoices.map((v) => (
                  <option key={v.id} value={v.piperModel}>
                    {v.name} · {v.langNative || v.lang}
                  </option>
                ))}
              </select>
            )}
          </label>
        )}

        {speakers.length > 0 && (
          <label className="block space-y-1">
            <span className="text-xs font-semibold text-neutral-200">Диктор</span>
            <select
              value={draft.speaker ?? ""}
              onChange={(e) => setDraft({ ...draft, speaker: e.target.value === "" ? null : Number(e.target.value) })}
              className="w-full bg-black/30 border border-white/10 rounded px-2 py-1.5 text-xs text-neutral-100 outline-none"
            >
              <option value="">По умолчанию</option>
              {speakers.map((s) => (
                <option key={s.id} value={s.id}>
                  #{s.id} {s.name}
                </option>
              ))}
            </select>
          </label>
        )}

        {isRvc && draft.rvc && (
          <>
            <div className="space-y-1.5">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-neutral-200">Высота голоса</span>
                <span className="text-xs font-mono text-[#EBA821]">
                  {draft.rvc.pitch > 0 ? "+" : ""}
                  {draft.rvc.pitch} полутонов
                </span>
              </div>
              <input
                type="range"
                min={-24}
                max={24}
                step={1}
                value={draft.rvc.pitch}
                onChange={(e) => patchRvc({ pitch: Number(e.target.value) })}
                className="w-full accent-[#EBA821]"
              />
              <div className="flex flex-wrap gap-1">
                {PITCH_HINTS.map((h) => (
                  <button
                    key={h.label}
                    type="button"
                    onClick={() => patchRvc({ pitch: h.value })}
                    className={`px-1.5 py-0.5 rounded text-[9px] font-mono border ${
                      draft.rvc?.pitch === h.value
                        ? "border-[#EBA821]/60 text-[#EBA821]"
                        : "border-white/10 text-neutral-400 hover:text-neutral-200"
                    }`}
                  >
                    {h.label} ({h.value > 0 ? "+" : ""}
                    {h.value})
                  </button>
                ))}
              </div>
            </div>

            <details className="group">
              <summary className="text-[11px] font-mono text-neutral-400 cursor-pointer hover:text-neutral-200">
                Дополнительно
              </summary>
              <div className="space-y-3 pt-3">
                {voice.hasIndex && (
                  <label className="flex items-center justify-between gap-3">
                    <span className="text-xs text-neutral-300">
                      Индекс тембра
                      <span className="block text-[10px] text-neutral-500">Точнее похожесть, но дольше загрузка</span>
                    </span>
                    <input
                      type="checkbox"
                      checked={draft.rvc.index !== null}
                      onChange={(e) => patchRvc({ index: e.target.checked ? "model.index" : null })}
                      className="accent-[#EBA821]"
                    />
                  </label>
                )}
                <label className="block space-y-1">
                  <span className="flex justify-between text-xs text-neutral-300">
                    Влияние индекса <span className="font-mono">{draft.rvc.indexRate.toFixed(2)}</span>
                  </span>
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.05}
                    value={draft.rvc.indexRate}
                    disabled={draft.rvc.index === null}
                    onChange={(e) => patchRvc({ indexRate: Number(e.target.value) })}
                    className="w-full accent-[#EBA821]"
                  />
                </label>
                <label className="block space-y-1">
                  <span className="flex justify-between text-xs text-neutral-300">
                    Защита согласных <span className="font-mono">{draft.rvc.protect.toFixed(2)}</span>
                  </span>
                  <input
                    type="range"
                    min={0}
                    max={0.5}
                    step={0.01}
                    value={draft.rvc.protect}
                    onChange={(e) => patchRvc({ protect: Number(e.target.value) })}
                    className="w-full accent-[#EBA821]"
                  />
                </label>
              </div>
            </details>
          </>
        )}

        {info.issue && <Notice tone="warn">{info.issue}</Notice>}
        {error && <Notice tone="error">{error}</Notice>}
        {voice.sourceUrl && (
          <div className="text-[10px] font-mono text-neutral-500 truncate">Источник: {voice.sourceUrl}</div>
        )}

        <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
          <Btn onClick={handlePreview} disabled={busy !== ""}>
            {busy === "preview" ? "Синтезирую…" : "▶ Прослушать"}
          </Btn>
          <Btn onClick={() => handleSave(false)} disabled={busy !== ""}>
            Сохранить
          </Btn>
          <Btn variant="primary" onClick={() => handleSave(true)} disabled={busy !== ""}>
            Сохранить и выбрать
          </Btn>
        </div>
      </div>
    </div>
  );
};
