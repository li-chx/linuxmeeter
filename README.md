# linuxmeeter

A VoiceMeeter-style virtual audio mixer for Linux, built natively on
**PipeWire**. Route any app or microphone through gated, compressed, EQ'd
channel strips into hardware outputs and virtual microphones that Discord,
OBS, or any recorder can use.

![linuxmeeter](docs/screenshot.png)

## Features

- **Input strips** — hardware strips capture real devices (mic, line in);
  virtual strips appear as output devices apps can play into
  (System / Music / Chat out of the box). Add, rename and remove inputs
  while the mixer is running.
- **Recorder and player** — record multiple buses into one 48 kHz, 16-bit
  stereo WAV and play files through the same buses. Switch routes live.
- **Per-strip DSP** — gate, compressor (with transfer-curve editor),
  4-band parametric EQ with an interactive response curve, and a
  VoiceMeeter-style **voice color** XY pad — all powered by the
  [LSP](https://lsp-plug.in) LV2 plugins inside PipeWire filter-chains

  ![EQ panel](docs/screenshot-eq.png)

  ![Dynamics panel](docs/screenshot-dyn.png)

- **Output buses** — add and remove hardware outputs (A) and **virtual
  microphones** (B). Each bus has its own fader, mute and limiter.
- **Routing matrix** — a button per bus on every input, applied as live
  PipeWire links; mute/solo; peak/RMS metering with clip latch at 30 fps
- **Default-output takeover** — one click sets the first virtual strip
  (initially System) as the default sink for desktop audio
- **Profiles** — mixer settings persist to `~/.config/linuxmeeter/` (TOML,
  hand-editable) and restores on launch; tray icon + close-to-tray +
  optional autostart keep your devices alive from login
- **Clean by design** — all virtual devices live in-process and vanish
  completely when the app exits; WirePlumber is never left managing our
  volumes

## Window layout

Resize the mixer with the bottom-right grip or use the maximize button.
Groups wrap as space runs out. Scroll down to reach the other rows.
This layout adapts [KianJRoss's upstream window changes](https://github.com/dslapelis/linuxmeeter/pull/10).

## Managing inputs and buses

Use **+** beside **Hardware** or **Virtual**. A new virtual input feeds
only A1 if it exists. Choose its name as the playback device in the app you want to mix.
A new hardware input starts with all routes off. You can leave its device
**Unassigned** and select a microphone later.

Click an input name to rename it or choose **Remove…**. Changes are saved to
the current profile. Renaming keeps the same PipeWire node name, routing and
effects. Playback through that input may pause briefly while its display name
updates. If **Default Out** is on, removing the first virtual input moves the
default to the next one. Removing the last virtual input turns takeover off.

Use **+A** to choose a hardware output or **+B** to create a virtual
microphone. New buses start with no inputs routed. Click a bus name to
rename or remove it. Removing a bus also removes its routes. Other bus IDs
stay unchanged, and deleted IDs are never reused. A bus in use by the
recorder or player must be deselected there before removal.

Existing four-bus profiles load directly. Once you add buses beyond A2 or
B2, use this build to open the profile. Older releases cannot read those IDs.

## Recording and playing audio

The **Recorder** sits above the bus faders. The top bar shortcut scrolls
to it and provides stop buttons while audio is running.

- **Recording folder** defaults to your Music directory, or your home folder
  if Music is unavailable. Choose a folder or type an existing absolute path
  (including `~/…`). Press Enter or leave the field to save the change. The
  folder is remembered across sessions in `linuxmeeter/recorder.toml` under
  your XDG configuration directory.
- **Record** starts a new timestamped stereo WAV immediately. **Stop** saves
  the take. Existing files are never overwritten. You can start with no
  buses selected and record silence for as long as you need.
- **Open file…** or **Last recording** loads a file without playing it.
  **Play** starts playback. The last finished take stays available during
  the next recording in the same session.
- Use the shared **I/O** buttons to toggle any combination of A and B buses.
  **Shift-click** to switch to just one bus. Changes apply to recording
  and playback together, even while both are running. Clearing the selection
  records silence and keeps playback advancing without sending it anywhere.

The player feeds each selected bus before its fader and limiter. The recorder
sums their post-limiter signals into one file, including any playback.
A signal present on multiple selected buses adds together and may clip.
Audio keeps running when the mixer is hidden in the tray. **Quit** stops
playback and finalizes the recording. A single WAV is limited to just under
4 GiB (about 6 h 12 min).

## Requirements

- PipeWire ≥ 1.0 with WirePlumber (the pulse compatibility layer is used by
  most apps, but linuxmeeter itself talks native PipeWire)
- `lsp-plugins-lv2` (gate/compressor/EQ/limiter DSP)
- `pw-record` and `pw-play` from the PipeWire tools. Playback formats depend
  on the installed decoder. The audio tests also use `pw-dump`.
- `webkit2gtk-4.1`, `gtk3`, `libayatana-appindicator` (UI shell + tray)

## Building

```sh
pnpm install
pnpm tauri dev          # development (mixer runs against your live graph)
pnpm tauri build --no-bundle   # release binary at target/release/linuxmeeter
```

Arch users: see `packaging/PKGBUILD`.

## Development notes

- `pnpm dev` in a plain browser runs the full UI against a **mock backend**
  with simulated meters — the design-iteration environment.
- The workspace splits into `lm-protocol` (shared types), `lm-engine`
  (all PipeWire code, testable headless — see `examples/`), and `src-tauri`
  (shell + IPC).
- `cargo run --example graph -p lm-engine` drives the full audio topology
  from a REPL without the UI.

## License

GPL-3.0-or-later. Bundled fonts (Inter, JetBrains Mono) are under the SIL
Open Font License.
