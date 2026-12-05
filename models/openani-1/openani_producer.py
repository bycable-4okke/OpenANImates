#!/usr/bin/env python3
"""OpenANI-1 as the local motion producer of OpenANImates.

Separates calm idle (no dialogue) from active audio-driven speech:
- In silence: calm breathing/posture around the relaxed standing pose (TAIL,
  damped torso/arms, closed neutral mouth with gentle natural blinking).
- During speech: smooth crossfade into full-amplitude audio-conditioned body
  gesticulation (d3 body flow + g5 AE) and 52-channel ARKit facial animation
  (g6 face flow), then smooth return to calm idle when the utterance finishes.

stdout carries the JSON-lines protocol and nothing else; logs go to stderr.
"""
import argparse
import json
import math
import os
import sys
import threading
import time
from pathlib import Path

protocol, sys.stdout = sys.stdout, sys.stderr   # nothing but the protocol may reach the host

import numpy as np
import torch
from scipy.spatial.transform import Rotation

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from openani import features, garment as cloth, model
from openani.checkpoint import load_checkpoint
from openani.data import MEL_BEFORE, RATE, log_mel, read_wav, relative, turn_states
from openani.generate import Steering, strength
from openani.gestures import CLIPS, Pinned
from openani.live import tether
from openani.model import (
    FACE_DIM,
    HISTORY,
    MEL_BINS,
    MEL_FRAMES,
    PAUSE,
    SPEAKING,
    TAIL,
    WINDOW,
)
from rig import Rig

FPS, AHEAD, STEPS = 30, 1.6, 4   # frames/s; lookahead seconds (prefetched async); flow steps of the distilled student
DEFAULT_FACE = HERE / "openani-1-face.safetensors"
DEFAULT_CLIPS = HERE / "gesture-clips"
DEFAULT_HF_REPO = os.environ.get("OPENANI_HF_REPO", "howdeploy/OpenANI-1")


def ensure_weight(path: Path, hf_repo: str, required: bool = True) -> Path | None:
    """Return local checkpoint `path`, downloading it from Hugging Face if missing."""
    if path.is_file():
        return path
    repo = (hf_repo or "").strip().strip("/")
    if not repo:
        if required:
            raise FileNotFoundError(f"Missing OpenANI-1 weight {path} and OPENANI_HF_REPO is empty")
        return None
    base = os.environ.get("HF_ENDPOINT", "https://huggingface.co").rstrip("/")
    url = f"{base}/{repo}/resolve/main/{path.name}"
    part = path.with_suffix(path.suffix + ".part")
    path.parent.mkdir(parents=True, exist_ok=True)
    print(f"OpenANI-1 downloading {path.name} from {url} ...", file=sys.stderr, flush=True)
    try:
        import urllib.request
        headers = {"User-Agent": "OpenANImates/0.0.1-alpha"}
        token = os.environ.get("HF_TOKEN") or os.environ.get("HUGGING_FACE_HUB_TOKEN")
        if token:
            headers["Authorization"] = f"Bearer {token.strip()}"
        req = urllib.request.Request(url, headers=headers)
        with urllib.request.urlopen(req, timeout=120) as resp, open(part, "wb") as out:
            while True:
                chunk = resp.read(1024 * 1024)
                if not chunk:
                    break
                out.write(chunk)
        os.replace(part, path)
        print(f"OpenANI-1 downloaded {path.name} ({path.stat().st_size / (1024 * 1024):.1f} MiB)", file=sys.stderr, flush=True)
        return path
    except Exception as exc:
        try:
            if part.exists():
                part.unlink()
        except OSError:
            pass
        print(f"OpenANI-1 download failed for {path.name}: {exc}", file=sys.stderr, flush=True)
        if required:
            raise
        return None

