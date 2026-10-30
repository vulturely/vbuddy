# Local AI benchmark

Before FamBuddy runs AI on the device, `scripts/bench/local-ai.sh` measures what a given Raspberry Pi can do. It builds a pinned llama.cpp (`v0.8.0`) and downloads one model (Qwen2.5-1.5B-Instruct, 4-bit `Q4_K_M`, SHA-256 `6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e`, refused if it does not match) into a scratch folder (`~/ai-bench` by default). It installs nothing system-wide and does not touch the running FamBuddy.

Run it on the Pi as a normal user (needs `cmake`, `g++`, `curl`; about 10 minutes the first time):

```sh
bash scripts/bench/local-ai.sh
```

It prints the model and memory, the CPU temperature before and after, and `llama-bench` prompt-processing (`pp`) and generation (`tg`) speeds in tokens per second. Rough guide for spoken answers: generation at 8+ tokens/s feels responsive; below 4 tokens/s answers take tens of seconds. Delete the folder afterwards to reclaim about 1.5 GB.

Measured on a Pi 5 (4 GB): about 46 tokens/s prompt processing, 5.8 tokens/s generation and about 1 GiB of memory. FamBuddy now ships this model and runtime; see [On-device AI](local-ai.md).
