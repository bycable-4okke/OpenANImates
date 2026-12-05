"""Generate body and face for one WAV with trained checkpoints, window by window, each window starting
from the frames the previous one produced.

python -m openani.generate --run runs/min1 --wav speech.wav --out out_dir --seeds 1 2 3 --tail 2
"""
import argparse
import json
from pathlib import Path

import numpy as np
import torch

from . import features, garment as cloth, model
from .gestures import CLIPS, Pinned
from .data import COMMAND_SCALE, HOP, MEL_BEFORE, RATE, log_mel, read_wav, root_command, turn_states
from .model import HISTORY, LISTENING, MEL_FRAMES, PAUSE, TAIL, WINDOW


# Manners the generator already performs at least as lively as the reference baseline. Strengthening the style or the speech
# there only adds extreme arm poses, so they are generated as trained.
CALM_STYLES = (2, 54)


def strength(style, style_guidance, guidance):
    """Style and speech guidance to use for a manner."""
    return (1.0, 1.0) if int(style) in CALM_STYLES else (style_guidance, guidance)


class Steering:
    """Keeps her at a place and heading (inspired by ANI-2 as a behavioral reference): the generator gets a command (openani/data.py) once she
    is more than 0.7 m or 25 degrees away, until she is back within 0.6 m and 15 degrees. In between it gets zeros
    and she moves freely. Changing `goal` = (x, z, yaw) sends her to another place: a change of scene."""

    def __init__(self, goal=(0.0, 0.0, 0.0), walk=True):
        self.goal, self.moving, self.turning = tuple(goal), False, False
        self.walk = walk   # False: she is only ever told to turn; getting to a place is left to the transition model

    def command(self, x, z, yaw):
        gx, gz, heading = self.goal
        turn = float(np.arctan2(np.sin(heading - yaw), np.cos(heading - yaw)))
        self.moving = self.walk and bool(np.hypot(gx - x, gz - z) > (0.595 if self.moving else 0.7))
        self.turning = bool(abs(turn) > np.radians(15 if self.turning else 25))
        return root_command(x, z, yaw, self.goal, float(self.moving), float(self.turning)) * np.array(COMMAND_SCALE, np.float32)


def load(run, device):
    parts = {}
    for name, build in (("ae", model.MotionAutoencoder), ("body", model.body_flow), ("face", model.face_flow)):
        saved = torch.load(Path(run) / name / "last.pt", map_location=device, weights_only=False)
        options = dict(saved["options"])
        if name != "ae":
            options["gestures"] = max(len(saved["gestures"]), 1)
        net = build(**options).to(device).eval()
        missing = net.load_state_dict(saved["ema"], strict=False).missing_keys
        if any(not key.startswith(("condition.anchor", "condition.garment", "condition.command")) for key in missing):
            raise KeyError(missing)
        if any(key.startswith("condition.anchor") for key in missing):  # trained before the place condition existed: it must have no effect
            torch.nn.init.zeros_(net.condition.anchor.weight), torch.nn.init.zeros_(net.condition.anchor.bias)
        parts[name] = net
        parts[name + "_stats"] = saved["stats"]
        parts["offsets"] = saved["offsets"]
        if name == "body":
            parts["gestures"] = saved["gestures"]
    return parts


