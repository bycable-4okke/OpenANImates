# OpenANImates

OpenANImates is an independent Rust companion with a transparent desktop client, an interactive CLI and a Telegram gateway. DSH runs the agent's conversation and keeps its session across changes of avatar. Users choose the dialogue provider and model, speech recognition service and speech synthesis service independently. HTTP and simple stdio dialogue adapters are also available. A body can come from a local avatar package with its own wardrobe or the built-in mannequin. Users supply their own avatars and dance catalogs separately from the public distribution.

OpenANI-1 is a local motion and facial animation model for humanoid 3D avatars. The desktop client applies the producer's skeletal motion and 52-channel ARKit blendshapes to imported VRM/GLB humanoids. Model weights are hosted at [howdeploy/OpenANI-1](https://huggingface.co/howdeploy/OpenANI-1) and downloaded automatically on first launch.

### Local motion producer

In **Настройки → Сцена → OpenANI-1 · локальные движения**, select a trusted program, enter each argument separately and click **Запустить OpenANI-1**. Enable **Запускать автоматически** (`openani_auto_start` in the agent profile) to start with the active humanoid at launch and after an avatar asset change. A full argument equal to `{avatar}` is replaced with the active model path. For example, `"openani":{"program":"/absolute/path/to/producer","args":["--avatar","{avatar}"]}` passes that path to the producer. The program runs with the current user's OS permissions. Avatar packages cannot configure executables. This interface is available in native desktop builds on mapped GLB/VRM skeletons.

The host starts the executable directly and exchanges UTF-8 JSON lines over stdin and stdout. It forwards a limited set of OS runtime, library path, locale, temporary directory and GPU selection variables. Supply producer-specific settings through its own arguments. Answer each request with one newline-terminated line of at most 16 KiB. Reserve stdout for the protocol. A minimal exchange in wire order follows.

```jsonl
{"type":"init","version":1,"bones":["hips","leftUpperArm"]}
{"type":"ready","version":1}
{"type":"sample","time_ms":250,"state":{"pose":"Front","activity":"Idle","reaction":"Neutral","contact":null}}
{"type":"pose","time_ms":250,"rotations":{"leftUpperArm":[0,0,0.258819,0.965926]}}
{"type":"stop"}
```

`bones` lists supported semantic joints on the current avatar. Timestamps are integer milliseconds since readiness. Echo the requested timestamp exactly. Each pose is a complete sample. Unit quaternions use `[x,y,z,w]` in a canonical rest basis (+X anatomical left, +Y up, +Z toward the viewer). For a joint with canonical world rest rotation B, the local rotation becomes `restLocal * inverse(B) * delta * B`. The desktop uses streamed rotations for the upper body. The host places the pelvis and feet for standing and steps, layers pointer reactions and speech onto the pose, and solves contact before skinning. Dances use their own tracks.

A producer can advertise `"garment_profile":true` in its ready message. Each sample then includes `state.garment`, the visible skirt outline in metres relative to the hips. Its 18 bands are 4 cm tall and start 64 cm below the hips. Each row contains the minimum and maximum X and Z, followed by the four diagonal maxima (+X+Z, +X−Z, −X+Z, −X−Z) on unit axes. Here +X points to the character’s right. An empty band has minimum X greater than maximum X. When the host requests `state.standing_arms`, a producer may return `"standing_arms":true` in the pose. The host then applies shoulder, upper arm, forearm and wrist rotations relative to the standing pose for the current outfit. Other joints use the rest basis as above.

The host holds one in-flight request and the latest pending sample. Startup allows 60 seconds and each sample allows 2 seconds. The desktop accepts replies up to 500 ms old, holds the last displayed base during a delay, and blends into the resumed stream. On stop it sends the final message, closes stdin and reaps the process. Producers should exit promptly on stop or EOF. Desktop playback and the diagnostic CLI use the same retargeting path. The Android and Telegram clients use their existing animation paths.

```sh
openanimates probe-openani character.vrm --profile agent.json --times-ms 0,250,500
openanimates probe-openani character.vrm --profile agent.json --times-ms 0,250,500 --baseline
```

Add `--hold left-hand X Y Z` (or another hand/foot, normalized avatar coordinates) or `--dance` to check precedence. Output includes offered bones, `frames` and an `after_stop` snapshot at the last timestamp. Each snapshot reports received rotations, actual joint metrics, anchors and the skinned geometry fingerprint. The baseline evaluates the same inputs with the producer disabled.

## Run

```sh
cargo test --offline
cargo run --offline -- resolve-outfit 'надень кимоно'
cargo run --offline
cargo run --offline -- --preset ani
cargo run --offline --features desktop --bin openanimates-desktop
```

The resolver writes an outfit ID or `none`, followed by a newline. Use `resolve-outfit --profile FILE PHRASE` for an avatar's vocabulary. The original form without a profile retains the Ani script vocabulary. The interactive process accepts one command per line. Enter `help` for the full list and `quit` to finish. To replay a script, redirect a text file into the executable. Each successful action prints the resulting state. Invalid commands print an error to stderr, preserve the previous state and allow the session to continue. A session with any command error exits with status 1. The following example uses `--preset ani`.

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

## Behavior

A clean installation starts with the neutral **Компаньон** and one **Базовый образ**. Set `"wardrobe":"ani"` to select the following original preset. Profiles saved by earlier versions with an Ani outfit or outfit assets retain that selection.

| ID | Outfit | Hairstyle | Dress lift and stocking damage |
| --- | --- | --- | --- |
| 00 | Bare | Previous style | No |
| 01 | Gothic dress | Twin tails | Yes |
| 02 | Black lace | Twin tails | Yes |
| 03 | White top | High ponytail | No |
| 04 | Kimono | Bun | No |

The Ani preset starts with outfit 01, blond hair and the front pose. Color applies across outfits. Equipping an outfit restores its stockings, cancels the current activity and clears contact. A lift from an enabled edge ends on `stop-lift` or after 30,000 ms. Dances use a separate `stop-dance` action.

The host advances simulated time explicitly with `advance`. A hand grab initially attracts the gaze to the hand. The default tuning shifts the gaze to the viewer after one second of stillness and produces puzzlement after four seconds of stillness. A slow direction reversal produces a happy reaction. Movement at 600 horizontal units per second or faster irritates the companion, and three jerks can break contact. Head taps and strokes differ: strokes require 350 ms of held contact and at least four horizontal units of motion. Timing and motion thresholds other than the 30-second lift limit are prototype settings exposed through `Tuning`. A host supplies signed horizontal displacements in its chosen coordinate scale.

## Desktop

### Clicking through the transparent window

The desktop window accepts input on the character silhouette, open menus, chat, settings and visible controls. Empty space and the cast shadow pass clicks to the window underneath. A press that began on the companion or its controls retains input during the drag. Releasing restores the silhouette. Transparent holes in a glTF base-color texture pass clicks unless another visible surface lies behind them. Coverage uses one sample per logical point on windows up to 1600 points per side. Larger windows use a coarser grid. Thin edges and bilinearly filtered alpha boundaries can differ from the input region.

The borderless desktop window requests transparency and always-on-top placement. On tiling Wayland compositors, configure floating and always-above rules for the exact app ID `OpenANImates`. ShojiWM sessions with a Wayland display use native Wayland, including when XWayland is available. Other Linux sessions prefer X11 when `DISPLAY` exists. Set `OPENANIMATES_WINDOW_BACKEND=wayland` or `x11` to choose explicitly.

Right-click the avatar or press F10 in the focused window. Use Up, Down, Home and End to select rows, Right to enter a list, Enter or Space to choose, and Left or Escape to back out. Desktop keeps the parent menu and list side by side. **Настройки → Режим окна** changes between overlay, background, PiP, fullscreen and the translucent holographic card.

In ShojiWM, `OPENANIMATES_SHOJI_INPUT=1` uses the existing `animates.input` compositor service for right-click near the silhouette, scroll, window placement and the optional global PTT shortcut. This mode identifies the surface as `AnimatesDesktop`. Run one companion with this app ID per compositor session.

| Platform | Native input path |
| --- | --- |
| Linux X11 | X Shape 1.1 input rectangles in client pixels. The app sends changed regions asynchronously on a private connection to the same server. |
| Linux Wayland | A surface-local `wl_region` is applied with `wl_surface.set_input_region` on the current display. The visual buffer and input region take effect together at the next surface commit. |
| Windows | Winit toggles the layered window's mouse passthrough. While it ignores mouse events, the client samples the pointer with `GetCursorPos` and `ScreenToClient` at a requested 20 ms interval. |
| macOS | Winit toggles AppKit mouse passthrough. The same timer reads the pointer relative to the current NSWindow and converts it into view coordinates, including Retina scale. |
| Android | The activity receives touch across its normal bounds. |

