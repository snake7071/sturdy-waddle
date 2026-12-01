/**
 * GNU General Public License v3.0
 * Piper catalog ("narrators"): listen before downloading, install with progress.
 */

import React, { useMemo, useState } from "react";
import piperCatalogRaw from "../../voice/piper-catalog.json";
import {
  voiceApi,
  playPreviewUrl,
  stopPlayback,
  piperVoiceId,
  newJobId,
  errorText,
  type VoiceInfo,
  type DownloadProgress,
} from "../../voice";
import { Btn, Badge, JobProgress, Notice } from "./ui";

interface PiperCatalogEntry {
  key: string;
  voice: string;
  langCode: string;
  langFamily: string;
  langNative: string;
  langEnglish: string;
  country: string;
  quality: string;
  speakers: number;
  sizeMb: number;
  onnxPath: string;
}

const CATALOG = piperCatalogRaw as unknown as PiperCatalogEntry[];
const QUALITY_ORDER: Record<string, number> = { high: 0, medium: 1, low: 2, x_low: 3 };

function sampleUrl(entry: PiperCatalogEntry, speaker = 0): string {
  const dir = entry.onnxPath.slice(0, entry.onnxPath.lastIndexOf("/"));
  return `https://huggingface.co/rhasspy/piper-voices/resolve/main/${dir}/samples/speaker_${speaker}.mp3`;
}

export const PiperCatalog: React.FC<{
  voices: VoiceInfo[];
  activeId: string | null;
  jobs: Record<string, DownloadProgress>;
  onCancel: (job: string) => void;
  onInstalled: (id: string) => void;
  onSelect: (id: string) => void;
  volume: number;
}> = ({ voices, activeId, jobs, onCancel, onInstalled, onSelect, volume }) => {
  // Default to the UI language's voices: most users want them first.
  const [lang, setLang] = useState<string>(() => (navigator.language || "ru").slice(0, 2));
  const [query, setQuery] = useState("");
  const [playing, setPlaying] = useState<string | null>(null);
  const [installing, setInstalling] = useState<Record<string, string>>({}); // key → job
  const [error, setError] = useState("");

  const langs = useMemo(() => {
    const map = new Map<string, { family: string; native: string; english: string; count: number }>();
    for (const c of CATALOG) {
      const cur = map.get(c.langFamily);
      if (cur) cur.count++;
      else map.set(c.langFamily, { family: c.langFamily, native: c.langNative, english: c.langEnglish, count: 1 });
    }
    return [...map.values()].sort((a, b) => a.english.localeCompare(b.english));
  }, []);

  const installedIds = new Set(voices.map((v) => v.id));

  const list = CATALOG.filter((c) => {
    const q = query.trim().toLowerCase();
    if (lang !== "all" && c.langFamily !== lang) return false;
    return (
      !q ||
      c.voice.toLowerCase().includes(q) ||
      c.langNative.toLowerCase().includes(q) ||
      c.langEnglish.toLowerCase().includes(q) ||
      c.country.toLowerCase().includes(q)
    );
  }).sort((a, b) => a.voice.localeCompare(b.voice) || (QUALITY_ORDER[a.quality] ?? 9) - (QUALITY_ORDER[b.quality] ?? 9));

  const play = async (c: PiperCatalogEntry) => {
    if (playing === c.key) {
      stopPlayback();
      setPlaying(null);
      return;
    }
    setError("");
    setPlaying(c.key);
    try {
      await playPreviewUrl(sampleUrl(c), volume);
    } catch {
      setError(`Сэмпл «${c.voice}» недоступен (нет сети?).`);
    } finally {
      setPlaying((cur) => (cur === c.key ? null : cur));
    }
  };

  const install = async (c: PiperCatalogEntry) => {
    const job = newJobId("piper");
    setError("");
    setInstalling((m) => ({ ...m, [c.key]: job }));
    try {
      const id = await voiceApi.installPiper(c.key, c.onnxPath, job);
      onInstalled(id);
    } catch (err) {
      const msg = errorText(err);
      if (msg !== "Отменено.") setError(`${c.voice}: ${msg}`);
    } finally {
      setInstalling((m) => {
        const { [c.key]: _done, ...rest } = m;
        return rest;
      });
    }
  };

  return (
    <div className="space-y-3">
      <div className="flex flex-col sm:flex-row gap-2">
        <select
          value={lang}
          onChange={(e) => setLang(e.target.value)}
          className="bg-black/30 border border-white/10 rounded px-2 py-1.5 text-xs text-neutral-100 outline-none sm:w-56"
        >
          <option value="all">Все языки ({CATALOG.length})</option>
          {langs.map((l) => (
            <option key={l.family} value={l.family}>
              {l.native} · {l.english} ({l.count})
            </option>
          ))}
        </select>
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Поиск по имени, стране…"
          className="flex-1 bg-black/30 border border-white/10 rounded px-2.5 py-1.5 text-xs text-neutral-100 outline-none focus:border-[#EBA821]/60"
        />
      </div>

      {error && <Notice tone="error">{error}</Notice>}

      <div className="max-h-[52vh] overflow-y-auto space-y-1 pr-1">
        {list.length === 0 && <div className="text-xs text-neutral-500 py-6 text-center">Ничего не найдено</div>}
        {list.map((c) => {
          const id = piperVoiceId(c.key);
          const installed = installedIds.has(id);
          const active = activeId === id;
          const job = installing[c.key];
          return (
            <div
              key={c.key}
              className={`px-2.5 py-2 rounded border space-y-1.5 ${
                active ? "border-[#EBA821]/60 bg-[#EBA821]/10" : "border-white/5 bg-black/20"
              }`}
            >
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => play(c)}
                  className={`w-7 h-7 shrink-0 rounded-full border flex items-center justify-center text-[10px] transition-colors ${
                    playing === c.key
                      ? "bg-[#EBA821] text-[#12141A] border-transparent"
                      : "border-white/15 text-neutral-300 hover:border-[#EBA821]/60 hover:text-[#EBA821]"
                  }`}
                  title="Послушать сэмпл (без скачивания)"
                >
                  {playing === c.key ? "■" : "▶"}
                </button>
                <div className="min-w-0 flex-1">
                  <div className="text-xs text-neutral-100 font-semibold truncate">
                    {c.voice}
                    <span className="text-neutral-500 font-normal"> · {c.langNative}, {c.country}</span>
                  </div>
                  <div className="flex items-center gap-1 mt-0.5">
                    <Badge tone={c.quality === "high" ? "green" : "muted"}>{c.quality}</Badge>
                    {c.speakers > 1 && <Badge>{c.speakers} дикторов</Badge>}
                    <span className="text-[10px] font-mono text-neutral-500">{Math.round(c.sizeMb)} МБ</span>
                  </div>
                </div>
                {installed ? (
                  active ? (
                    <Badge tone="green">Выбран</Badge>
                  ) : (
                    <Btn small onClick={() => onSelect(id)}>
                      Выбрать
                    </Btn>
                  )
                ) : (
                  <Btn small variant="success" disabled={Boolean(job)} onClick={() => install(c)}>
                    {job ? "…" : "Установить"}
                  </Btn>
                )}
              </div>
              {job && <JobProgress progress={jobs[job]} onCancel={() => onCancel(job)} />}
            </div>
          );
        })}
      </div>
      <div className="text-[10px] text-neutral-500">
        Голоса проекта Piper (rhasspy/piper-voices). Работают полностью офлайн после скачивания.
      </div>
    </div>
  );
};