@torch.no_grad()
def perform(parts, pcm, start_features, start_face, seed, tail=2.0, steps=4, guidance=1.0, gesture=None, device="cuda",
            final=True, style=18, place=(0.0, 0.0, 0.0), face_steps=None, style_guidance=1.0, pin=True, before=None,
            garment=None, steering=None, waiting=False, command_guidance=1.0):
    """Returns ([T,DIM] features, [T,52] face). `gesture` = (name, start_seconds, length_seconds) or a list of them.
    `place` = (yaw, x, z) of the starting pose relative to where the session began.

    `final=False` means more speech of the same turn follows: trailing silence is a pause, not the end.
    `garment` = the player's profile of the worn skirt, [18,8] (openani/garment.py); None = no skirt.
    `before` = the sound that came right before `pcm` (the previous phrase). Without it the first window hears the
    blank lead-in that only the very start of a training take has.
    `steering` = a Steering that holds her place; it remembers whether she is on her way, so one object serves a session.
    `waiting` = nobody speaks and no reply is under way: `pcm` is silence and she listens for all of it.
    """
    stats, face_stats = parts["body_stats"], parts["face_stats"]
    speech_frames = int(len(pcm) / RATE * features.FPS)
    total = speech_frames + int(tail * features.FPS)
    windows = -(-total // WINDOW)
    frames = windows * WINDOW
    pad = np.full((MEL_FRAMES, model.MEL_BINS), np.log(1e-5), np.float32)
    lead = pad
    if before is not None and len(before) >= RATE:
        heard = MEL_FRAMES // 2  # pose frames of earlier sound, as many mel frames as the lead-in holds
        lead = log_mel(np.concatenate((before[-heard * (RATE // features.FPS):], pcm[:RATE])), heard + 1)[:MEL_FRAMES]
    mel = torch.from_numpy(np.concatenate((lead, log_mel(pcm, frames), pad))).to(device)
    mel = (mel - stats["mel_mean"]) / stats["mel_std"]
    state, speech_end = turn_states(pcm, frames)
    if final:
        state[speech_end + int(1.5 * features.FPS):] = LISTENING if tail > 1.5 else TAIL
    else:
        state[state == TAIL] = PAUSE
        speech_end = frames + 8 * features.FPS
    if waiting:
        state[:], speech_end = LISTENING, -2 * features.FPS
    generator = torch.Generator(device=device).manual_seed(seed)
    history = ((start_features.to(device) - stats["mean"]) / stats["std"])[None]
    face_history = ((start_face.to(device) - face_stats["face_mean"]) / face_stats["face_std"])[None]
    body_out, face_out = [], []
    gestures = [gesture] if gesture and isinstance(gesture[0], str) else list(gesture or [])
    # `pin=False` leaves the gesture to the generator alone; pinned, the authored clip guarantees it.
    pinned = [Pinned(name, begin, length) for name, begin, length in gestures if name in CLIPS and pin]
    yaw, x, z = (float(v) for v in place)
    worn = cloth.describe(cloth.none(1, device) if garment is None else torch.as_tensor(garment, dtype=torch.float32, device=device)[None])
    for index in range(windows):
        first = index * WINDOW
        chunk = mel[MEL_FRAMES + first * 2 - MEL_BEFORE:][:MEL_FRAMES].T[None]
        turn = torch.tensor([int(state[min(first + WINDOW // 2, frames - 1)])], device=device)
        left = float(np.clip((speech_end - first) / features.FPS, -2, 8))
        remaining = torch.tensor([[left / 4, 1.0]], device=device)
        style_id = torch.full((1,), int(style), dtype=torch.long, device=device)
        gesture_id = torch.zeros(1, dtype=torch.long, device=device)
        cue = torch.zeros(1, 2, device=device)
        for name, begin, length in gestures:
            begin, end = begin * features.FPS, (begin + length) * features.FPS
            if begin - WINDOW <= first < end and name in parts["gestures"]:
                gesture_id[0] = parts["gestures"].index(name) + 1
                cue[0, 0], cue[0, 1] = (first - begin) / features.FPS / 4, (end - first) / features.FPS / 4
        anchor = torch.tensor([[np.sin(yaw), 1 - np.cos(yaw), 3 * x, 3 * z]], dtype=torch.float32, device=device)
        conditions = (chunk, turn, remaining, style_id, gesture_id, cue, anchor)
        command = None if steering is None else torch.from_numpy(steering.command(x, z, yaw))[None].to(device)
        noise = torch.randn(1, model.LATENT_TOKENS, model.LATENT_DIM, device=device, generator=generator)
        unnamed = parts["body"].condition.style.num_embeddings - 1  # the id of takes whose style was never recorded
        latent = parts["body"].sample(history, *conditions, steps=steps, guidance=guidance, noise=noise,
                                      style_guidance=style_guidance, null_style=unnamed, garment=worn, command=command,
                                      command_guidance=command_guidance) * stats["latent_std"]
        window = parts["ae"].decode(history, latent)
        if pinned:
            raw = (window[0].float() * stats["std"] + stats["mean"]).cpu().numpy()
            if any([gesture.apply(raw, first) for gesture in pinned]):
                window = ((torch.from_numpy(raw).to(device) - stats["mean"]) / stats["std"])[None].to(window.dtype)
        body_out.append(window[0])
        for vx, vz, rate in (window[0, :, :3].float() * stats["std"][:3] + stats["mean"][:3]).tolist():
            x, z = x + (vx * np.cos(yaw) + vz * np.sin(yaw)) / features.FPS, z + (-vx * np.sin(yaw) + vz * np.cos(yaw)) / features.FPS
            yaw += rate / features.FPS
        history = window[:, -HISTORY:]
        face_noise = torch.randn(1, WINDOW, model.FACE_DIM, device=device, generator=generator)
        # A face model trained before styles were tracked knows fewer style ids; it gets its default one.
        known = parts["face"].condition.style.num_embeddings
        none = torch.zeros_like(gesture_id)  # the face model is not told about gestures
        face_conditions = (chunk, turn, remaining, style_id if int(style) < known else torch.zeros_like(style_id), none, cue * 0, anchor)
        face = parts["face"].sample(face_history, *face_conditions, steps=face_steps or steps, noise=face_noise)
        face_out.append(face[0])
        face_history = face[:, -HISTORY:]
    body = torch.cat(body_out)[:total] * stats["std"] + stats["mean"]
    face = (torch.cat(face_out)[:total] * face_stats["face_std"] + face_stats["face_mean"]).clamp(0, 1)
    return body.float().cpu().numpy(), face.float().cpu().numpy()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True)
    parser.add_argument("--wav", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--start", type=Path, required=True, help="prepared take .npz whose first frames are the starting pose")
    parser.add_argument("--seeds", type=int, nargs="+", default=[1709, 4021, 8101])
    parser.add_argument("--tail", type=float, default=2.0)
    parser.add_argument("--steps", type=int, default=4)
    parser.add_argument("--guidance", type=float, default=1.0)
    parser.add_argument("--gesture", nargs=3, metavar=("NAME", "START", "LENGTH"))
    parser.add_argument("--style", type=int, default=18)
    parser.add_argument("--device", default="cuda")
    args = parser.parse_args()
    parts = load(args.run, args.device)
    with np.load(args.start) as take:
        start, start_face = torch.from_numpy(take["features"][:HISTORY]), torch.from_numpy(take["face"][:HISTORY])
        offsets = take["offsets"]
    pcm = read_wav(args.wav)
    args.out.mkdir(parents=True, exist_ok=True)
    gesture = (args.gesture[0], float(args.gesture[1]), float(args.gesture[2])) if args.gesture else None
    for seed in args.seeds:
        body, face = perform(parts, pcm, start, start_face, seed, args.tail, args.steps, args.guidance, gesture, args.device, style=args.style)
        np.savez_compressed(args.out / f"seed-{seed}.npz", body=features.decode(body, offsets), face=face)
    (args.out / "report.json").write_text(json.dumps(dict(wav=str(args.wav), run=args.run, seeds=args.seeds,
                                                         tail=args.tail, steps=args.steps, guidance=args.guidance,
                                                         gesture=args.gesture), indent=1))


if __name__ == "__main__":
    main()
