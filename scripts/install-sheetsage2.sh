#!/usr/bin/env bash
set -euo pipefail

os=$(uname -s)
arch=$(uname -m)
case "$os" in
    Darwin) install_root="$HOME/Library/Application Support/LocalTools/SheetSage2" ;;
    *) install_root="${XDG_DATA_HOME:-$HOME/.local/share}/LocalTools/SheetSage2" ;;
esac

backend=auto
detect_only=0
non_interactive=0
seed_model_dir=
reuse_python=
port=17862
threads=0
while (($#)); do
    case "$1" in
        --detect-only) detect_only=1; shift ;;
        --non-interactive) non_interactive=1; shift ;;
        --backend|--install-root|--seed-model-dir|--reuse-python|--port|--threads)
            if (($# < 2)); then printf 'Missing value for %s\n' "$1" >&2; exit 2; fi
            case "$1" in
                --backend) backend=$2 ;;
                --install-root) install_root=$2 ;;
                --seed-model-dir) seed_model_dir=$2 ;;
                --reuse-python) reuse_python=$2 ;;
                --port) port=$2 ;;
                --threads) threads=$2 ;;
            esac
            shift 2
            ;;
        *) printf 'Unknown option %s\n' "$1" >&2; exit 2 ;;
    esac
done

case "$backend" in auto|cu128|cu126|mps|cpu|skip) ;; *) echo "Unknown backend $backend" >&2; exit 2 ;; esac
if [[ ! $port =~ ^[0-9]{1,5}$ || ! $threads =~ ^[0-9]{1,2}$ ]] ||
   ((10#$port < 1 || 10#$port > 65535 || 10#$threads > 32)); then
    echo 'Port must be 1-65535 and threads must be 0-32.' >&2
    exit 2
fi
port=$((10#$port))
threads=$((10#$threads))
if [[ $backend == skip && $detect_only == 0 ]]; then
    echo 'SheetSage2 installation skipped.'
    exit 0
fi

base_python=()
version_check='import sys; sys.exit(not ((3, 10) <= sys.version_info[:2] <= (3, 12)))'
if [[ -n $reuse_python ]]; then
    if ! command -v "$reuse_python" >/dev/null 2>&1; then
        echo "Python interpreter not found: $reuse_python" >&2
        exit 1
    fi
    base_python=("$reuse_python")
else
    for candidate in 'py -3.12' 'py -3.11' 'py -3.10' python3.12 python3.11 python3.10 python python3; do
        read -r -a probe_python <<< "$candidate"
        if command -v "${probe_python[0]}" >/dev/null 2>&1 &&
           "${probe_python[@]}" -I -c "$version_check" >/dev/null 2>&1; then
            base_python=("${probe_python[@]}")
            break
        fi
    done
    if ((${#base_python[@]} == 0)) && ((detect_only)); then
        for candidate in python3 python; do
            if command -v "$candidate" >/dev/null 2>&1; then
                base_python=("$candidate")
                break
            fi
        done
    fi
    if ((${#base_python[@]} == 0)); then
        echo 'SheetSage2 requires Python 3.10-3.12 (numpy<2).' >&2
        exit 1
    fi
fi
report=$("${base_python[@]}" -I - "$os" "$arch" "$install_root" <<'PY'
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

os_name, arch, install_root = sys.argv[1:]
os_name = {"Darwin": "macos", "Linux": "linux"}.get(os_name, os_name.lower())
arch = {"arm64": "aarch64", "amd64": "x86_64"}.get(arch, arch)

def probe(*args):
    try:
        return subprocess.check_output(args, text=True, stderr=subprocess.DEVNULL, timeout=1.5)
    except (OSError, subprocess.SubprocessError):
        return ""

def ram_mb():
    if os_name == "macos":
        value = probe("sysctl", "-n", "hw.memsize").strip()
        return int(value) // 1048576 if value.isdecimal() else 0
    if os_name == "linux":
        for line in Path("/proc/meminfo").read_text().splitlines():
            if line.startswith("MemTotal:"):
                return int(line.split()[1]) // 1024
    return 0

root = Path(install_root).expanduser().absolute()
existing = next((path for path in (root, *root.parents) if path.is_dir()), None)
disk = shutil.disk_usage(existing).free // 1048576 if existing else None
cores = os.cpu_count() or 1
ram = ram_mb()
gpus = []
apple = os_name == "macos" and arch == "aarch64"
if apple:
    gpus.append({"name": "Apple Silicon", "vendor": "apple_silicon"})
best_major = 0
for line in probe("nvidia-smi", "--query-gpu=name,memory.total,compute_cap",
                  "--format=csv,noheader,nounits").splitlines():
    parts = [part.strip() for part in line.rsplit(",", 2)]
    if len(parts) != 3:
        continue
    name, vram, capability = parts
    gpu = {"name": name, "vendor": "nvidia"}
    if vram.isdecimal():
        gpu["vram_mb"] = int(vram)
    cc = capability.split(".")
    if len(cc) == 2 and all(part.isdecimal() for part in cc):
        gpu["compute_capability"] = [int(part) for part in cc]
        if gpu.get("vram_mb", 4000) >= 4000:
            best_major = max(best_major, int(cc[0]))
    gpus.append(gpu)
if not gpus and os_name == "linux":
    for card in sorted(Path("/sys/class/drm").glob("card*")):
        if not card.name[4:].isdecimal():
            continue
        vendor_path = card / "device/vendor"
        if vendor_path.is_file():
            vendor = {"0x10de": "nvidia", "0x1002": "amd", "0x8086": "intel"}.get(
                vendor_path.read_text().strip(), "other")
            gpus.append({"name": f"{vendor} {card.name}", "vendor": vendor})

if 0 < ram < 7168 or (disk is not None and disk < 5120):
    recommended = "skip"
elif apple:
    recommended = "mps"
elif best_major >= 10:
    recommended = "cu128"
elif best_major >= 7:
    recommended = "cu126"
else:
    recommended = "cpu"

print(json.dumps(dict(os=os_name, arch=arch, logical_cores=cores, total_ram_mb=ram,
                      free_disk_mb=disk, gpus=gpus, recommended_backend=recommended,
                      recommended_threads=max(2, min(8, cores // 2))), indent=2))
PY
)
if ((detect_only)); then
    printf '%s\n' "$report"
    exit 0
fi
read -r recommended recommended_threads < <("${base_python[@]}" -I -c 'import json,sys; r=json.loads(sys.argv[1]); print(r["recommended_backend"], r["recommended_threads"])' "$report")
requested_backend=$backend
if [[ $backend == auto ]]; then
    backend=$recommended
    if ((!non_interactive)) && [[ -t 0 ]]; then
        printf '%s\n' "$report"
        choices=cpu/skip
        case "$os:$arch" in
            Darwin:arm64) choices="mps/$choices" ;;
            Linux:*) choices="cu128/cu126/$choices" ;;
        esac
        printf 'SheetSage2 backend (%s) [%s]: ' "$choices" "$recommended"
        read -r choice
        backend=${choice:-$recommended}
    fi
fi
case "$backend" in
    skip) echo 'SheetSage2 installation skipped.'; exit 0 ;;
    cu128|cu126)
        if [[ $os != Linux ]]; then echo 'CUDA requires Linux in this installer.' >&2; exit 2; fi
        device=cuda
        ;;
    mps)
        if [[ $os:$arch != Darwin:arm64 ]]; then echo 'MPS requires Apple Silicon.' >&2; exit 2; fi
        device=mps
        ;;
    cpu) device=cpu ;;
    *) echo "Unknown backend $backend" >&2; exit 2 ;;
esac
if [[ -n $reuse_python && $requested_backend == auto ]]; then device=auto; fi
if ((threads == 0)); then threads=$recommended_threads; fi

revision=fc5537d158e6045d5f45b3410c831fce638ca4c1
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
mkdir -p -- "$install_root"
install_root=$(cd -- "$install_root" && pwd -P)
data_dir="$install_root/data"
model_dir="$install_root/models/SheetSage2"
server="$install_root/server.py"
mkdir -p -- "$data_dir" "$model_dir"
cp -- "$script_dir/sheetsage2_server.py" "$server"
if [[ ! -f $model_dir/config.json || ! -f $model_dir/model.safetensors ]]; then
    if [[ -n $seed_model_dir && -f $seed_model_dir/model.safetensors ]]; then
        cp -R -- "$seed_model_dir/." "$model_dir"
    fi
fi

if [[ -n $reuse_python ]]; then
    python_path=$(command -v "$reuse_python")
    if [[ $python_path != /* ]]; then python_path="$PWD/$python_path"; fi
else
    python_path="$install_root/venv/bin/python"
    if [[ ! -x $python_path ]]; then
        "${base_python[@]}" -I -m venv "$install_root/venv"
    fi
    if ! "$python_path" -I -c "$version_check"; then
        echo "SheetSage2 requires Python 3.10-3.12 (numpy<2). Replace the incompatible venv at $install_root/venv." >&2
        exit 1
    fi
    torch_index=()
    case "$os:$backend" in
        Linux:cu128|Linux:cu126|Linux:cpu)
            torch_index=(--index-url "https://download.pytorch.org/whl/$backend")
            ;;
    esac
    "$python_path" -I -m pip install --force-reinstall "${torch_index[@]}" 'torch==2.8.0' 'torchaudio==2.8.0'
    "$python_path" -I -m pip install --index-url https://pypi.org/simple 'transformers==4.45.2' 'numpy<2' 'scipy==1.13.1' 'mir_eval==0.8.2' 'pretty_midi==0.2.10' 'huggingface_hub==0.36.0' 'safetensors==0.5.3' 'einops' 'mido==1.3.3' 'setuptools==78.1.1'
fi

if [[ ! -f $model_dir/config.json || ! -f $model_dir/model.safetensors ]]; then
    "$python_path" -I -c 'import sys; from huggingface_hub import snapshot_download; snapshot_download("sheet-sage/SheetSage2", revision=sys.argv[1], local_dir=sys.argv[2])' "$revision" "$model_dir"
fi

"$python_path" -I "$server" --check --model-dir "$model_dir"

"$python_path" -I - "$data_dir/settings.json" "$python_path" "$server" "$model_dir" "$revision" "$port" "$device" "$threads" <<'PY'
import json
import sys
from pathlib import Path

output, python, server, model_dir, revision, port, device, threads = sys.argv[1:]
path = Path(output)
temp = path.with_suffix(".tmp")
temp.write_text(json.dumps(dict(
    python=python, server=server, model_dir=model_dir, model_name=f"SheetSage2 ({revision[:7]})",
    endpoint=f"http://127.0.0.1:{port}", device=device, threads=int(threads), license="CC BY-NC 4.0",
), indent=2) + "\n", encoding="utf-8")
temp.replace(path)
print(f"Installed SheetSage2 settings at {path}")
PY