Windows and macOS re-entry can take one polling interval plus frame preparation time. A fast move followed immediately by a click can reach the preceding region. These paths use the current position without recording pointer history or installing system-wide hooks. Unsupported native window systems use ordinary rectangular input. Numbers below can be verified without creating a window. Native event delivery and monitor transitions still require a desktop session.

```sh
openanimates inspect-input-mask mannequin --width 440 --height 610 --dpi 1.5 --ui 12,12,83,32
openanimates inspect-input-mask character.vrm --zoom 1.2 --pose back --hold left-hand,0.48,0.55,0.1
openanimates inspect-input-mask character.glb --clip 0 --time-ms 400 --point 220,305 --drag
```

The diagnostic emits JSON arrays of client-pixel rectangles `[left, top, width, height]` for `body`, `shadow` and `input`. The top-left pixel is the origin, and right and bottom bounds are exclusive. Supply each UI rectangle in logical points using `--ui x,y,width,height`. The desktop derives them from the current widget layout. Use repeated `--point x,y` in logical points to query the visible face index, source texture index and interaction target at individual positions. A transparent foreground texel allows the query to reach the geometry behind it. `bench-frame` includes CPU time for preparing the input region under `ms.input_mask` and in the total. It reuses the prepared idle region and skips silhouette generation during active holds.

### Controls

**Повернута спиной** turns the view over 600 ms and moves the pelvis slightly back, with a small bend at the spine and knees. A mapped humanoid uses its leg length and anatomical axes to set the displacement. Both resting ankles keep their original positions and orientations. The built-in mannequin uses the same proportions. Clicking the posterior part of the pelvis through the current outfit prompts a brief embarrassed reaction. A higher click on the back still lets you drag the window. Authored dance poses take priority; stopping a dance restores the selected stance. The Telegram gateway also remembers the selected stance for each chat.

```sh
openanimates inspect-model character.vrm --action "повернись спиной" --advance 300
openanimates inspect-model character.vrm --pose back --press backside --release --advance 100
openanimates inspect-model character.vrm --pose back --action "повернись лицом" --advance 600
openanimates inspect-input-mask character.vrm --turn-to back --time-ms 300 --point 220,305
```

`stance` reports the turn fraction, lean, brief recoil and number of rear pelvic faces. `pose_metrics.bones` contains measured world-space positions in normalized model units and bone orientations. `pose_metrics.morph_weights` and `gaze` show the eyelid and expression changes for a rear click. The response peaks around 100 ms and settles within 650 ms from the press, including after an early release. `--pose` sets a settled starting pose. `--action` and `--advance` simulate the transition. Use `--pose back --point x,y` in the input diagnostic to query a settled rear surface in logical window points.

Right-click the visible character to open the Russian menu at the pointer. Hover a category to open its submenu beside it, or use F10, arrow keys, Home, End and Enter with the window focused. Escape dismisses the menu. Touch users can hold an unassigned body area for 550 ms. Android also provides a menu button. Drag the character's torso to move the window, scroll to change scale, or press its head and hands to interact. Settings accept a local Wavefront OBJ, glTF, GLB or VRM file. The loader fits the default scene to the viewport.

For a skinned glTF 2 model, open **Танец** to choose a named clip. Clips loop from their start time, and **Остановить танец** restores the base pose. The renderer blends up to four joint influences per vertex, including inverse bind matrices, and samples translation, rotation and scale channels using LINEAR or STEP interpolation. VRM 0.x and VRM 1.0 humanoid mappings supply head, hand and foot hit regions. Mapped upper and lower bones use two-link inverse kinematics with bend limits and the authored rest plane. Holding a foot shifts the hips toward the support leg and counterbalances the arms. Release blends limbs back over 220 ms. VRM 0.x forward orientation is normalized to the shared scene.

GLB binary chunks, sparse accessors, embedded base64 resources and local relative files beside a glTF document are supported. Base-color PNG/JPEG textures use the selected UV set and KHR_texture_transform. Compatible image, sampler and alpha settings share a decoded texture. OPAQUE, MASK and BLEND materials are handled. Texture limits are 4096 pixels per side and 64 megapixels in total. Morph positions use node or mesh default weights and authored LINEAR/STEP animation tracks before skinning, including facial and eye shapes. OBJ displays static polygon geometry. Imported glTF supports triangle primitives, up to 250,000 faces and 128 MiB of buffers. Desktop GL respects both sampler axes. Additional weight sets, CUBICSPLINE tracks, compressed geometry, VRM spring bones and animation audio remain outside the renderer.

The built-in mannequin supports dragging the hem of either dress directly, including side and center segments. Direct drag tracks the pointer until release. On a simulated skirt the hem is only lifted: it follows the pointer upwards up to the fabric's `lift` (0.25 m by default, set per fabric in `rig-dynamics.json`) and never farther than the cloth is long; the separate menu gesture retains its 30-second timer. Stockings have their own surface patches over the shin. A sufficiently large pull removes a patch, exposing its edges. Pulling a neighboring edge deforms nearby cloth while preserving the hole. Repair restores the intact surface. Directional shadows project the current geometry onto wall and floor receivers at the same scene scale. These interactions have numerical tests; their appearance requires a user check.

### Imported surface materials

The native GL renderer can use lighting from the root glTF `extras.openanimates.lighting` object. For example:

```json
{
  "space":"world", "direction":[0.4,0.7,0.6], "color":[1,0.98,0.95],
  "intensity":0.6, "additionalIntensity":0.1, "ambient":[0.25,0.28,0.32],
  "point":{"position":[-1,1,1],"color":[1,0.8,0.65],"intensity":0.2,"range":3}
}
```

Direction points from the surface to the light. With `space:"world"`, direction and optional point position/range are in original glTF coordinates and units, before avatar fitting. RGB lighting values are display colours: the renderer lights colours as they are stored and does not decode them to linear light. Coincident directional lights share one 1024² depth map of the current skinned geometry, including garment holes. Single-sided casters are drawn by their far side. The receiver steps one shadow texel off its surface and towards the light, scaled by `1.1 − N·L`, and a depth comparison filter softens the shadow edge. BLEND casters use a deterministic coverage pattern. The optional point light has smooth finite-range attenuation and contributes diffuse and specular light. Only the directional light casts self-shadows.

Desktop GL accepts a glTF tangent-space `normalTexture` with `scale` and its selected/transformed UV set. It reconstructs a tangent basis from the deformed surface and UV derivatives. In a toon material, the optional `skin` object accepts linear RGB `scatterColor`, `rimColor`, `outlineColor`, and scalar `diffusion`, `rimIntensity`, `rimThreshold`, `rimSoftness`, `rimBaseMix`. Diffusion wraps diffuse light across the terminator. The rim uses the angle between view and normal. A face can supply `skin.faceShadow` with `texture:{index}`, optional `mask:{index}`, `offset`, `threshold`, `softness`, `strength` and `replaceGeometry`. It compares the red channel to light azimuth in the posed head frame, mirroring UV0 for the other side of the face. The result adjusts the diffuse band before mesh shadows.

For tearable material, mark the outer surface `role:"stockings"` and its independent underlying surface `role:"skin"`. The latter has a 0.0002 normalized-unit depth bias for coincident surfaces. A tear removes the selected patch from color, shadow and picking. A normal body press begins window movement after six logical points of pointer travel. To follow a particular press numerically, run `openanimates inspect-input-mask avatar.glb --outfit 01 --fragment --pull X,Y,DX,DY`. The report identifies the captured target, the visible primitive after release, and the result after repair.

For a lit material the importer accepts glTF `occlusionTexture` and `KHR_materials_specular`. An optional toon band belongs to the **material**:

```json
{
  "occlusionTexture": {"index": 1, "strength": 0.7},
  "pbrMetallicRoughness": {"roughnessFactor": 0.55},
  "extensions": {"KHR_materials_specular": {
    "specularFactor": 0.75, "specularTexture": {"index": 2},
    "specularColorFactor": [1, 0.9, 0.8], "specularColorTexture": {"index": 3}
  }},
  "extras": {"openanimates": {"toon": {
    "shadowColor": [0.68, 0.70, 0.76], "threshold": 0.42, "softness": 0.16
  }}}
}
```

