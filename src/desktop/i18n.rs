use std::borrow::Cow;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::profile::UiLanguage;

static CURRENT_LANG: AtomicU8 = AtomicU8::new(0); // 0 = En, 1 = Ru

pub(super) fn set_language(lang: UiLanguage) {
    let v = match lang {
        UiLanguage::En => 0,
        UiLanguage::Ru => 1,
    };
    CURRENT_LANG.store(v, Ordering::Relaxed);
}

pub(super) fn language() -> UiLanguage {
    if CURRENT_LANG.load(Ordering::Relaxed) == 1 {
        UiLanguage::Ru
    } else {
        UiLanguage::En
    }
}

pub(super) fn tr<'a>(text: &'a str) -> Cow<'a, str> {
    if language() == UiLanguage::Ru {
        return Cow::Borrowed(text);
    }
    if let Some(en) = lookup_exact(text) {
        return Cow::Borrowed(en);
    }
    if let Some(en) = translate_dynamic(text) {
        return Cow::Owned(en);
    }
    Cow::Borrowed(text)
}

fn translate_dynamic(text: &str) -> Option<String> {
    if let Some(rest) = text.strip_prefix("Активная модель: ") {
        if let Some(model) = rest.strip_suffix(". Передаёт агенту имя персонажа, путь к модели, текущий наряд, позу, эмоции и недавние касания.") {
            return Some(format!(
                "Active model: {model}. Passes character name, model path, active outfit, pose, emotions, and recent contacts to the agent."
            ));
        }
    }
    if let Some(rest) = text.strip_prefix("MCP-инструмент запуска программ Linux (терминал, браузер и любые назначенные приложения). Агент может сам спрашивать путь и сохранять их в ") {
        let path = rest.strip_suffix('.').unwrap_or(rest);
        return Some(format!(
            "MCP tool for launching Linux apps (terminal, browser, and any configured apps). The agent can ask for paths and save them to {path}."
        ));
    }
    if let Some(rest) = text.strip_prefix("Конфиг приложений: ") {
        if let Some(path) = rest.strip_suffix(" (переключается в «Плагины → Плагины агента»).") {
            return Some(format!(
                "App config: {path} (toggled in Plugins → Agent Plugins)."
            ));
        }
    }
    if let Some(num) = text.strip_suffix(" см") {
        return Some(format!("{num} cm"));
    }
    if let Some(num) = text.strip_suffix(" м") {
        return Some(format!("{num} m"));
    }
    let prefixes = [
        ("Не настроено: ", "Not configured: "),
        ("Ошибка запроса: ", "Request error: "),
        ("Ошибка DSH: ", "DSH error: "),
        ("DSH handshake ОК · ", "DSH handshake OK · "),
        ("Панель DSH доступна: ", "DSH panel available: "),
        ("Запуск: ", "Launch: "),
        ("Локальная сессия DSH: ", "Local DSH session: "),
        ("Не удалось открыть папку: ", "Failed to open folder: "),
        ("Не удалось запустить blender: ", "Failed to start Blender: "),
        ("Ошибка конвертации: ", "Conversion error: "),
        ("Пакет собран, но не открылся: ", "Package built, but failed to open: "),
        ("Сигнал рабочего стола: ", "Desktop signal: "),
        ("Профиль Telegram: ", "Telegram profile: "),
        ("Ошибка вывода: ", "Output error: "),
        ("Ошибка синтеза: ", "Synthesis error: "),
        ("Дуплекс остановлен: ", "Duplex stopped: "),
        ("Активен · пропущено блоков: ", "Active · dropped blocks: "),
        ("Пропуск аудио · потеряно блоков: ", "Audio drop · lost blocks: "),
        ("Ошибка: ", "Error: "),
        ("Сквозной ввод недоступен: ", "Click-through unavailable: "),
        ("Шейдер поверхности недоступен: ", "Surface shader unavailable: "),
    ];
    for (ru_p, en_p) in prefixes {
        if let Some(rest) = text.strip_prefix(ru_p) {
            return Some(format!("{en_p}{rest}"));
        }
    }
    None
}

