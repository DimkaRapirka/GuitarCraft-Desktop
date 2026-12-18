<p align="center">
  <img src="src-tauri/icons/icon.png" width="128" height="128" alt="GuitarCraft icon">
</p>

<h1 align="center">GuitarCraft</h1>

<p align="center">
  <strong>A desktop guitar amp, cabinet simulator, and pedalboard.</strong><br>
  Plug in through an audio interface, shape your sound, and save the whole rig as a preset.
</p>

<p align="center">
  <img alt="Rust audio engine" src="https://img.shields.io/badge/Audio_engine-Rust-b7410e?style=flat-square&amp;logo=rust">
  <img alt="macOS, Windows, and Linux" src="https://img.shields.io/badge/Desktop-macOS_%C2%B7_Windows_%C2%B7_Linux-485f7b?style=flat-square">
  <img alt="MIDI and local MCP control" src="https://img.shields.io/badge/Control-MIDI_%C2%B7_MCP-6d527e?style=flat-square">
</p>

<p align="center">
  <a href="https://github.com/DimkaRapirka/GuitarCraft-Desktop/releases/latest"><strong>Download GuitarCraft</strong></a>
  · <a href="#features">Features</a>
  · <a href="#get-started">Get started</a>
  · <a href="#downloads">Downloads</a>
  · <a href="#build-from-source">Build from source</a>
</p>

<p align="center">
  <img src="docs/images/amplifier.jpg" width="100%" alt="GuitarCraft amplifier studio with its signal chain, Crunch channel, and Ember combo skin"><br>
  <sub>The Crunch channel with the Ember combo skin and the full signal chain above it.</sub>
</p>

<table>
  <tr>
    <td width="25%" valign="top"><h3>Amp and cabinet</h3>Four amp channels, movable virtual microphones, and cabinet impulse responses.</td>
    <td width="25%" valign="top"><h3>Pedalboard</h3>25 built-in pedals. Place effects in front of the amp or after the cabinet.</td>
    <td width="25%" valign="top"><h3>Practice tools</h3>Tuner, metronome, tap tempo, and built-in guitar recordings for trying a rig.</td>
    <td width="25%" valign="top"><h3>Rig control</h3>Save presets, map a MIDI controller, or edit the chain with a local MCP client.</td>
  </tr>
</table>

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/pedalboard.jpg" alt="Pedalboard with Clari(not) Clean, Fuzz Factory, Crown Drive, and Drip Spring" width="100%"><br>
      <sub>Envelope vibrato, fuzz, overdrive, and spring reverb in the Velvet Crunch rig.</sub>
      <h3>Build a signal chain</h3>
      Drag effects into order, bypass individual blocks, and save their routing and settings together. Add rack EQ, delay, and reverb wherever they fit your rig.
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/catalog.jpg" alt="Fuzz Factory in the searchable pedal catalog, with its five knobs and audition control" width="100%"><br>
      <sub>Fuzz Factory selected in the built-in pedal catalog.</sub>
      <h3>Audition a pedal in context</h3>
      Search by name, effect, or sound. Use Audition in Chain to hear an effect in your rig before adding it. Build custom effects from DSP blocks and save them in the same catalog.
    </td>
  </tr>
</table>

### Voice the amp and cabinet

Switch between Clean, Crunch, Rhythm, and Lead. Choose a speaker cabinet, position two virtual microphones, or load your own impulse response.

On Rhythm, select **Punch** for tighter bass and a more pronounced pick attack. On Lead, try **Sustain** for a smoother decay and more midrange. In both modes Master drives the power stage and Depth shapes the bass resonance. **Classic** keeps the original response and is the default for older projects. The amp and whole-chain views share these settings. The VST3 exposes **Rhythm Punch** and **Lead Sustain** for automation.

On either modeled 4×12 cabinet, the numbered buttons on each mic strip select the top left (1), top right (2), bottom left (3) or bottom right (4) speaker. Assign both microphones to the same speaker or use two different ones. Each speaker has a variation of the cabinet response. **STD** restores the original response. Existing presets use STD until you select a speaker. A custom cabinet IR replaces the close microphones.

<p align="center">
  <img src="docs/images/cabinet.jpg" alt="Cabinet editor with a 4×12 Greenback cabinet, a movable Dynamic 57 microphone, and the controls for adding a second microphone or loading an impulse response" width="100%"><br>
  <sub>A 4×12 Greenback cabinet with a Dynamic 57 microphone positioned 30% from the center of the speaker.</sub>
</p>

### Rehearse and compare

Tune the guitar, tap in a tempo, or lock the delay to the preset BPM. Select a built-in DI recording and press Play to try a rig without an interface. Use A/B to compare your edits with the saved sound.

The desktop DI menu includes four palm-muted riffs, four continuous performances and the original four synthesized examples. Start with **E · Tight riff** at 120 BPM. **Drop D · Gallop** tests fast picking, **Drop C · Breakdown** leaves space for the gate to close, and **E · Pick dynamics** repeats a phrase at different strengths. Click the loop's BPM button to apply its tempo to synchronized delay and the metronome. Switching clips keeps your current tempo. **File…** opens your own recording. Only built-in selections are remembered across launches.

