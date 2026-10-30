#!/usr/bin/env bash
# Measures on-device AI on this Raspberry Pi before FamBuddy picks a model
# (docs/local-ai-benchmark.md). Builds a pinned llama.cpp and downloads one
# checksum-pinned model into a scratch folder; installs nothing system-wide and
# does not touch the running FamBuddy. Usage: bash local-ai.sh [folder]
set -euo pipefail
LLAMA_TAG=v0.8.0
MODEL_URL=https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf
MODEL_SHA256=6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e
dir=${1:-$HOME/ai-bench}

[[ "$(uname -m)" == aarch64 ]] || {
  echo 'Use 64-bit Raspberry Pi OS.' >&2
  exit 1
}
for tool in cmake g++ curl sha256sum tar; do
  command -v "$tool" >/dev/null || {
    echo "Install $tool first." >&2
    exit 1
  }
done
mkdir -p "$dir"
cd "$dir"
fetch() {
  curl --fail --show-error --silent --location --proto '=https' --proto-redir '=https' \
    --tlsv1.2 --retry 3 "$1" --output "$2"
}
if [[ ! -x build/bin/llama-bench ]]; then
  fetch "https://github.com/ggml-org/llama.cpp/archive/refs/tags/$LLAMA_TAG.tar.gz" llama.tar.gz
  echo "llama.cpp $LLAMA_TAG source sha256: $(sha256sum llama.tar.gz | cut -d' ' -f1)"
  rm -rf src && mkdir src
  tar --extract --gzip --file llama.tar.gz --directory src --strip-components=1
  cmake -S src -B build -DCMAKE_BUILD_TYPE=Release -DGGML_NATIVE=ON -DLLAMA_CURL=OFF \
    -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_SERVER=OFF
  cmake --build build --parallel "$(nproc)" --target llama-bench
fi
model=model.gguf
if [[ ! -f "$model" ]] || ! echo "$MODEL_SHA256  $model" | sha256sum --check --status; then
  fetch "$MODEL_URL" "$model.part"
  echo "$MODEL_SHA256  $model.part" | sha256sum --check --strict
  mv "$model.part" "$model"
fi
temperature() { vcgencmd measure_temp 2>/dev/null || echo "temp=unknown"; }
echo "== $(tr -d '\0' </proc/device-tree/model 2>/dev/null || echo unknown) · $(nproc) cores"
free -h | sed -n 1,2p
echo "before: $(temperature)"
# Prompt processing (pp) and generation (tg) speed: tokens per second, 4 threads.
./build/bin/llama-bench -m "$model" -t "$(nproc)" -p 128 -n 128 -r 3
echo "after: $(temperature)"
grep -E 'MemAvailable' /proc/meminfo
