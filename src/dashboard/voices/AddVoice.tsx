/**
 * GNU General Public License v3.0
 * Add a voice from files (drag & drop / file picker) or a link.
 */

import React, { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  voiceApi,
  newJobId,
  errorText,
  formatBytes,
  hfRepoFromUrl,
  type HfModel,
  type ImportOutcome,
  type DownloadProgress,
} from "../../voice";
import { Btn, JobProgress, Notice, SectionTitle, Badge } from "./ui";

const VOICE_EXTENSIONS = ["onnx", "json", "pth", "index", "zip"];

export const AddVoice: React.FC<{
  jobs: Record<string, DownloadProgress>;
  onCancel: (job: string) => void;
  onImported: (outcome: ImportOutcome) => void;
}> = ({ jobs, onCancel, onImported }) => {
  const [dragOver, setDragOver] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [url, setUrl] = useState("");
  const [urlJob, setUrlJob] = useState<string | null>(null);
  const [repo, setRepo] = useState<HfModel | null>(null);
  const [variantJob, setVariantJob] = useState<Record<string, string>>({});

  const importPaths = async (paths: string[]) => {
    const relevant = paths.filter((p) => VOICE_EXTENSIONS.includes(p.split(".").pop()?.toLowerCase() ?? ""));
    if (relevant.length === 0) {
      setError("Нужны файлы голоса: .onnx + .onnx.json (Piper), .pth [+ .index] (персонаж RVC) или .zip с ними.");
      return;
    }
    setBusy(true);
    setError("");
    try {
      onImported(await voiceApi.importFiles(relevant));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  // Native drag & drop gives real file paths (HTML5 drops don't in Tauri).
  useEffect(() => {
    let disposed = false;
    const unlisten = getCurrentWebview().onDragDropEvent((event) => {
      if (disposed) return;
      const p = event.payload;
      if (p.type === "enter" || p.type === "over") setDragOver(true);
      else if (p.type === "leave") setDragOver(false);
      else if (p.type === "drop") {
        setDragOver(false);
        void importPaths(p.paths);
      }
    });
    return () => {
      disposed = true;
      unlisten.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const pickFiles = async () => {
    const picked = await open({
      multiple: true,
      title: "Файлы голоса",
      filters: [{ name: "Голос (Piper, RVC, zip)", extensions: VOICE_EXTENSIONS }],
    });
    if (!picked) return;
    await importPaths(Array.isArray(picked) ? picked : [picked]);
  };

  const fromUrl = async () => {
    const link = url.trim();
    if (!link) return;
    setError("");
    setRepo(null);
    const hfRepo = hfRepoFromUrl(link);
    if (hfRepo) {
      setBusy(true);
      try {
        setRepo(await voiceApi.hfModel(hfRepo));
      } catch (err) {
        setError(errorText(err));
      } finally {
        setBusy(false);
      }
      return;
    }
    const job = newJobId("url");
    setUrlJob(job);
    try {
      onImported(await voiceApi.importUrl(link, job));
      setUrl("");
    } catch (err) {
      const msg = errorText(err);
      if (msg !== "Отменено.") setError(msg);
    } finally {
      setUrlJob(null);
    }
  };

  const installVariant = async (file: string) => {
    if (!repo) return;
    const variant = repo.variants.find((v) => v.file === file);
    if (!variant) return;
    const job = newJobId("hf");
    setVariantJob((m) => ({ ...m, [file]: job }));
    setError("");
    try {
      onImported(await voiceApi.installHf(repo, variant, true, job));
    } catch (err) {
      const msg = errorText(err);
      if (msg !== "Отменено.") setError(msg);
    } finally {
      setVariantJob((m) => {
        const { [file]: _done, ...rest } = m;
        return rest;
      });
    }
  };

  return (
    <div className="space-y-5">
      <div
        className={`rounded-md border-2 border-dashed p-6 text-center space-y-3 transition-colors ${
          dragOver ? "border-[#EBA821] bg-[#EBA821]/10" : "border-white/15 bg-black/20"
        }`}
      >
        <div className="text-sm text-neutral-200">{busy ? "Импортирую…" : "Перетащите файлы голоса сюда"}</div>
        <div className="text-[11px] text-neutral-500 leading-relaxed">
          <b className="text-neutral-300">Piper</b>: <code>voice.onnx</code> + <code>voice.onnx.json</code>
          <br />
          <b className="text-neutral-300">Персонаж (RVC)</b>: <code>model.pth</code> и, если есть, <code>.index</code>
          <br />
          или <code>.zip</code> с любым из них (как на weights.gg, voice-models.com)
        </div>
        <Btn variant="primary" onClick={pickFiles} disabled={busy}>
          Выбрать файлы…
        </Btn>
      </div>

      <div className="space-y-2">
        <SectionTitle>По ссылке</SectionTitle>
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void fromUrl();
          }}
        >
          <input
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="https://huggingface.co/автор/модель  или прямая ссылка на .zip / .pth / .onnx"
            className="flex-1 bg-black/30 border border-white/10 rounded px-2.5 py-1.5 text-xs text-neutral-100 outline-none focus:border-[#EBA821]/60"
          />
          <Btn variant="primary" type="submit" disabled={!url.trim() || busy || Boolean(urlJob)}>
            {urlJob ? "Скачиваю…" : "Добавить"}
          </Btn>
        </form>
        {urlJob && <JobProgress progress={jobs[urlJob]} onCancel={() => onCancel(urlJob)} />}
      </div>

      {repo && (
        <div className="rounded-md border border-white/10 bg-black/20 p-3 space-y-2">
          <div className="flex items-center justify-between gap-2">
            <div className="text-xs font-semibold text-neutral-100 truncate">{repo.id}</div>
            {repo.license && <Badge>{repo.license}</Badge>}
          </div>
          {repo.variants.map((v) => {
            const job = variantJob[v.file];
            return (
              <div key={v.file} className="space-y-1">
                <div className="flex items-center gap-2">
                  <div className="min-w-0 flex-1 text-[11px] text-neutral-300 truncate" title={v.file}>
                    {v.label} <span className="text-neutral-500 font-mono">· {formatBytes(v.size + v.extraSize)}</span>
                  </div>
                  <Btn small variant="success" disabled={Boolean(job)} onClick={() => void installVariant(v.file)}>
                    {job ? "…" : "Установить"}
                  </Btn>
                </div>
                {job && <JobProgress progress={jobs[job]} onCancel={() => onCancel(job)} />}
              </div>
            );
          })}
        </div>
      )}

      {error && <Notice tone="error">{error}</Notice>}
    </div>
  );
};
