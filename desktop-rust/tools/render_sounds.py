"""Render the additional DingDong notification tones offline.

Requires numpy, scipy, pyloudnorm. For remaster experiments pass --output
outside the packaged bank and --speech-source with the 22.05 kHz originals.
"""
import argparse
from pathlib import Path

import numpy as np
import pyloudnorm as pyln
from scipy import signal
from scipy.io import wavfile

RATE = 44100
METER = pyln.Meter(RATE, block_size=0.2)
# Modal resonances (frequency ratio, relative weight, relative decay).
# The upper modes decay early so the end of each note stays soft.
VOICES = {
    "felt": [(1, 1, 1), (2.001, .18, .65), (3, .05, .33), (4.02, .05, .25)],
    "bell": [(1, 1, 1), (1.003, .23, .9), (2.003, .28, .7), (3.01, .11, .52), (4.13, .06, .28)],
    "wood": [(1, 1, 1), (2.01, .12, .46), (3.98, .23, .3), (6.9, .11, .2)],
    "glass": [(1, 1, 1), (2.005, .19, .72), (2.998, .21, .48), (5.24, .055, .29)],
    "pluck": [(1, 1, 1), (2, .32, .65), (3, .15, .51), (4, .09, .34), (5, .06, .24)],
    "pop": [(1, 1, 1), (2.0, .11, .6), (3, .04, .4)],
    "reed": [(1, 1, 1), (2, .44, .65), (3, .2, .6), (4, .10, .35), (5, .06, .28)],
}
# Each score is an instrument, decay in ms, and (onset in ms, MIDI note, accent).
SCORES = {
    "ding-deep": ("bell", 199, [(0, 67, .93), (192, 74, 1), (204, 62, .24)]),
    "ding-soft": ("felt", 188, [(0, 76, .82), (175, 71, 1), (185, 64, .23)]),
    "ding-bright": ("glass", 135, [(0, 81, .87), (138, 76, 1)]),
    "ding-crisp": ("pluck", 78, [(0, 74, 1), (91, 81, .82)]),
    "ding-wood": ("wood", 109, [(0, 72, .88), (158, 67, 1), (161, 55, .22)]),
    "joy": ("pluck", 105, [(0, 74, .76), (89, 78, .8), (184, 81, 1), (295, 78, .53)]),
    "level-up": ("glass", 100, [(0, 67, .8), (78, 71, .88), (156, 74, .9), (256, 79, 1)]),
    "ta-da": ("reed", 136, [(0, 69, .76), (148, 73, .48), (158, 76, .85), (165, 69, .6)]),
    "bubble": ("pop", 75, [(0, 72, .89), (145, 79, 1)]),
    "coin": ("glass", 108, [(0, 83, .76), (79, 88, .94), (83, 76, .34)]),
    "fanfare": ("reed", 117, [(0, 62, .85), (133, 69, .86), (236, 69, .71), (380, 74, 1), (382, 66, .47)]),
    "arcade": ("pluck", 79, [(0, 72, .9), (73, 79, .86), (146, 76, .74), (219, 84, .9)]),
    "bloom": ("felt", 203, [(0, 62, .94), (95, 69, .69), (173, 73, .7), (250, 78, .74)]),
    "sunrise": ("bell", 207, [(0, 60, .89), (182, 67, .79), (378, 76, .84)]),
    "popcorn": ("pop", 63, [(0, 67, .95), (115, 74, .83), (192, 71, .85), (342, 79, 1)]),
    "glimmer": ("glass", 178, [(0, 78, .93), (57, 85, .59), (222, 81, .63)]),
    "rocket": ("pop", 124, [(0, 60, .82), (68, 64, .66), (137, 67, .72), (221, 76, .96)]),
    "confetti": ("wood", 78, [(0, 76, .95), (75, 84, .76), (163, 79, .84), (226, 72, .77), (311, 88, .65)]),
    "marimba": ("wood", 133, [(0, 65, 1), (123, 72, .9), (238, 69, .96)]),
    "candy": ("pop", 100, [(0, 76, .96), (112, 79, .88), (248, 84, .82)]),
    "sparkle": ("glass", 118, [(0, 74, .85), (63, 81, .78), (126, 86, .81), (255, 90, .52)]),
    "success": ("bell", 155, [(0, 69, .93), (122, 73, .72), (243, 76, .91), (245, 64, .36)]),
    "celebrate": ("pluck", 157, [(0, 72, .88), (90, 76, .72), (182, 79, .84), (335, 84, .75), (337, 72, .62)]),
}


