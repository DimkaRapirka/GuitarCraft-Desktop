"""Rebuild the eight recorded DI loops from Guitar-TECHS (CC BY 4.0).
See app/assets/di/CREDITS.txt for authors, sources, edits and archive layout.
Run python3 tools/build-di.py /path/to/extracted/archives with NumPy, SciPy
and SoundFile installed. This is an offline asset tool, not a build dependency.
"""
import json
import sys
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import butter, sosfilt, sosfiltfilt

SR = 48000
BANK = Path(__file__).resolve().parents[1] / "app/assets/di"
# Recorded pick onsets, in samples, low to high frets. Keep a little
# pre-roll to retain string scrape and the first contact of the pick.
BRIDGE = [792, 189144, 382872, 573840, 766944, 958560, 1152144, 1342608,
          1533288, 1726416, 1917744, 2110224, 2305200]
NECK = [1104, 190728, 382776, 576048, 768240, 958632, 1150992, 1344840,
        1533336, 1727064, 1919904, 2110584, 2303160]
# The recorded sixth string has little energy above 1 kHz. Keep its low
# register but borrow pick definition from the same player's muted A string.
FIFTH = [4417944, 4605336, 4800360, 4991112, 5184384, 5376240, 5566008,
         5759880, 5953872, 6143952, 6335280, 6527040, 6719832]
ATTACK = butter(2, 440, fs=SR, btype="highpass", output="sos")
OPEN = [
    [0, 191040, 383328, 573360, 766920, 958104, 1151136, 1342584, 1536384,
     1726824, 1919952, 2112480, 2305920],
    [4413912, 4607904, 4798920, 4992000, 5186688, 5374416, 5566032, 5760168,
     5951184, 6143832, 6334968, 6527856, 6719880],
    [8830104, 9024192, 9215640, 9406584, 9598776, 9791664, 9982560, 10173720,
     10368576, 10556592, 10751136, 10942392, 11134176],
]

# Four bars per loop. Each cell is a sixteenth. ! x o are accented, normal
# and ghosted palm strokes. Digits are power chords above the pedal note,
# a/b/c are short palm-muted fills. A dash extends the preceding note.
SCORES = {
    "di_punch_e": (0, [
        "!xx. !.xx 3-.x !x5-",
        "!x.x !.xx !.ac 1-..",
        "!xx. !.xx 3-.x 5-6-",
        "!..o !xx. 3-1- 0--.",
    ]),
    "di_gallop_d": (-2, [
        "!.xx !.xx !.xx 3-5-",
        "!.xx !.xx c.ba !.xx",
        "!.xx !.xx !x!x 6-5-",
        "!.xx 3-xx 1-xx 0--.",
    ]),
    "di_break_c": (-4, [
        "!--. ..o! -.xx .!..",
        "!..x .!-. ..1- 0-..",
        "!--. ..o! -.xx .!.x",
        "!-.. 3-.! .1-. !...",
    ]),
    "di_touch_e": (0, [
        "!-.. x-.. !-.. 0--.",
        "!-.. x-.. !-.. 0--.",
        "!-.. x-.. !-.. 0--.",
        "!-.. x-.. !-.. 0--.",
    ]),
}
# Continuous performances, no note quantization. The bass pickup in 06
# anticipates bar nine. In 04 count eighth notes as beats (double time).
TAKES = {"di_chops": ("11", 0), "di_arpeggio": ("04", 0),
         "di_funk": ("06", 32 * 60 / 90 - 0.070), "di_solo": ("08", 0)}


def read(root, archive, name, seconds=None):
    path = root / archive / "audio/directinput" / ("directinput_" + name + ".wav")
    samples, sr = sf.read(path, frames=-1 if seconds is None else SR * seconds,
                          always_2d=True)
    assert sr == SR and np.allclose(samples[:, 0], samples[:, -1])
    return samples[:, 0]


def edges(samples, attack_ms, release_ms):
    for side, ms in [(samples, attack_ms), (samples[::-1], release_ms)]:
        n = min(len(side), round(SR * ms / 1000))
        side[:n] *= np.sin(np.linspace(0, np.pi / 2, n)) ** 2


def stroke(recording, onset, shift, length, level, release):
    # Varispeed keeps the recorded attack intact. Compensate for differences
    # in pickup level using the body of the note, before applying dynamics.
    rate = 2 ** (shift / 12)
    start = max(0, onset - 168)
    positions = np.arange(length) * rate
    excerpt = recording[start:start + int(positions[-1]) + 2]
    note = np.interp(positions, np.arange(len(excerpt)), excerpt)
    level_ref = np.std(note[:int(0.055 * SR)])
    note *= level / max(level_ref, .003)
    edges(note, 1.1, release)
    return note


