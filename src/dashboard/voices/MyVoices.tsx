/**
 * GNU General Public License v3.0
 * "My voices": installed voices with preview, select, edit, delete.
 */

import React, { useState } from "react";
import { voiceApi, stopPlayback, errorText, formatBytes, type VoiceInfo } from "../../voice";
import { Btn, Badge, Notice } from "./ui";
import { previewVoice } from "./VoiceEditor";

export const MyVoices: React.FC<{
  voices: VoiceInfo[];
  activeId: string | null;
  onSelect: (id: string) => void;
  onEdit: (voice: VoiceInfo) => void;
  onChanged: () => void;
  onBrowse: (tab: "catalog" | "characters" | "add") => void;
}> = ({ voices, activeId, onSelect, onEdit, onChanged, onBrowse }) => {
  const [playing, setPlaying] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [error, setError] = useState("");

  const play = async (v: VoiceInfo) => {
    if (playing === v.id) {
      stopPlayback();
      setPlaying(null);
      return;
    }
    setError("");
    setPlaying(v.id);
    try {
      await previewVoice(v.id, v.lang);
    } catch (err) {
      setError(`${v.name}: ${errorText(err)}`);
    } finally {
      setPlaying((cur) => (cur === v.id ? null : cur));
    }
  };

  const remove = async (v: VoiceInfo) => {
    setError("");
    try {
      await voiceApi.remove(v.id);
      setConfirmDelete(null);
      onChanged();
    } catch (err) {
      setError(errorText(err));
      setConfirmDelete(null);
    }
  };

  if (voices.length === 0) {
    return (
      <div className="border border-dashed border-white/15 rounded-md p-6 text-center space-y-3">
        <div className="text-sm text-neutral-300">Пока ни одного голоса</div>
        <div className="text-[11px] text-neutral-500">
          Установите диктора из каталога, найдите голос персонажа или добавьте свои файлы.
        </div>
        <div className="flex flex-wrap justify-center gap-2">
          <Btn variant="primary" onClick={() => onBrowse("catalog")}>
            Каталог дикторов
          </Btn>
          <Btn onClick={() => onBrowse("characters")}>Голоса персонажей</Btn>
          <Btn onClick={() => onBrowse("add")}>Добавить файлы</Btn>
        </div>
      </div>
    );
  }

  const sorted = [...voices].sort((a, b) => {
    if (a.id === activeId) return -1;
    if (b.id === activeId) return 1;
    if (a.kind !== b.kind) return a.kind === "rvc" ? -1 : 1;
    return a.name.localeCompare(b.name);
  });

  return (
    <div className="space-y-2">
      {error && <Notice tone="error">{error}</Notice>}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
        {sorted.map((v) => {
          const active = v.id === activeId;
          return (
            <div
              key={v.id}
              className={`rounded-md border p-3 flex flex-col gap-2 transition-colors ${
                active ? "border-[#EBA821]/70 bg-[#EBA821]/[0.07]" : "border-white/10 bg-black/20 hover:border-white/20"
              }`}
            >
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <div className="text-sm text-neutral-100 font-semibold truncate" title={v.name}>
                    {v.name}
                  </div>
                  <div className="flex flex-wrap items-center gap-1 mt-1">
                    <Badge tone={v.kind === "rvc" ? "purple" : "accent"}>{v.kind === "rvc" ? "Персонаж" : "Piper"}</Badge>
                    {(v.langNative || v.lang) && <Badge>{v.langNative || v.lang}</Badge>}
                    {v.kind === "rvc" && v.rvc && v.rvc.pitch !== 0 && (
                      <Badge>
                        {v.rvc.pitch > 0 ? "+" : ""}
                        {v.rvc.pitch} тон
                      </Badge>
                    )}
                    {active && <Badge tone="green">Активный</Badge>}
                  </div>
                </div>
                <span className="text-[10px] font-mono text-neutral-500 shrink-0">{formatBytes(v.sizeBytes)}</span>
              </div>

              {v.issue && <div className="text-[10px] text-[#EBA821] leading-snug">{v.issue}</div>}

              <div className="flex flex-wrap items-center gap-1.5 mt-auto">
                <Btn small onClick={() => play(v)} disabled={!v.ready && playing !== v.id}>
                  {playing === v.id ? "■ Стоп" : "▶ Прослушать"}
                </Btn>
                {!active && (
                  <Btn small variant="primary" onClick={() => onSelect(v.id)}>
                    Выбрать
                  </Btn>
                )}
                <Btn small onClick={() => onEdit(v)}>
                  Настроить
                </Btn>
                {confirmDelete === v.id ? (
                  <>
                    <Btn small variant="danger" onClick={() => remove(v)}>
                      Удалить?
                    </Btn>
                    <Btn small onClick={() => setConfirmDelete(null)}>
                      Нет
                    </Btn>
                  </>
                ) : (
                  <Btn small variant="danger" onClick={() => setConfirmDelete(v.id)} className="ml-auto">
                    Удалить
                  </Btn>
                )}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