ARKIT_52 = (
    "eyeBlinkLeft", "eyeLookDownLeft", "eyeLookInLeft", "eyeLookOutLeft", "eyeLookUpLeft", "eyeSquintLeft", "eyeWideLeft",
    "eyeBlinkRight", "eyeLookDownRight", "eyeLookInRight", "eyeLookOutRight", "eyeLookUpRight", "eyeSquintRight", "eyeWideRight",
    "jawForward", "jawLeft", "jawRight", "jawOpen",
    "mouthClose", "mouthFunnel", "mouthPucker", "mouthLeft", "mouthRight",
    "mouthSmileLeft", "mouthSmileRight", "mouthFrownLeft", "mouthFrownRight",
    "mouthDimpleLeft", "mouthDimpleRight", "mouthStretchLeft", "mouthStretchRight",
    "mouthRollLower", "mouthRollUpper", "mouthShrugLower", "mouthShrugUpper",
    "mouthPressLeft", "mouthPressRight", "mouthLowerDownLeft", "mouthLowerDownRight",
    "mouthUpperUpLeft", "mouthUpperUpRight",
    "browDownLeft", "browDownRight", "browInnerUp", "browOuterUpLeft", "browOuterUpRight",
    "cheekPuff", "cheekSquintLeft", "cheekSquintRight", "noseSneerLeft", "noseSneerRight",
    "tongueOut",
)

ARM_JOINTS = {
    side + part
    for side in ("left", "right")
    for part in (
        "Shoulder", "UpperArm", "LowerArm", "Hand",
        "ThumbMetacarpal", "ThumbProximal", "ThumbDistal",
        "IndexProximal", "IndexIntermediate", "IndexDistal",
        "MiddleProximal", "MiddleIntermediate", "MiddleDistal",
        "RingProximal", "RingIntermediate", "RingDistal",
        "LittleProximal", "LittleIntermediate", "LittleDistal",
    )
}


def smoothstep(t):
    t = max(0.0, min(1.0, float(t)))
    return t * t * (3.0 - 2.0 * t)


def idle_blink(time_sec):
    """Natural periodic eye blink every ~4.2 s (duration ~0.16 s)."""
    cycle = 4.2
    phase = (time_sec + 1.1) % cycle
    if phase < 0.07:
        return smoothstep(phase / 0.07)
    if phase < 0.16:
        return 1.0 - smoothstep((phase - 0.07) / 0.09)
    return 0.0


