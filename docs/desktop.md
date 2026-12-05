# Desktop Client, Controls & Rendering

## Running Desktop & CLI

```sh
cargo test --offline
cargo run --offline -- resolve-outfit 'надень кимоно'
cargo run --offline
cargo run --offline -- --preset ani
cargo run --offline --features desktop --bin openanimates-desktop
```

The interactive CLI accepts one command per line (`help` for the full list, `quit` to exit). Redirect a text file into the executable to replay a script:

```text
wear 02
color purple
pose back
lift center
advance 30000
model local-demo
harness http
press left-hand
advance 1000
advance 3000
release
wear 04
wear 00
status
quit
```

## Built-in Behavior & Ani Preset

A clean installation starts with the neutral **Компаньон** and one **Базовый образ**. Set `"wardrobe":"ani"` to select the original preset:

| ID | Outfit | Hairstyle | Dress lift and stocking damage |
| --- | --- | --- | --- |
| `00` | Bare | Previous style | No |
| `01` | Gothic dress | Twin tails | Yes |
| `02` | Black lace | Twin tails | Yes |
| `03` | White top | High ponytail | No |
| `04` | Kimono | Bun | No |

The Ani preset starts with outfit `01`, blond hair, and the front pose. Equipping an outfit restores its stockings, cancels the current activity, and clears contact. A hem lift ends on `stop-lift` or after 30,000 ms. Dances use `stop-dance`.

## Transparent Click-Through Window

The desktop window accepts input on the character silhouette, open menus, chat, settings, and visible controls. Empty space and the cast shadow pass clicks to the window underneath. A press that began on the companion retains input during a drag; releasing restores silhouette passthrough. Transparent holes in a glTF base-color texture pass clicks unless another visible surface lies behind them.

- On tiling Wayland compositors, configure floating and always-above rules for app ID `OpenANImates`.
- ShojiWM sessions with a Wayland display use native Wayland. Other Linux sessions prefer X11 when `DISPLAY` exists. Override with `OPENANIMATES_WINDOW_BACKEND=wayland` or `x11`.
- In ShojiWM, `OPENANIMATES_SHOJI_INPUT=1` uses `animates.input` (app ID `AnimatesDesktop`).

| Platform | Native input path |
| --- | --- |
| Linux X11 | X Shape 1.1 input rectangles in client pixels, sent asynchronously on a private connection. |
| Linux Wayland | Surface-local `wl_region` applied via `wl_surface.set_input_region` on surface commit. |
| Windows | Winit layered-window mouse passthrough + 20 ms `GetCursorPos` / `ScreenToClient` re-entry polling. |
| macOS | Winit AppKit mouse passthrough + 20 ms NSWindow pointer polling (Retina-aware). |
| Android | Activity receives touch across its normal bounds. |

Inspect input masks headlessly:

```sh
openanimates inspect-input-mask mannequin --width 440 --height 610 --dpi 1.5 --ui 12,12,83,32
openanimates inspect-input-mask character.vrm --zoom 1.2 --pose back --hold left-hand,0.48,0.55,0.1
openanimates inspect-input-mask character.glb --clip 0 --time-ms 400 --point 220,305 --drag
```

## Controls & Interactions

- **Menu:** right-click the character or press `F10`. Navigate with arrows, `Home`/`End`, `Enter`/`Space`, `Escape`. Touch users hold an unassigned body area for 550 ms.
- **Window modes (**Настройки → Режим окна**):** overlay, background, PiP, fullscreen, translucent holographic card.
- **Direct manipulation:** drag torso/waist to move the window, scroll to scale, grab head/hands/feet for IK reactions, lift simulated skirt hems, tear/repair stocking patches.
- **Back stance (**Повернута спиной**):** turns over 600 ms while keeping resting ankles planted.
- **Actions & context:** natural-language commands (`подними подол по центру`, `потанцуй`, `хватит`, `покрась волосы в розовый`, `постучи по экрану`, `отойди назад`) work across menu, text, and voice.

### Integrating Desktop Knocks on Linux

OpenANImates publishes screen-knock events atomically to `~/.local/state/animates/desktop-shake.json`:

```sh
dir="$HOME/.local/state/animates"
mkdir -p "$dir"
inotifywait -qm -e moved_to --format '%f' "$dir" |
while IFS= read -r file; do
    if [ "$file" = desktop-shake.json ]; then
        jq -c '{seq, at, kind, strength}' "$dir/$file"
    fi
done
```

## Imported Models, Materials & Lighting

Supported formats: **VRM 0.x / 1.0**, **GLB / glTF 2.0**, **Wavefront OBJ** (up to 250,000 triangles, 128 MiB buffers, 4096 px/side textures, 64 Mi-texels decoded budget).

### Lighting (`extras.openanimates.lighting`)

```json
{
  "space": "world",
  "direction": [0.4, 0.7, 0.6],
  "color": [1, 0.98, 0.95],
  "intensity": 0.6,
  "additionalIntensity": 0.1,
  "ambient": [0.25, 0.28, 0.32],
  "point": {"position": [-1, 1, 1], "color": [1, 0.8, 0.65], "intensity": 0.2, "range": 3}
}
```

- **Self-shadows:** shared 1024² depth map of live skinned geometry (including garment holes).
- **Normal maps & skin shading:** tangent-space `normalTexture`, toon `skin` (`scatterColor`, `rimColor`, `outlineColor`, `diffusion`, `faceShadow` SDF).
- **Toon, AO, Specular & MatCaps:** `occlusionTexture`, `KHR_materials_specular`, `extras.openanimates.toon` (`shadowColor`, `threshold`, `softness`, `additiveMatcap`, `shadowMatcap`, `alphaMatcap`, `outline`, `specularBaseMix`), and `KHR_materials_unlit`.
- **HDR Bloom:** `lighting.style.bloom` accumulates linear premultiplied color into RGBA16F with quarter-res highlight blur and smooth highlight shoulder.

## Model Inspection & CPU Benchmarks

```sh
cargo run --locked --features desktop --bin openanimates -- inspect-model character.vrm
cargo run --locked --features desktop --bin openanimates -- inspect-model character.vrm --hold left-hand 0.56 0.25 0.10
cargo run --locked --features desktop --bin openanimates -- inspect-model character.vrm --materials --material-faces 0,24,100
cargo run --release --locked --features desktop --bin openanimates -- bench-frame character.vrm --frames 100 --warmup 10 --mode all --width 440 --height 610 --verify-atlas true
```

Build the portable core library without desktop dependencies:

```sh
cargo build --no-default-features --lib
```
