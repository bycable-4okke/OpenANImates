# Telegram Gateway (`openanimates-telegram`)

`openanimates-telegram` is a standalone long-polling executable that keeps each authorized private chat's companion state separate from the desktop client and other chats.

## Setup & Launch

```sh
export OPENANIMATES_TELEGRAM_TOKEN="<bot-token>"
export OPENANIMATES_TELEGRAM_ALLOWED="<your-telegram-user-id>"
export OPENANIMATES_TELEGRAM_STATE="/path/to/private-directory/telegram-state.json"

# Optional HTTP provider override (new profiles default to DSH):
export OPENANIMATES_CHAT_HARNESS=http
export OPENANIMATES_CHAT_URL=http://127.0.0.1:8080/v1/chat/completions
export OPENANIMATES_CHAT_MODEL=my-installed-model

cargo run --locked --features desktop --bin openanimates-telegram
```

- Set `OPENANIMATES_TELEGRAM_PROFILE` for a gateway-specific avatar/wardrobe/DSH/speech profile.
- The state directory must exist; the gateway locks its store to prevent duplicate pollers.
- Use `--once` to process a single batch and exit.

## Commands & Media Replies

| Input | Reply / Effect |
| --- | --- |
| `/outfit`, `/hair` | List choices and show active selection |
| `/outfit 04`, `/hair pink` | Save selection and confirm |
| Natural-language outfit request | Change outfit quietly |
| Text message | Text reply with current chat appearance & context |
| Voice message or `/voice TEXT` | Ogg/Opus voice reply |
| `/circle` | Silent 2-second outfit preview video note |
| `/circle TEXT` | Square 512×512 30 fps H.264/AAC video note with lip-synced TTS (up to 59 s) |

Explicit Russian delivery cues (**ответь голосом**, **пришли кружок**, **ответь текстом**) switch reply format automatically. Media encoding requires `ffmpeg` on `PATH` with `libopus`, `aac`, and `libx264`.

## Delivery Checkpoints & Recovery

The gateway persists accepted updates and prepared replies before synthesis/delivery, checkpointing each confirmed part. If a connection drops mid-send, stop the gateway and resolve manually:

```sh
openanimates-telegram --resolve UPDATE_ID sent
openanimates-telegram --resolve UPDATE_ID retry
```

## Headless Media Test

```sh
cargo test --locked --features desktop --test telegram -- --ignored
```
