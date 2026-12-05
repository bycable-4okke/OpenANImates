#!/usr/bin/env python3
"""Reproducible performance, physics, and controllability benchmark for OpenANI-1."""
import argparse
import json
import math
import time
from pathlib import Path

import numpy as np
import torch
from scipy.signal import argrelextrema

HERE = Path(__file__).resolve().parent
import sys
sys.path.insert(0, str(HERE))

from openani import features, garment as cloth, model
from openani.checkpoint import load_checkpoint
from openani.data import MEL_BEFORE, RATE, log_mel, read_wav, relative, turn_states
from openani.generate import Steering, strength
from openani.live import tether
from openani.model import FACE_DIM, HISTORY, MEL_BINS, MEL_FRAMES, PAUSE, SPEAKING, TAIL, WINDOW

FPS = 30
STEPS = 4


def synthetic_speech(duration_sec=20.0, seed=42):
    """Deterministic speech-like 24 kHz waveform with syllable bursts, formants, and natural pauses."""
    rng = np.random.default_rng(seed)
    n = int(duration_sec * RATE)
    t = np.arange(n, dtype=np.float32) / RATE
    # Fundamental pitch modulation + harmonic formants
    f0 = 195.0 + 35.0 * np.sin(2 * np.pi * 0.65 * t) + 15.0 * np.sin(2 * np.pi * 1.9 * t)
    phase = np.cumsum(2 * np.pi * f0 / RATE)
    carrier = (
        0.50 * np.sin(phase)
        + 0.30 * np.sin(2 * phase)
        + 0.15 * np.sin(3 * phase)
        + 0.05 * rng.standard_normal(n).astype(np.float32)
    )
    # Syllable envelope (~3.5 Hz) gated by phrase windows with pauses
    env = np.zeros(n, dtype=np.float32)
    phrases = [(0.5, 4.2), (5.0, 9.5), (10.6, 15.2), (16.0, 19.2)]
    for a, b in phrases:
        lo, hi = int(a * RATE), min(n, int(b * RATE))
        if hi <= lo:
            continue
        tp = np.arange(hi - lo, dtype=np.float32) / RATE
        syll = 0.5 + 0.5 * np.sin(2 * np.pi * (3.4 + 0.3 * np.sin(tp)) * tp)
        syll = np.power(np.clip(syll, 0.0, 1.0), 1.4)
        fade = np.minimum(1.0, np.minimum(tp / 0.08, (tp[-1] - tp) / 0.08))
        env[lo:hi] = syll * fade
    pcm = (0.28 * carrier * env).astype(np.float32)
    return pcm


def default_skirt_profile():
    """Synthetic wide dress profile [18, 8] matching standard player format (used when no .bin is supplied)."""
    p = np.zeros((cloth.BANDS, 8), dtype=np.float32)
    for i in range(cloth.BANDS):
        # Bands 0..17 from -0.64 m up to +0.08 m relative to hips; skirt from band 2..15
        if i < 2 or i > 15:
            p[i] = [10.0, -10.0, 10.0, -10.0, -10.0, -10.0, -10.0, -10.0]
        else:
            frac = 1.0 - (i - 2) / 13.0  # wider near bottom hem
            rx = 0.18 + 0.12 * frac
            rz = 0.16 + 0.11 * frac
            d = 0.70710678 * (rx + rz) * 0.72
            p[i] = [-rx, rx, -rz, rz, d, d, d, d]
    return p


def load_models(model_path, face_path, device):
    pack = load_checkpoint(model_path)
    ae = model.MotionAutoencoder(**pack["ae"]["options"]).to(device).eval()
    ae.load_state_dict(pack["ae"]["weights"])
    gestures = list(pack["body"]["gestures"])
    body = model.body_flow(gestures=max(len(gestures), 1), **pack["body"]["options"]).to(device).eval()
    body.load_state_dict(pack["body"]["weights"])
    stats = {k: v.to(device) if torch.is_tensor(v) else v for k, v in pack["body"]["stats"].items()}

    face, fstats = None, None
    if face_path and face_path.is_file():
        fpack = load_checkpoint(face_path)
        fopt = dict(fpack["options"])
        fopt["gestures"] = max(len(fpack.get("gestures", ())), 1)
        face = model.face_flow(**fopt).to(device).eval()
        face.load_state_dict(fpack["ema"], strict=False)
        fstats = {k: v.to(device) if torch.is_tensor(v) else v for k, v in fpack["stats"].items()}
    return pack, ae, body, stats, face, fstats


