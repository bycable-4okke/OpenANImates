# Аватары, гардероб и танцы

## Профили и переносимая установка

Настройки сохраняются в `OpenANImates/profile.json` в каталоге конфигураций ОС (`OPENANIMATES_PROFILE` или `--profile PATH` переопределяют путь). Для portable-режима положите `openanimates-profile.json` рядом с бинарником:

```json
{"asset": "models/character.glb"}
```

Сканер персонажей и конвертер `.blend` ищут модели в `OPENANIMATES_CHARACTERS_DIR`, либо в `<local_data_dir>/OpenANImates/characters`.

## Гардероб и пакеты аватаров

Вы можете задать имя персонажа, обращения, наряды, причёски и голосовые команды в JSON-манифесте (`format: "openanimates-avatar/1"`):

```json
{
  "format": "openanimates-avatar/1",
  "asset": "models/traveler.glb",
  "wardrobe": {
    "name": "Ива",
    "default": "rain",
    "outfits": [
      {"id":"rain","name":"Накидка","aliases":["накидку"],"hem":["right"]}
    ]
  }
}
```

Смена пакета аватара (**Настройки → Персонаж → Выбрать пакет…**) меняет только 3D-тело, сохраняя историю диалога, сессию DSH, личную память и настройки голоса.

## Расширения glTF / GLB / VRM (`extras.openanimates`)

- `humanoid` — карта VRM-костей для обычных GLB-моделей.
- `restingPose: "standing"` — опускает руки вдоль тела в покое.
- `role` на материале / меше / примитиве:

| Роль | Эффект |
| --- | --- |
| `skirt` | Нижний край юбки реагирует на поднятие подола и физику ткани |
| `stockings` | Интерактивный капрон с разрывом и восстановлением поверх кожи ног |
| `hair` | Покраска волос с сохранением яркости и прозрачности |
| `garment` | Фильтрация видимости по `outfits` и `hairstyles` |

- `expressions` — привязка морфов эмоций (`blink`, `blush`, `happy`, `angry`, `surprised`, `look*`) и гласных для липсинка (`aa`, `ih`, `ou`, `ee`, `oh`).

## Библиотека танцев

Подключите каталог JSON, папку или отдельный пакет в **Настройки → Библиотека танцев**:

```json
{"version":1,"dances":[{"id":"example","title":"Пример","aliases":["образец"],"motion":"example.motion.json","clip":0,"audio":"example.wav"}]}
```

Поддерживаются **VRMA**, **glTF/GLB**, нормализованный **JSON** и пакеты **Unity** (`.me`, `.unity3d`, `.bundle` из `OPENANIMATES_DANCE_PATH` или стандартных папок Workshop/Mods). Аудио — PCM16 WAV до 192 МиБ.