The native desktop GL renderer samples base color, AO and specular maps per fragment. Ambient occlusion uses linear red, specular strength uses linear alpha, and specular color RGB is decoded from sRGB. Each map has its own `texCoord`, `KHR_texture_transform` and wrap modes. The shared CPU renderer samples auxiliary maps at triangle centroids. Both paths share decoded image data by image index and limit total decoded textures to 64 Mi-texels.

The optional desktop fields inside `extras.openanimates.toon` are `additiveMatcap`, `shadowMatcap`, `alphaMatcap` and `outline`. Each MatCap takes a glTF texture reference `"texture": {"index": N}`, optional `mask` in the same format, and `intensity`. The color lookup uses the interpolated camera-space normal at `[0.5 + 0.5 Nx, 0.5 - 0.5 Ny]`. Masks sample the red channel at mesh UV0. Shadow blends a multiplicative RGB factor, additive adds tinted RGB above `brightCutoff` with `baseMix` and a smooth `maskRange`, and alpha blends tinted RGB by the MatCap's alpha. Shadow and alpha masks support `invertMask`. These layers preserve the glTF surface coverage. An outline with positive `width` expands the back-facing hull in projected normal direction and multiplies albedo by its `color` tint. The optional `specularBaseMix` (0–1) is the share of the surface's own colour in its highlight: 0 shines white, 1 shines in the colour of the surface. Hair defaults to 0.856, other surfaces to 0. These are approximations for authored materials. Transparent faces use back-to-front triangle order, so intersections can still show sorting artifacts.

The optional `lighting.style` controls overall `baseGain`, additional light `additionalGain` and RGB `additionalTint`, toon `shadowStrength` and RGB `shadowTint`, `rimGain`, RGB `rimTint`, `rimMask` and `outlineWidth`. Rim strength is the light added at the silhouette, `rimIntensity × rimGain`: 1 adds full white. Its `bloom` object accepts linear luminance `threshold`, `intensity`, linear RGB `tint` and 0–8 blur `iterations`. The desktop renderer accumulates linear premultiplied color into an RGBA16F target and filters highlights at quarter resolution after cutting them to what the screen shows (1.0), preserving silhouette alpha when compositing over the desktop. A smooth shoulder above 0.75 linear peak retains hue in bright skin and fabric. If floating-point color rendering is unavailable the app reports the missing bloom and applies the highlight shoulder directly.

Lighting uses a camera-space direction `L = normalize([-0.4,0.7,0.8])` and an orthographic view direction `V = [0,0,1]`. With `d = dot(N,L)` and `a = 1 + strength × (R − 1)`, smooth diffuse is `0.69a + 0.31 max(d,0)`. Toon instead blends from `shadowColor × a` to `[1,1,1] × (0.69a + 0.31)` with a smoothstep centered on `threshold` and full width `softness`; zero width gives a step. All three toon fields have the defaults shown above and accept values in [0,1]. The additional highlight is `0.26 × specularFactor × mapAlpha × specularColorFactor × linearMapRGB × max(d,0) × max(dot(N,normalize(L+V)),0)^p`, where `p = 2 + 126 × (1 − roughnessFactor)^2`. Omitted specular maps multiply by one. This is a direct-light approximation using surface coefficients and 8-bit output. The material with `KHR_materials_unlit` displays its base color and opacity directly.

The CPU pose applies weighted morph-target `NORMAL` deltas before the inverse-transpose skin or node transform and accounts for local garment deformation. The native desktop GL path interpolates the three posed normals. Missing normals use the current geometric normal. The shared CPU path for Android, Telegram, headless diagnostics and unsupported desktop GL uses one shading normal per triangle and supports the diffuse band and masked specular highlight. A successful desktop upload reports `surface=fragment-gl installed` and resource counts on stderr.

For a numerical check, `openanimates inspect-model MODEL --materials --material-faces 0,24,100` emits per-material counts and samples with AO, specular RGB, exponent, geometric and shading normals, base color, projected diffuse RGBA and additive highlight RGB. The same command accepts `--pose back`, `--hold left-hand X Y Z`, or `--clip INDEX --time-ms MS`. Face indices refer to the evaluated model. An edge-on triangle has null projected colors.

Inspect a local GLB, glTF or VRM without creating a window:

```sh
cargo run --locked --features desktop --bin openanimates -- inspect-model character.vrm
cargo run --locked --features desktop --bin openanimates -- inspect-model character.vrm --hold left-hand 0.56 0.25 0.10
cargo run --locked --features desktop --bin openanimates -- inspect-model animated.glb --clip 0 --time-ms 350
```

The JSON report includes file statistics, the model's name and VRM version, humanoid mappings, decoded texture counts, clip names, normalized endpoint coordinates, bounds and a geometry fingerprint for comparing poses on the same build.

Measure CPU preparation for an imported character in release mode with the same pose, shadow, depth sort, picking and egui mesh preparation used by the desktop client.

```sh
cargo run --release --locked --features desktop --bin openanimates -- bench-frame character.vrm --frames 100 --warmup 10 --mode all --width 440 --height 610 --verify-atlas true
```

The JSON gives median and 95th-percentile milliseconds per phase. Measurements exclude loading, checksum generation, egui submission, the GPU and window presentation. Rest repeats one pose and viewport. Hold moves the left wrist, and release samples its 220 ms return repeatedly. Both require a left-hand mapping. Animated uses the selected embedded clip (`--clip 0` by default) or procedural hip movement on a mapped skeleton. Checkpoints report original geometry and material order, UVs, shadow and anchors, plus the actual number of draw meshes after packing. Use `--outfit 01` to select an outfit and `--max-texture-side 4096` to exercise smaller pages. A value of zero disables packing.

Texture pages keep compatible filters together and reserve a one-pixel sampling border for each image using its S and T wrapping modes. A triangle fits when all three UVs can be mapped continuously into one tile. Other triangles use the original texture handle. That egui path applies the source S wrapping mode to both axes. The atlas adds at most 104 MiB per RGBA page and 192 MiB total pixel storage, beyond the decoded source images. The optional CPU atlas check fills actual pages and compares bilinear samples against their source images before timing.

In a headless test on a 54,728-triangle model, the same rest pose required one character mesh at a maximum texture side of 8192, 9,077 meshes at 4096 and 26,343 meshes at 2048. The desktop client uses the graphics backend's reported limit. Shadow and interface submissions are additional.

Build the portable core with `cargo build --no-default-features --lib`. The shared Android foreground window, ARM64 packaging instructions and touch acceptance scenarios are in [android/README.md](android/README.md).

## Conversation

In **Настройки**, select a dialogue model and **HTTP(S)**, **Программа** (simple JSON Lines), or **DSH SDK** (duplex JSON-RPC). Android offers HTTP(S). In **Диалог**, enter a message and send it. A recognized wardrobe request changes the outfit locally. Other messages go to the selected provider. The cancel button discards the pending turn. The local CLI supports the same transports.

```text
harness http
endpoint http://127.0.0.1:8080/v1/chat/completions
model my-installed-model
ask Привет!
wait
```

For remote providers use the full HTTPS Chat Completions URL. If required, set `OPENANIMATES_API_KEY` in the parent process environment. The HTTP adapter sends it as a bearer token to the configured endpoint. The default URL uses loopback. Sending a question or tapping the head with the equipped toy hammer invokes the configured harness. To avoid blocking in a CLI script, use `poll` or `cancel` instead of `wait`. A response must fit within 1 MiB and arrive within 90 seconds.

The HTTP adapter requests streaming by default and accepts either a complete JSON response or UTF-8 SSE Chat Completions chunks (`choices[0].delta.content`). Disable **Запрашивать поток ответа** or set `"streaming": false` in the profile for providers that reject streaming requests. The stdio adapter accepts a complete JSON line or consecutive delta lines terminated by a finish reason or `[DONE]`. Desktop displays text as it arrives and commits a completed question and answer to history together. A new input cancels the pending turn.

### DSH SDK

New desktop, CLI and Telegram profiles select **DSH SDK**. Choose a model ID in **Настройки** before sending a message. The registered default provider ID is `deepseek-official`. A different registered SDK provider can be selected independently. Android currently offers HTTP(S). The normal chat and microphone controls use the selected adapter. A portable profile can contain the following settings.

```json
{"harness":"dsh","model":"my-model","dsh":{"provider":"deepseek-official","runtime":"portable"},"speech":{"speak_replies":false}}
```

