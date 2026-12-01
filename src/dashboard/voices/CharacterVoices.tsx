/**
 * GNU General Public License v3.0
 * Character voices: the optional RVC runtime, Hugging Face search, install by link.
 */

import React, { useState } from "react";
import {
  voiceApi,
  newJobId,
  errorText,
  formatBytes,
  hfRepoFromUrl,
  type HfModel,
  type HfVariant,
  type ImportOutcome,
  type RuntimeStatus,
  type DownloadProgress,
} from "../../voice";
import { Btn, Badge, JobProgress, Notice, SectionTitle } from "./ui";

const SUGGESTIONS = ["Hatsune Miku", "Kagamine Rin", "Megumin", "Rem", "GLaDOS", "Zero Two"];

export const RuntimeCard: React.FC<{
  status: RuntimeStatus | null;
  jobs: Record<string, DownloadProgress>;
  onCancel: (job: string) => void;
  onChanged: () => void;
}> = ({ status, jobs, onCancel, onChanged }) => {
  const [job, setJob] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [confirmRemove, setConfirmRemove] = useState(false);

  const install = async () => {
    const id = newJobId("runtime");
    setJob(id);
    setError("");
    try {
      await voiceApi.installRuntime(id);
    } catch (err) {
      const msg = errorText(err);
      if (msg !== "Отменено.") setError(msg);
    } finally {
      setJob(null);
      onChanged();
    }
  };

  const remove = async () => {
    setConfirmRemove(false);
    try {
      await voiceApi.removeRuntime();
    } catch (err) {
      setError(errorText(err));
    }
    onChanged();
  };

  const installed = status?.installed;
  return (
    <div
      className={`rounded-md border p-3 space-y-2 ${
        installed ? "border-[#2E9E6B]/40 bg-[#2E9E6B]/[0.06]" : "border-[#8B6CEF]/40 bg-[#8B6CEF]/[0.07]"
      }`}
    >
      <div className="flex items-start justify-between gap-3">
        <div>
          <div className="text-xs font-semibold text-neutral-100 flex items-center gap-2">
            Дополнение «Голоса персонажей»
            {installed ? <Badge tone="green">Установлено</Badge> : <Badge tone="purple">Не установлено</Badge>}
          </div>
          <div className="text-[10px] text-neutral-400 mt-1 leading-relaxed">
            Перекрашивает голос Piper в тембр персонажа (RVC). Работает локально на процессоре примерно со скоростью
            речи: фраза синтезируется, пока звучит предыдущая. После запуска голос прогревается ~10–15 с.
            {installed
              ? ` Занимает ${formatBytes(status?.sizeBytes ?? 0)}.`
              : " Скачается ~1–1,5 ГБ (Python, PyTorch CPU, модели высоты тона)."}
          </div>
        </div>
        {!job &&
          (installed ? (
            confirmRemove ? (
              <div className="flex gap-1">
                <Btn small variant="danger" onClick={remove}>
                  Удалить?
                </Btn>
                <Btn small onClick={() => setConfirmRemove(false)}>
                  Нет
                </Btn>
              </div>
            ) : (
              <Btn small onClick={() => setConfirmRemove(true)}>
                Удалить
              </Btn>
            )
          ) : (
            <Btn variant="primary" onClick={install}>
              Установить
            </Btn>
          ))}
      </div>
      {job && <JobProgress progress={jobs[job] ?? { job, stage: "Подготовка…", received: 0, total: 0, done: false, error: null }} onCancel={() => onCancel(job)} />}
      {error && <Notice tone="error">{error}</Notice>}
    </div>
  );
};

const VariantRow: React.FC<{
  model: HfModel;
  variant: HfVariant;
  jobs: Record<string, DownloadProgress>;
  onCancel: (job: string) => void;
  onImported: (outcome: ImportOutcome) => void;
}> = ({ model, variant, jobs, onCancel, onImported }) => {
  const [withIndex, setWithIndex] = useState(variant.extraSize < 400_000_000);
  const [job, setJob] = useState<string | null>(null);
  const [error, setError] = useState("");
  const isRvc = variant.kind === "rvc";
  const total = variant.size + (variant.extra && (withIndex || !isRvc) ? variant.extraSize : 0);

  const install = async () => {
    const id = newJobId("hf");
    setJob(id);
    setError("");
    try {
      onImported(await voiceApi.installHf(model, variant, !isRvc || withIndex, id));
    } catch (err) {
      const msg = errorText(err);
      if (msg !== "Отменено.") setError(msg);
    } finally {
      setJob(null);
    }
  };

  return (
    <div className="pl-3 border-l border-white/10 space-y-1">
      <div className="flex items-center gap-2">
        <div className="min-w-0 flex-1">
          <div className="text-[11px] text-neutral-200 truncate" title={variant.file}>
            {variant.label}
          </div>
          <div className="flex items-center gap-1.5 text-[10px] font-mono text-neutral-500">
            <Badge tone={isRvc ? "purple" : variant.kind === "piper" ? "accent" : "muted"}>{variant.kind}</Badge>
            {formatBytes(total)}
            {isRvc && variant.extra && (
              <label className="flex items-center gap-1 cursor-pointer" title="Индекс улучшает похожесть, но бывает большим">
                <input type="checkbox" checked={withIndex} onChange={(e) => setWithIndex(e.target.checked)} className="accent-[#EBA821]" />
                индекс {formatBytes(variant.extraSize)}
              </label>
            )}
          </div>
        </div>
        <Btn small variant="success" disabled={Boolean(job)} onClick={install}>
          {job ? "…" : "Установить"}
        </Btn>
      </div>
      {job && <JobProgress progress={jobs[job]} onCancel={() => onCancel(job)} />}
      {error && <Notice tone="error">{error}</Notice>}
    </div>
  );
};

