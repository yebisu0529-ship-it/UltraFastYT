import argparse
import ctypes
import hmac
import ipaddress
import json
import os
import socket
import statistics
import sys
import threading
import time
from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MAX_AUDIO_BYTES = 268_435_456
DEFAULT_MAX_SECONDS = 1200.0
REVISION = "fc5537d158e6045d5f45b3410c831fce638ca4c1"


def set_below_normal_priority():
    if sys.platform == "win32":
        try:
            ctypes.windll.kernel32.SetPriorityClass(
                ctypes.windll.kernel32.GetCurrentProcess(), 0x4000
            )
        except OSError:
            pass


def start_parent_watchdog(parent_pid):
    if parent_pid <= 0:
        return

    if sys.platform == "win32":
        from ctypes import wintypes

        kernel32 = ctypes.windll.kernel32
        kernel32.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
        kernel32.OpenProcess.restype = wintypes.HANDLE
        kernel32.WaitForSingleObject.argtypes = (wintypes.HANDLE, wintypes.DWORD)
        kernel32.WaitForSingleObject.restype = wintypes.DWORD
        handle = kernel32.OpenProcess(0x00100000, False, parent_pid)
        if not handle:
            os._exit(0)

        def watch():
            kernel32.WaitForSingleObject(handle, 0xFFFFFFFF)
            os._exit(0)
    else:
        def watch():
            while True:
                time.sleep(2.0)
                if os.getppid() != parent_pid:
                    os._exit(0)

    thread = threading.Thread(target=watch, daemon=True)
    thread.start()


def ensure_loopback(host):
    addr = ipaddress.ip_address(host)
    if not addr.is_loopback:
        raise ValueError(f"Refusing to bind non-loopback host: {host}")


def pick_device(requested, torch):
    if requested == "cpu":
        return "cpu"
    mps = getattr(torch.backends, "mps", None)
    for device, backend in (("cuda", torch.cuda), ("mps", mps)):
        if requested not in ("auto", device):
            continue
        if backend is not None and backend.is_available():
            try:
                probe = torch.zeros(1, device=device, dtype=torch.float32) + 1.0
                float(probe.item())
                return device
            except Exception as exc:
                print(f"{device.upper()} probe failed: {exc}", file=sys.stderr, flush=True)
        if requested == device:
            raise RuntimeError(f"{device.upper()} requested but GPU probe failed")
    return "cpu"


def parse_lab_rows(text):
    rows = []
    if not text:
        return rows
    for line in text.splitlines():
        line = line.strip()
        if line:
            rows.append(line.split("\t"))
    return rows