class AudioTimeline:
    """Continuous 24 kHz mono float32 speech buffer aligned to the 30 fps frame clock."""

    def __init__(self, mel_mean, mel_std):
        self.mel_mean = float(mel_mean)
        self.mel_std = float(mel_std)
        self.silence_mel = float((np.log(1e-5) - self.mel_mean) / self.mel_std)
        self.step = RATE // FPS  # 800 samples per 30 fps pose frame
        self.segments = []       # list of (start_frame, end_frame, pcm_float32, state_array)
        self.last_speech_end = -1000

    def add(self, start_frame, pcm):
        pcm = np.asarray(pcm, dtype=np.float32)
        if pcm.size == 0:
            return start_frame
        frames = max(1, int(np.ceil(len(pcm) / self.step)))
        if self.segments:
            prev_end = self.segments[-1][1]
            if start_frame < prev_end:
                start_frame = prev_end
        states, speech_end = turn_states(pcm, frames)
        end_frame = start_frame + frames
        self.segments = (self.segments + [(start_frame, end_frame, pcm, states)])[-32:]
        self.last_speech_end = max(self.last_speech_end, start_frame + speech_end)
        return start_frame

    def clear_after(self, frame):
        kept = []
        new_end = -1000
        for s, e, pcm, states in self.segments:
            if s >= frame:
                continue
            if e > frame:
                cut_frames = max(0, frame - s)
                pcm = pcm[: cut_frames * self.step]
                states = states[:cut_frames]
                e = s + cut_frames
            if e > s:
                kept.append((s, e, pcm, states))
                new_end = max(new_end, e)
        self.segments = kept
        self.last_speech_end = min(self.last_speech_end, max(new_end, frame))

    def snapshot(self):
        return list(self.segments), self.last_speech_end

    def has_audio_near(self, frame, segments=None):
        segs = self.segments if segments is None else segments
        for s, e, _, _ in segs:
            if s - FPS <= frame <= e + int(1.5 * FPS):
                return True
        return False

    def speech_envelope(self, frame, fade_in=7.0, fade_out=20.0, segments=None):
        """Smooth [0..1] envelope: 1.0 during queued speech, 0.0 in silence."""
        segs = self.segments if segments is None else segments
        weight = 0.0
        for s, e, _, _ in segs:
            if frame < s - 1:
                continue
            if s <= frame <= e:
                w = smoothstep((frame - s + 1.0) / fade_in)
            elif e < frame <= e + fade_out:
                w = 1.0 - smoothstep((frame - e) / fade_out)
            else:
                w = 0.0
            if w > weight:
                weight = w
        return weight

    def window_conditioning(self, first_frame, device, audio_snap=None):
        """Return (mel [1, 80, 72], turn_id, remaining [1, 2], speaking_bool) for [first_frame, first_frame + WINDOW)."""
        if audio_snap is None:
            segments, last_speech_end = self.segments, self.last_speech_end
        else:
            segments, last_speech_end = audio_snap
        if not self.has_audio_near(first_frame, segments=segments):
            mel = torch.full((1, MEL_BINS, MEL_FRAMES), self.silence_mel, device=device)
            # TAIL is trained in both d3 body and g6/face (unlike LISTENING which g6/face never saw).
            turn = torch.tensor([TAIL], device=device)
            remaining = torch.tensor([[-0.5, 1.0]], device=device)
            return mel, turn, remaining, False

        lead_frames = MEL_BEFORE // 2  # 14 pose frames
        total_pose_frames = lead_frames + (MEL_FRAMES - MEL_BEFORE) // 2 + 2  # 38 pose frames
        buf_start = first_frame - lead_frames
        buf = np.zeros(total_pose_frames * self.step + 1024, dtype=np.float32)

        for s, e, pcm, _ in segments:
            ov_start = max(s, buf_start)
            ov_end = min(e, buf_start + total_pose_frames)
            if ov_end <= ov_start:
                continue
            src_lo = (ov_start - s) * self.step
            dst_lo = (ov_start - buf_start) * self.step
            length = min(len(pcm) - src_lo, len(buf) - dst_lo, (ov_end - ov_start) * self.step)
            if length > 0:
                buf[dst_lo : dst_lo + length] = pcm[src_lo : src_lo + length]

        mel_np = log_mel(buf, total_pose_frames)[:MEL_FRAMES]
        if len(mel_np) < MEL_FRAMES:
            pad = np.full((MEL_FRAMES - len(mel_np), MEL_BINS), np.log(1e-5), dtype=np.float32)
            mel_np = np.concatenate((mel_np, pad), axis=0)
        mel_np = (mel_np - self.mel_mean) / self.mel_std
        mel = torch.from_numpy(mel_np.T.copy()).unsqueeze(0).to(device)

        mid = first_frame + WINDOW // 2
        turn_id = None
        for s, e, _, states in segments:
            if s <= mid < e:
                turn_id = int(states[mid - s])
                break
        if turn_id is None:
            turn_id = PAUSE if mid < last_speech_end else TAIL
        left = float(np.clip((last_speech_end - first_frame) / FPS, -2.0, 8.0))
        remaining = torch.tensor([[left / 4.0, 1.0]], dtype=torch.float32, device=device)
        speaking = turn_id in (SPEAKING, PAUSE) or mid <= last_speech_end + 8
        return mel, torch.tensor([turn_id], device=device), remaining, speaking


class GestureTimeline:
    """Scheduled body gestures (heart, wave, etc.) aligned to the 30 fps frame clock."""

    def __init__(self, known, clips_dir):
        self.known = list(known)
        self.clips_dir = clips_dir if clips_dir and clips_dir.is_dir() else None
        self.items = []  # list of (name, start_frame, end_frame, pinned_or_none)

    def add(self, name, start_frame, duration_sec):
        if name not in self.known:
            return None
        dur = max(2.0, min(8.0, float(duration_sec)))
        frames = int(round(dur * FPS))
        pinned = None
        if self.clips_dir is not None and name in CLIPS and (self.clips_dir / name / "motion.npz").is_file():
            try:
                pinned = Pinned(name, start_frame / FPS, dur, source=self.clips_dir)
                frames = len(pinned.clip)
            except Exception as exc:
                print(f"OpenANI-1 gesture clip load error ({name}): {exc}", file=sys.stderr, flush=True)
        end_frame = start_frame + frames
        # Replace any overlapping future gesture so the new command takes effect cleanly.
        self.items = [it for it in self.items if it[2] <= start_frame][-15:]
        self.items.append((name, start_frame, end_frame, pinned))
        return start_frame

    def snapshot(self):
        return list(self.items)

    def window_conditioning(self, first_frame, device, snap=None):
        items = self.items if snap is None else snap
        gesture_id = torch.zeros(1, dtype=torch.long, device=device)
        cue = torch.zeros(1, 2, device=device)
        active_pinned = []
        for name, begin_f, end_f, pinned in items:
            if begin_f - WINDOW <= first_frame < end_f and name in self.known:
                gesture_id[0] = self.known.index(name) + 1
                cue[0, 0] = (first_frame - begin_f) / FPS / 4.0
                cue[0, 1] = (end_f - first_frame) / FPS / 4.0
                if pinned is not None:
                    active_pinned.append(pinned)
        return gesture_id, cue, active_pinned

    def heart_envelope(self, frame, fade_in=10.0, fade_out=14.0, snap=None):
        """Smooth [0..1] envelope specifically for symmetric two-handed hearts (`heart`, `heart-send`)."""
        items = self.items if snap is None else snap
        weight = 0.0
        for name, s, e, _ in items:
            if name not in ("heart", "heart-send"):
                continue
            if frame < s or frame > e + fade_out:
                continue
            if s <= frame <= e:
                w = smoothstep((frame - s) / fade_in)
            elif e < frame <= e + fade_out:
                w = 1.0 - smoothstep((frame - e) / fade_out)
            else:
                w = 0.0
            weight = max(weight, w)
        return weight

    def envelope(self, frame, fade_in=6.0, fade_out=14.0, snap=None):
        """Smooth [0..1] envelope: 1.0 during a commanded gesture so arms aren't damped in silence."""
        items = self.items if snap is None else snap
        weight = 0.0
        for _, s, e, _ in items:
            if frame < s - 2 or frame > e + fade_out:
                continue
            if s <= frame <= e:
                w = smoothstep((frame - s + 2.0) / fade_in)
            elif e < frame <= e + fade_out:
                w = 1.0 - smoothstep((frame - e) / fade_out)
            else:
                w = smoothstep((frame - (s - 2.0)) / fade_in)
            if w > weight:
                weight = w
        return weight