const ModelCard: React.FC<{
  model: HfModel;
  jobs: Record<string, DownloadProgress>;
  onCancel: (job: string) => void;
  onImported: (outcome: ImportOutcome) => void;
}> = ({ model, jobs, onCancel, onImported }) => {
  const [expanded, setExpanded] = useState(model.variants.length <= 3);
  const shown = expanded ? model.variants : model.variants.slice(0, 3);
  return (
    <div className="rounded-md border border-white/10 bg-black/20 p-3 space-y-2">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="text-xs font-semibold text-neutral-100 truncate">{model.id.split("/")[1]}</div>
          <div className="text-[10px] text-neutral-500 font-mono truncate">
            {model.author} · ♥ {model.likes} · ↓ {model.downloads}
          </div>
        </div>
        <div className="flex flex-wrap justify-end gap-1">
          {model.license && <Badge>{model.license}</Badge>}
          <Badge>{model.variants.length} вар.</Badge>
        </div>
      </div>
      <div className="space-y-2">
        {shown.map((v) => (
          <VariantRow key={v.file} model={model} variant={v} jobs={jobs} onCancel={onCancel} onImported={onImported} />
        ))}
      </div>
      {model.variants.length > 3 && (
        <button type="button" onClick={() => setExpanded(!expanded)} className="text-[10px] font-mono text-neutral-400 hover:text-[#EBA821]">
          {expanded ? "свернуть" : `ещё ${model.variants.length - 3}…`}
        </button>
      )}
    </div>
  );
};

export const CharacterVoices: React.FC<{
  runtime: RuntimeStatus | null;
  jobs: Record<string, DownloadProgress>;
  onCancel: (job: string) => void;
  onRuntimeChanged: () => void;
  onImported: (outcome: ImportOutcome) => void;
}> = ({ runtime, jobs, onCancel, onRuntimeChanged, onImported }) => {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<HfModel[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState("");

  const search = async (q = query) => {
    const text = q.trim();
    if (!text) return;
    setQuery(text);
    setSearching(true);
    setError("");
    try {
      // A pasted repo link opens that repo directly.
      const repo = hfRepoFromUrl(text);
      setResults(repo ? [await voiceApi.hfModel(repo)] : await voiceApi.searchHf(text));
    } catch (err) {
      setError(errorText(err));
      setResults(null);
    } finally {
      setSearching(false);
    }
  };

  return (
    <div className="space-y-4">
      <RuntimeCard status={runtime} jobs={jobs} onCancel={onCancel} onChanged={onRuntimeChanged} />

      <div className="space-y-2">
        <SectionTitle>Найти голос персонажа</SectionTitle>
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void search();
          }}
        >
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Имя персонажа или ссылка на huggingface.co/…"
            className="flex-1 bg-black/30 border border-white/10 rounded px-2.5 py-1.5 text-xs text-neutral-100 outline-none focus:border-[#EBA821]/60"
          />
          <Btn variant="primary" type="submit" disabled={searching || !query.trim()}>
            {searching ? "Ищу…" : "Найти"}
          </Btn>
        </form>
        <div className="flex flex-wrap gap-1">
          {SUGGESTIONS.map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => void search(s)}
              className="px-2 py-0.5 rounded-full border border-white/10 text-[10px] text-neutral-400 hover:text-[#EBA821] hover:border-[#EBA821]/40"
            >
              {s}
            </button>
          ))}
        </div>
        <div className="text-[10px] text-neutral-500 leading-relaxed">
          Поиск идёт по открытым RVC-моделям сообщества на Hugging Face. Модели созданы сторонними авторами —
          соблюдайте их лицензии; голоса реальных людей используйте только с их согласия.
        </div>
      </div>

      {error && <Notice tone="error">{error}</Notice>}
      {results && results.length === 0 && (
        <Notice>Ничего не нашлось. Попробуйте имя латиницей или вставьте ссылку на модель (вкладка «Добавить»).</Notice>
      )}
      {results && results.length > 0 && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-2">
          {results.map((m) => (
            <ModelCard key={m.id} model={m} jobs={jobs} onCancel={onCancel} onImported={onImported} />
          ))}
        </div>
      )}
    </div>
  );
};