For a local or remote OpenAI-compatible service choose **Совместимый адрес** under **Маршрут модели DSH**, enter its API base URL (usually ending in `/v1`) and its context window in tokens, then select the model from the catalogue. The stock SDK loads its `@deepseek-ai/dsh-llm-pi-ai` adapter under provider ID `openanimates-compatible`. The same profile applies to desktop, CLI and Telegram. Selecting a route preserves the channel's session directory and optional memory tools.

```json
{"harness":"dsh","model":"local-dialogue","dsh":{"route":"compatible","base_url":"http://127.0.0.1:11434/v1","context_window":8192}}
```

Enter the key in **API-ключ на этот запуск** after setting the base URL. The desktop keeps it in memory for the current launch. Set `OPENANIMATES_DSH_API_KEY` in the process environment for repeated launches, CLI or Telegram. A loopback server without a configured key receives a placeholder for SDK compatibility. Remote endpoints require HTTPS. Credentials, query parameters and fragments in the URL are rejected. With `"dsh":{"route":"gpt"}`, the SDK registers its catalog provider `openai-codex`. Enter a supported model ID separately.

For GPT, click **Открыть управление аккаунтом DSH** or run `openanimates dsh-account PROFILE.json`. DSH opens its official owner panel in the default browser. In DSH choose **Модели → openai-login** and follow the SDK's account flow. Keep the companion or CLI running while using the panel. **Закрыть панель DSH**, exiting the app, typing `stop` in the CLI, EOF or Ctrl+C terminates the service. The owner check and browser access link are managed by DSH. Readiness reports the loopback service status only.

The web panel and the GPT route point DSH's credential backend at `<PROFILE.json>.dsh/account/.credentials.yaml`. Use the same agent profile path in Desktop, CLI and optionally `OPENANIMATES_TELEGRAM_PROFILE` to share this SDK account while conversation histories stay separate. Only DSH manages the file contents. One panel can run per agent profile. `openanimates dsh-account PROFILE.json --no-open` suppresses browser launch and prints one JSON readiness line with the public loopback origin. The authenticated URL is never printed by the companion. `probe-dsh` continues to use a disposable SDK home.

In the interactive CLI use `dsh-route compatible http://localhost:11434/v1`, `dsh-route gpt` or `provider deepseek-official`, then `model MODEL_ID`. Older profiles default to `"route":"registered"` and retain their configured provider. Additional route patches apply only to the stock SDK startup.

The portable launcher resolves both components relative to the running application. It executes `runtime/node/bin/node` (Windows `runtime/node/node.exe`) with `runtime/dsh/node_modules/@deepseek-ai/dsh/lib/bin.js --profile sdk-minimal --patch <absolute companion.yaml>`. Desktop settings show the selected executable and SDK entry point. A missing component reports the expected paths. Choose **Внешний dsh (PATH)** or set `dsh.runtime` to `path` to run your installed `dsh` with the same arguments and restrictions. Older profiles that explicitly selected DSH or supplied launch arguments use `auto`, which uses PATH when the runtime directory is absent. Previous explicit HTTP, stdio and custom SDK selections are retained.

Set **Каталог runtime DSH** (`dsh.runtime_dir`) to the absolute `runtime` directory of a separately unpacked OpenANImates bundle to reuse its Node and DSH packages.

Run `openanimates probe-dsh PROFILE.json` to verify the selected program and model settings. The probe initializes the SDK in a disposable home, requests shutdown and prints JSON with the runtime selection, program, entrypoint, provider, model and SDK serverInfo. It sends no prompt and creates no conversation identity. It verifies transport and startup. Account authentication, model access and generation require the SDK's normal provider flow.

OpenANImates creates a private working directory and a separate persistent `DSH_HOME` for each conversation identity. The supplied patch disables the persistent and terminal Bash and PowerShell plugins, filesystem, working-directory and MCP resources. Configure provider credentials through the selected SDK's supported mechanisms. Keep credentials out of the profile, arguments and patch. The application imports no browser sessions or account tokens.

For an alternative **trusted** SDK-compatible process set `dsh.program` to its executable and `dsh.args` to an array of individual strings, or edit the argument rows in settings. A custom command runs directly with its exact arguments, inherited working directory and the user's process permissions. The stock patch and private SDK home apply specifically to the stock command. The `dsh.custom` checkbox explicitly opts out with the same command line. The adapter rejects every SDK approval and cancels every SDK user question. A custom program or plugin can still perform operations using the user's OS permissions.

Typed and transcribed turns submit current companion context and the current phrase. DSH owns the conversation history. Each turn starts a peer, initializes it, resumes the saved SDK session if present, then prompts and waits. Matching, completed assistant text is delivered after the wait. Events from other sessions, reasoning, interrupted messages and duplicate sequences are excluded. After an ambiguous interruption the next turn resumes and drains the unfinished turn before sending a new prompt. A resume error is reported with its RPC method and code.

Stock DSH also registers the local `avatar` MCP server for ordinary user turns on desktop, CLI and Telegram, independently of the personal memory setting. For example, asking the agent to choose an outfit for a walk lets it read the current catalog and select a suitable entry. Direct wardrobe commands still work immediately.

| Tool | Arguments | Host result |
| --- | --- | --- |
| `avatar_state` | `{}` | Current avatar name, outfit and hairstyle IDs, hair color, base pose, garment capabilities and available IDs. |
| `avatar_apply` | `{"action":"outfit","value":"rain","request_id":"choice-1"}` | `{"request_id":"choice-1","changed":true,"state":{...}}` after the selected resource has been accepted. |

`action` accepts `outfit`, `hair` and `pose`. Choose a `value` from the returned `outfits[].id`, `colors` or `poses`. Each live user turn allows 24 avatar calls. Repeating a successful request with the same ID returns its receipt. Reusing that ID for different arguments fails. Cancellation, completion and a change of body invalidate pending actions. Actions already committed to the scene remain in effect. A rejected change returns an MCP error. When the last change failed, the host reports the failure to the user, preserving the reply if earlier changes succeeded.

Desktop installs the resource through its ordinary model loader. The CLI validates the selected outfit resource. Telegram validates it with the video avatar loader and saves it for the requesting account before confirming the tool. The MCP payload omits model paths, chat history and credentials. `openanimates probe-turn PROFILE --text "Выбери образ для прогулки"` reports the resulting outfit and local `selected_asset` for device-free diagnostics.

Desktop `avatar_state` also returns window mode, zoom, viewport and recent contact events. Select an effect from the event's own `effects` array and pass its `sequence` with `action: "reaction"` to `avatar_apply`. Reaction tickets expire after 12 seconds.

On Linux Desktop, **Спросить со снимком экрана** sends one fresh frame with the current DSH request. You can also type `/экран` or say **Посмотри на экран**. Capture uses `grim` with the active ShojiWM monitor or `xrandr` and FFmpeg with the primary X11 monitor. The selected DSH provider receives the JPEG as part of that request.

To connect existing Claude channels on Linux, set `dsh.agent_channels` in your desktop profile to an object mapping names to absolute paths of private channel sockets. Use `/агенты` to list configured names, `/агент ИМЯ` for status and the latest reply, and `/передай ИМЯ: текст задачи` to send to one connected session. The stock DSH tool `desktop_request` also handles explicit requests such as **Открой Ghostty**, **Открой CanvasTTY** and **Открой Brave** when their executables are on PATH. The user message specifies the exact action and the host permits one execution during that turn.

Identity records live beside the selected profile under `<profile>.dsh/desktop`, `cli` or `probe`. Telegram uses `<telegram-state>.dsh/bot-<bot-id>/telegram-<user-id>`. Keep these directories with the SDK state across restarts. A separate profile path or gateway state path creates a separate conversation. On Unix the adapter applies mode 0700 to its sidecar, active channel, stock SDK home and workspace, and 0600 to the identity, lock and patch. It also corrects permissions on earlier versions of its own active paths. Windows inherits the profile directory's ACL. Input is bounded to 1 MiB per line and 4 MiB of replies per turn, with a 90-second dialogue deadline. Normal shutdown allows the peer up to three seconds for its acknowledgement and another three to exit. Cancellation uses a short shutdown grace followed by kill and wait when needed.

To exercise the same turn controller and keep audio devices closed:

```sh
openanimates probe-turn /absolute/profile.json --text "Расскажи про облака."
openanimates probe-turn /absolute/profile.json --wav /absolute/input.wav
```