def frames(ms):
    return round(ms * RATE / 1000)


def edge(length):
    return np.sin(np.linspace(0, np.pi / 2, length)) ** 2


# Each patch adds a short attack and damped room response to the existing
# score. Time values are seconds, noise level is relative to a unit strike.
# Attack / contact time / contact level / band in Hz / resonator spread.
PATCHES = {
    "wood":  (.0040, .009, .017, (420, 2330), .0011),
    "felt":  (.0140, .018, .009, (170, 1240), .0017),
    "bell":  (.0065, .012, .008, (650, 2600), .0007),
    "glass": (.0068, .010, .006, (720, 3110), .0012),
    "pluck": (.0061, .011, .012, (440, 2280), .0024),
    "pop":   (.0048, .006, .007, (310, 1620), .0011),
    "reed":  (.0110, .054, .011, (280, 1780), .0020),
}


def contact(t, patch, rng):
    """Soft, filtered contact noise. Fade it in and out with the strike."""
    _, decay, gain, band, _ = patch
    sos = signal.butter(2, band, btype="bandpass", fs=RATE, output="sos")
    noise = signal.sosfilt(sos, rng.standard_normal(t.size))
    noise /= max(np.std(noise), 1e-9)
    return noise * gain * (1 - np.exp(-t / .0025)) ** 2 * np.exp(-t / decay)


def strike(instrument, decay_ms, midi, strength, count, rng):
    patch = PATCHES[instrument]
    rise, _, _, _, spread = patch
    frequency = 440 * 2 ** ((midi - 69) / 12)
    t = np.arange(count) / RATE
    tau = decay_ms / 1000
    # Keep the transient softer on high notes. Retain the wood knock,
    # the small pitch drop of a pluck and the quick upward sweep of a pop.
    touch = (1 - np.exp(-t / rise)) ** 2
    bend = {"pop": -.28, "wood": .014, "felt": .002}.get(instrument, .006)
    elapsed = t + bend * .017 * (1 - np.exp(-t / .017))
    dry = contact(t, patch, rng)
    for i, (mode, level, damping) in enumerate(VOICES[instrument]):
        hz = mode * frequency
        if hz > 10000:
            continue
        # Unequal starting phases avoid summing every overtone into one
        # bright spike. Do not detune the fundamental or change the score.
        phase = 2 * np.pi * hz * elapsed
        if i:
            phase += rng.uniform(-.78, .78)
            phase += 2 * np.pi * hz * rng.uniform(-spread, spread) * t
            # Leave some bite in the upper modes of the brighter patches.
            cutoff = 2950 if instrument in ("glass", "pluck") else 2700
            level *= .15 + .85 / np.sqrt(1 + (hz / cutoff) ** 4)
        amp = touch * np.exp(-t / (tau * damping))
        dry += level * amp * np.sin(phase)
    if instrument in ("felt", "reed", "pluck"):
        two = 2 * np.pi * frequency * (1 - spread) * elapsed
        dry += .18 * touch * np.exp(-t / (tau * 1.22)) * np.sin(two + .7)
    if instrument in ("wood", "glass", "bell"):
        # The resonating body adds a brief, quieter layer below the strike.
        body = 2 * np.pi * frequency * .5008 * elapsed
        weight = {"wood": .22, "bell": .095, "glass": .075}[instrument]
        dry += weight * touch * np.exp(-t / (tau * .73)) * np.sin(body + .4)
    return strength * dry