class Body:
    """Continuous OpenANI-1 body + face generator."""

    def __init__(self, pack, face_pack, device, style, seed, leash, clips_dir=None):
        self.device = device
        self.leash = leash
        self.style_id = int(style)
        self.ae = model.MotionAutoencoder(**pack["ae"]["options"]).to(device).eval()
        self.ae.load_state_dict(pack["ae"]["weights"])
        self.gestures = list(pack["body"]["gestures"])
        self.flow = model.body_flow(gestures=max(len(self.gestures), 1), **pack["body"]["options"]).to(device).eval()
        self.flow.load_state_dict(pack["body"]["weights"])
        self.stats = {key: value.to(device) if torch.is_tensor(value) else value for key, value in pack["body"]["stats"].items()}
        self.offsets = pack["body"]["offsets"]
        self.rest = pack["rest"]
        self.style = torch.full((1,), self.style_id, dtype=torch.long, device=device)
        self.unnamed_style = self.flow.condition.style.num_embeddings - 1
        self.noise = torch.Generator(device=device).manual_seed(seed)
        self.steering = Steering()
        self.worn = cloth.describe(cloth.none(1, device))
        self.audio = AudioTimeline(self.stats["mel_mean"], self.stats["mel_std"])
        self.gestures_tl = GestureTimeline(self.gestures, clips_dir)
        self.shown = None

        self.face_flow = None
        self.face_stats = None
        self.face_rest = None
        self.face_shown = None
        if face_pack is not None:
            options = dict(face_pack["options"])
            options["gestures"] = max(len(face_pack.get("gestures", ())), 1)
            net = model.face_flow(**options).to(device).eval()
            net.load_state_dict(face_pack["ema"], strict=False)
            self.face_flow = net
            self.face_stats = {key: value.to(device) if torch.is_tensor(value) else value for key, value in face_pack["stats"].items()}
            mean = self.face_stats["face_mean"].detach().float().cpu().numpy()
            self.face_rest = np.repeat(mean[None, :], HISTORY, axis=0).astype(np.float32)

    @torch.no_grad()
    def window(self, first_frame, audio_snap=None, worn_snap=None, gesture_snap=None):
        mel, turn, remaining, speaking = self.audio.window_conditioning(first_frame, self.device, audio_snap=audio_snap)
        gesture_id, cue, active_pinned = self.gestures_tl.window_conditioning(first_frame, self.device, snap=gesture_snap)
        gesturing = bool(gesture_id.item() > 0)
        garment = self.worn if worn_snap is None else worn_snap
        if self.shown is None:
            start, root, yaw = self.rest, (0.0, 0.0), 0.0
        else:
            start = features.encode(self.shown[-HISTORY:])[0]
            # Gentle pull toward rest pose in silence so idle stays centered without window-edge jerks.
            leash = self.leash * 0.2 if (speaking or gesturing) else max(self.leash, 0.05)
            start = start + leash * (np.asarray(self.rest, np.float32) - start)
            forward = Rotation.from_quat(self.shown[-1, 183:187], scalar_first=True).apply([0, 0, 1])
            root, yaw = (float(self.shown[-1, 0]), float(self.shown[-1, 2])), float(np.arctan2(forward[0], forward[2]))

        stats = self.stats
        history = ((torch.from_numpy(np.asarray(start, np.float32)).to(self.device) - stats["mean"]) / stats["std"])[None]
        across, ahead, heading = (float(v) for v in relative(root[0], root[1], yaw, 0.0, 0.0, 0.0))
        anchor = torch.tensor([[np.sin(heading), 1 - np.cos(heading), 3 * across, 3 * ahead]], dtype=torch.float32, device=self.device)
        command = torch.from_numpy(self.steering.command(across, ahead, heading))[None].to(self.device)
        nothing = torch.zeros(1, dtype=torch.long, device=self.device)
        zero_cue = torch.zeros(1, 2, device=self.device)
        noise = torch.randn(1, model.LATENT_TOKENS, model.LATENT_DIM, device=self.device, generator=self.noise)

        if speaking:
            style_guidance, audio_guidance = strength(self.style_id, 1.5, 1.5)
        elif gesturing:
            style_guidance, audio_guidance = 1.0, 1.5
        else:
            style_guidance, audio_guidance = 1.0, 1.0

        latent = self.flow.sample(
            history, mel, turn, remaining, self.style, gesture_id, cue, anchor,
            steps=STEPS, guidance=audio_guidance, noise=noise,
            style_guidance=style_guidance, null_style=self.unnamed_style,
            garment=garment, command=command,
        ) * stats["latent_std"]
        made = (self.ae.decode(history, latent)[0].float() * stats["std"] + stats["mean"]).cpu().numpy()
        for pinned in active_pinned:
            pinned.apply(made, first_frame)
        frames = features.decode(np.concatenate((np.asarray(start, np.float32)[-1:], made)), self.offsets, root, yaw)
        frames = tether(frames, (0.0, 0.0, 0.0), 1.0)
        self.shown = frames[1:]

        face_frames = None
        if self.face_flow is not None:
            audio_segs = None if audio_snap is None else audio_snap[0]
            if speaking or self.audio.speech_envelope(first_frame + WINDOW // 2, fade_out=12.0, segments=audio_segs) > 0.005:
                fstats = self.face_stats
                fstart = self.face_rest if self.face_shown is None else self.face_shown[-HISTORY:]
                fhist = ((torch.from_numpy(np.asarray(fstart, np.float32)).to(self.device) - fstats["face_mean"]) / fstats["face_std"])[None]
                fnoise = torch.randn(1, WINDOW, FACE_DIM, device=self.device, generator=self.noise)
                known = self.face_flow.condition.style.num_embeddings
                fstyle = self.style if self.style_id < known else torch.zeros_like(self.style)
                fmel = mel
                if "mel_mean" in fstats and "mel_std" in fstats:
                    raw_mel = mel * float(stats["mel_std"]) + float(stats["mel_mean"])
                    fmel = (raw_mel - fstats["mel_mean"]) / fstats["mel_std"]
                face_norm = self.face_flow.sample(
                    fhist, fmel, turn, remaining, fstyle, nothing, zero_cue, anchor,
                    steps=STEPS, noise=fnoise,
                )
                face_frames = (face_norm[0] * fstats["face_std"] + fstats["face_mean"]).clamp(0.0, 1.0).float().cpu().numpy()
                self.face_shown = face_frames
            else:
                # Calm silence: keep face neutral without hallucinating speech movements.
                face_frames = np.zeros((WINDOW, FACE_DIM), dtype=np.float32)
                self.face_shown = None
        return frames, face_frames


def send(message):
    print(json.dumps(message, separators=(",", ":")), file=protocol, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model", type=Path, default=HERE / "openani-1-body.safetensors")
    parser.add_argument("--face", type=Path, default=DEFAULT_FACE)
    parser.add_argument("--clips", type=Path, default=DEFAULT_CLIPS)
    parser.add_argument("--hf-repo", default=DEFAULT_HF_REPO, help="Hugging Face repo id for automatic weight download")
    parser.add_argument("--avatar", type=Path, required=True, help="the GLB or VRM avatar shown by the host")
    parser.add_argument("--style", type=int, default=18, help="manner of motion, 0..82")
    parser.add_argument("--seed", type=int, default=int(time.time()) % 100000)
    parser.add_argument("--leash", type=float, default=0.03,
                        help="share of the way back to the relaxed pose every idle window starts with, 0..1")
    parser.add_argument("--device", default="cuda" if torch.cuda.is_available() else "cpu")
    args = parser.parse_args()
    first = json.loads(sys.stdin.readline())
    if first.get("type") != "init" or first.get("version") != 1:
        raise SystemExit("OpenANI-1: the host did not start with init, version 1")
    model_path = ensure_weight(args.model, args.hf_repo, required=True)
    face_path = ensure_weight(args.face, args.hf_repo, required=False) if args.face else None
    pack = load_checkpoint(model_path)
    face_pack = load_checkpoint(face_path) if face_path and face_path.is_file() else None
    rig = Rig(args.avatar, pack["rig"], set(first["bones"]))
    body = Body(pack, face_pack, args.device, args.style, args.seed, min(max(args.leash, 0.0), 1.0), clips_dir=args.clips)
    reference = rig.rotations(features.decode(body.rest[-1:], body.offsets))
    made = []           # body rotations per frame
    face_made = []      # [52] ARKit face weights per frame (or None)
    source = []         # corresponding model body frames for rewinding
    face_source = []    # corresponding model face frames for rewinding
    worn = cloth.none()[0].tolist()
    last_sample = None
    base = 0            # frame index of made[0]
    target_until = int(AHEAD * FPS) + WINDOW
    generation = 0
    needs_resync = False
    stop_worker = False
    worker_error = None
    lock = threading.Lock()
    cond = threading.Condition(lock)

    def rig_rotations(frames, start_frame):
        heart_env = np.array(
            [body.gestures_tl.heart_envelope(start_frame - 1 + idx) for idx in range(len(frames))],
            dtype=np.float32,
        )
        rotations = rig.rotations(frames, heart_weight=heart_env)
        # Per-frame activity envelope (speech or commanded gesture) across [start_frame - 1 .. start_frame + WINDOW - 1]
        env = np.array(
            [
                max(
                    body.audio.speech_envelope(start_frame - 1 + idx, fade_in=7.0, fade_out=22.0),
                    body.gestures_tl.envelope(start_frame - 1 + idx, fade_in=6.0, fade_out=14.0),
                )
                for idx in range(len(frames))
            ],
            dtype=np.float32,
        )
        for name in list(rotations):
            if name == "hips" or name.endswith(("Leg", "Foot", "Toes")):
                del rotations[name]
                continue
            idle_gain = 0.10 if name in ARM_JOINTS else 0.18
            gains = idle_gain + (1.0 - idle_gain) * env
            if np.any(gains < 0.999):
                neutral = Rotation.from_quat(reference[name])
                rel = neutral.inv() * Rotation.from_quat(rotations[name])
                rotations[name] = (neutral * Rotation.from_rotvec(gains[:, None] * rel.as_rotvec())).as_quat()
        return [{name: values[index] for name, values in rotations.items()} for index in range(len(frames))]

    def rewind_future_locked(from_frame=None):
        """Trim pre-generated future frames starting at `from_frame` (must hold `lock`).
        Preserves a minimal 2-frame cushion past `last_sample` so live playback never stalls
        while still honoring explicit caller offsets (`speech_clear`, `garment`, `speech`)."""
        nonlocal generation, needs_resync
        if from_frame is None:
            from_frame = 0 if last_sample is None else last_sample + 4
        elif last_sample is not None:
            from_frame = max(from_frame, last_sample + 2)
        keep = max(0, min(len(made), from_frame - base))
        if keep >= len(made):
            return
        del made[keep:]
        del source[keep:]
        del face_made[keep:]
        del face_source[keep:]
        generation += 1
        needs_resync = True
        cond.notify_all()

    def resync_body_from_source(src_tail, fsrc_tail):
        if src_tail:
            body.shown = np.stack([src_tail[0]] * (HISTORY - len(src_tail)) + src_tail)
            if fsrc_tail:
                body.face_shown = np.stack([fsrc_tail[0]] * (HISTORY - len(fsrc_tail)) + fsrc_tail)
            else:
                body.face_shown = None
        else:
            body.shown = None
            body.face_shown = None

    def append_window_locked(frames, face_frames, first_frame, gen):
        nonlocal base
        if gen != generation:
            return False
        window = rig_rotations(frames, first_frame)
        start, window = window[0], window[1:]
        if made:
            last = made[-1]
            gap = {name: Rotation.from_quat(last[name]) * Rotation.from_quat(start[name]).inv() for name in start}
            blend = min(len(window), 8)
            for index in range(blend):
                left = 1 - (index + 1) / (blend + 1)
                left = left * left * (3 - 2 * left)
                for name, turn in gap.items():
                    eased = Rotation.from_rotvec(turn.as_rotvec() * left)
                    window[index][name] = (eased * Rotation.from_quat(window[index][name])).as_quat()
        made.extend(window)
        source.extend(frames[1:])
        if face_frames is not None:
            # Apply smooth speech fade-in/out on face weights so mouth closes cleanly in silence.
            shaped = face_frames.copy()
            for idx in range(len(shaped)):
                fw = body.audio.speech_envelope(first_frame + idx, fade_in=5.0, fade_out=11.0)
                shaped[idx] *= fw
            face_made.extend(shaped)
            face_source.extend(face_frames)
        safe_keep_from = max(0, (last_sample or 0) - base - 2 * FPS)
        drop = min(len(made) - 6 * FPS, safe_keep_from)
        if drop > 0:
            del made[:drop]
            del source[:drop]
            if face_made:
                del face_made[:drop]
                del face_source[:drop]
            base += drop
        cond.notify_all()
        return True

    def prefetch_loop():
        nonlocal needs_resync, worker_error
        try:
            while True:
                with lock:
                    while not stop_worker and (base + len(made) > target_until):
                        cond.wait(timeout=0.05)
                    if stop_worker:
                        return
                    gen = generation
                    first_frame = base + len(made)
                    audio_snap = body.audio.snapshot()
                    gesture_snap = body.gestures_tl.snapshot()
                    worn_snap = body.worn
                    if needs_resync:
                        src_tail = list(source[-HISTORY:])
                        fsrc_tail = list(face_source[-HISTORY:]) if face_source else []
                        needs_resync = False
                    else:
                        src_tail = None
                        fsrc_tail = None
                if src_tail is not None:
                    resync_body_from_source(src_tail, fsrc_tail)
                frames, face_frames = body.window(
                    first_frame, audio_snap=audio_snap, worn_snap=worn_snap, gesture_snap=gesture_snap
                )
                with lock:
                    if not append_window_locked(frames, face_frames, first_frame, gen):
                        needs_resync = True
        except Exception as exc:
            with lock:
                worker_error = exc
                cond.notify_all()

    # Warm up the first windows synchronously before signalling ready so playback starts smoothly.
    with lock:
        init_gen = generation
    while True:
        with lock:
            if base + len(made) > target_until:
                break
            first_frame = base + len(made)
        frames, face_frames = body.window(first_frame)
        with lock:
            append_window_locked(frames, face_frames, first_frame, init_gen)

    worker = threading.Thread(target=prefetch_loop, name="openani-prefetch", daemon=True)
    worker.start()

    send({
        "type": "ready",
        "version": 1,
        "garment_profile": True,
        "speech_audio": True,
        "face": body.face_flow is not None,
        "gestures": body.gestures,
    })
    print(
        f"OpenANI-1 ready on {args.device}: {len(rig.joints)} joints, face={body.face_flow is not None}, gestures={len(body.gestures)}, style {args.style}",
        file=sys.stderr,
        flush=True,
    )
    try:
        for line in sys.stdin:
            request = json.loads(line)
            kind = request.get("type")
            if kind == "stop":
                break
            if kind == "speech":
                wav_path = request.get("wav_path")
                start_ms = int(request.get("start_ms", 0))
                if wav_path:
                    try:
                        pcm = read_wav(Path(wav_path))
                        with lock:
                            req_start = max(int(round(start_ms * FPS / 1000.0)), (last_sample or 0) + 1)
                            actual_start = body.audio.add(req_start, pcm)
                            # Only rewind pre-generated windows whose mel lookahead overlaps the new audio.
                            affected = max(actual_start - (MEL_BEFORE // 2), (last_sample or 0) + 9)
                            if affected < base + len(made):
                                rewind_future_locked(affected)
                        print(
                            f"OpenANI-1 speech queued: start_frame={actual_start}, dur={len(pcm)/RATE:.2f}s",
                            file=sys.stderr,
                            flush=True,
                        )
                    except Exception as exc:
                        print(f"OpenANI-1 speech load error: {exc}", file=sys.stderr, flush=True)
                    finally:
                        try:
                            if os.path.basename(wav_path).startswith("openani-speech-"):
                                os.unlink(wav_path)
                        except OSError:
                            pass
                continue
            if kind == "speech_clear":
                with lock:
                    body.audio.clear_after((last_sample or 0) + 1)
                    rewind_future_locked((last_sample or 0) + 4)
                continue
            if kind == "gesture":
                gname = request.get("name")
                start_ms = int(request.get("start_ms", 0))
                dur = float(request.get("duration_sec", 4.0))
                if gname:
                    actual = None
                    with lock:
                        req_start = max(int(round(start_ms * FPS / 1000.0)), (last_sample or 0) + 4)
                        actual = body.gestures_tl.add(gname, req_start, dur)
                        if actual is not None:
                            affected = max(actual - 6, (last_sample or 0) + 4)
                            if affected < base + len(made):
                                rewind_future_locked(affected)
                    if actual is not None:
                        print(
                            f"OpenANI-1 gesture queued: name={gname}, start_frame={actual}, dur={dur:.2f}s",
                            file=sys.stderr,
                            flush=True,
                        )
                    else:
                        print(
                            f"OpenANI-1 gesture ignored (unknown): {gname}",
                            file=sys.stderr,
                            flush=True,
                        )
                continue
            if kind != "sample":
                continue
            state = request.get("state", {})
            rows = state.get("garment")
            changed = rows is not None and rows != worn
            if changed:
                profile = np.asarray(rows, dtype=np.float32)
                if profile.shape != (cloth.BANDS, 8) or not np.isfinite(profile).all():
                    raise ValueError("garment must contain 18 finite bands of 8 bounds")
                worn_desc = cloth.describe(torch.from_numpy(profile).to(body.device)[None])
                with lock:
                    body.worn = worn_desc
                    worn = rows
                    rewind_future_locked((last_sample or 0) + 6)
            at = request["time_ms"] * FPS / 1000.0
            with lock:
                if worker_error is not None:
                    raise worker_error
                # If the host paused or throttled for seconds, rebase the timeline instead of
                # synchronously diffusing dozens of missed windows and timing out.
                if made and int(at) > base + len(made) + 2 * FPS:
                    base = int(at) - len(made) + 1
                want_ahead = int(at + AHEAD * FPS) + WINDOW
                if want_ahead > target_until:
                    target_until = want_ahead
                    cond.notify_all()
                need_idx = int(at) + 1
                while (base + len(made) <= need_idx or len(made) < 2) and worker_error is None:
                    cond.wait(timeout=0.05)
                if worker_error is not None:
                    raise worker_error
                low = min(max(int(at) - base, 0), len(made) - 2)
                last_sample = base + low
                part = min(max(at - base - low, 0.0), 1.0)
                before_rot = made[low]
                after_rot = made[low + 1]
                f_pair = (face_made[low], face_made[low + 1]) if face_made and low + 1 < len(face_made) else None
            rotations = {}
            for name, before in before_rot.items():
                after = after_rot[name]
                mixed = (1 - part) * before + part * (after if np.dot(before, after) >= 0 else -after)
                mixed /= np.linalg.norm(mixed)
                rotations[name] = [round(float(v), 6) for v in mixed]
            pose = {"type": "pose", "time_ms": request["time_ms"], "rotations": rotations}
            if f_pair is not None:
                f = (1.0 - part) * f_pair[0] + part * f_pair[1]
                face_dict = {
                    name: round(float(val), 4)
                    for name, val in zip(ARKIT_52, f)
                    if val > 0.003
                }
                # In silence, add gentle periodic eye blinking while keeping the mouth completely closed.
                blink = idle_blink(request["time_ms"] / 1000.0)
                if blink > 0.003:
                    face_dict["eyeBlinkLeft"] = round(max(face_dict.get("eyeBlinkLeft", 0.0), blink), 4)
                    face_dict["eyeBlinkRight"] = round(max(face_dict.get("eyeBlinkRight", 0.0), blink), 4)
                if face_dict:
                    pose["face"] = face_dict
            send(pose)
    finally:
        with lock:
            stop_worker = True
            cond.notify_all()
        worker.join(timeout=2.0)


if __name__ == "__main__":
    main()