def riff(name, bpm, banks):
    offset, bars = SCORES[name]
    step = SR * 15 / bpm
    result = np.zeros(round(64 * step))
    rng = np.random.default_rng(411 + bpm)
    muted, onsets = banks["neck" if offset == -4 else "bridge"]
    rotation = [0, 2, 1, 3, 0, 1, 2, 0, 3, 1, 0, 2]
    count = 0
    for bar, row in enumerate(bars):
        pattern = row.replace(" ", "")
        assert len(pattern) == 16
        touch = name == "di_touch_e"
        dynamic = [.27, .54, .98, .46][bar] if touch else 1.
        for j, symbol in enumerate(pattern):
            if symbol in ".-":
                continue
            slot = bar * 16 + j
            hold = 1
            while j + hold < 16 and pattern[j + hold] == "-":
                hold += 1
            # Mild push and pull. Keep every downbeat anchored and leave
            # room for the previous hand stop before a new pick attack.
            late = 0 if j == 0 else np.clip(rng.normal(0.6, 2.2), -3.2, 5.)
            start = round(slot * step + (2 + late) * SR / 1000)
            gain = dynamic * rng.uniform(.95, 1.04)
            if symbol.isdigit():
                chord = offset + int(symbol)
                end = round((slot + hold - .04) * step)
                for string, weight in enumerate([.91, .68, .47]):
                    pitch = chord + (2 if string else 0)
                    fret = max(0, pitch)
                    pos = start + round(string * rng.uniform(.0028, .0043) * SR)
                    note = stroke(banks["open"], OPEN[string][fret], pitch - fret,
                                  end - pos, gain * weight, 30)
                    result[pos:end] += note
            else:
                fret = {"a": 1, "b": 3, "c": 5}.get(symbol, 0)
                hit = {"!": 1.12, "x": .76, "o": .32}.get(symbol, .93)
                cut = {"!": .97, "x": .82, "o": .48}.get(symbol, .87)
                # Repeated low notes use different recorded strokes.
                source = fret + rotation[count % len(rotation)]
                count += 1
                shift = offset + fret - source + rng.uniform(-.026, .026)
                length = round((hold - 1 + cut + rng.uniform(-.04, .035)) * step)
                note = stroke(muted, onsets[source], shift, length, gain * hit,
                              min(38., length * 310 / SR))
                fifth = fret + (source + bar) % 4
                pick = stroke(banks["bridge"][0], FIFTH[fifth],
                              shift + source - 5 - fifth, length, gain * hit,
                              min(34., length * 320 / SR))
                amount = 1.12 if symbol == "!" else .83
                note += amount * sosfiltfilt(ATTACK, pick)
                edges(note, .6, 2.)
                result[start:start + length] += note
    return result


def build(root):
    banks = {
        "open": read(root, "P1_singlenotes", "allsinglenotes", 236),
        "bridge": (read(root, "P1_techniques", "PalmMute", 144), BRIDGE),
        "neck": (read(root, "P2_techniques", "PalmMute", 51), NECK),
    }
    for item in json.loads((BANK / "loops.json").read_text(encoding="utf-8")):
        name, bpm = Path(item["file"]).stem, item.get("bpm")
        if item["group"] == "classic":
            continue
        length = round(SR * 16 * 60 / bpm)
        if name in TAKES:
            track, begin = TAKES[name]
            start = round(SR * begin)
            x = read(root, "P3_music", track)[start:start + length].copy()
        else:
            x = riff(name, bpm, banks)
        assert len(x) == length
        # Remove subsonic drift, preserve uncompressed dynamics. Match the
        # typical DI level across loops with a hard ceiling on offline gain.
        x = sosfilt(butter(2, 32, fs=SR, btype="highpass", output="sos"), x)
        edges(x, 2.5, 65 if name == "di_arpeggio" else 24)
        x *= min(.48 / np.max(np.abs(x)), .059 / np.std(x))
        sf.write(BANK / item["file"], np.rint(x * 32767).astype(np.int16), SR,
                 subtype="PCM_16")
        print(f"{name:16s} {bpm:3d} BPM   peak {np.max(abs(x)):.3f}"
              f"   RMS {20 * np.log10(np.std(x)):.1f} dBFS")


if __name__ == "__main__":
    build(Path(sys.argv[1]))