The WAV path uses the profile's configured transcription service. Enabling `speech.speak_replies` also exercises the configured TTS service and counts the returned WAV bytes. The probe prints timing and turn counters. For the returned text use `openanimates --profile /absolute/profile.json`, then `ask TEXT` and `wait`.

#### Building a portable distribution

Build the four native binaries for the destination OS and architecture. Supply an unpacked matching Node distribution and a clean SDK production deploy containing `node_modules/@deepseek-ai/dsh/lib/bin.js`. The packaging step uses Python 3.9+ and performs no installation or download.

```sh
cargo build --offline --locked --release --features desktop,packages --bins
python3 tools/package-runtime.py --platform linux --rust-dir target/release \
  --node-dir /build/node-linux --dsh-dir /build/sdk-deploy \
  --dsh-license /build/sdk-legal --rust-notices /build/rust-notices.txt \
  --out OpenANImates-linux.tar.gz
```

The destination file must be new. Linux and macOS produce tar.gz archives preserving internal SDK links. For a Windows ZIP use `--platform windows`, four Windows EXEs, Windows Node and a production `node_modules` with ordinary directories (for example a hoisted installation). A pnpm deployment with linked directories is supported by the tar.gz format. Use inputs built for the target, including any native Node modules. The packer collects the project license, supplied notices, Node's distribution license, SDK module files and license/notice files at the deploy root. Pass `--dsh-license` for an upstream license or directory of notices outside the deploy, and supply the Rust binary release's third-party notices in its directory or via `--rust-notices`. Release authors should check the notices against their exact dependency builds. Use only verified production inputs. Profiles, developer workspaces, authentication homes, avatars and dance catalogs belong outside these input directories. Archive order, timestamps and path spelling are fixed for reproducible packaging using identical inputs and tooling.

The Telegram gateway reads DSH settings from its portable profile and `OPENANIMATES_TELEGRAM_PROFILE`. Environment overrides are `OPENANIMATES_CHAT_HARNESS=dsh`, `OPENANIMATES_CHAT_MODEL`, `OPENANIMATES_DSH_PROVIDER`, `OPENANIMATES_DSH_PROGRAM`, and `OPENANIMATES_DSH_ARGS` (a JSON array of strings). SDK replies continue through the gateway's text, voice and video-note paths.

### Shared personal notes

Personal notes are off by default. In **Настройки → Личная память**, choose a dedicated private folder, turn on notes and select the desktop client and any Telegram accounts you personally own. The gateway independently enforces its usual private-chat allowlist. Point the desktop and gateway profiles at the same folder to share notes across their individual conversations.

```json
{"memory":{"enabled":true,"desktop":true,"telegram_ids":[17],"repo":"/absolute/private/companion-notes"}}
```

Use **Запомни: У моего вымышленного маяка зелёный фонарь.**, **Вспомни маяк фонар**, **Покажи заметки**, or **Прочитай заметку raw-…** in desktop, interactive CLI (`ask`, then `wait`), or an authorized Telegram chat. A write confirmation includes the actual record ID. Reading a raw record reports its originating channel, host turn ID and Unix timestamp in milliseconds. For longer lists or documents, follow the returned continuation such as **Покажи заметки 100**. The phrases **не запоминай**, **не сохраняй**, and **не записывай** veto writes for the current turn. A normal question with a veto can still receive a normal answer.

The host handles explicit memory commands with any dialogue adapter, including DSH. Local note commands and their results stay out of subsequent provider prompts. Normal conversations retain the selected provider's own session and data policies. Desktop speech and Telegram voice readbacks use the configured TTS when selected.

#### Model access through DSH

With the stock DSH profile, an authorized user's ordinary conversation also registers **five MCP tools**. The model can search before answering a personal question, read the supporting source and store a conversation summary. Model-driven memory sends the content of requested records into the selected DSH provider's conversation. To use only explicit local note commands, choose HTTP or simple stdio. Disabling personal memory or removing the account from its access list prevents tool registration on subsequent turns.

The ephemeral stock patch keeps the seven disabled plugins and inserts a separate `@deepseek-ai/dsh-mcp-client` named `memory`. It starts `openanimates memory-mcp` directly, with stdio transport and automatic reconnect disabled. Install the CLI beside the desktop or Telegram executable. CLI conversations use their own executable. Desktop text and microphone turns share the same host integration. Android uses its HTTP dialogue path.

| MCP tool | Arguments |
| --- | --- |
| `memory_search` | `query` |
| `memory_list` | Optional `offset` |
| `memory_read` | Record `id` and optional `offset` |
| `memory_note` | Optional `title`, and `body` or an exact `quote` from the current user turn |
| `memory_topic` | `slug`, `body`, `sources`, and `previous_revision` for an existing topic |

The server negotiates MCP 2025-11-25, 2025-06-18 or 2025-03-26. Each tool returns one text content block containing the host's JSON result, or `isError: true` with the reason. Model arguments select only the operation's documented fields. The host supplies the repository, channel, source phrase, DSH session ID, timestamp and host turn ID. A successful raw write and a topic revision record their actual session and turn. `не записывай`, `не запоминай` and `не сохраняй` prohibit writes for that turn while retaining read access. An assistant's text alone does not create a record.

The host serves this turn through a private Unix domain socket or a local Windows named pipe. A temporary descriptor holds the endpoint and a random capability; on Unix its mode is 0600 under a 0700 directory. The original phrase and policy stay in host memory. Negotiation and discovery can run in more than one helper process. The host accepts up to 24 tool calls shared by all helpers, only during the active prompt. Return, cancellation and the dialogue deadline revoke access. A write committed before revocation remains durable. A missing CLI or undiscovered tool set produces a visible adapter error.

To opt in with a trusted custom DSH configuration, set `dsh.custom_memory_mcp=true` (desktop checkbox **Профиль подключает MCP личной памяти**). Configure that server's MCP client to launch the absolute executable supplied in `OPENANIMATES_MEMORY_COMMAND` with the sole argument `memory-mcp`, and pass its inherited `OPENANIMATES_MEMORY_BRIDGE` environment value to that child. The value is a path to this turn's descriptor. Keep the descriptor and its contents out of logs and prompts. Custom DSH command arguments stay exactly as configured. A custom program runs with the account's ordinary process permissions.

The five operations below are also available as `openanimates memory PROFILE '<JSON>' [--text 'current user turn']`, or as a single chat command `/memory <JSON>`. The CLI uses the desktop memory permission. It prints one JSON result on stdout or a diagnostic on stderr and a nonzero exit status.

| Operation | Example JSON |
| --- | --- |
| Store a raw note | `{"op":"note","quote":"зелёный фонарь"}` |
| Find current notes and topics | `{"op":"search","query":"маяк фонар"}` |
| List a page | `{"op":"list","offset":0}` |
| Read a page, including an archived revision | `{"op":"read","id":"topic-маяк","offset":0}` |
| Write or revise a topic | `{"op":"topic","slug":"маяк","body":"Описание маяка.","sources":["raw-…"],"previous_revision":null}` |

For a summary, use `{"op":"note","title":"Цвет огня","body":"Владелец описал зелёный фонарь.","quote":"зелёный фонарь"}`. The quote is optional with a body. Each supplied quote must be an exact substring of the current user turn. A CLI raw write requires `--text` to supply that turn. The host supplies provenance. Raw IDs hash the complete original Markdown with SHA-256. A topic update requires the current full-file SHA-256 revision from a read or list, plus 1–8 raw source IDs for this update. The replacement retains previous source links and links to the archived revision. A stale revision produces a conflict. Search matches any Unicode word prefix, folds case and ё/е, and ranks multiple term matches and title hits higher. It returns up to 10 records. List pages contain at most 100 records, read pages 10,000 Unicode scalar values. Both return `next_offset` when another page exists.

The repository contains `raw-*.md`, `topic-*.md` and `archive-*.md`. The leading HTML comment carries JSON metadata. Edit a topic's Markdown body to update its revision and searchable text immediately. Raw and archive records are content-verified. Host clients lock the repository during reads and writes, sync a temporary file and publish it by rename. Editors running independently should respect `.openanimates.lock` to serialize simultaneous writes. The folder can be newly created under an existing parent. On Unix use mode 0700 for the repository and 0600 for records. The program leaves permissions of existing user paths under the owner's control. Windows uses the folder's ACL. The filesystem adapter opens components under directory handles and accepts single-link regular files. Keep private backups of the repository when moving to another machine.

### Actions and interaction context

