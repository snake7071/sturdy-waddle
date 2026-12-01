/**
 * GNU General Public License v3.0
 * Shared bits of the Voices tab: HUD-styled primitives and download tracking.
 */

import React, { useEffect, useState } from "react";
import { onDownloadProgress, voiceApi, formatBytes, type DownloadProgress } from "../../voice";

export const ACCENT = "#EBA821";

export const SectionTitle: React.FC<{ children: React.ReactNode; right?: React.ReactNode }> = ({ children, right }) => (
  <div className="flex items-center justify-between gap-3">
    <div className="text-[11px] font-mono font-bold tracking-widest uppercase text-neutral-400">// {children}</div>
    {right}
  </div>
);

type BtnVariant = "primary" | "ghost" | "danger" | "success";

export const Btn: React.FC<
  React.ButtonHTMLAttributes<HTMLButtonElement> & { variant?: BtnVariant; small?: boolean }
> = ({ variant = "ghost", small, className = "", ...rest }) => {
  const styles: Record<BtnVariant, string> = {
    primary: "bg-[#EBA821] text-[#12141A] hover:bg-[#d89619] border-transparent font-bold",
    ghost: "bg-white/5 text-neutral-200 hover:bg-white/10 border-white/10",
    danger: "bg-[#D94848]/10 text-[#D94848] hover:bg-[#D94848]/20 border-[#D94848]/40",
    success: "bg-[#2E9E6B]/15 text-[#2E9E6B] hover:bg-[#2E9E6B]/25 border-[#2E9E6B]/40 font-bold",
  };
  return (
    <button
      type="button"
      {...rest}
      className={`${small ? "px-2 py-1 text-[10px]" : "px-3 py-1.5 text-[11px]"} rounded font-mono border transition-colors disabled:opacity-40 disabled:cursor-not-allowed shrink-0 ${styles[variant]} ${className}`}
    />
  );
};

export const Badge: React.FC<{ children: React.ReactNode; tone?: "accent" | "muted" | "green" | "purple" }> = ({
  children,
  tone = "muted",
}) => {
  const tones = {
    accent: "bg-[#EBA821]/15 text-[#EBA821] border-[#EBA821]/30",
    muted: "bg-white/5 text-neutral-400 border-white/10",
    green: "bg-[#2E9E6B]/15 text-[#2E9E6B] border-[#2E9E6B]/30",
    purple: "bg-[#8B6CEF]/15 text-[#A890F5] border-[#8B6CEF]/30",
  };
  return (
    <span className={`inline-flex items-center px-1.5 py-px rounded border text-[9px] font-mono uppercase tracking-wide ${tones[tone]}`}>
      {children}
    </span>
  );
};

/** Progress of one download job; renders nothing when idle. */
export const JobProgress: React.FC<{ progress?: DownloadProgress; onCancel?: () => void }> = ({ progress, onCancel }) => {
  if (!progress || progress.done) return null;
  const pct = progress.total > 0 ? Math.min(100, (progress.received / progress.total) * 100) : null;
  return (
    <div className="space-y-1">
      <div className="flex items-center justify-between gap-2 text-[10px] font-mono text-neutral-400">
        <span className="truncate">{progress.stage || "Подготовка…"}</span>
        <span className="flex items-center gap-2 shrink-0">
          {progress.total > 0 && (
            <span>
              {formatBytes(progress.received)} / {formatBytes(progress.total)}
            </span>
          )}
          {onCancel && (
            <button type="button" onClick={onCancel} className="text-neutral-500 hover:text-[#D94848]">
              отмена
            </button>
          )}
        </span>
      </div>
      <div className="h-1 rounded-full bg-white/10 overflow-hidden">
        {pct === null ? (
          <div className="h-full w-1/3 bg-[#EBA821] animate-pulse" />
        ) : (
          <div className="h-full bg-[#EBA821] transition-all duration-150" style={{ width: `${pct}%` }} />
        )}
      </div>
    </div>
  );
};

/** Tracks `voice-download-progress` events by job id. */
export function useDownloads() {
  const [jobs, setJobs] = useState<Record<string, DownloadProgress>>({});
  useEffect(() => {
    const unlisten = onDownloadProgress((p) =>
      setJobs((prev) => {
        if (p.done) {
          const { [p.job]: _gone, ...rest } = prev;
          return rest;
        }
        return { ...prev, [p.job]: p };
      })
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, []);
  const cancel = (job: string) => {
    voiceApi.cancel(job).catch(() => {});
  };
  return { jobs, cancel };
}

export const Notice: React.FC<{ tone?: "info" | "warn" | "error" | "ok"; children: React.ReactNode }> = ({
  tone = "info",
  children,
}) => {
  const tones = {
    info: "text-neutral-300 bg-white/[0.03] border-white/10",
    warn: "text-[#EBA821] bg-[#EBA821]/10 border-[#EBA821]/30",
    error: "text-[#E26A6A] bg-[#D94848]/10 border-[#D94848]/30",
    ok: "text-[#4CC38A] bg-[#2E9E6B]/10 border-[#2E9E6B]/30",
  };
  return <div className={`px-3 py-2 rounded border text-[11px] leading-relaxed whitespace-pre-line ${tones[tone]}`}>{children}</div>;
};
