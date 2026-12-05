# Agent Harness, DSH SDK & Personal Memory

OpenANImates separates the 3D companion from the dialogue engine. Choose between **DSH SDK** (duplex JSON-RPC agent harness with MCP tools), **HTTP(S)** Chat Completions (streaming SSE or full JSON), or **Program (stdio)** JSON Lines.

## HTTP(S) & Stdio Adapters

### HTTP(S)

```text
harness http
endpoint http://127.0.0.1:8080/v1/chat/completions
model my-installed-model
ask Привет!
wait
```

Set `OPENANIMATES_API_KEY` for Bearer auth on remote HTTPS endpoints. Disable streaming with `"streaming": false` if your server rejects SSE.

### Stdio

Select `harness stdio` and `executable /absolute/path/to/program`. Each turn writes one UTF-8 JSON line (`{"model": "...", "messages": [...]}`) to stdin, closes stdin, and reads one JSON line (`{"choices":[{"message":{"role":"assistant","content":"..."}}]}`) from stdout.

## DSH SDK (Agentic Harness)

New desktop, CLI, and Telegram profiles default to **DSH SDK**.

### Routes

- **Registered provider** (e.g. `deepseek-official`):
  ```json
  {"harness":"dsh","model":"my-model","dsh":{"provider":"deepseek-official","runtime":"portable"},"speech":{"speak_replies":false}}
  ```
- **OpenAI-compatible endpoint** (local or remote `/v1`):
  ```json
  {"harness":"dsh","model":"local-dialogue","dsh":{"route":"compatible","base_url":"http://127.0.0.1:11434/v1","context_window":8192}}
  ```
  Supply keys via desktop settings (in-memory per launch) or `OPENANIMATES_DSH_API_KEY`.
- **GPT route (`"route":"gpt"`):** click **Открыть управление аккаунтом DSH** or run `openanimates dsh-account PROFILE.json` to authenticate via DSH's account panel. Credentials stay in `<PROFILE.json>.dsh/account/.credentials.yaml`.

### Runtime & Diagnostics

The portable launcher looks for `runtime/node/bin/node` and `runtime/dsh/node_modules/@deepseek-ai/dsh/lib/bin.js` (or set `dsh.runtime` to `path` / `dsh.runtime_dir`).

```sh
openanimates probe-dsh PROFILE.json
openanimates probe-turn /absolute/profile.json --text "Расскажи про облака."
openanimates probe-turn /absolute/profile.json --wav /absolute/input.wav
```

Each conversation identity gets an isolated private working directory and persistent `DSH_HOME` under `<profile>.dsh/{desktop,cli,probe}` (mode `0700`/`0600` on Unix). The stock patch disables terminal/filesystem plugins and registers scoped local MCP servers.

### Built-in MCP Tools

#### 1. Avatar Control (`avatar`)

Registered automatically for ordinary turns on desktop, CLI, and Telegram:

| Tool | Arguments | Result |
| --- | --- | --- |
| `avatar_state` | `{}` | Active avatar name, outfit/hairstyle IDs, hair color, pose, viewport, recent contact events, available IDs. |
| `avatar_apply` | `{"action":"outfit\|hair\|pose\|reaction\|gesture","value":"...","request_id":"..."}` | Applies outfit, hair color, pose, facial reaction, or OpenANI-1 3D gesture (`heart`, `wave`, etc.). |

#### 2. Screen Capture & Desktop Launcher (Linux Desktop)

- **Screen context:** click **Спросить со снимком экрана**, type `/экран`, or say **Посмотри на экран** (`grim` on ShojiWM or `xrandr` + FFmpeg on X11).
- **Desktop launcher (`desktop_launcher`):** opt-in plugin in **Харнесс → Плагины → Плагины агента** allowing the agent to launch configured desktop apps (`~/.config/OpenANImates/desktop-apps.json`).
- **Claude channels:** map channel names to private socket paths in `dsh.agent_channels` and interact via `/агенты`, `/агент NAME`, `/передай NAME: task`.

## Shared Personal Memory

Personal notes are **off by default**. Enable them in **Настройки → Личная память** and point desktop and Telegram profiles at the same private folder to share memory across channels:

```json
{"memory":{"enabled":true,"desktop":true,"telegram_ids":[17],"repo":"/absolute/private/companion-notes"}}
```

Explicit commands work with any harness:
- **Запомни: ...** — store a raw note
- **Вспомни ...** — full-text Unicode prefix search (case + `ё/е` folded)
- **Покажи заметки** / **Прочитай заметку raw-…**
- **не запоминай / не сохраняй / не записывай** — veto writes for the current turn

### Memory MCP Server (`openanimates memory-mcp`)

With stock DSH, authorized users also get 5 scoped MCP tools (served over a private Unix socket / Windows named pipe, max 24 calls per turn, revoked on turn end):

| MCP Tool | Arguments |
| --- | --- |
| `memory_search` | `query` |
| `memory_list` | Optional `offset` |
| `memory_read` | `id`, optional `offset` |
| `memory_note` | Optional `title`, plus `body` or exact `quote` from current user turn |
| `memory_topic` | `slug`, `body`, `sources`, `previous_revision` |

CLI / chat direct interface: `openanimates memory PROFILE '<JSON>' [--text 'current user turn']` or `/memory <JSON>`.

Files are stored as content-verified Markdown (`raw-*.md`, `topic-*.md`, `archive-*.md`) with `.openanimates.lock` serialization.

## Building a Portable Runtime Bundle

```sh
cargo build --offline --locked --release --features desktop,packages --bins
python3 tools/package-runtime.py --platform linux --rust-dir target/release \
  --node-dir /build/node-linux --dsh-dir /build/sdk-deploy \
  --dsh-license /build/sdk-legal --rust-notices /build/rust-notices.txt \
  --out OpenANImates-linux.tar.gz
```

Use `--platform windows` for a Windows ZIP bundle.
