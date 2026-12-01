# GNU General Public License v3.0
"""
Companion RVC worker — converts speech into a character's voice.

Spawned by the Rust core (src-tauri/src/voice/rvc.rs) inside the app-managed
"voice runtime" venv. Protocol: one JSON object per line on stdin, one JSON
reply per line on stdout. Everything else (library logs, progress bars) goes
to stderr so stdout stays a clean channel.

    {"id": 1, "cmd": "convert", "input": "in.wav", "output": "out.wav",
     "model": "model.pth", "index": "model.index" | null,
     "pitch": 0, "index_rate": 0.6, "protect": 0.33}
    -> {"id": 1, "ok": true, "ms": 812}

    {"id": 2, "cmd": "ping"} -> {"id": 2, "ok": true}

`python rvc_worker.py prefetch` downloads the HuBERT feature extractor once
(used by the installer) and exits.

The worker exits when stdin closes, i.e. together with the app.
"""

import json
import os
import sys
import time

# Keep the protocol channel clean: anything printed by libraries goes to stderr.
PROTOCOL = sys.stdout
sys.stdout = sys.stderr

HERE = os.path.dirname(os.path.abspath(__file__))
RMVPE = os.path.join(HERE, "rmvpe.pt")
HUBERT_REPO = "r3gm/hubert_base"


def reply(obj):
    PROTOCOL.write(json.dumps(obj, ensure_ascii=False) + "\n")
    PROTOCOL.flush()


def prefetch():
    from huggingface_hub import snapshot_download

    snapshot_download(HUBERT_REPO)
    print("hubert ready", file=sys.stderr)


def main():
    import soundfile as sf
    from infer_rvc_python import BaseLoader

    loader = BaseLoader(only_cpu=os.environ.get("COMPANION_RVC_GPU") != "1", rmvpe_path=RMVPE)
    reply({"id": 0, "ok": True, "ready": True})

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        req_id = None
        try:
            req = json.loads(line)
            req_id = req.get("id")
            cmd = req.get("cmd")
            if cmd == "ping":
                reply({"id": req_id, "ok": True})
                continue
            if cmd != "convert":
                raise ValueError(f"unknown command: {cmd}")

            started = time.time()
            model = req["model"]
            index = req.get("index") or ""
            # One tag per model+settings: the loader keeps the last model and its
            # index in memory, so consecutive lines of a reply convert quickly.
            f0 = req.get("f0", "rmvpe")
            tag = f"{model}|{index}|{f0}|{req.get('pitch', 0)}|{req.get('index_rate', 0.6)}|{req.get('protect', 0.33)}"
            if tag not in loader.model_config:
                loader.apply_conf(
                    tag=tag,
                    file_model=model,
                    pitch_algo=f0,
                    pitch_lvl=int(req.get("pitch", 0)),
                    file_index=index,
                    index_influence=float(req.get("index_rate", 0.6)),
                    respiration_median_filtering=3,
                    envelope_ratio=0.25,
                    consonant_breath_protection=float(req.get("protect", 0.33)),
                )
            audio, sr = loader.generate_from_cache(audio_data=req["input"], tag=tag)
            sf.write(req["output"], audio, sr)
            reply({"id": req_id, "ok": True, "ms": int((time.time() - started) * 1000)})
        except Exception as exc:  # report and keep serving
            reply({"id": req_id, "ok": False, "error": f"{type(exc).__name__}: {exc}"})


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "prefetch":
        prefetch()
    else:
        main()