For VST3, put a dry WAV from [app/assets/di](app/assets/di) on a track and loop it in the DAW. The new clips use direct input audio from [Guitar-TECHS](https://guitar-techs.github.io/) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The palm-muted loops are arrangements of individual recorded strokes. The other four retain the player's original phrasing. See [credits and edit notes](app/assets/di/CREDITS.txt) for the sources. The WAVs ship with the project. To reproduce them from the extracted source archives, use `python3 tools/build-di.py /path/to/archives` with NumPy, SciPy and SoundFile.

### Control GuitarCraft over MCP

Enable MCP in **Settings → Agents (MCP)** to search the catalog, change effects, and save presets from a local MCP client. The setting also displays the configuration for the bundled MCP server. Edits made through MCP appear in the app’s undo history.

## Get started

1. Connect your guitar to an audio interface. Open **Settings → Audio** and select the input device, the channel you plugged into, and the output device.
2. Select a factory preset. Use **+** on the signal chain to browse or add an effect.
3. Choose **Save as…** to save a copy of the rig.

### Interface languages

GuitarCraft starts in English. Choose **English** or **Русский** under **Settings → Language**, then reopen the app to apply your selection. The interface uses translation catalogs in [`crates/gc-ui/locales`](crates/gc-ui/locales) for future languages.

## Updates

From version 0.11.0, GuitarCraft checks for a new release when it opens. Choose **Update and restart** to install it, or **Later** to keep playing. Updates are signed and verified before installation. On Linux, your system may ask for an administrator password.

If you use 0.10.1 or earlier, install the latest release once to enable in-app updates.

## Downloads

| Platform | Package | Installation |
| --- | --- | --- |
| macOS · Apple Silicon | DMG | Open the image and drag GuitarCraft to Applications. The bundle uses ad hoc signing. |
| Windows · x64 | EXE | Run the installer. GuitarCraft uses Microsoft WebView2. |
| Linux · x86-64 | DEB | Open the package with your installer or run `sudo apt install ./GuitarCraft_*_amd64.deb`. Tested on Ubuntu 22.04. |

Get the installers and SHA-256 checksums from the [latest release](https://github.com/DimkaRapirka/GuitarCraft-Desktop/releases/latest).

## Build from source

Use stable Rust and Node.js 22. On macOS, install Xcode Command Line Tools. On Windows, install the MSVC Rust toolchain, Visual Studio C++ build tools, and WebView2. On Ubuntu, install `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libxdo-dev`, and `libasound2-dev`.

```sh
rustup target add wasm32-unknown-unknown
npm ci
npm run bundle
```

GuitarCraft uses Tauri for its desktop shell and Rust compiled to WebAssembly for its interface. The Rust audio engine processes the signal locally through Core Audio, WASAPI, ASIO on Windows, or ALSA. Each installer includes the GuitarCraft MCP sidecar.

On Windows, open **Settings → Audio → Audio driver**. Choose WASAPI for system devices or select an installed ASIO driver for both capture and playback. Check the guitar input and monitor pair against the interface's routing. Set sample rate and buffer size in the driver's control panel and reconnect in GuitarCraft. Close other audio applications if the device is busy.

### Build the GuitarCraft VST3 effect

Run `npm run bundle:vst3` on Windows x64 or macOS. Copy the entire `target/release/bundle/vst3/GuitarCraft.vst3` directory to a [VST3 plug-in location](https://steinbergmedia.github.io/vst3_dev_portal/pages/Technical%2BDocumentation/Locations%2BFormat/Plugin%2BLocations.html) and rescan in the DAW. The host manages the audio interface, track routing and project state.

The mono/stereo plug-in embeds the desktop rack editor on Windows and macOS. It uses the same DSP, 25 pedals, four amplifier channels, five cabinets, dual mics, room, custom IRs, EQ, delay, reverb, gate, transposition and doubler. It shares the desktop preset and pedal libraries. Each DAW instance stores its own chain, settings, active custom pedal definitions and impulse data in the project. Automation covers the main controls. Use **DAW SYNC** for tempo or set BPM manually. Recording, DI playback, hardware settings and metronome belong to the host.

The full rack keeps the original VST3 class ID. Back up the earlier compact bundle outside the scan path, replace the whole bundle and test existing sessions on a copy. The additional active effects can change the sound. Windows requires the WebView2 Runtime. Keep the adjacent `WebView2Loader.dll` in the bundle when using the LLVM-MinGW build.

To match the input level, start playback or enable track monitoring, open **Settings → Audio**, click **Measure** and play for six seconds. The plug-in measures the peak across both input channels before the INPUT gain and suggests a trim targeting −12 dBFS. Click **Apply INPUT** to use it. If the source clips, reduce its gain upstream and measure again.

To check a build, run Steinberg's VST3 validator on the bundle and run `python tools/check-vst3.py target/release/bundle/vst3/GuitarCraft.vst3` with NumPy and Pedalboard 0.9.17 installed. Run `cargo test --release -p gc-vst3` for direct comparisons with the desktop rack. The `editor-test` feature is for automated UI tests only.

### Prepare an update release

Collect the matching Windows EXE, Linux DEB and macOS DMG in a release directory on the signing Mac. With the matching macOS app built and `TAURI_SIGNING_PRIVATE_KEY_PATH` set to the release key, run `node tools/sign-updates.mjs <release-directory>`. Upload the installers, macOS app archive and generated `latest.json` to the same draft release before publishing it as the latest stable version.
