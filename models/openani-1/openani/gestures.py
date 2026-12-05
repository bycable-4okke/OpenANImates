"""Authored gestures pinned onto generated motion.

A gesture clip owns the arms (and fingers) for its length: it is blended in over whatever the arms were doing,
held, and released back to the generator. The generator sees the pinned frames as its own history, so the body
keeps moving with the speech around the gesture and the way out of it is generated, not replayed.
"""
from pathlib import Path

import numpy as np
import torch
from scipy.spatial.transform import Rotation

from . import features

ARMS, LEFT, RIGHT = list(range(9, 53)), list(range(9, 31)), list(range(31, 53))
# name -> (joints the gesture owns; first frame of the approach, of the hold, of the release, last frame in its clip;
# shortest and longest hold in frames when a training take is made).
# The clips are the tracks the owner approved on the Unity rig (heart-classic of revision 4, the wave of revision 2,
# the two-handed hem reference v3), fitted through the player by tools/fit_clip.py; the hem leans the spine as well.
CLIPS = {"heart": (ARMS, (11, 49, 168, 208), (30, 150)),
         "wave": (RIGHT, (11, 37, 109, 153), (30, 110)),
         "hem": ([1] + ARMS, (216, 268, 282, 341), (14, 60)),
         # More approved variants (revisions 3 and 4): a tilted heart beside the cheek, a heart pushed towards the
         # viewer (the push and the way back are inside its hold), a wide wave over the head, a short one with the
         # left hand at the shoulder, and both hands.
         "heart-cheek": (ARMS, (11, 49, 168, 208), (30, 150)),
         "heart-send": (ARMS, (11, 49, 168, 208), (100, 150)),
         "wave-high": (RIGHT, (11, 33, 109, 153), (30, 110)),
         "wave-left": (LEFT, (11, 40, 108, 150), (30, 100)),
         "wave-both": (ARMS, (11, 40, 118, 158), (30, 110))}
SOURCE = Path(__file__).resolve().parent.parent / "gesture-clips"


def rotations(frames, joints):
    """[T,DIM] features -> local rotation matrices [T,J,3,3] of the given joints."""
    six = torch.from_numpy(np.asarray(frames)[:, 4:].reshape(len(frames), features.BONES, 6)[:, joints].astype(np.float64))
    return features.rotation_matrices(six).numpy()


def smooth(count):
    t = (np.arange(count) + 1) / (count + 1)
    return t * t * (3 - 2 * t)


def resample(matrices, positions):
    """Rotation track [T,J,3,3] read at fractional frame positions."""
    low = np.clip(np.floor(positions).astype(int), 0, len(matrices) - 2)
    part = (positions - low)[:, None].repeat(matrices.shape[1], 1).ravel()
    a = Rotation.from_matrix(matrices[low].reshape(-1, 3, 3))
    b = Rotation.from_matrix(matrices[low + 1].reshape(-1, 3, 3))
    return (a * Rotation.from_rotvec((a.inv() * b).as_rotvec() * part[:, None])).as_matrix().reshape(len(positions), -1, 3, 3)


def bounce(count, span):
    """Frame offsets that walk a hold of `span` frames back and forth, so a longer hold never jumps."""
    index = np.arange(count) % (2 * span)
    return np.where(index <= span, index, 2 * span - index).astype(np.float64)


def blend(a, b, weight):
    """Per-frame slerp between two [T,J,3,3] tracks, weight [T] of b."""
    ra, rb = Rotation.from_matrix(a.reshape(-1, 3, 3)), Rotation.from_matrix(b.reshape(-1, 3, 3))
    w = np.asarray(weight, np.float64)[:, None].repeat(a.shape[1], 1).ravel()
    return (ra * Rotation.from_rotvec((ra.inv() * rb).as_rotvec() * w[:, None])).as_matrix().reshape(a.shape)


def _mirror_x(matrices):
    """Mirror local rotation matrices [...,3,3] across the X=0 sagittal plane: (x,y,z,w) -> (x,-y,-z,w)."""
    q = Rotation.from_matrix(matrices.reshape(-1, 3, 3)).as_quat()
    q[:, 1] = -q[:, 1]
    q[:, 2] = -q[:, 2]
    return Rotation.from_quat(q).as_matrix().reshape(matrices.shape)


def load_clip(name, source=SOURCE):
    joints = CLIPS[name][0]
    with np.load(Path(source) / name / "motion.npz") as take:
        mats = rotations(features.encode(take["body"])[0], joints)
    # Symmetric two-handed hearts (`heart`, `heart-send`): enforce exact left/right symmetry
    # so both hands stay at the same height and depth instead of inheriting torso-tilt asymmetry.
    if name in ("heart", "heart-send") and joints == ARMS and mats.shape[1] == 44:
        left = mats[:, :22]
        right_m = _mirror_x(mats[:, 22:])
        sym_left = blend(left, right_m, np.full(len(mats), 0.5))
        mats = np.concatenate((sym_left, _mirror_x(sym_left)), axis=1)
    return mats


class Pinned:
    """One commanded gesture laid out on the clock of a take: frame -> (joints, rotations, weight)."""

    def __init__(self, name, begin, length, source=SOURCE):
        self.joints, (first, hold, release, last), _ = CLIPS[name]
        track = load_clip(name, source)
        count = max(int(round(length * features.FPS)), 60)
        rise, fall = np.arange(first, hold, 1.0), np.arange(release, last, 1.0)
        stay = hold + bounce(max(count - len(rise) - len(fall), 1), release - hold)
        clip, leave = resample(track, np.concatenate((rise, stay))), resample(track, fall)
        ease = min(8, len(leave))
        leave[:ease] = blend(np.repeat(clip[-1:], ease, 0), leave[:ease], smooth(ease))
        self.clip = np.concatenate((clip, leave))
        self.weight = np.ones(len(self.clip))
        self.weight[:24] = smooth(24)
        self.weight[-22:] = 1 - smooth(22)
        self.begin = int(round(begin * features.FPS))

    def apply(self, frames, first):
        """Pin the gesture onto raw feature frames [T,DIM] (numpy, edited in place) whose first frame is `first`."""
        low, high = max(first, self.begin), min(first + len(frames), self.begin + len(self.clip))
        if low >= high:
            return False
        mine = rotations(frames[low - first:high - first], self.joints)
        part = slice(low - self.begin, high - self.begin)
        mixed = blend(mine, self.clip[part], self.weight[part])
        six = frames[:, 4:].reshape(len(frames), features.BONES, 6)
        six[low - first:high - first, self.joints] = mixed[:, :, :, :2].transpose(0, 1, 3, 2).reshape(high - low, len(self.joints), 6)
        return True
