# Локальный генератор движений OpenANI-1

**OpenANI-1** — локальная реалтайм-модель движений тела (30 fps) и 52 ARKit-блендшейпов лица для гуманоидных 3D-аватаров (VRM / GLB). Веса модели лежат на [howdeploy/OpenANI-1](https://huggingface.co/howdeploy/OpenANI-1) и скачиваются автоматически при первом запуске `models/openani-1/openani_producer.py`.

Архитектура и полные бенчмарки на RTX 4060 / CPU: [models/openani-1/README.md](../models/openani-1/README.md).

## Включение в приложении

В **Настройки → Голос и микрофон** (секция **OpenANI-1 · анимация в реальном времени**) укажите программу-генератор и аргументы, затем нажмите **Запустить**. Включите **Запускать OpenANI-1 автоматически** (`openani_auto_start` в профиле), чтобы модель стартовала сама при открытии приложения и смене аватара.

Аргумент `{avatar}` автоматически заменяется на путь к текущей 3D-модели:

```json
{"openani":{"program":"/absolute/path/to/producer","args":["--avatar","{avatar}"]}}
```

## Протокол (NDJSON через stdio)

Хост запускает продюсер напрямую и обменивается строками UTF-8 JSON через stdin/stdout. В дочерний процесс пробрасывается ограниченный набор переменных окружения (runtime, локаль, GPU и `OPENANI_HF_REPO`, `HF_TOKEN`, `HF_ENDPOINT`). Каждый ответ — одна строка JSON до 16 КиБ:

```jsonl
{"type":"init","version":1,"bones":["hips","leftUpperArm"]}
{"type":"ready","version":1}
{"type":"sample","time_ms":250,"state":{"pose":"Front","activity":"Idle","reaction":"Neutral","contact":null}}
{"type":"pose","time_ms":250,"rotations":{"leftUpperArm":[0,0,0.258819,0.965926]}}
{"type":"stop"}
```

- `bones` — поддерживаемые семантические кости текущего аватара.
- Кватернионы `[x, y, z, w]` задаются в каноническом rest-базисе (+X анатомически влево, +Y вверх, +Z к зрителю).
- Верх тела управляется потоком от продюсера; таз, стопы, реакции на касания и речь накладываются хостом.

### Профиль юбки (`garment_profile`) и `standing_arms`

Если продюсер возвращает `"garment_profile": true` в `ready`, каждый `sample` содержит `state.garment` — 18 горизонтальных срезов юбки по 4 см (начиная с 64 см ниже таза), чтобы руки не проходили сквозь пышную одежду.

### Диагностика (`probe-openani`)

```sh
openanimates probe-openani character.vrm --profile agent.json --times-ms 0,250,500
openanimates probe-openani character.vrm --profile agent.json --times-ms 0,250,500 --baseline
```
