# Avatars, Wardrobe & Dance Catalog

## Profiles & Portable Setup

The desktop client saves settings to `OpenANImates/profile.json` under the OS config directory (override with `OPENANIMATES_PROFILE` or `--profile PATH`).

For a portable setup, place `openanimates-profile.json` beside the executable:

```json
{"asset": "models/character.glb"}
```

Priority order: built-in defaults → portable JSON → personal JSON → `OPENANIMATES_AVATAR` env var.

### Custom Character Directories

The character scanner and `.blend` converter check `OPENANIMATES_CHARACTERS_DIR` first, falling back to `<OS local data dir>/OpenANImates/characters`.

## Wardrobe Schema

Define a character's name, aliases, outfits, hairstyles, and natural-language commands:

```json
{
  "asset": "models/traveler.glb",
  "wardrobe": {
    "name": "Ива",
    "aliases": ["Ивушка"],
    "default": "rain",
    "outfits": [
      {"id":"rain","name":"Плащ","aliases":["плащик"],"commands":["соберись в поход"],"hairstyle":"braid","hem":["right"]},
      {"id":"trail","name":"Дорожные гольфы","aliases":["гольфы"],"stockings":true,"asset":"models/trail.glb"}
    ]
  }
}
```

Inspect and test profiles headlessly:

```sh
openanimates outfits --profile traveler.json
openanimates resolve-outfit --profile traveler.json 'Ивушка, надень гольфы!'
openanimates inspect-profile traveler.json --outfit trail
```

## Switching Avatar Packages (Same Agent Identity)

A standalone UTF-8 avatar manifest (`format: "openanimates-avatar/1"`) lets you swap 3D bodies while keeping conversation history, DSH identity, personal memory, and speech services intact:

```json
{
  "format": "openanimates-avatar/1",
  "asset": "models/traveler.glb",
  "wardrobe": {
    "name": "Ива",
    "default": "rain",
    "outfits": [{"id":"rain","name":"Накидка","aliases":["накидку"],"hem":["right"]}]
  }
}
```

Load via **Настройки → Окно и сцена → Персонаж → Выбрать пакет аватара** or CLI:

```text
avatar load /absolute/path/to/avatar.json
avatar status
avatar reset
```

## Authoring glTF / GLB / VRM Extensions (`extras.openanimates`)

- **Humanoid bone map** (root `extras.openanimates.humanoid`): map VRM bone names to glTF node indices for plain +Z-facing GLBs.
- **Resting pose:** root `extras.openanimates.restingPose: "standing"` lowers mapped arms beside the torso while idle.
- **Surface roles** (material / mesh / primitive `extras.openanimates.role`):

| Role | Effect |
| --- | --- |
| `skirt` | Bind-space lower-edge segments react to hem dragging, lifting gestures, and skirt physics. |
| `stockings` | Tearable nylon patches over the legs with neighbor deformation and repair. |
| `hair` | Hair-color tinting preserving luminance, opacity, and detail. |
| `garment` | Outfit visibility filtering (`extras.openanimates.outfits` / `hairstyles`). |

- **Facial expressions** (mesh `extras.openanimates.expressions`): bind `blink`, `blush`, `happy`, `angry`, `surprised`, `lookLeft`, `lookRight`, `lookUp`, `lookDown`, plus vowel shapes `aa`, `ih`, `ou`, `ee`, `oh` by target name or morph index.

## External Dance Catalog

Configure `"dance_catalog": "dances/dances.json"` in a profile or **Настройки → Библиотека танцев**.

```json
{"version":1,"dances":[{"id":"example","title":"Пример","aliases":["образец"],"motion":"example.motion.json","clip":0,"audio":"example.wav"}]}
```

Supported motion formats:
- **VRMA** (`VRMC_vrm_animation`)
- **glTF / GLB** with mapped humanoid bones & morph tracks
- **Normalized JSON** (`rotations`, `hips`, `expressions`, `look`)
- **Unity dance packages** (`.me`, `.unity3d`, `.bundle`) — auto-discovered from `OPENANIMATES_DANCE_PATH` or standard Steam Workshop / MateEngineX folders when no catalog is set.

Audio accepts mono/stereo PCM16 RIFF/WAV up to 192 MiB. Inspect dances headlessly:

```sh
cargo run --locked --features desktop --bin openanimates -- inspect-dance dances/dances.json
cargo run --locked --no-default-features --features packages --bin openanimates-packages -- /path/to/packages
```