@torch.no_grad()
def rollout(pack, ae, body, stats, face, fstats, pcm, device, style_id=18, seed=1,
            garment_profile=None, run_face=True, use_guidance=False):
    total_frames = max(WINDOW, int(math.ceil(len(pcm) / (RATE / FPS))))
    n_windows = total_frames // WINDOW
    states, speech_end = turn_states(pcm, total_frames)
    mel_full = log_mel(pcm, total_frames + 20)
    mel_mean, mel_std = float(stats["mel_mean"]), float(stats["mel_std"])
    silence_mel = float((np.log(1e-5) - mel_mean) / mel_std)

    offsets = pack["body"]["offsets"]
    rest = np.asarray(pack["rest"], np.float32)
    style = torch.full((1,), style_id, dtype=torch.long, device=device)
    unnamed = body.condition.style.num_embeddings - 1
    nothing = torch.zeros(1, dtype=torch.long, device=device)
    zero_cue = torch.zeros(1, 2, device=device)
    gen = torch.Generator(device=device).manual_seed(seed)
    steering = Steering()

    if garment_profile is not None:
        worn = cloth.describe(torch.from_numpy(garment_profile).to(device)[None])
    else:
        worn = cloth.describe(cloth.none(1, device))

    shown = None
    fshown = None
    frest = None
    if face is not None:
        fmean = fstats["face_mean"].detach().float().cpu().numpy()
        frest = np.repeat(fmean[None, :], HISTORY, axis=0).astype(np.float32)

    all_frames = []
    all_feat = []
    all_face = []

    for w in range(n_windows):
        first = w * WINDOW
        # Build mel window [1, 80, 72]
        m_start = first * 2 - MEL_BEFORE
        m_end = m_start + MEL_FRAMES
        seg = np.full((MEL_FRAMES, MEL_BINS), np.log(1e-5), dtype=np.float32)
        src_lo, dst_lo = max(0, m_start), max(0, -m_start)
        src_hi = min(len(mel_full), m_end)
        if src_hi > src_lo:
            seg[dst_lo : dst_lo + (src_hi - src_lo)] = mel_full[src_lo:src_hi]
        mel_np = (seg - mel_mean) / mel_std
        mel = torch.from_numpy(mel_np.T.copy()).unsqueeze(0).to(device)

        mid = min(first + WINDOW // 2, len(states) - 1)
        turn_id = int(states[mid])
        left = float(np.clip((speech_end - first) / FPS, -2.0, 8.0))
        remaining = torch.tensor([[left / 4.0, 1.0]], dtype=torch.float32, device=device)
        turn = torch.tensor([turn_id], device=device)

        if shown is None:
            start, root, yaw = rest, (0.0, 0.0), 0.0
        else:
            start = features.encode(shown[-HISTORY:])[0]
            from scipy.spatial.transform import Rotation
            fwd = Rotation.from_quat(shown[-1, 183:187], scalar_first=True).apply([0, 0, 1])
            root, yaw = (float(shown[-1, 0]), float(shown[-1, 2])), float(np.arctan2(fwd[0], fwd[2]))

        hist = ((torch.from_numpy(np.asarray(start, np.float32)).to(device) - stats["mean"]) / stats["std"])[None]
        across, ahead, heading = (float(v) for v in relative(root[0], root[1], yaw, 0.0, 0.0, 0.0))
        anchor = torch.tensor([[np.sin(heading), 1 - np.cos(heading), 3 * across, 3 * ahead]], dtype=torch.float32, device=device)
        command = torch.from_numpy(steering.command(across, ahead, heading))[None].to(device)
        noise = torch.randn(1, model.LATENT_TOKENS, model.LATENT_DIM, device=device, generator=gen)

        sg, ag = strength(style_id, 1.5, 1.5) if use_guidance else (1.0, 1.0)
        latent = body.sample(
            hist, mel, turn, remaining, style, nothing, zero_cue, anchor,
            steps=STEPS, guidance=ag, noise=noise, style_guidance=sg,
            null_style=unnamed, garment=worn, command=command,
        ) * stats["latent_std"]
        made = (ae.decode(hist, latent)[0].float() * stats["std"] + stats["mean"]).cpu().numpy()
        frames = features.decode(np.concatenate((np.asarray(start, np.float32)[-1:], made)), offsets, root, yaw)
        frames = tether(frames, (0.0, 0.0, 0.0), 1.0)
        shown = frames[1:]
        all_frames.append(shown)
        all_feat.append(made)

        if run_face and face is not None:
            fstart = frest if fshown is None else fshown[-HISTORY:]
            fhist = ((torch.from_numpy(np.asarray(fstart, np.float32)).to(device) - fstats["face_mean"]) / fstats["face_std"])[None]
            fnoise = torch.randn(1, WINDOW, FACE_DIM, device=device, generator=gen)
            fmel = mel
            if "mel_mean" in fstats and "mel_std" in fstats:
                raw = mel * float(stats["mel_std"]) + float(stats["mel_mean"])
                fmel = (raw - fstats["mel_mean"]) / fstats["mel_std"]
            fnorm = face.sample(fhist, fmel, turn, remaining, style, nothing, zero_cue, anchor, steps=STEPS, noise=fnoise)
            fframes = (fnorm[0] * fstats["face_std"] + fstats["face_mean"]).clamp(0.0, 1.0).float().cpu().numpy()
            fshown = fframes
            all_face.append(fframes)

    return (
        np.concatenate(all_frames, axis=0),
        np.concatenate(all_feat, axis=0),
        np.concatenate(all_face, axis=0) if all_face else None,
    )


@torch.no_grad()
def bench_speed(pack, ae, body, stats, face, fstats, device, warmup=10, iters=100, run_face=False):
    hist = torch.zeros(1, HISTORY, features.DIM, device=device)
    mel = torch.zeros(1, MEL_BINS, MEL_FRAMES, device=device)
    turn = torch.tensor([SPEAKING], device=device)
    remaining = torch.tensor([[0.5, 1.0]], device=device)
    style = torch.tensor([18], device=device)
    nothing = torch.zeros(1, dtype=torch.long, device=device)
    zero_cue = torch.zeros(1, 2, device=device)
    anchor = torch.zeros(1, 4, device=device)
    worn = cloth.describe(cloth.none(1, device))
    command = torch.zeros(1, 5, device=device)
    fhist = torch.zeros(1, HISTORY, FACE_DIM, device=device)

    def step():
        latent = body.sample(
            hist, mel, turn, remaining, style, nothing, zero_cue, anchor,
            steps=STEPS, guidance=1.0, style_guidance=1.0, garment=worn, command=command,
        ) * stats["latent_std"]
        _ = ae.decode(hist, latent)
        if run_face and face is not None:
            _ = face.sample(fhist, mel, turn, remaining, style, nothing, zero_cue, anchor, steps=STEPS)

    if device.type == "cuda":
        torch.cuda.reset_peak_memory_stats(device)
    for _ in range(warmup):
        step()
    if device.type == "cuda":
        torch.cuda.synchronize(device)
    t0 = time.perf_counter()
    for _ in range(iters):
        step()
    if device.type == "cuda":
        torch.cuda.synchronize(device)
    elapsed = time.perf_counter() - t0
    ms_win = (elapsed / iters) * 1000.0
    ms_frame = ms_win / WINDOW
    fps = 1000.0 / ms_frame
    rtf = (elapsed / iters) / (WINDOW / FPS)
    vram_mb = torch.cuda.max_memory_allocated(device) / (1024 * 1024) if device.type == "cuda" else 0.0
    return dict(ms_window=round(ms_win, 2), ms_frame=round(ms_frame, 3), fps=round(fps, 1), rtf=round(rtf, 4), vram_mb=round(vram_mb, 1))


def beat_consistency(pcm, hand_pos, sigma=0.1):
    """Standard Beat Consistency (BC) between audio energy onset beats and hand kinematic beats."""
    n_frames = len(hand_pos)
    step = RATE // FPS
    # Audio energy envelope per 30 fps frame
    padded = np.pad(pcm[: n_frames * step], (0, max(0, n_frames * step - len(pcm))))
    energy = np.sqrt((padded.reshape(n_frames, step) ** 2).mean(1))
    # Audio onset strength
    onset = np.maximum(0.0, np.diff(energy, prepend=energy[0]))
    thresh = max(0.005, float(np.percentile(onset, 80)))
    audio_beats = argrelextrema(onset, np.greater, order=4)[0]
    audio_beats = audio_beats[onset[audio_beats] > thresh] / FPS

    # Kinematic beats: local minima of hand speed
    vel = np.linalg.norm(np.diff(hand_pos, axis=0) * FPS, axis=-1).mean(axis=-1)
    kin_beats = argrelextrema(vel, np.less, order=3)[0] / FPS
    if len(audio_beats) == 0 or len(kin_beats) == 0:
        return 0.0
    scores = []
    for ab in audio_beats:
        d = np.min(np.abs(kin_beats - ab))
        scores.append(math.exp(-(d * d) / (2 * sigma * sigma)))
    return float(np.mean(scores))


def analyze_motion(frames, feat, offsets, pcm, garment_profile=None):
    pos = features.joint_positions(
        torch.from_numpy(feat.astype(np.float32)),
        torch.from_numpy(np.asarray(offsets, np.float32)),
    ).numpy()
    hands = pos[:, list(features.HANDS), :]  # [T, 2, 3]
    vel = np.diff(hands, axis=0) * FPS
    speed = np.linalg.norm(vel, axis=-1)  # [T-1, 2]
    acc = np.diff(vel, axis=0) * FPS
    jerk = np.linalg.norm(np.diff(acc, axis=0) * FPS, axis=-1)

    # Window seam continuity ratio: step size at window boundary vs inside window
    step_dist = np.linalg.norm(np.diff(hands, axis=0), axis=-1).mean(axis=-1)  # [T-1]
    idx = np.arange(len(step_dist))
    seam_mask = ((idx + 1) % WINDOW) == 0
    seam_ratio = float(step_dist[seam_mask].mean() / max(step_dist[~seam_mask].mean(), 1e-6))

    # Foot skating: planar speed of feet in world frame when foot is near ground
    # World foot positions = root planar + local foot rotated by heading
    from scipy.spatial.transform import Rotation
    pelvis_q = frames[:, 183:187]
    fwd = Rotation.from_quat(pelvis_q, scalar_first=True).apply([0, 0, 1])
    yaw = np.arctan2(fwd[:, 0], fwd[:, 2])
    root_xz = frames[:, [0, 2]]
    feet_local = pos[:, list(features.FEET), :]  # [T, 2, 3]
    cos_y, sin_y = np.cos(yaw)[:, None], np.sin(yaw)[:, None]
    fx = root_xz[:, 0:1] + feet_local[:, :, 0] * cos_y + feet_local[:, :, 2] * sin_y
    fz = root_xz[:, 1:2] - feet_local[:, :, 0] * sin_y + feet_local[:, :, 2] * cos_y
    fy = feet_local[:, :, 1]
    f_speed = np.sqrt(np.diff(fx, axis=0) ** 2 + np.diff(fz, axis=0) ** 2) * FPS * 100.0  # cm/s
    ground_y = np.percentile(fy, 20) + 0.03
    contact = (fy[:-1] <= ground_y) & (fy[1:] <= ground_y)
    foot_skate_cms = float(f_speed[contact].mean()) if contact.any() else float(f_speed.mean())

    # Root drift
    drift_m = np.linalg.norm(root_xz, axis=-1)
    heading_deg = np.abs(np.degrees(np.arctan2(np.sin(yaw), np.cos(yaw))))

    bc = beat_consistency(pcm, hands)

    out = dict(
        hand_speed_ms=round(float(speed.mean()), 3),
        hand_jerk_ms3=round(float(jerk.mean()), 1),
        seam_ratio=round(seam_ratio, 3),
        foot_skate_cms=round(foot_skate_cms, 2),
        beat_consistency=round(bc, 3),
        root_drift_p95_m=round(float(np.percentile(drift_m, 95)), 3),
        root_drift_max_m=round(float(drift_m.max()), 3),
        heading_p95_deg=round(float(np.percentile(heading_deg, 95)), 1),
    )

    if garment_profile is not None:
        pts = cloth.arm_points(torch.from_numpy(pos)[None])
        prof = torch.from_numpy(garment_profile)[None]
        g = cloth.gap(pts, prof)[0].amin(dim=(-1, -2)).numpy()  # min gap per frame (m), <0 = inside
        out["cloth_inside_pct"] = round(float((g < 0.0).mean() * 100.0), 1)
        out["cloth_deep2cm_pct"] = round(float((g < -0.02).mean() * 100.0), 1)
        out["cloth_max_pen_cm"] = round(float(max(0.0, -g.min()) * 100.0), 2)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model", type=Path, default=HERE / "openani-1-body.safetensors")
    parser.add_argument("--face", type=Path, default=HERE / "openani-1-face.safetensors")
    parser.add_argument("--garment", type=Path, default=None, help="Optional player profile.bin [18,8] float32")
    parser.add_argument("--wav", type=Path, default=None, help="Optional PCM16 WAV for speech benchmark")
    parser.add_argument("--cpu-bench", action="store_true", help="Also benchmark CPU inference speed")
    parser.add_argument("--json", action="store_true", help="Print JSON summary")
    args = parser.parse_args()

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    pack, ae, body, stats, face, fstats = load_models(args.model, args.face, device)

    params = {
        "ae_m": round(model.parameters(ae) / 1e6, 2),
        "body_flow_m": round(model.parameters(body) / 1e6, 2),
        "face_flow_m": round(model.parameters(face) / 1e6, 2) if face is not None else 0.0,
    }
    params["total_m"] = round(params["ae_m"] + params["body_flow_m"] + params["face_flow_m"], 2)

    gpu_name = torch.cuda.get_device_name(0) if device.type == "cuda" else "CPU"
    speed_body = bench_speed(pack, ae, body, stats, face, fstats, device, warmup=10, iters=100, run_face=False)
    speed_both = bench_speed(pack, ae, body, stats, face, fstats, device, warmup=10, iters=100, run_face=True)

    speed_cpu = None
    if args.cpu_bench and device.type == "cuda":
        cdev = torch.device("cpu")
        cpack, cae, cbody, cstats, cface, cfstats = load_models(args.model, args.face, cdev)
        speed_cpu = {
            "body_only": bench_speed(cpack, cae, cbody, cstats, cface, cfstats, cdev, warmup=3, iters=20, run_face=False),
            "body_and_face": bench_speed(cpack, cae, cbody, cstats, cface, cfstats, cdev, warmup=3, iters=20, run_face=True),
        }

    pcm = read_wav(args.wav) if args.wav else synthetic_speech(20.0, seed=42)
    silence = np.zeros(int(20.0 * RATE), dtype=np.float32)
    profile = cloth.read(args.garment) if args.garment and args.garment.is_file() else default_skirt_profile()

    # Speech vs silence + garment ablation
    offsets = pack["body"]["offsets"]
    f_sp_no_cloth, feat_sp_no_cloth, _ = rollout(pack, ae, body, stats, face, fstats, pcm, device, style_id=18, seed=1, garment_profile=None, run_face=False)
    f_sp_cloth, feat_sp_cloth, _ = rollout(pack, ae, body, stats, face, fstats, pcm, device, style_id=18, seed=1, garment_profile=profile, run_face=False)
    f_sil, feat_sil, _ = rollout(pack, ae, body, stats, face, fstats, silence, device, style_id=18, seed=1, garment_profile=None, run_face=False)

    m_speech_no_cloth = analyze_motion(f_sp_no_cloth, feat_sp_no_cloth, offsets, pcm, garment_profile=profile)
    m_speech_cloth = analyze_motion(f_sp_cloth, feat_sp_cloth, offsets, pcm, garment_profile=profile)
    m_silence = analyze_motion(f_sil, feat_sil, offsets, silence, garment_profile=None)

    # Diversity across 4 seeds on identical speech
    hand_tracks = []
    for s in (1, 2, 3, 4):
        _, feat_s, _ = rollout(pack, ae, body, stats, face, fstats, pcm, device, style_id=18, seed=s, garment_profile=None, run_face=False)
        pos_s = features.joint_positions(
            torch.from_numpy(feat_s.astype(np.float32)),
            torch.from_numpy(np.asarray(offsets, np.float32)),
        ).numpy()
        hand_tracks.append(pos_s[:, list(features.HANDS), :])
    dists = []
    for i in range(len(hand_tracks)):
        for j in range(i + 1, len(hand_tracks)):
            dists.append(np.linalg.norm(hand_tracks[i] - hand_tracks[j], axis=-1).mean() * 100.0)
    diversity_cm = round(float(np.mean(dists)), 2)

    # 60s continuous stability
    pcm60 = np.concatenate([pcm, np.zeros(int(10 * RATE), np.float32), pcm, np.zeros(int(10 * RATE), np.float32)])
    f60, feat60, _ = rollout(pack, ae, body, stats, face, fstats, pcm60, device, style_id=18, seed=7, garment_profile=profile, run_face=False)
    m_60s = analyze_motion(f60, feat60, offsets, pcm60, garment_profile=profile)

    report = {
        "device": gpu_name,
        "pytorch": torch.__version__,
        "steps": STEPS,
        "params_millions": params,
        "speed_gpu": {"body_only": speed_body, "body_and_face": speed_both},
        "speed_cpu": speed_cpu,
        "speech_no_garment": m_speech_no_cloth,
        "speech_with_garment": m_speech_cloth,
        "silence_idle": m_silence,
        "diversity_hands_cm": diversity_cm,
        "continuous_60s": m_60s,
    }
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
