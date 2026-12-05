# Voice, Lip-Sync & Hands-Free Duplex

## Speech Synthesis (TTS) & Recognition (STT)

Configure providers in **Настройки → Голос и микрофон**:
- **Silero · v5_ru** — local loopback service on port `8765` (`systemctl --user start animates-speech.service`).
- **ESpeech · Маша** — local loopback service on port `8766` (`systemctl --user start animates-espeech.service`).
- **Custom HTTP(S)** — OpenAI-compatible `/v1/audio/transcriptions` (STT) and `/v1/audio/speech` (TTS, `response_format: wav`).

### CLI Usage

```sh
export OPENANIMATES_STT_URL=http://127.0.0.1:8080/v1/audio/transcriptions
export OPENANIMATES_STT_MODEL=whisper-1
export OPENANIMATES_TTS_URL=http://127.0.0.1:8080/v1/audio/speech
export OPENANIMATES_TTS_MODEL=tts-1
export OPENANIMATES_TTS_VOICE=alloy

cargo run --locked -- transcribe recording.wav
cargo run --locked -- synthesize reply.wav 'Привет!'
```

Optional keys: `OPENANIMATES_STT_KEY`, `OPENANIMATES_TTS_KEY`. Optional word hint: `OPENANIMATES_STT_PROMPT` (or `speech.stt_prompt`). WAV support covers RIFF PCM16, 1–2 channels, 8–192 kHz, up to 16 MiB.

## Desktop Controls & Push-to-Talk

- **Right Alt:** tap to open centered text input; tap again to send; hold 200 ms+ to record voice and release to transcribe.
- **F9:** record while focused.
- Sentences stream into TTS as they complete, prefetching up to one WAV ahead. Pressing mic or sending a new message interrupts playback immediately.

## Formant Lip-Sync

Desktop speech and Telegram video notes analyze WAV energy and the first two vocal resonances every 20 ms to drive five vowel morphs (`aa`, `ih`, `ou`, `ee`, `oh`, VRM 1.0/0.x bindings, or fallback `jawOpen` / `jaw` joint) plus subtle head and chest motion.

```sh
openanimates inspect-speech character.vrm reply.wav --time-ms 0,120,340,850
```

## Hands-Free Duplex Conversation

Enable **Разговор без кнопки** in desktop chat or speech settings. The capture worker mixes timestamped digital copies of outgoing speech and dance audio, runs a linear acoustic path estimate + [Sonora](https://github.com/dignifiedquire/sonora) WebRTC AEC3 residual echo gate + [Earshot](https://github.com/pykeio/earshot) VAD (10 ms mono blocks at 16 kHz, 480 ms pre-roll, 420 ms silence end-of-turn, 30 s max utterance).

Test duplex DSP headlessly on recorded WAV pairs:

```sh
cargo run --release --locked --features duplex -- probe-duplex far.wav microphone.wav
openanimates probe-duplex far.wav microphone.wav --segments-dir new-utterances --trace
```
