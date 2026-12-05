<div align="center">

# OpenANImates

<h3>Универсальный open-source движок личного 3D AI-компаньона в духе Ani от Grok (2025), но с современным агентским харнесом</h3>

<p>
<strong>Читать на других языках</strong><br>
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
<a href="#возможности">Возможности</a> ·
<a href="#быстрый-старт">Быстрый старт</a> ·
<a href="#модель-движений-openani-1">OpenANI-1</a> ·
<a href="#документация">Документация</a>
</p>

<!-- СЛОТ ПОД GIF-ДЕМКУ: положи запись в docs/assets/demo.gif и раскомментируй блок ниже -->
<!--
<p>
  <img src="docs/assets/demo.gif" alt="OpenANImates Demo" width="760">
</p>
-->

</div>

---

**OpenANImates** — локальный 3D AI-компаньон на Rust с прозрачным desktop-клиентом поверх окон, интерактивным CLI, Telegram-шлюзом и Android-клиентом. Подключай свои VRM/GLB-аватары и любые локальные или облачные LLM — компаньон двигается, говорит, помнит контекст и выполняет действия через изолированные MCP-инструменты.

## Возможности

- **Прозрачное 3D-окно поверх рабочего стола** — нативный click-through по силуэту на Linux (X11 и Wayland), Windows и macOS; режимы на рабочем столе, портретной карточки, PiP и полного экрана.
- **Реалтайм-физика и интерактивность** — рендер VRM 0.x/1.0 и GLB/glTF 2.0 с toon/PBR-шейдингом, самозатенением, HDR bloom, физикой юбок/плащей/волос, интерактивными колготками, IK конечностей и танцами (VRMA / Unity).
- **Нейросетевые движения OpenANI-1** — локальная генерация движений тела (30 fps) и 52 ARKit-блендшейпов лица от голоса, с учётом коллизий юбки и 3D-жестами (веса скачиваются автоматически с Hugging Face).
- **Современный агентский харнесс** — подключаемый **DSH SDK**, OpenAI-совместимый **HTTP(S)** или **stdio** с встроенными **MCP-инструментами** (управление аватаром/жестами, запуск программ ПК, снимки экрана, общая личная Markdown-память).
- **Голос, липсинк и разговор без кнопки** — потоковые STT/TTS (Silero, ESpeech или любой OpenAI-совместимый API), формантный липсинк и полнодуплексный режим с AEC3 + VAD.
- **Единый агент в нескольких каналах** — одна личность и общая память между Desktop, CLI и Telegram (текст, голосовые и видеокружки с липсинком).

## Быстрый старт

### Требования

- **Rust** (edition 2021)
- Для сборки на Linux: заголовки X11/Wayland и ALSA (`libasound2-dev` / `alsa-lib`)
- Опционально для локальной модели **OpenANI-1**: Python 3.10+ с `torch`, `numpy`, `scipy`, `safetensors`

### Сборка и запуск

```bash
git clone https://github.com/howdeploy/OpenANImates.git
cd OpenANImates

# Desktop 3D-компаньон
cargo run --release --features desktop --bin openanimates-desktop

# Интерактивный CLI
cargo run --release -- --preset ani
```

При первом запуске **OpenANI-1** скрипт `models/openani-1/openani_producer.py` автоматически скачает `openani-1-body.safetensors` (~119 МБ) и `openani-1-face.safetensors` (~22 МБ) с [howdeploy/OpenANI-1](https://huggingface.co/howdeploy/OpenANI-1) (переопределяется через `OPENANI_HF_REPO`).

## Модель движений OpenANI-1

OpenANI-1 — 4-шаговая flow-matching модель (`36.59M` параметров) для реалтайм-анимации на GPU и CPU:

| Компонент / Режим | Параметры | Задержка / кадр | Скорость | Пик VRAM |
|---|---:|---:|---:|---:|
| Body + AE (RTX 4060) | 30.96M | **2.00 мс** | **500.3 FPS** | 153.2 МБ |
| Body + Face ARKit (RTX 4060) | 36.59M | **3.13 мс** | **320.0 FPS** | 153.2 МБ |
| Body + AE (CPU) | 30.96M | **3.53 мс** | **283.3 FPS** | — |
| Body + Face ARKit (CPU) | 36.59M | **5.29 мс** | **189.0 FPS** | — |

- **Веса и полные бенчмарки:** [huggingface.co/howdeploy/OpenANI-1](https://huggingface.co/howdeploy/OpenANI-1) · [models/openani-1/README.md](models/openani-1/README.md)
- **Протокол продюсера и диагностика:** [docs/openani.ru.md](docs/openani.ru.md)

## Документация

| Гайд | Что внутри |
| --- | --- |
| [**Десктоп, управление и рендер**](docs/desktop.ru.md) | Прозрачное click-through окно, управление, PBR/toon-материалы, тени, bloom, `inspect-model` и `bench-frame` |
| [**Протокол OpenANI-1**](docs/openani.ru.md) | NDJSON stdio протокол, профили коллизий юбки, standing arms, `probe-openani` |
| [**Харнесс агента, DSH SDK и память**](docs/harness-and-memory.ru.md) | DSH SDK / HTTP(S) / stdio, MCP-серверы аватара/лаунчера/памяти, общая личная память, сборка portable-бандла |
| [**Аватары, гардероб и танцы**](docs/avatars-and-dances.ru.md) | Профили, пакеты аватаров, `extras.openanimates` (`skirt`, `stockings`, `hair`), каталоги танцев VRMA и Unity |
| [**Голос, липсинк и дуплекс**](docs/voice.ru.md) | Silero / ESpeech / OpenAI STT и TTS, push-to-talk, формантный липсинк, разговор без кнопки (AEC3 + Earshot) |
| [**Telegram-шлюз**](docs/telegram.ru.md) | Настройка `openanimates-telegram`, команды, голосовые и видеокружки 512×512 с липсинком |
| [**Android-клиент (EN)**](android/README.md) | Сборка ARM64 и настройка мобильного клиента |

### Архитектура и спецификации (EN)

- [docs/behavior.md](docs/behavior.md) — автомат состояний и тайминги реакций
- [docs/cleanroom_physics_spec.md](docs/cleanroom_physics_spec.md) — архитектура физики ткани, волос и коллайдеров
- [docs/skirt_solver_spec.md](docs/skirt_solver_spec.md) — спецификация солвера юбки
- [docs/parity.md](docs/parity.md) — кросс-платформенный паритет

## Лицензия

- Исходный код **OpenANImates**: [MIT License](LICENSE).
- Веса и инференс-пакет **OpenANI-1**: [Apache License 2.0](models/openani-1/LICENSE) (см. [NOTICE](models/openani-1/NOTICE)).
- Пользовательские аватары, пакеты танцев и сторонние зависимости сохраняют свои лицензии.
