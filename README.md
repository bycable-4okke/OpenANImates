<div align="center">

# OpenANImates

<h3>Open-source 3D AI companion engine inspired by Grok's Ani (2025) — rebuilt with a modern agentic harness</h3>

<p>
<strong>Read this in other languages</strong><br>
<a href="README.md">🇺🇸 English</a> ·
<a href="README.ru.md">🇷🇺 Русский</a>
</p>

<p>
<img alt="Rust" src="https://img.shields.io/badge/Rust-2021-DEA584?style=flat-square&logo=rust&logoColor=white">
<a href="https://huggingface.co/howdeploy/OpenANI-1"><img alt="OpenANI-1 Weights" src="https://img.shields.io/badge/Hugging%20Face-OpenANI--1-FFD21E?style=flat-square&logo=huggingface&logoColor=black"></a>
<a href="https://github.com/howdeploy/OpenANImates/releases/tag/0.0.1"><img alt="Version" src="https://img.shields.io/badge/release-0.0.1--alpha-22D3EE?style=flat-square"></a>
<a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-3FB950?style=flat-square"></a>
</p>

<p>
<a href="#highlights">Highlights</a> ·
<a href="#quick-start">Quick Start</a> ·
<a href="#openani-1-motion-model">OpenANI-1</a> ·
<a href="#documentation">Documentation</a>
</p>

<!-- DEMO GIF SLOT: drop your recording at docs/assets/demo.gif and uncomment below -->
<!--
<p>
  <img src="docs/assets/demo.gif" alt="OpenANImates Demo" width="760">
</p>
-->

</div>

---

**OpenANImates** is a local-first Rust 3D companion engine with a transparent click-through desktop client, an interactive CLI, a Telegram gateway, and an Android client. Bring your own VRM/GLB avatars, choose any local or cloud LLM, and let your companion move, speak, remember, and act through scoped MCP tools.

## Highlights

- **Transparent click-through 3D desktop** — native silhouette passthrough on Linux (X11 & Wayland), Windows, and macOS; overlay, PiP, fullscreen, and holographic card window modes.
- **Real-time avatar physics & interaction** — VRM 0.x/1.0 & GLB/glTF 2.0 renderer with toon/PBR shading, self-shadows, HDR bloom, multi-layer cloth/skirt & hair simulation, tearable stockings, limb IK, and Unity/VRMA dance playback.
- **OpenANI-1 neural motion** — real-time 30 fps body + 52-channel ARKit facial animation driven by speech audio, garment collision profiles, and 3D gesture presets (weights auto-downloaded from Hugging Face).
- **Modern agentic harness** — pluggable **DSH SDK**, OpenAI-compatible **HTTP(S)**, or **stdio** backends with built-in **MCP tools** for avatar outfits/reactions/gestures, desktop app launching, screen context, and shared personal Markdown memory.
- **Voice, lip-sync & hands-free duplex** — streaming TTS/STT (Silero, ESpeech, or any OpenAI-compatible API), formant vowel lip-sync, and full-duplex AEC3 + VAD conversation.
- **Multi-channel continuity** — share the same agent identity and personal memory across Desktop, CLI, and Telegram (text, voice, and lip-synced video circles).

## Quick Start

### Prerequisites

- **Rust** toolchain (edition 2021)
- Linux desktop builds: X11/Wayland & ALSA dev headers (`libasound2-dev` / `alsa-lib`)
- Optional for **OpenANI-1** local motion: Python 3.10+ with `torch`, `numpy`, `scipy`, `safetensors`

### Build & Run

```bash
git clone https://github.com/howdeploy/OpenANImates.git
cd OpenANImates

# Desktop 3D companion
cargo run --release --features desktop --bin openanimates-desktop

# Interactive CLI
cargo run --release -- --preset ani
```

On first launch of **OpenANI-1**, `models/openani-1/openani_producer.py` automatically downloads `openani-1-body.safetensors` (~119 MB) and `openani-1-face.safetensors` (~22 MB) from [howdeploy/OpenANI-1](https://huggingface.co/howdeploy/OpenANI-1) (override with `OPENANI_HF_REPO`).

## OpenANI-1 Motion Model

OpenANI-1 is a 4-step latent flow-matching model (`36.59M` total params) running locally in real time on both GPU and CPU:

| Component / Mode | Params | Latency / Frame | Throughput | Peak VRAM |
|---|---:|---:|---:|---:|
| Body + AE (RTX 4060) | 30.96M | **2.00 ms** | **500.3 FPS** | 153.2 MB |
| Body + Face ARKit (RTX 4060) | 36.59M | **3.13 ms** | **320.0 FPS** | 153.2 MB |
| Body + AE (CPU) | 30.96M | **3.53 ms** | **283.3 FPS** | — |
| Body + Face ARKit (CPU) | 36.59M | **5.29 ms** | **189.0 FPS** | — |

- **Weights & full benchmarks:** [huggingface.co/howdeploy/OpenANI-1](https://huggingface.co/howdeploy/OpenANI-1) · [models/openani-1/README.md](models/openani-1/README.md)
- **Producer protocol & diagnostics:** [docs/openani.md](docs/openani.md)

## Documentation

| Guide | What it covers |
| --- | --- |
| [**Desktop, Controls & Rendering**](docs/desktop.md) | Transparent click-through window, controls, PBR/toon materials, self-shadows, bloom, `inspect-model` & `bench-frame` |
| [**OpenANI-1 Motion Producer**](docs/openani.md) | NDJSON stdio wire protocol, garment collision profiles, standing arms, `probe-openani` |
| [**Agent Harness, DSH SDK & Memory**](docs/harness-and-memory.md) | DSH SDK / HTTP(S) / stdio adapters, avatar/desktop/memory MCP servers, shared personal notes, portable runtime packaging |
| [**Avatars, Wardrobe & Dances**](docs/avatars-and-dances.md) | Profiles, portable avatar packages, `extras.openanimates` roles (`skirt`, `stockings`, `hair`), VRMA & Unity dance catalogs |
| [**Voice, Lip-Sync & Duplex**](docs/voice.md) | Silero / ESpeech / OpenAI STT & TTS, push-to-talk, formant lip-sync, AEC3 + Earshot hands-free mode |
| [**Telegram Gateway**](docs/telegram.md) | `openanimates-telegram` setup, commands, voice & 512×512 lip-synced video circles, checkpoint recovery |
| [**Android Client**](android/README.md) | ARM64 packaging and touch client setup |

### Architecture & Design Specs

- [docs/behavior.md](docs/behavior.md) — interaction state machine and timing rules
- [docs/cleanroom_physics_spec.md](docs/cleanroom_physics_spec.md) — cloth, hair & collider physics architecture
- [docs/skirt_solver_spec.md](docs/skirt_solver_spec.md) — skirt solver and garment-fit specification
- [docs/parity.md](docs/parity.md) — cross-platform parity notes

## License

- **OpenANImates** source code: [MIT License](LICENSE).
- **OpenANI-1** model weights & inference package: [Apache License 2.0](models/openani-1/LICENSE) (see [NOTICE](models/openani-1/NOTICE)).
- User-supplied avatars, dance packages, and third-party dependencies retain their own licenses.
