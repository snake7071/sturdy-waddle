/**
 * GNU General Public License v3.0
 * Speech-to-Text (dictation) built on the WebView's SpeechRecognition API.
 *
 * Availability is platform-dependent: Chromium-based WebViews (Windows WebView2)
 * expose it; WebKitGTK on Linux usually does not. When unavailable the UI falls
 * back to typing and native offline STT (whisper.cpp / sherpa-onnx) can be added
 * later behind this same interface.
 */

type RecognitionResultHandler = (text: string, isFinal: boolean) => void;

const SpeechRecognitionCtor: any =
  typeof window !== "undefined"
    ? (window as any).SpeechRecognition || (window as any).webkitSpeechRecognition
    : null;

/** True when the current WebView exposes the SpeechRecognition API. */
export function isSTTSupported(): boolean {
  return Boolean(SpeechRecognitionCtor);
}

/** Picks a sensible recognition language from the OS/browser locale. */
export function defaultSTTLanguage(): string {
  const nav = typeof navigator !== "undefined" ? navigator.language : "en-US";
  return nav || "en-US";
}

export interface STTOptions {
  lang?: string;
  /** Keep listening across pauses (default: false). */
  continuous?: boolean;
  /** Emit interim (still-changing) results (default: true). */
  interim?: boolean;
  onResult?: RecognitionResultHandler;
  onError?: (error: string) => void;
  onEnd?: () => void;
}

export class SpeechRecognizer {
  private recognition: any = null;
  private active = false;

  public start(options: STTOptions = {}): boolean {
    if (!SpeechRecognitionCtor) {
      options.onError?.("speech_recognition_unavailable");
      return false;
    }

    this.abort();

    try {
      const recognition = new SpeechRecognitionCtor();
      recognition.lang = options.lang || defaultSTTLanguage();
      recognition.continuous = options.continuous ?? false;
      recognition.interimResults = options.interim ?? true;
      recognition.maxAlternatives = 1;

      recognition.onresult = (event: any) => {
        let interimText = "";
        let finalText = "";
        for (let i = event.resultIndex; i < event.results.length; i++) {
          const result = event.results[i];
          const text = result[0]?.transcript ?? "";
          if (result.isFinal) finalText += text;
          else interimText += text;
        }
        if (finalText.trim()) {
          options.onResult?.(finalText.trim(), true);
        } else if (interimText.trim()) {
          options.onResult?.(interimText.trim(), false);
        }
      };

      recognition.onerror = (event: any) => {
        const code = event?.error || "unknown";
        // "no-speech"/"aborted" are normal, not worth surfacing as errors.
        if (code !== "no-speech" && code !== "aborted") {
          options.onError?.(String(code));
        }
      };

      recognition.onend = () => {
        this.active = false;
        options.onEnd?.();
      };

      recognition.start();
      this.recognition = recognition;
      this.active = true;
      return true;
    } catch (err) {
      console.warn("[SpeechRecognizer] start failed:", err);
      options.onError?.(String(err));
      return false;
    }
  }

  public stop(): void {
    try {
      this.recognition?.stop();
    } catch {
      /* ignore */
    }
  }

  public abort(): void {
    try {
      this.recognition?.abort();
    } catch {
      /* ignore */
    }
    this.recognition = null;
    this.active = false;
  }

  public isActive(): boolean {
    return this.active;
  }
}