The menu, typed dialogue and transcribed speech share companion actions. Examples include `подними подол по центру`, `подними подол слева`, `потанцуй`, `хватит`, `покрась волосы в розовый`, `постучи по экрану` and `отойди назад`. The two dresses support the 30-second hem gesture. The stop command ends the current dance or gesture. The spray can follows the character's hand. Use **Действия** to equip or put away the toy hammer.

The CLI accepts `say PHRASE` for local actions and `ask PHRASE` for dialogue or local actions. Outfit requests complete silently in dialogue even when repeated. The next question carries the recent outfit count over a 15-second window, the current appearance and timestamped interactions. Use `events` to inspect that context and `advance MILLISECONDS` to move the CLI clock. A head tap with the toy hammer queues one complaint for the selected harness.

In the desktop app a short mouse tap on the head starts a recoil, followed by a knock on the desktop. Stroking the crown is a separate gesture. With the toy hammer equipped, the same click sends a complaint to the current dialogue harness. DSH uses it to review the last request and response. Dragging the waist or torso carries the avatar window. The chest has its own pointer-driven spring response.

#### Integrating desktop knocks on Linux

OpenANImates publishes contacts from the active animation to `~/.local/state/animates/desktop-shake.json`. Shoji Shell already consumes these events. Other panels can watch the containing directory for an atomic rename to that filename. This example prints one event per observed update with inotify-tools and jq.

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

For a new `seq`, use `kind == "knock"` and the normalized `strength` to drive a panel animation. On `restore`, return the panel to its resting layout. The `at` value is Unix time in milliseconds. Ignore stale events on startup and respect the desktop's reduced-motion setting. The avatar also knocks in applications running without a shell integration.

A combined request such as `Надень белый топ и скажи, как тебе этот образ?` applies the outfit immediately and sends the question with the resulting appearance. For one minute after an explicit appearance discussion, the desktop can ask for a single optional reaction to a subsequent outfit change. It waits 750 ms and suppresses the reaction if the last 15 seconds contain multiple wardrobe selections. The provider may return an empty assistant message for this event. Silence creates neither a dialogue entry nor a voice request.

### Local profile and portable avatar

The graphical client saves the avatar path, appearance, pose, distance, zoom, dialogue and speech provider choices to `OpenANImates/profile.json` under the OS configuration directory. On Android the app uses private storage. `OPENANIMATES_PROFILE` sets a different personal file. To persist a scripted CLI session, use `openanimates --profile PATH`. API tokens are read from environment variables.

For a portable installation, place `openanimates-profile.json` beside the graphical executable:

```json
{"asset": "models/character.glb"}
```

Settings load in ascending priority from the built-in defaults, portable JSON and personal JSON. Each relative asset path resolves against its own JSON file. An explicit personal `"asset": null` selects the mannequin. `OPENANIMATES_AVATAR` overrides the asset for launch. You can also choose a model path in the graphical client.

For self-authored +Z-facing glTF/GLB models, an optional root-level bone map enables the same limb interaction code as VRM. Supply integer glTF node indices using VRM human bone names, for example `"extras": {"openanimates": {"humanoid": {"leftUpperArm": 3, "leftLowerArm": 4, "leftHand": 5}}}`. The importer rejects indices outside the node table. A declared VRM extension takes precedence. `openanimates inspect-model FILE` (build with `--features desktop`) reports the bone map, anchors and a null VRM version for a plain GLB.

### Imported wardrobe and expressions

Give a character its own name, forms of address and outfits in its profile. Entries appear in catalog order in the keyboard and pointer menus and Telegram's `/outfit` list. Typed and transcribed requests use the same vocabulary.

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

Optional `commands` are complete phrases that select the entry. Matching ignores case, ё/е, extra whitespace, commas and final sentence punctuation. A leading address using the avatar's name or alias is optional. Quoting or discussing the phrase leaves the selection alone. A command that selects two outfits invalidates the catalog.

IDs allow Unicode letters and numbers, dots, underscores and hyphens, up to 128 UTF-8 bytes. Each catalog accepts 1–256 entries within the 64 KiB profile limit. Names, aliases and IDs must identify one entry after case folding and ё/е normalization. Omitted `hairstyle` inherits the previous style. An omitted `hem` or `stockings` leaves that interaction unavailable. Allowed edge names are `left`, `center` and `right`. A per-entry `asset` selects a model, otherwise the shared profile asset is used. On a shared model, glTF material, mesh or primitive `extras.openanimates.outfits` and `hairstyles` are optional arrays of exact IDs. Both supplied filters must match. A hairstyle ID selects authored parts through these tags, or a hairstyle supplied by the outfit's model. The procedural fallback has three built-in hair shapes.

```sh
openanimates outfits --profile traveler.json
openanimates resolve-outfit --profile traveler.json 'Ивушка, надень гольфы!'
openanimates probe-turn traveler.json --text 'Ива, надень плащик!'
openanimates inspect-profile traveler.json --outfit trail
openanimates --profile traveler.json
```

In the interactive CLI, use `outfits`, `wear trail`, `say Ива, надень плащик!` and `status`. The profile saves the selected ID and inherited hairstyle as `selected_outfit` and `active_hairstyle`. Telegram uses the same profile layout and stores each allowed account's selection separately. Set `OPENANIMATES_TELEGRAM_PROFILE` for a gateway-specific profile.

#### Switch bodies while keeping the same agent

A separate UTF-8 avatar manifest supplies appearance within the current agent profile. It takes a format identifier, optional shared GLB, VRM or glTF asset, and a wardrobe using the schema above.

```json
{
  "format": "openanimates-avatar/1",
  "asset": "models/traveler.glb",
  "wardrobe": {
    "name": "Ива", "default": "rain",
    "outfits": [{"id":"rain","name":"Накидка","aliases":["накидку"],"hem":["right"]}]
  }
}
```

Open **Настройки → Окно и сцена → Персонаж**. Use **Выбрать пакет аватара** for a JSON manifest or **Выбрать 3D-модель** for GLB, glTF, VRM and OBJ files. **Вернуть выбор до пакета** restores the previous selection. In `openanimates --profile agent.json` use the following commands. Spaces in the path are supported.

```text
avatar load /absolute/path to package/avatar.json
avatar status
avatar reset
```

The agent profile stores `avatar_package` and the package's current outfit and hairstyle. The manifest's model references must resolve to files inside its directory. Unknown manifest fields are rejected. A successful switch keeps the current pose, conversation, DSH identity, personal memory configuration and speech services, and ends contact and playback associated with the old body. A failed live load keeps the active body and interaction. If a previously selected manifest is missing at startup, the CLI and desktop report the error and use the base appearance. The bundled release CLI decodes the selected model with the desktop mesh loader. A chat-only build validates the glTF structure, buffers and local resource references without preparing textures for display. The regular profile and raw-model settings remain available for the base appearance.

Set `"censor": true` on any outfit to draw two opaque screen-space covers at chest and pelvis, including in Telegram video. The default is false. The Ani preset enables covers for outfit 00. For a separate model per inherited hairstyle, add e.g. `"hair_assets":{"braid":"models/trail-braid.glb","short":"models/trail-short.glb"}` to that outfit. A matching file takes precedence over its `asset`.

An Ani portable or personal profile may also associate each built-in outfit with a file using the earlier `outfit_assets` layout. For outfit 00, an optional object selects the inherited hairstyle. Paths resolve against the JSON file that supplies them.

```json
{
  "asset": "models/base.glb",
  "outfit_assets": {
    "00": {"twin_tails":"models/bare-twins.glb","ponytail":"models/bare-pony.glb","bun":"models/bare-bun.glb","default":"models/bare.glb"},
    "01": "models/dress.glb",
    "outfit_04": "models/kimono.glb"
  }
}
```

The desktop keeps the active model in memory. Selecting another file loads and checks it before replacing the active resource. An error restores the previous outfit. Selecting a file or mannequin in settings pins the choice across outfit changes and restarts. **По наряду** resumes selection from the profile. `OPENANIMATES_AVATAR` takes priority at startup.

Authors can add `extras.openanimates` to a glTF material, mesh or primitive. Each field resolves in that order, with the primitive taking priority. The optional `outfits` field is an array such as `["01","02"]` and controls visibility. The `role` field accepts:

| Role | Effect |
| --- | --- |
| `skirt` | The importer locates lower-edge segments in bind space. Pulling a segment or asking the character to lift the hem displaces the actual skirt vertices. Small disconnected decorations are excluded. |
| `stockings` | Bind-space patches retain their identities during skinning. Tearing removes their triangles, dragging the exposed boundary displaces neighbors on the same leg and repair restores the surface. Model the skin and the stocking as separate surfaces. |
| `hair` | Hair color tints the material and the luminance of its base-color texture. Material opacity and hair detail are retained. |
| `garment` | Outfit visibility applies to the authored surface. |

Facial expressions belong to mesh extras. For example, `"extras": {"targetNames":["blinkLeft","blinkRight","blush"],"openanimates":{"expressions":{"blink":["blinkLeft",1],"blush":"blush"}}}`. Each binding accepts one name, a zero-based index, or a list of either. Supported expressions are `blink`, `blush`, `happy`, `angry`, `surprised`, `lookLeft`, `lookRight`, `lookUp` and `lookDown`. Interaction weights overlay authored morph animation. Unmarked materials and facial tracks retain their authored behavior.

Root `extras.openanimates.restingPose: "standing"` lowers mapped arms beside the torso while idle. A selected clip takes over the pose. For outfit 00 the renderer draws two opaque screen-space covers after all triangles, using mapped chest/spine and hips when available.

```sh
openanimates inspect-profile openanimates-profile.json --outfit 04 --outfit 00
openanimates inspect-model dress.glb --outfit 01 --action 'подними подол по центру' --advance 500
openanimates inspect-model dress.glb --outfit 01 --hold hem:6 0.08 0.05 0.20
openanimates inspect-model dress.glb --outfit 01 --tear stocking:left:3:4
openanimates inspect-model face.glb --press head --advance 500 --move 20
```

The numerical report includes geometry and color checksums, bindings, face count, anchors and cover positions. Telegram video notes use the portable profile beside the gateway executable, or a separate profile selected by `OPENANIMATES_TELEGRAM_PROFILE` with the same wardrobe fields. The gateway resolves the requesting chat's outfit and inherited hairstyle, loads the avatar once for the clip and samples the base-color textures on the CPU.

Mapped VRM fingers flex for a knock, hem pinch, spray grip and head stroke. Each hand derives its curl axes from the model's knuckle positions. Both hands participate in side and center hem gestures. Finger bending uses segment clearance, and rotation about the forearm shares wrist twist. During a sideways leg lift, ankle orientation, shoulder balance and the support foot use the solved pose. Gaze shifts smoothly from the held limb toward the viewer. External dance tracks take full control of the skeleton and expression weights during playback.

`inspect-model` and the model form of `inspect-dance` include normalized joint positions and XYZW orientations in `pose_metrics.bones`. The hand reports include palm normals, the separation between phalanx axes, and finger-tip positions. A tip uses a weighted mesh vertex, a terminal node or an estimate from the preceding phalanx; the report identifies the source. During a hem gesture, `pinch.hem_distance` measures the gap between the midpoint of the thumb/index tips and their selected cloth anchor. Effective reach depends on the model's arm lengths and cloth geometry.

For a local external adapter, select `harness stdio` and `executable /absolute/path/to/program`. Each turn starts the selected executable directly and writes one UTF-8 JSON line to stdin, then closes stdin. The request has fields `model` and `messages` (an array of `role` and `content` strings). Return one UTF-8 line in the form `{"choices":[{"message":{"role":"assistant","content":"Привет!"}}]}` with a final LF. The host owns history and cancels a pending child process when its operation is dropped. Starting a program grants it the local user's normal process permissions.

MIT covers the original project sources. Third-party dependencies and user-supplied models retain their own licenses.

## External dance catalog

Set `"dance_catalog":"dances/dances.json"` in a profile or use **Настройки → Библиотека танцев** to populate **Танцы**. A menu selection or a typed or transcribed request such as **Ани, станцуй образец!** starts the same player. **Хватит** stops motion and music. Selecting a dance loads its tracks in a background worker and retains the active avatar. On desktop, animation time follows the first scheduled output buffer. Motion completion ends the track even when the bundled audio is longer. A shorter audio track ends while the movement finishes. Android currently plays normalized motion silently.

When a profile names no catalog, the desktop client looks for installed dance packages where their players keep them: the directories in `OPENANIMATES_DANCE_PATH`, or otherwise `~/.local/share/Steam/steamapps/workshop/content/3625270` and `~/.config/unity3d/Shinymoon/MateEngineX/Mods`. Folders are searched to four levels. A `.me` archive is listed when it describes a dance and carries `dance.bundle`; `.unity3d` and `.bundle` files are listed by name, with a leading `Camera` dropped. The first forty titles in identifier order fill the menu. The packages stay in their folders.

A version 1 catalog resolves paths against its own directory:

```json
{"version":1,"dances":[{"id":"example","title":"Пример","aliases":["образец"],"motion":"example.motion.json","clip":0,"audio":"example.wav"}]}
```

Motion may be VRMA with `VRMC_vrm_animation`, glTF/GLB with mapped humanoid bones, or normalized JSON. The glTF modes read LINEAR and STEP rotations, hips translation, authored expression weights and VRMA look direction. For glTF morph animation, standard mesh `extras.targetNames` bind by name. Explicit `extras.openanimates.expressions` can group or rename channels. Target VRM models can also use their standard preset or custom expression bindings. The renderer converts rotation deltas through the rest orientation of each target bone. A missing target channel is skipped.

```json
{
  "version":1,"duration":1.0,
  "rotations":{"leftUpperArm":{"times":[0,1],"values":[[0,0,0,1],[0,0,0.38268343,0.9238795]]}},
  "hips":{"times":[0,1],"values":[[0,0,0],[0,0.05,0]]},
  "expressions":{"blink":{"times":[0,1],"values":[0,0.8]}},
  "look":{"times":[0,1],"values":[[0,0],[0.4,-0.2]]}
}
```

Times and duration use seconds. Rotations are XYZW quaternions expressing each joint's delta from bind in the neutral world basis (+Y up, +Z forward); parent motion is applied by the target hierarchy. Hips displacement uses fractions of the pelvis height above the feet. Look X points toward the character's left and Y points upward, both in the range −1 to +1. Expression values range from zero to one. Each track can set `"step":true`. Music accepts mono or stereo PCM16 RIFF/WAV up to 192 MiB, independently from speech's 16 MiB limit. The catalog may omit audio.

```sh
cargo run --locked --features desktop --bin openanimates -- inspect-dance dances/dances.json
cargo run --locked --features desktop --bin openanimates -- inspect-dance dances/dances.json example 0.5 model.glb
cargo run --locked --no-default-features --features packages --bin openanimates-packages -- /path/to/packages
```

The desktop library accepts a folder of `.me`, `.unity3d` and `.bundle` dances, one package, or a JSON catalog referencing packages. The importer reads Unity's streamed, dense and constant Humanoid curves and recognized blend shapes, then uses the same player as normalized clips. It chooses a Humanoid clip and the longest readable embedded soundtrack by default. Use `clip_id` and `audio_id` to select exact Unity object IDs, or override the soundtrack with an external PCM16 `audio` file. The package inventory reports IDs. Joint orientations approximate Unity's avatar-specific retargeting. Camera, Unity IK and ACL-compressed motion require additional support. Keep the library and its media outside the public distribution.

## Voice

In **Настройки → Голос и микрофон → Озвучка**, select **Движок синтеза** and **Голос**. **Silero · v5_ru** uses the installed service on loopback port 8765. **ESpeech · Маша** uses port 8766. The local services must be running. On Linux installations with the corresponding systemd units, start them with `systemctl --user start animates-speech.service` or `systemctl --user start animates-espeech.service`. **Свой HTTP(S)** uses the configured URL and the model and voice selected in the speech panel. Speech recognition has its own **Распознавание речи** page.

The CLI recognizes a PCM16 WAV file and writes synthesized speech to a new file:

```sh
export OPENANIMATES_STT_URL=http://127.0.0.1:8080/v1/audio/transcriptions
export OPENANIMATES_STT_MODEL=whisper-1
export OPENANIMATES_TTS_URL=http://127.0.0.1:8080/v1/audio/speech
export OPENANIMATES_TTS_MODEL=tts-1
export OPENANIMATES_TTS_VOICE=alloy
cargo run --locked -- transcribe recording.wav
cargo run --locked -- synthesize reply.wav 'Привет!'
```

Optional bearer credentials come from `OPENANIMATES_STT_KEY` and `OPENANIMATES_TTS_KEY`. The STT contract uses multipart POST with `model` and `file` fields and a JSON `text` response. TTS uses JSON POST with `model`, `voice`, `input` and `response_format: wav`. WAV support covers RIFF PCM16, one or two channels, 8–192 kHz and up to 16 MiB per file.