def extract_chart(result, audio_len_hint_ms=0):
    labs = result.get("labs") or {}
    downbeats_ms = []
    for row in parse_lab_rows(labs.get("downbeat", "")):
        try:
            ms = int(round(float(row[0]) * 1000.0))
            if ms >= 0:
                downbeats_ms.append(ms)
        except (ValueError, IndexError):
            continue

    beat_times = []
    meter_weights = Counter()
    raw_beats = []
    for row in parse_lab_rows(labs.get("beat", "")):
        try:
            t = float(row[0])
            beat_times.append(t)
            meter = f"{int(row[2])}/{int(row[3])}" if len(row) >= 4 else None
            raw_beats.append((t, meter))
        except (ValueError, IndexError):
            continue

    for i, (t, meter) in enumerate(raw_beats):
        if meter:
            nxt = raw_beats[i + 1][0] if i + 1 < len(raw_beats) else t + 0.5
            meter_weights[meter] += max(0.0, nxt - t)

    gaps = [b - a for a, b in zip(beat_times, beat_times[1:]) if b > a]
    bpm = round(60.0 / statistics.median(gaps), 2) if gaps else None
    meter_label = meter_weights.most_common(1)[0][0] if meter_weights else None

    chords = []
    for row in parse_lab_rows(labs.get("chord", "")):
        try:
            s_ms = max(0, int(round(float(row[0]) * 1000.0)))
            e_ms = max(0, int(round(float(row[1]) * 1000.0)))
            if e_ms > s_ms:
                chords.append({"start_ms": s_ms, "end_ms": e_ms, "label": row[2]})
        except (ValueError, IndexError):
            continue

    key_weights = Counter()
    duration_ms = int(round(float(result.get("duration_seconds") or 0.0) * 1000.0))
    for row in parse_lab_rows(labs.get("key", "")):
        try:
            t0 = float(row[0])
            t1 = float(row[1])
            key_weights[row[2]] += max(0.0, t1 - t0)
            duration_ms = max(duration_ms, int(round(t1 * 1000.0)))
        except (ValueError, IndexError):
            continue
    key_label = key_weights.most_common(1)[0][0] if key_weights else None

    sections = []
    for row in parse_lab_rows(labs.get("structure", "")):
        try:
            s_ms = max(0, int(round(float(row[0]) * 1000.0)))
            e_ms = max(0, int(round(float(row[1]) * 1000.0)))
            if e_ms > s_ms:
                sections.append({"start_ms": s_ms, "end_ms": e_ms, "label": row[2]})
        except (ValueError, IndexError):
            continue

    melody = []
    for row in parse_lab_rows(labs.get("melody_full", "")):
        try:
            s_ms = max(0, int(round(float(row[0]) * 1000.0)))
            e_ms = max(0, int(round(float(row[1]) * 1000.0)))
            pitch = int(round(float(row[2])))
            if e_ms > s_ms and 0 <= pitch <= 127:
                melody.append({"start_ms": s_ms, "end_ms": e_ms, "pitch": pitch})
        except (ValueError, IndexError):
            continue

    if duration_ms == 0 and audio_len_hint_ms > 0:
        duration_ms = audio_len_hint_ms

    return {
        "version": 1,
        "duration_ms": duration_ms,
        "bpm": bpm,
        "key_label": key_label,
        "meter_label": meter_label,
        "downbeats_ms": downbeats_ms,
        "chords": chords,
        "melody": melody,
        "sections": sections,
    }


def cuda_supports_bf16(torch):
    try:
        return torch.cuda.is_bf16_supported(including_emulation=False)
    except TypeError:
        return torch.cuda.get_device_capability()[0] >= 8 and torch.cuda.is_bf16_supported()


def make_handler(state):
    expected_token = os.environ.get("RYTM_SHEETSAGE_TOKEN", "").encode("utf-8")
    loopback_hosts = {"127.0.0.1", "localhost", "[::1]", "::1"}

    class Handler(BaseHTTPRequestHandler):
        timeout = 30

        def parse_request(self):
            if not super().parse_request():
                return False
            hosts = self.headers.get_all("Host", [])
            host = hosts[0].strip().lower() if len(hosts) == 1 else ""
            if host not in loopback_hosts:
                name, _, port = host.rpartition(":")
                host = name if port.isascii() and port.isdecimal() and name != "::1" else ""
            if "Origin" in self.headers or host not in loopback_hosts:
                self.close_connection = True
                self._send_json(403, {"ok": False, "error": "forbidden"})
                return False
            return True

        def log_message(self, format, *args):
            return

        def _send_json(self, status, payload):
            body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if self.path == "/health":
                self._send_json(
                    200,
                    {
                        "ok": True,
                        "model": "SheetSage2",
                        "revision": REVISION,
                        "device": state["device"],
                        "busy": state["lock"].locked(),
                        "threads": state["threads"],
                    },
                )
                return
            self._send_json(404, {"ok": False, "error": "not found"})

        def do_POST(self):
            if self.path != "/v1/transcribe":
                self.close_connection = True
                self._send_json(404, {"ok": False, "error": "not found"})
                return
            supplied_token = self.headers.get("X-Rytm-Sheetsage-Token", "").encode("utf-8")
            if expected_token and not hmac.compare_digest(supplied_token, expected_token):
                self.close_connection = True
                self._send_json(401, {"ok": False, "error": "unauthorized"})
                return
            content_type = self.headers.get("Content-Type", "").split(";", 1)[0].strip().lower()
            if not content_type.startswith(("application/octet-stream", "audio/")):
                self.close_connection = True
                self._send_json(415, {"ok": False, "error": "unsupported content type"})
                return
            try:
                length = int(self.headers.get("Content-Length", "0"))
            except ValueError:
                self.close_connection = True
                self._send_json(400, {"ok": False, "error": "invalid Content-Length"})
                return
            if length <= 0 or length > MAX_AUDIO_BYTES:
                self.close_connection = True
                self._send_json(400, {"ok": False, "error": "invalid audio payload size"})
                return
            if not state["lock"].acquire(blocking=False):
                self.close_connection = True
                self._send_json(503, {"ok": False, "busy": True, "error": "SheetSage2 is busy"})
                return
            try:
                audio_bytes = self.rfile.read(length)
                if len(audio_bytes) != length:
                    self._send_json(400, {"ok": False, "error": "truncated audio body"})
                    return
                t0 = time.perf_counter()
                try:
                    dtype = state["dtype"]
                    result = state["model"].transcribe(
                        audio_bytes,
                        output_dir=None,
                        dtype=dtype,
                        max_seconds=state["max_seconds"],
                    )
                    chart = extract_chart(result)
                    elapsed_ms = int(round((time.perf_counter() - t0) * 1000.0))
                    self._send_json(
                        200,
                        {
                            "ok": True,
                            "device": state["device"],
                            "elapsed_ms": elapsed_ms,
                            "chart": chart,
                        },
                    )
                except ValueError as exc:
                    self._send_json(400, {"ok": False, "error": str(exc)})
                except Exception as exc:
                    print(f"transcribe error: {exc}", file=sys.stderr, flush=True)
                    self._send_json(500, {"ok": False, "error": str(exc)})
            finally:
                state["lock"].release()

    return Handler


