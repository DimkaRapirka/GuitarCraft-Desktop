"""Integration test using a real host. Run with pedalboard and numpy installed."""
import sys
import wave
from pathlib import Path

import numpy as np
from pedalboard import load_plugin

bundle = str(Path(sys.argv[1]).resolve())


def explain_windows_load_failure():
    """Report why the module itself does not load, which a host scan hides."""
    import ctypes
    import os
    binary = Path(bundle, "Contents", "x86_64-win", "GuitarCraft.vst3")
    print("binary:", binary, binary.exists() and binary.stat().st_size)
    os.add_dll_directory(str(binary.parent))
    try:
        module = ctypes.WinDLL(str(binary))
    except OSError as error:
        print("LoadLibrary failed:", error)
        return
    for name in ("InitDll", "GetPluginFactory", "ExitDll"):
        print(name, "exported:", hasattr(module, name))
    module.InitDll.restype = ctypes.c_bool
    print("InitDll ->", module.InitDll())
    module.GetPluginFactory.restype = ctypes.c_void_p
    print("GetPluginFactory ->", module.GetPluginFactory())


def load():
    # Pedalboard's JUCE accepts only a single-file .vst3 on Windows, so pass the
    # module inside the bundle there. DAWs scan the bundle directory itself.
    path = bundle
    if sys.platform == "win32" and Path(bundle).is_dir():
        path = str(Path(bundle, "Contents", "x86_64-win", "GuitarCraft.vst3"))
    try:
        plugin = load_plugin(path)
    except ImportError:
        if sys.platform == "win32":
            explain_windows_load_failure()
        raise
    assert plugin.name == "GuitarCraft"
    assert {"doubler", "transpose", "delay_enabled", "eq_low", "reverb_mix",
            "amplifier_enabled", "depth", "bypass", "rhythm_punch",
            "lead_sustain"} <= set(plugin.parameters)
    return plugin


with wave.open("app/assets/di/di_riff.wav", "rb") as wav:
    assert wav.getnchannels() == 1 and wav.getsampwidth() == 2
    rate = wav.getframerate()
    riff = np.frombuffer(wav.readframes(rate), dtype="<i2").astype("float32") / 32768


def render(p, x=riff, sr=rate, block=128):
    y = p.process(x, sr, buffer_size=block, reset=True)
    assert y.shape == x.shape and np.isfinite(y).all()
    assert np.abs(y).max() <= 1.0
    return y


def different(a, b):
    return np.mean(np.abs(a - b)) > 1e-4


p = load()
clean = render(p)
assert different(clean, riff) and np.max(np.abs(clean)) > 0.001
for hz in (44100, 48000, 96000):
    x = np.arange(hz // 4) / hz
    x = (0.15 * np.sin(2 * np.pi * 220 * x)).astype("float32")
    stereo = np.stack((x, np.zeros_like(x)))
    y = render(p, stereo, hz, 113)
    assert different(y[0], x) and np.max(np.abs(y[1])) < 1e-6
print("Mono DI and stereo channel isolation passed at 44.1/48/96 kHz")

for key in ("channel", "cabinet"):
    prev = None
    for value in p.parameters[key].valid_values:
        setattr(p, key, value)
        y = render(p)
        if prev is not None:
            assert different(y, prev), (key, value)
        prev = y
print("Four amp channels and five cabinets passed")

for channel, switch in [("Rhythm", "rhythm_punch"), ("Lead", "lead_sustain")]:
    amp = load()
    amp.channel = channel
    amp.gain = 6.7
    classic = render(amp)
    assert not getattr(amp, switch)
    setattr(amp, switch, True)
    voiced = render(amp)
    assert different(classic, voiced)
    recalled = load()
    recalled.raw_state = amp.raw_state
    assert getattr(recalled, switch)
    np.testing.assert_allclose(render(recalled, block=71), voiced, atol=3e-5, rtol=1e-4)
    setattr(recalled, switch, False)
    np.testing.assert_allclose(render(recalled), classic, atol=3e-5, rtol=1e-4)
print("Rhythm Punch and Lead Sustain automation, recall and return to Classic passed")

p.depth = 8.5
p.channel = "Rhythm"
p.cabinet = "4x12 Greenback"
p.klar_drive = True
p.ribbon_121_blend = 67.0
wet = render(p)
saved = p.raw_state
restored = load()
restored.raw_state = saved
replay = render(restored, block=511)
assert restored.channel == "Rhythm" and abs(restored.depth - 8.5) < 0.02
assert restored.klar_drive and restored.cabinet == "4x12 Greenback"
assert abs(restored.ribbon_121_blend - 67.0) < 0.11
np.testing.assert_allclose(wet, replay, atol=3e-5, rtol=1e-4)
restored.klar_output = 0.0
assert np.max(np.abs(render(restored)[-4096:])) < 1e-6
restored.bypass = True
np.testing.assert_array_equal(render(restored), riff)
dry = load()
dry.raw_state = restored.raw_state
np.testing.assert_array_equal(render(dry), riff)
print("State recall, variable buffers, zero Output and sample-exact Bypass passed")

rack = load()
baseline = render(rack)
for key, value in [("eq_high_mid", -10.0), ("delay_time_ms", 105.0),
                   ("delay_mix", 0.6), ("delay_enabled", True),
                   ("reverb_mix", 0.42), ("transpose", -3.0)]:
    setattr(rack, key, value)
fx = render(rack)
assert different(fx, baseline)
stereo = np.stack((riff, riff))
rack.doubler = True
wide = render(rack, stereo, block=257)
assert different(wide[0], wide[1])
again = load()
again.raw_state = rack.raw_state
assert again.doubler and again.delay_enabled and abs(again.transpose + 3.0) < 0.01
np.testing.assert_allclose(render(again, stereo, block=71), wide, atol=3e-5, rtol=1e-4)
np.testing.assert_allclose(render(again, stereo, block=1024), wide, atol=3e-5, rtol=1e-4)
again.reset()
np.testing.assert_array_equal(render(again, np.zeros_like(stereo)), np.zeros_like(stereo))
print("EQ, delay, reverb, transpose, stereo doubler, recall and transport reset passed")

# Switching bypass during continuous playback must never replay frozen echoes.
p = load()
p.delay_enabled = True
p.delay_mix = 0.6
render(p)
p.bypass = True
np.testing.assert_array_equal(p.process(riff, rate, buffer_size=128, reset=False), riff)
p.bypass = False
silence = np.zeros_like(riff)
resumed = p.process(silence, rate, buffer_size=128, reset=False)
np.testing.assert_array_equal(resumed, silence)
print("Live bypass and delay history reset passed")
