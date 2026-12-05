# Десктоп-клиент, управление и рендер

## Запуск Desktop и CLI

```sh
cargo test --offline
cargo run --offline -- resolve-outfit 'надень кимоно'
cargo run --offline
cargo run --offline -- --preset ani
cargo run --offline --features desktop --bin openanimates-desktop
```

Интерактивный CLI принимает команды построчно (`help` — список команд, `quit` — выход).

## Базовое поведение и пресет Ani

Чистая установка запускается с нейтральным **Компаньоном**. Пресет `"wardrobe":"ani"` включает классический набор нарядов:

| ID | Наряд | Причёска | Поднятие подола и колготки |
| --- | --- | --- | --- |
| `00` | База | Прошлая причёска | Нет |
| `01` | Готическое платье | Два хвоста | Да |
| `02` | Чёрное кружево | Два хвоста | Да |
| `03` | Белый топ | Высокий хвост | Нет |
| `04` | Кимоно | Пучок | Нет |

## Прозрачное окно (click-through)

Окно принимает клики только по силуэту персонажа, открытым меню, чату и элементам интерфейса — пустое пространство и тень пропускают клики в окна под ним.

- В тайлинговых Wayland-композиторах настройте floating + always-above для `app_id = OpenANImates`.
- Выбор бэкенда вручную: `OPENANIMATES_WINDOW_BACKEND=wayland` или `x11`.
- В ShojiWM: `OPENANIMATES_SHOJI_INPUT=1` (использует `animates.input`, app ID `AnimatesDesktop`).

| Платформа | Нативный путь ввода |
| --- | --- |
| Linux X11 | X Shape 1.1 input-прямоугольники в пикселях клиента |
| Linux Wayland | `wl_region` через `wl_surface.set_input_region` синхронно с кадром |
| Windows | Layered mouse passthrough + опрос `GetCursorPos` раз в 20 мс |
| macOS | AppKit mouse passthrough + опрос курсора NSWindow (с учётом Retina) |
| Android | Стандартный touch-ввод Activity |

## Управление и интеракции

- **Меню:** ПКМ по персонажу или `F10` (стрелки, `Enter`, `Esc`). На тач-экране — долгое нажатие 550 мс.
- **Язык интерфейса:** **Настройки → Окно и сцена → Общие → Язык** (`English` / `Русский`).
- **Режимы окна:** на рабочем столе, портретный режим (карточка с фоном в углу), PiP, полный экран.
- **Прямые касания:** перетаскивание окна за торс, колесо мыши — масштаб, захват рук/ног/головы с IK, подъём подола, интерактивные колготки (включаются в **Опции движка → Прочее**).
- **Стук по экрану (Linux):** события публикуются атомарно в `~/.local/state/animates/desktop-shake.json`.

## Импорт 3D-моделей, материалы и освещение

Поддерживаются **VRM 0.x / 1.0**, **GLB / glTF 2.0** и **Wavefront OBJ** (до 250 000 треугольников, буферы до 128 МиБ, текстуры до 4096 px).

- **Шейдерные пресеты:** родной шейдер модели (Auto / MToon), Soft Toon + SSS Rim, Crisp Cel-Shade.
- **Свет и тени:** 1024² карта самозатенения живой геометрии (учитывает прорехи ткани), normal maps, AO, `KHR_materials_specular`, MatCaps, контур и RGBA16F HDR Bloom.

## Диагностика и бенчмарк рендера

```sh
cargo run --locked --features desktop --bin openanimates -- inspect-model character.vrm
cargo run --release --locked --features desktop --bin openanimates -- bench-frame character.vrm --frames 100 --warmup 10 --mode all --width 440 --height 610 --verify-atlas true
```