def render(instrument, decay_ms, score):
    samples = np.zeros(frames(score[-1][0] + 5 * decay_ms + 54))
    rng = np.random.default_rng(721 + int(decay_ms))
    for onset, midi, strength in score:
        segment = samples[frames(onset):]
        segment += strike(instrument, decay_ms, midi, strength, len(segment), rng)
    # A short diffuse room instead of discrete bright echoes. No long reverb
    # to overlap a second alert. Random parameters are fixed for each patch.
    time = np.arange(frames(124)) / RATE
    room = rng.standard_normal(len(time)) * np.exp(-time / .032)
    room[:frames(10)] = 0.
    room *= .1 / np.linalg.norm(room)
    room = signal.sosfilt(signal.butter(2, 3100, fs=RATE, output="sos"), room)
    samples += signal.fftconvolve(samples, room)[:len(samples)]
    samples[-frames(92):] *= edge(frames(92))[::-1]
    return samples


def write(path, samples, target):
    samples -= samples.mean()
    samples[:frames(2)] *= edge(frames(2))
    samples[-frames(5):] *= edge(frames(5))[::-1]
    gain = 10 ** ((target - METER.integrated_loudness(samples)) / 20)
    samples *= min(gain, .42 / abs(samples).max())
    # Deterministic triangular dither, with exact digital silence at both ends.
    rng = np.random.default_rng(305)
    quantized = np.rint(samples * 32767 + rng.random(len(samples)) - rng.random(len(samples)))
    quantized[[0, -1]] = 0
    wavfile.write(path, RATE, quantized.astype("<i2"))


def speech(path):
    rate, pcm = wavfile.read(path)
    if rate != 22050 or pcm.ndim != 1 or pcm.dtype != np.int16:
        raise ValueError(f"Use the original mono speech recording for {path}")
    samples = signal.resample_poly(pcm.astype(float) / 32768, 2, 1)
    band = signal.butter(2, [105, 8300], "bandpass", fs=RATE, output="sos")
    samples = signal.sosfiltfilt(band, samples)
    # Ease the brittle consonants and very short level spikes in isolated syllables.
    treble = signal.butter(2, 4600, "highpass", fs=RATE, output="sos")
    samples -= .31 * signal.sosfiltfilt(treble, samples)
    window = np.hanning(frames(26))
    rms = np.sqrt(np.maximum(0, signal.fftconvolve(samples**2, window/window.sum(), mode="same")))
    samples /= (1 + (rms / .14)**2)**.20
    return .65 * np.tanh(samples / .65)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--speech-source", type=Path)
    packaged = Path(__file__).resolve().parents[1] / "assets/Sounds"
    parser.add_argument("--output", type=Path, default=packaged)
    args = parser.parse_args()
    preserve_originals = args.output.resolve() == packaged.resolve()
    if preserve_originals and args.speech_source:
        parser.error("Use a separate --output to remaster spoken numbers.")
    args.output.mkdir(parents=True, exist_ok=True)
    for name, mix in SCORES.items():
        if preserve_originals and name.startswith("ding-"):
            continue
        target = {"ding-soft": -24, "ding-deep": -21.5}.get(name, -22.5)
        write(args.output / f"{name}.wav", render(*mix), target)
    if preserve_originals:
        raise SystemExit(0)
    queue = args.output / "queue-call"
    queue.mkdir(parents=True, exist_ok=True)
    write(queue / "ding.wav", render("felt", 87, [(0, 74, .85), (94, 81, 1)]), -23)
    if args.speech_source:
        for name in (*range(10), "bai", "qing", "hao", "shi"):
            write(queue / f"{name}.wav", speech(args.speech_source / f"{name}.wav"), -22.5)