def main():
    parser = argparse.ArgumentParser(description="SheetSage2 loopback inference sidecar")
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=17862)
    parser.add_argument("--device", choices=["auto", "cpu", "cuda", "mps"], default="auto")
    parser.add_argument("--threads", type=int, default=0)
    parser.add_argument("--max-seconds", type=float, default=DEFAULT_MAX_SECONDS)
    parser.add_argument("--parent-pid", type=int, default=0)
    args = parser.parse_args()

    if not args.check:
        ensure_loopback(args.host)
        set_below_normal_priority()
        start_parent_watchdog(args.parent_pid)

    model_dir = Path(args.model_dir).resolve()
    os.environ.setdefault("PYTORCH_ENABLE_MPS_FALLBACK", "1")
    try:
        import torch
        from transformers import AutoConfig, AutoModel

        with (model_dir / "config.json").open(encoding="utf-8") as config_file:
            auto_map = json.load(config_file).get("auto_map")
        for auto_class in ("AutoConfig", "AutoModel"):
            reference = auto_map.get(auto_class) if isinstance(auto_map, dict) else None
            if not isinstance(reference, str) or "." not in reference or "--" in reference:
                raise ValueError(f"SheetSage2 requires local code for {auto_class}")
        if args.check:
            import mir_eval
            import numpy
            import pretty_midi
            import torchaudio

            AutoConfig.from_pretrained(
                str(model_dir), trust_remote_code=True, local_files_only=True
            )
            print(json.dumps({"ok": True}))
            return 0

        if args.threads > 0:
            torch.set_num_threads(args.threads)
        device = pick_device(args.device, torch)
        dtype = "bf16" if device == "cuda" and cuda_supports_bf16(torch) else "fp32"
        t0 = time.perf_counter()
        model = (
            AutoModel.from_pretrained(
                str(model_dir), trust_remote_code=True, local_files_only=True
            )
            .eval()
            .to(device)
        )
    except Exception as exc:
        print(json.dumps({"ok": False, "error": f"SheetSage2 local load failed: {exc}"}), file=sys.stderr)
        return 1
    load_s = time.perf_counter() - t0

    state = {
        "model": model,
        "dtype": dtype,
        "device": device,
        "threads": torch.get_num_threads(),
        "max_seconds": args.max_seconds,
        "lock": threading.Lock(),
    }
    class LoopbackServer(ThreadingHTTPServer):
        address_family = socket.AF_INET6 if ":" in args.host else socket.AF_INET

    server = LoopbackServer((args.host, args.port), make_handler(state))
    print(
        f"SheetSage2 ready on http://{args.host}:{args.port} device={device} "
        f"threads={state['threads']} load={load_s:.1f}s",
        flush=True,
    )
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    sys.exit(main())
