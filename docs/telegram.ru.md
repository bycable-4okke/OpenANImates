# Telegram-шлюз (`openanimates-telegram`)

`openanimates-telegram` — отдельный long-polling бинарник. Для каждого разрешённого приватного чата хранится своё состояние персонажа, наряд и история диалога.

## Настройка и запуск

```sh
export OPENANIMATES_TELEGRAM_TOKEN="<bot-token>"
export OPENANIMATES_TELEGRAM_ALLOWED="<your-telegram-user-id>"
export OPENANIMATES_TELEGRAM_STATE="/path/to/private-directory/telegram-state.json"

# Опционально для HTTP-провайдера (по умолчанию используется DSH):
export OPENANIMATES_CHAT_HARNESS=http
export OPENANIMATES_CHAT_URL=http://127.0.0.1:8080/v1/chat/completions
export OPENANIMATES_CHAT_MODEL=my-installed-model

cargo run --locked --features desktop --bin openanimates-telegram
```

- `OPENANIMATES_TELEGRAM_PROFILE` задаёт отдельный профиль аватара/гардероба/DSH/голоса для шлюза.
- `--once` обрабатывает одну пачку апдейтов и завершается.

## Команды и медиа-ответы

| Ввод | Ответ / эффект |
| --- | --- |
| `/outfit`, `/hair` | Список вариантов и текущий выбор |
| `/outfit 04`, `/hair pink` | Смена наряда / цвета волос |
| Фраза про смену одежды | Тихая смена образа |
| Текстовое сообщение | Текстовый ответ с учётом текущего образа и контекста |
| Голосовое или `/voice ТЕКСТ` | Голосовой ответ (Ogg/Opus) |
| `/circle` | Двухсекундный видеокружок с показом образа |
| `/circle ТЕКСТ` | Квадратный видеокружок 512×512 30 fps (H.264/AAC) с озвучкой и липсинком (до 59 с) |

Явные просьбы (**ответь голосом**, **пришли кружок**, **ответь текстом**) автоматически выбирают формат ответа. Для кодирования медиа требуется `ffmpeg` в `PATH` (`libopus`, `aac`, `libx264`).

## Восстановление доставки

Шлюз сохраняет чекпоинты доставки. Если связь оборвалась на неподтверждённой отправке, остановите шлюз и выполните:

```sh
openanimates-telegram --resolve UPDATE_ID sent
openanimates-telegram --resolve UPDATE_ID retry
```
