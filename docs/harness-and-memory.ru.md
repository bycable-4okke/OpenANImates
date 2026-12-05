# Харнесс агента, DSH SDK и личная память

OpenANImates отделяет 3D-компаньона от движка диалога. Поддерживаются **DSH SDK** (дуплексный агентский харнесс с MCP-инструментами), **HTTP(S)** Chat Completions (SSE-стриминг или JSON) и **Программа (stdio)** JSON Lines.

## HTTP(S) и Stdio

Для **HTTP(S)** укажите URL `/v1/chat/completions` и модель; для Bearer-токена задайте `OPENANIMATES_API_KEY`.
Для **stdio** каждая реплика отправляется одной строкой JSON (`model`, `messages`) в stdin и читается одной строкой JSON (`choices[0].message.content`) из stdout.

## DSH SDK (агентский харнесс)

Новые профили Desktop, CLI и Telegram по умолчанию используют **DSH SDK**:
- **Провайдер SDK** (например `deepseek-official`).
- **Совместимый API** (любой локальный или удалённый `/v1`, ключ в настройках на запуск или `OPENANIMATES_DSH_API_KEY`).
- **Маршрут GPT (`"route":"gpt"`):** авторизация через панель аккаунта DSH (**Открыть управление аккаунтом DSH** или `openanimates dsh-account PROFILE.json`).

Проверка подключения без запуска чата:

```sh
openanimates probe-dsh PROFILE.json
openanimates probe-turn /absolute/profile.json --text "Расскажи про облака."
```

### Встроенные MCP-инструменты

1. **`avatar` (управление моделью):** `avatar_state` и `avatar_apply` (`outfit`, `hair`, `pose`, `reaction`, `gesture` для 3D-жестов OpenANI-1).
2. **Снимок экрана и лаунчер ПК (Linux Desktop):**
   - `/экран` или кнопка **Спросить со снимком экрана** прикладывает свежий кадр монитора к запросу.
   - `desktop_launcher` (включается в **Харнесс → Плагины → Плагины агента**) позволяет агенту запускать настроенные приложения Linux (`~/.config/OpenANImates/desktop-apps.json`).
   - Каналы агентских сессий (`dsh.agent_channels`): `/агенты`, `/агент ИМЯ`, `/передай ИМЯ: текст`.

## Общая личная память (`ani-memory`)

По умолчанию **выключена**. Включается в **Харнесс → Плагины** (отдельно для **Памяти компаньона** и **Памяти агента / LLM Wiki**):

```json
{"memory":{"enabled":true,"desktop":true,"telegram_ids":[],"repo":"/absolute/private/companion-notes"}}
```

- Прямые команды работают с любым харнессом: **Запомни: ...**, **Вспомни ...**, **Покажи заметки**, вето **не запоминай / не сохраняй / не записывай**.
- В штатном DSH регистрируются 5 MCP-инструментов (`memory_search`, `memory_list`, `memory_read`, `memory_note`, `memory_topic`) поверх приватного Unix-сокета / именованного канала (до 24 вызовов за ход).
- Хранилище — обычные Markdown-файлы (`raw-*.md`, `topic-*.md`, `archive-*.md`) с блокировкой `.openanimates.lock`.

## Сборка portable-бандла

```sh
cargo build --offline --locked --release --features desktop,packages --bins
python3 tools/package-runtime.py --platform linux --rust-dir target/release \
  --node-dir /build/node-linux --dsh-dir /build/sdk-deploy \
  --dsh-license /build/sdk-legal --rust-notices /build/rust-notices.txt \
  --out OpenANImates-linux.tar.gz
```