fn lookup_exact(ru: &str) -> Option<&'static str> {
    Some(match ru {
        // Theme picker & common theme helpers
        "Системная" => "System",
        "Графит" => "Graphite",
        "Обсидиан" => "Obsidian",
        "Норд" => "Nord",
        "Бумага" => "Paper",
        "Песок" => "Sand",
        "Закрыть · Esc" => "Close · Esc",
        "Выберите" => "Select",

        // Language setting
        "Язык" => "Language",

        // Context menu
        "Персонаж" => "Character",
        "Одежда" => "Wardrobe",
        "Цвет волос" => "Hair Color",
        "Позы" => "Poses",
        "Танцы" => "Dances",
        "Колготки" => "Stockings",
        "Предметы" => "Items",
        "Режим окна" => "Window Mode",
        "Настройки" => "Settings",
        "Диалог" => "Chat",
        "Закрыть окно" => "Close Window",
        "Стандартный" => "Default",
        "Блонд" => "Blond",
        "Тёмно-зелёный" => "Dark Green",
        "Кислотно-зелёный" => "Acid Green",
        "Фиолетовый" => "Purple",
        "Розовый" => "Pink",
        "Обычная" => "Front",
        "Спиной" => "Back",
        "Остановить танец" => "Stop Dance",
        "Начать танец" => "Start Dance",
        "Восстановить" => "Repair",
        "Взять молоток" => "Equip Hammer",
        "Убрать молоток" => "Put Away Hammer",
        "На рабочем столе" => "On Desktop",
        "Портретный режим" => "Portrait Mode",
        "Верхний правый" => "Top Right",
        "Верхний левый" => "Top Left",
        "Нижний правый" => "Bottom Right",
        "Нижний левый" => "Bottom Left",
        "+ Добавить персонажа…" => "+ Add Character…",
        "≡  Меню" => "≡  Menu",
        "Выключить микрофон" => "Mute Microphone",

        // Settings pages & subtabs
        "Окно и сцена" => "Window & Scene",
        "Опции движка" => "Engine Options",
        "Выбор 3D-модели" => "Select 3D Model",
        "Выбор пакета персонажа" => "Select Avatar Package",
        "Харнесс" => "Harness",
        "Голос и микрофон" => "Voice & Mic",
        "Библиотека танцев" => "Dance Library",
        "← Назад" => "← Back",
        "Назад" => "Back",
        "Общие" => "General",
        "Портрет" => "Portrait",
        "Физика" => "Physics",
        "Настройка тела" => "Body Sliders",
        "Освещение" => "Lighting",
        "Прочее" => "Misc",
        "Плагины" => "Plugins",
        "Инструменты" => "Tools",
        "Провайдер" => "Provider",
        "Среда" => "Runtime",

        // Body slider categories
        "Все" => "All",
        "Грудь" => "Chest",
        "Бёдра" => "Hips",
        "Торс" => "Torso",
        "Ноги" => "Legs",

        // File browser
        "На папку выше" => "Parent Folder",
        "Домашняя папка" => "Home Folder",
        "В папке нет манифестов JSON" => "No JSON manifests in this folder",
        "В папке нет моделей GLB, glTF, VRM или OBJ" => "No GLB, glTF, VRM, or OBJ models in this folder",
        "Обновить список" => "Refresh List",
        "Встроенный манекен" => "Built-in Mannequin",
        "Нет домашней папки" => "No home directory",
        "Выберите файл GLB, glTF, VRM или OBJ" => "Select a GLB, glTF, VRM, or OBJ file",

        // Scene -> General & Portrait
        "Оформление" => "Appearance",
        "Окно и масштаб" => "Window & Scale",
        "Масштаб персонажа" => "Character Scale",
        "Посадка на окна и хотбар" => "Window & Hotbar Seating",
        "В РАЗРАБОТКЕ" => "IN PROGRESS",
        "Предпросмотр и фон" => "Preview & Background",
        "Крупный портрет на выбранном фоне в углу экрана. Переключается также через ПКМ." => "Close-up portrait on a custom background in the screen corner. Also toggleable via right-click.",
        "Выбрать картинку фона…" => "Choose Background Image…",
        "Открыт выбор файла…" => "File picker open…",
        "Нажмите, чтобы заменить фон" => "Click to replace background",
        "PNG, JPG или WebP" => "PNG, JPG, or WebP",
        "Цвет фона" => "Background Color",
        "Убрать фон" => "Remove Background",
        "Масштаб фона" => "Background Scale",
        "Сдвиг фона по X" => "Background Offset X",
        "Сдвиг фона по Y" => "Background Offset Y",
        "Камера и кадрирование" => "Camera & Framing",
        "Сбросить кадр" => "Reset Frame",
        "Угол экрана" => "Screen Corner",
        "Поворот камеры" => "Camera Yaw",
        "Наклон камеры" => "Camera Pitch",
        "Масштаб портрета" => "Portrait Zoom",
        "Смещение по X" => "Offset X",
        "Смещение по Y" => "Offset Y",
        "Ширина карточки" => "Card Width",
        "Высота карточки" => "Card Height",

        // Engine -> Physics
        "Гравитация" => "Gravity",
        "Жёсткость" => "Stiffness",
        "Затухание" => "Damping",
        "Реакция на курсор" => "Cursor Response",
        "Управление физикой" => "Physics Control",
        "Симуляция физики" => "Physics Simulation",
        "Источник расчёта физики" => "Physics Solver Mode",
        "Физика OpenANImates" => "OpenANImates Physics",
        "Авторская (из модели)" => "Author (Model Native)",
        "В этой модели нет встроенной авторской физики (SpringBone / Wiggle)" => "This model has no embedded author physics (SpringBone / Wiggle)",
        "В текущей модели нет авторских пружин (SpringBone / Wiggle) — используется физика движка." => "The current model has no author springs (SpringBone / Wiggle) — using engine physics.",
        "Активна авторская физика из модели. Переключите на «Физика OpenANImates», чтобы включить тканевый солвер и тонкую настройку." => "Model native author physics is active. Switch to OpenANImates Physics to enable cloth solver and fine tuning.",
        "Верхняя одежда (плащи, рукава, ленты)" => "Outerwear (Coats, Sleeves, Ribbons)",
        "Тонкая настройка верха" => "Fine-tune Outerwear",
        "Сбросить" => "Reset",
        "Нижняя одежда (юбки, подолы, коллизии)" => "Lower Garments (Skirts, Hems, Collisions)",
        "Тонкая настройка низа" => "Fine-tune Lower Garments",
        "Физика груди" => "Chest Physics",
        "Физика груди (тряска и инерция)" => "Chest Physics (Bounce & Inertia)",
        "Тонкая настройка груди" => "Fine-tune Chest",
        "Волосы и детали" => "Hair & Details",
        "Волосы (чёлка, пряди, хвосты)" => "Hair (Bangs, Strands, Ponytails)",
        "Тонкая настройка волос" => "Fine-tune Hair",
        "Свисание при наклоне" => "Lean Gravity Hang",
        "Ушки и хвостики" => "Ears & Tails",
        "Тонкая настройка ушек и хвостиков" => "Fine-tune Ears & Tails",
        "Ветер и касания курсора" => "Wind & Cursor Touch",
        "Радиус зоны курсора" => "Cursor Influence Radius",
        "Турбулентность" => "Turbulence",
        "Задаёт радиус и силу завихрений, с которыми движение курсора колышет волосы и ткань." => "Controls the radius and swirl strength of cursor motion on hair and cloth.",

        // Engine -> Body Sliders
        "У текущей модели нет перенесённых слайдеров тела (MustardUI / shape keys). Переконвертируйте .blend модель с поддержкой слайдеров фигуры." => "The current model has no exported body sliders (MustardUI / shape keys). Re-convert the .blend model with body slider support.",
        "В этой категории нет слайдеров." => "No sliders in this category.",
        "Сбросить по умолчанию" => "Reset to Defaults",

        // Engine -> Lighting
        "Шейдерная сборка и стиль рендера" => "Shader Pipeline & Render Style",
        "Родной шейдер модели (Auto / MToon)" => "Model Native Shader (Auto / MToon)",
        "Мягкий аниме-градиент (Soft Toon + SSS Rim)" => "Soft Anime Gradient (Soft Toon + SSS Rim)",
        "Чёткий ступенчатый контур (Crisp Cel-Shade)" => "Crisp Stepped Cel-Shade",
        "Шейдерный пайплайн" => "Shader Pipeline",
        "Использует оригинальные параметры материалов самой модели (OpenANI Toon / VRM MToon) без переопределения." => "Uses the model's original material parameters (OpenANI Toon / VRM MToon) without overrides.",
        "Плавный светотеневой переход, тёплое подповерхностное рассеивание кожи (SSS), объёмный контурный Depth-Rim и мягкое свечение." => "Smooth shading transition, warm skin subsurface scattering (SSS), volumetric depth rim, and soft bloom.",
        "Контрастная двухтоновая cel-ступенька, чистое лицо без самозатенения, тонкий графитовый лайн и сдержанный нейтральный свет." => "Crisp two-tone cel step, clean face without self-shadowing, thin graphite outline, and neutral lighting.",
        "Источник света в сцене" => "Scene Light Source",
        "Сбросить освещение" => "Reset Lighting",
        "Горизонталь (азимут)" => "Horizontal (Azimuth)",
        "Высота источника" => "Light Elevation",
        "Перетащите точку слева, чтобы повернуть свет вокруг персонажа." => "Drag the point on the left to orbit the light around the character.",
        "Яркость и тени" => "Brightness & Shadows",
        "Яркость света" => "Light Intensity",
        "Фоновый свет" => "Ambient Light",
        "Сила теней" => "Shadow Strength",
        "Мягкость теней" => "Shadow Softness",
        "Контурный свет (Rim)" => "Rim Light",
        "Стена для тени сзади" => "Back Shadow Wall",
        "Расстояние до стены" => "Wall Distance",

        // Engine -> Misc
        "Контент и 18+" => "Content & 18+",
        "Фильтр 18+ (плашки цензуры)" => "18+ Filter (Censor Bars)",
        "Когда включено, откровенные зоны на поддерживаемых нарядах закрываются плашками цензуры. Выключите, чтобы убрать плашки." => "When enabled, sensitive areas on supported outfits are covered by censor bars. Turn off to hide them.",
        "Интерактивные элементы" => "Interactive Elements",
        "Интерактивные колготки" => "Interactive Stockings",
        "Включает раздел «Колготки» (кнопка «Восстановить») в контекстном меню и интерактивный разрыв колготок касанием. По умолчанию отключено." => "Enables the Stockings context menu (Repair button) and interactive nylon tearing by dragging. Disabled by default.",

        // Avatar page
        "Активный персонаж" => "Active Character",
        "Пакет персонажа" => "Avatar Package",
        "Отдельная 3D-модель" => "Standalone 3D Model",
        "Одежда и наряды" => "Outfits & Wardrobe",
        "Источник модели" => "Model Source",
        "Выбрать пакет…" => "Choose Package…",
        "Файл VRM / GLB…" => "VRM / GLB File…",
        "Конвертация…" => "Converting…",
        "Конвертировать модель…" => "Convert Model…",
        "Отключить текущий пакет" => "Unload Current Package",
        "Вернуть прошлый пакет" => "Restore Previous Package",
        "Поддерживаются пакеты OpenANImates (.zip / папка), одиночные файлы VRM / GLB и автоконвертация .blend / .vrm / .fbx / .glb в OpenANI-1." => "Supports OpenANImates packages (.zip / folder), standalone VRM / GLB files, and auto-conversion of .blend / .vrm / .fbx / .glb to OpenANI-1.",
        "Режим по умолчанию (без внешнего пакета)" => "Default Mode (No External Package)",
        "Модель по текущему наряду" => "Model by Active Outfit",
        "Поведение" => "Behavior",
        "Следить взглядом за курсором" => "Look at Cursor",
        "Когда включено, персонаж следит глазами и головой за курсором при наведении." => "When enabled, the character tracks the cursor with eyes and head.",

        // Dances page
        "Источник библиотеки" => "Library Source",
        "Каталог JSON, папка танцев или файл .me, .unity3d, .bundle" => "JSON catalog, dance folder, or .me / .unity3d / .bundle file",
        "Каталог танцев · JSON" => "Dance Catalog · JSON",
        "Подключить" => "Load",
        "Отключить" => "Unload",
        "Танцев в библиотеке" => "Dances in Library",

        // Dialog page
        "Модель диалога" => "Dialogue Model",
        "Модель" => "Model",
        "Системные инструкции DSH" => "DSH System Instructions",
        "Очистить" => "Clear",
        "Например: Отвечай кратко, по-дружески, на русском. Перед правкой файлов уточняй план." => "Example: Reply concisely and friendly. Confirm your plan before editing files.",
        "Передаются агенту DSH в каждом диалоге — задают стиль общения, характер и правила выполнения задач." => "Passed to the DSH agent on every turn — defines tone, personality, and task rules.",

        // Harness -> Providers & Runtime
        "Подключение и провайдер" => "Connection & Provider",
        "На Android доступен HTTP(S)." => "HTTP(S) is available on Android.",
        "Тип харнесса" => "Harness Type",
        "Программа" => "Program",
        "Маршрут DSH" => "DSH Route",
        "Провайдер SDK" => "SDK Provider",
        "Совместимый API" => "Compatible API",
        "Базовый URL API (например, http://localhost:11434/v1)" => "API Base URL (e.g. http://localhost:11434/v1)",
        "Окно контекста, токены" => "Context Window (tokens)",
        "API-ключ на этот запуск" => "API Key (this session)",
        "Для постоянного ключа задайте переменную OPENANIMATES_DSH_API_KEY перед запуском." => "For a persistent key, set OPENANIMATES_DSH_API_KEY before launch.",
        "В официальной панели DSH выберите «Модели → openai-login»." => "In the official DSH panel, choose Models → openai-login.",
        "Открыть управление аккаунтом DSH" => "Open DSH Account Manager",
        "Для выбранного маршрута требуется штатный профиль DSH." => "The stock DSH profile is required for this route.",
        "Путь к программе JSON Lines" => "Path to JSON Lines executable",
        "Запрашивать поток ответа" => "Request Streaming Response",
        "Укажите путь к программе" => "Specify executable path",
        "Запрос к модели выполняется…" => "Waiting for model response…",
        "Последний ответ получен" => "Last response received",
        "Настроено · не проверялось" => "Configured · not tested",
        "Статус харнесса" => "Harness Status",
        "Проверка DSH SDK…" => "Probing DSH SDK…",
        "Handshake не проверялся для текущих настроек" => "Handshake not verified for current settings",
        "Handshake не проверялся" => "Handshake not verified",
        "Проверить DSH" => "Probe DSH",
        "Запуск панели DSH…" => "Starting DSH panel…",
        "Панель DSH закрыта" => "DSH panel closed",
        "Остановка панели DSH…" => "Stopping DSH panel…",
        "Закрыть панель DSH" => "Close DSH Panel",
        "Среда запуска DSH" => "DSH Runtime Environment",
        "Среда запуска" => "Runtime",
        "Автоматически" => "Auto",
        "Комплект приложения" => "Bundled Runtime",
        "Внешний dsh (PATH)" => "External dsh (PATH)",
        "Каталог runtime DSH (пусто для комплекта рядом с приложением)" => "DSH runtime directory (blank for bundled runtime)",
        "Каналы агентских сессий" => "Agent Session Channels",
        "Приватный сокет из профиля DSH · /агенты, /агент ИМЯ, /передай ИМЯ: текст" => "Private socket from DSH profile · /агенты, /агент NAME, /передай NAME: text",
        "Программа и профиль DSH" => "DSH Executable & Profile",
        "Программа DSH" => "DSH Executable",
        "Аргументы запуска" => "Launch Arguments",
        "Удалить аргумент" => "Remove argument",
        "Убрать аргумент" => "Remove argument",
        "+ Добавить аргумент" => "+ Add Argument",
        "Использовать свой профиль без патча компаньона" => "Use custom DSH profile without companion patch",
        "Штатный профиль изолирует DSH_HOME рядом с профилем пользователя и управляет плагинами через вкладки «Плагины» и «Инструменты»." => "The stock profile isolates DSH_HOME beside your profile and manages plugins via Plugins and Tools tabs.",
        "Своя программа запускается с выбранными аргументами, собственным DSH_HOME и правами пользователя. Опции MCP доступны во вкладке «Инструменты»." => "Custom executables run with your arguments, DSH_HOME, and OS permissions. MCP options are in the Tools tab.",

        // Harness -> Plugins & Tools
        "Плагины компаньона касаются самой 3D-модельки: она знает, что её трогают, знает своего персонажа, наряд, позу и ведёт личную память.\nПлагины агента — общие инструменты: управление ПК, файлы, терминал, MCP и агентская LLM Wiki." => "Companion plugins belong to the 3D character: touch awareness, active avatar, outfit, pose, and personal memory.\nAgent plugins are general tools: desktop control, files, terminal, MCP, and agent LLM Wiki.",
        "Плагины компаньона" => "Companion Plugins",
        "Моделька, наряд и касания (avatar-state)" => "Avatar, Outfit & Touch (avatar-state)",
        "Включён" => "Enabled",
        "Выключен" => "Disabled",
        "Память компаньона (личная)" => "Companion Memory (Personal)",
        "Отдельная память персонажа (scope='companion'): личные события, касания, предпочтения и история общения с ней." => "Dedicated character memory (scope='companion'): personal events, touches, preferences, and conversation history.",
        "Разрешить доступ к памяти в этом клиенте и CLI" => "Allow memory access in this client and CLI",
        "Абсолютный путь к папке памяти компаньона" => "Absolute path to companion memory folder",
        "Укажите абсолютный путь к папке для памяти компаньона." => "Specify an absolute folder path for companion memory.",
        "Плагины агента" => "Agent Plugins",
        "Память агента · LLM Wiki (ani-memory)" => "Agent Memory · LLM Wiki (ani-memory)",
        "Отдельная база знаний агента (scope='agent'): Markdown-вики, проекты и общие рабочие заметки между сессиями." => "Separate agent knowledge base (scope='agent'): Markdown wiki, projects, and cross-session notes.",
        "Абсолютный путь к папке LLM Wiki агента" => "Absolute path to agent LLM Wiki folder",
        "Укажите абсолютный путь к папке Markdown-вики агента." => "Specify an absolute folder path for the agent Markdown wiki.",
        "В «Инструменты → MCP» включите «Профиль подключает MCP личной памяти», чтобы DSH получал инструменты вики." => "In Tools → MCP, enable 'Profile connects personal memory MCP' so DSH receives wiki tools.",
        "Запуск приложений ПК (desktop_launcher)" => "Desktop App Launcher (desktop_launcher)",
        "Харнесс DSH не выбран — агентские плагины DSH сейчас не используются." => "DSH harness is not selected — DSH agent plugins are inactive.",
        "Агентские плагины DSH" => "DSH Agent Plugins",
        "Управляется вашим профилем DSH" => "Managed by your DSH profile",
        "Управляется профилем DSH" => "Managed by DSH profile",
        "Подключён свой профиль DSH: активные плагины определяются самим DSH и не переопределяются списком OpenANImates." => "Custom DSH profile active: enabled plugins are defined by DSH itself.",
        "Общие тулы агента (управление ПК, файлы, терминал, MCP). Детальные опции кода и MCP также доступны во вкладке «Инструменты»." => "General agent tools (desktop control, files, terminal, MCP). Detailed code and MCP options are also in the Tools tab.",
        "Сбросить всё к настройкам DSH" => "Reset All to DSH Defaults",
        "по умолчанию DSH" => "DSH default",
        "включён вручную" => "manually enabled",
        "выключен вручную" => "manually disabled",
        "Код и терминал" => "Code & Terminal",
        "Харнесс DSH не выбран — инструменты кода и терминала сейчас не используются." => "DSH harness is not selected — code and terminal tools are inactive.",
        "Инструменты кода" => "Code Tools",
        "В своём профиле DSH набор инструментов файловой системы и терминала задаётся самим профилем." => "In a custom DSH profile, filesystem and terminal tools are controlled by the profile itself.",
        "Управление доступом агента к файлам, рабочей директории и терминалу." => "Control agent access to files, working directory, and terminal.",
        "По умолчанию DSH" => "DSH Default",
        "Вкл" => "On",
        "Выкл" => "Off",
        "avatar-state (моделька, наряд, касания)" => "avatar-state (avatar, outfit, touches)",
        "desktop_launcher (запуск приложений ПК)" => "desktop_launcher (launch desktop apps)",
        "ani-memory · Память компаньона (companion)" => "ani-memory · Companion Memory (companion)",
        "ani-memory · Память агента / LLM Wiki (agent)" => "ani-memory · Agent Memory / LLM Wiki (agent)",
        "Включение и пути папок для обеих систем памяти настраиваются на вкладке «Плагины»." => "Enable switches and folder paths for both memory systems are configured in the Plugins tab.",
        "Профиль подключает MCP личной памяти" => "Profile connects personal memory MCP",

        // Harness -> Telegram
        "Telegram-шлюз" => "Telegram Gateway",
        "Включить Telegram-шлюз" => "Enable Telegram Gateway",
        "Шлюз позволяет общаться с персонажем прямо внутри Telegram." => "Allows chatting with your companion directly inside Telegram.",
        "Разрешённые Telegram ID с доступом к боту" => "Allowed Telegram User IDs",
        "Убрать аккаунт" => "Remove account",
        "+ Добавить мой Telegram ID" => "+ Add Telegram ID",

        // Voice & Speech
        "Управление" => "Controls",
        "Правый Alt для чата и микрофона" => "Right Alt for Chat & Mic",
        "Нажмите для текста, удерживайте для записи голоса. В активном окне также работает F9." => "Tap for text, hold to record voice. F9 also records when focused.",
        "Разговор без кнопки" => "Hands-Free Duplex",
        "Озвучивать ответы" => "Speak Replies (TTS)",
        "Актуальное состояние аудио" => "Live Audio Status",
        "Распознавание речи (STT)" => "Speech Recognition (STT)",
        "Озвучка (TTS)" => "Speech Synthesis (TTS)",
        "Голос" => "Voice",
        "Голос доступен в настольной сборке." => "Voice is available in desktop builds.",
        "Остановлено" => "Stopped",
        "Распознавание…" => "Transcribing…",
        "Последний запрос ОК" => "Last request OK",
        "TTS и вывод" => "TTS & Output",
        "Озвучка выключена" => "TTS disabled",
        "Воспроизведение…" => "Playing…",
        "Синтез речи…" => "Synthesizing speech…",
        "Последний синтез ОК" => "Last synthesis OK",
        "Запуск свободного микрофона…" => "Starting hands-free mic…",
        "Свободный микрофон активен" => "Hands-free mic active",
        "Слушает реплику…" => "Listening for speech…",
        "Идёт запись (PTT)…" => "Recording (PTT)…",
        "Режим по кнопке (PTT)" => "Push-to-Talk (PTT)",
        "Микрофон / дуплекс" => "Mic / Duplex",
        "Движок распознавания" => "STT Engine",
        "Локальный GigaAM · http://127.0.0.1:8765/v1/audio/transcriptions (16 кГц)" => "Local GigaAM · http://127.0.0.1:8765/v1/audio/transcriptions (16 kHz)",
        "Модель распознавания" => "STT Model",
        "Модель (вручную)" => "Model (custom)",
        "Адрес сервиса распознавания" => "STT Endpoint URL",
        "Слова-подсказки" => "Word Hints",
        "Движок синтеза" => "TTS Engine",
        "ESpeech · Маша" => "ESpeech · Masha",
        "Модель синтеза" => "TTS Model",
        "Адрес сервиса озвучки" => "TTS Endpoint URL",
        "Время последней реплики, мс" => "Last Turn Latency (ms)",
        "Удерживайте, чтобы перебить" => "Hold to interrupt",
        "Удерживайте, чтобы говорить" => "Hold to speak",
        "Останавливаю воспроизведение…" => "Stopping playback…",
        "Идёт запись · отпустите для отправки" => "Recording · release to send",
        "Свободный микрофон выключен" => "Hands-free mic off",
        "Свободный микрофон включён" => "Hands-free mic on",
        "Слушаю реплику…" => "Listening…",

        // OpenANI-1 live settings
        "OpenANI-1 · анимация в реальном времени" => "OpenANI-1 · Real-Time Motion",
        "Запускать OpenANI-1 автоматически" => "Auto-start OpenANI-1",
        "Остановка…" => "Stopping…",
        "Подключение OpenANI-1…" => "Connecting OpenANI-1…",
        "Подключён · кадры поступают" => "Connected · receiving frames",
        "Подключён · кадры устарели (>4с)" => "Connected · stale frames (>4s)",
        "Подключён · ожидание кадра" => "Connected · waiting for frame",
        "Завершение…" => "Shutting down…",
        "Статус OpenANI-1" => "OpenANI-1 Status",
        "Остановить" => "Stop",
        "Недоступно: текущий аватар без скелета" => "Unavailable: active avatar has no skeleton",
        "Отключился · переподключение…" => "Disconnected · reconnecting…",
        "Генератор OpenANI-1 не найден" => "OpenANI-1 producer not found",
        "OpenANI-1 не запущен" => "OpenANI-1 stopped",
        "Запустить" => "Start",
        "Параметры запуска OpenANI-1" => "OpenANI-1 Launch Options",
        "Программа генератора" => "Producer Executable",
        "Сначала остановите текущий процесс OpenANI-1" => "Stop the running OpenANI-1 process first",
        "Выберите GLB или VRM с картой humanoid-костей" => "Select a GLB or VRM with a humanoid bone map",
        "Не найден генератор OpenANI-1" => "OpenANI-1 producer not found",
        "Процесс OpenANI-1 завершился" => "OpenANI-1 process exited",
        "Истекло время диагностического кадра OpenANI-1" => "OpenANI-1 probe frame timed out",

        // Chat & status messages
        "Слушаю…" => "Listening…",
        "Сообщение…" => "Message…",
        "Отправить · Enter" => "Send · Enter",
        "Ход завершён" => "Turn completed",
        "Поток проверки DSH завершился" => "DSH probe finished",
        "Внешнему танцу требуется скелет персонажа" => "External dances require a rigged character",
        "Загрузка танца…" => "Loading dance…",
        "Загрузчик танца остановлен" => "Dance loader stopped",
        "На этой платформе танец воспроизводится без звука" => "Dance audio is not supported on this platform",
        "Танец уже остановлен" => "Dance is already stopped",
        "Подол уже отпущен" => "Hem is already released",
        "Сначала завершите текущее действие" => "Finish the current action first",
        "Действие недоступно для выбранного наряда или края" => "Action unavailable for this outfit or edge",
        "Модель сконвертирована в OpenANI-1 и загружена" => "Model converted to OpenANI-1 and loaded",
        "Не найден диалог выбора файла (zenity / kdialog)" => "File picker not found (zenity / kdialog)",
        "Используйте CLI: openanimates convert-model <файл> -o <папка>" => "Use CLI: openanimates convert-model <file> -o <dir>",
        "Выберите файл модели (.blend / .vrm / .fbx / .glb)…" => "Select model file (.blend / .vrm / .fbx / .glb)…",
        "Не найден tools/convert_to_openani.py" => "tools/convert_to_openani.py not found",
        "Поток конвертации остановлен" => "Conversion thread stopped",
        "Поиск настроек…" => "Search settings…",
        "Ничего не найдено" => "Nothing found",
        "Очистить поиск" => "Clear search",
        "Модель не загружена" => "No model loaded",
        "Первый запуск" => "First launch",
        "Загрузите свою первую 3D-модель (VRM / GLB / FBX / .blend) или пакет персонажа." => "Load your first 3D model (VRM / GLB / FBX / .blend) or character package.",
        _ => return None,
    })
}