In desktop **Диалог**, type a message or hold the microphone button and release to transcribe. Both inputs use the same dialogue history and speech queue. The first complete sentence can enter synthesis while the harness is still returning text. The queue prefetches up to one WAV during playback and plays sentences in order. Disable **Озвучивать ответы на текст и речь** (`speech.speak_replies`) for text-only replies. Local outfit and dance commands run silently.

**Прервать ответ**, sending another message, or pressing the microphone button interrupts a reply. Push-to-talk waits for the previous speech output worker to close, then allows 100 ms of quiet before capturing while the button is held. Capture is limited to 30 seconds. Linux, Windows and macOS desktop builds use CPAL. Linux requires ALSA development headers. Device behavior and OS microphone permissions need interactive verification. Android currently provides a source-only text client, including streamed text.

Tap right Alt to open text input at the centre of the display. Tap it again with a draft to send. Hold it for 200 ms to record and release it to transcribe. The companion viewport keeps its own position and size. Escape closes text input. F9 also records while the app is focused. Global right Alt is available via ShojiWM's input service or native polling on X11, Windows and macOS.

Desktop speech and Telegram video notes share a WAV-derived animation track. Short overlapping windows estimate energy and the first two vocal resonances every 20 ms. Five blended vowel weights drive the mouth; low energy closes it. Small head and chest movements follow speech energy. Each desktop sentence is analysed once on the audio worker. Sampling starts at the first CPAL buffer's scheduled playback instant and ends at the WAV duration, cancellation or mute. Dance audio has its own clock. An external dance retains its authored face and bone motion.

The model uses per-mesh `extras.openanimates.expressions` mappings named `aa`, `ih`, `ou`, `ee`, `oh`, VRM 1.0 expression binds, VRM 0.x blend-shape groups or matching target names. VRM morph bind weights apply individually. Unmapped vowels can open a `jawOpen` morph or rotate a semantic `jaw` joint. A static mesh retains its geometry. Vocal resonances approximate vowel shapes and can confuse similar vowels across speakers. This uses the source audio alone.

```sh
openanimates inspect-speech character.vrm reply.wav --time-ms 0,120,340,850
```

The JSON report includes vowel weights, estimated formants in Hz, mouth opening, head motion, current posed geometry fingerprint, bones and morph weights. Each vowel binding triple contains the node index, the morph index and its weight. Use `mannequin` in place of the file name for the built-in companion. All times are relative to the first sample.

### Hands-free conversation

Enable **Разговор без кнопки** in the desktop dialogue or speech settings for the current session. The microphone starts closed on each launch. An on-stage **Выключить микрофон** button turns listening off even with the chat panel closed. While enabled, the app monitors the default input continuously, including during speech or dance music playback. Detected user speech interrupts the previous reply. Each completed utterance goes to the configured STT endpoint once.

The capture worker mixes timestamped digital copies of the speech and music actually submitted to CPAL, after device-rate conversion. It processes 10 ms mono blocks at 16 kHz. A linear acoustic path estimate removes early reflections on the microphone timeline. Sonora's WebRTC AEC3 supplies an additional residual-echo estimate for the gate, and Earshot classifies speech. The detector retains up to 480 ms before triggering and waits for 420 ms of quiet to end a turn. The STT buffer holds at most 30 seconds per utterance. Both upstream DSP libraries use BSD-3-Clause licenses. [Sonora](https://github.com/dignifiedquire/sonora) · [Earshot](https://github.com/pykeio/earshot)

```sh
cargo run --release --locked --features duplex -- probe-duplex far.wav microphone.wav
openanimates probe-duplex far.wav microphone.wav --segments-dir new-utterances --trace
```

Both PCM16 WAV files start at the same time. They may have different rates or channel counts. The probe uses the desktop DSP, reports trigger and utterance boundaries in milliseconds, and can export the accepted 16 kHz PCM or 100 ms level samples. It opens no devices and calls no provider. Headless checks cover synthesized speech and simulated rooms. Actual CPAL timestamps, independent device clocks, hardware volume, speaker distortion, room changes and OS processing affect echo cancellation. Sound from other apps has no digital reference. Queue overruns discard interrupted capture, and input-device errors switch off hands-free mode. Device changes can require enabling it again.

Optionally set the STT word hint in settings, `speech.stt_prompt`, or `OPENANIMATES_STT_PROMPT` (for example `кимоно, тёмно-зелёный`). Nonempty hints are sent in the multipart `prompt` field. Their effect depends on the recognizer. The action resolver still requires a supported command.

```sh
openanimates probe-turn profile.json --text 'Что на полке?'
openanimates probe-turn profile.json --wav question.wav
```

The probe runs the configured providers and consumes synthesized WAVs without using an audio device. It emits per-turn counters, stage timestamps in milliseconds, media byte count and resulting activity. A null timestamp means the stage was skipped. Desktop settings show the same timing fields, including output worker submission and the first scheduled device callback. The probe leaves the output-device timestamps empty. A desktop speech preference affects desktop and the probe. Telegram keeps its channel-specific delivery rules below.

## Telegram gateway

`openanimates-telegram` is an independent long-polling desktop executable. It keeps each authorized private chat's companion state separate from the desktop window and other chats. Set `OPENANIMATES_TELEGRAM_TOKEN` to the bot token and `OPENANIMATES_TELEGRAM_ALLOWED` to comma-separated numeric user IDs using your normal secret configuration. Supply the chat provider and speech configuration described above. New profiles select DSH. For a loopback HTTP provider use:

```sh
export OPENANIMATES_CHAT_URL=http://127.0.0.1:8080/v1/chat/completions
export OPENANIMATES_CHAT_HARNESS=http
export OPENANIMATES_CHAT_MODEL=my-installed-model
export OPENANIMATES_TELEGRAM_STATE=/path/to/private-directory/telegram-state.json
cargo run --locked --features desktop --bin openanimates-telegram
```

The state directory must exist. The gateway locks its store to keep two pollers from sharing it. Outfit, inherited hairstyle, hair color and polling offset survive restart. HTTP and simple stdio keep conversation history in memory per user. DSH resumes the SDK conversation for that account. The allowlist is checked before media downloads, model calls and replies. Ctrl+C stops polling. Use `--once` to process one batch and exit.

The gateway saves accepted updates before acknowledging them. It persists the prepared response before synthesis or delivery and checkpoints each confirmed part. It retries known failures and resumes pending work after restart. If a connection ends during an unconfirmed send, inspect the private chat and stop the gateway before running `openanimates-telegram --resolve UPDATE_ID sent` or `openanimates-telegram --resolve UPDATE_ID retry`, with the same environment and state path. The first marks that part delivered and the second makes it eligible for the next run. The gateway reads STT and TTS from the layered Telegram profile.

| Input | Reply or effect |
| --- | --- |
| `/outfit`, `/hair` | List choices and display the active selection |
| `/outfit 04`, `/hair pink` | Save the selection and confirm it |
| Recognized natural-language outfit request | Change outfit quietly |
| Text question | Text answer with the current chat's appearance and conversation context |
| Voice message or `/voice TEXT` | Ogg/Opus voice reply |
| `/circle` | Silent two-second outfit preview |
| `/circle TEXT` | Square H.264/AAC video note with synthesized reply |

Media requires FFmpeg on PATH with the Opus, AAC and libx264 codecs. The gateway reads `openanimates-profile.json` beside its executable for the avatar and outfit assets. `OPENANIMATES_TELEGRAM_PROFILE` selects a separate gateway profile in its place. Each chat owns its pose and wardrobe. A spoken video note samples the same WAV as its audio track at 512×512 and fixed 30 FPS. Spoken replies may last up to 59 seconds. Explicit Russian delivery requests such as **ответь голосом**, **пришли кружок** and **ответь текстом** select the reply format. A combined clothing command and circle request shows the new outfit silently, or includes speech when a greeting or other message was requested. `OPENANIMATES_TELEGRAM_BASE` can override the Bot API for local testing. `OPENANIMATES_CHAT_HARNESS=stdio` and `OPENANIMATES_CHAT_EXECUTABLE` select the external JSON Lines adapter.

The ordinary test suite exercises filtering, appearance, chat context and deduplication against a loopback mock Bot API. To also verify generated media using installed software codecs without opening a device or window:

```sh
cargo test --locked --features desktop --test telegram -- --ignored
```
