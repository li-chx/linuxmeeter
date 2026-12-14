# linuxmeeter

A [PipeWire](https://pipewire.org/) mixer for Linux. Send apps and microphones to
headphones, speakers, and virtual microphones, then record any mix as a stereo WAV.

![linuxmeeter with five inputs, five buses, and the recorder set to B1 and B3](docs/screenshot.png)

To stream the mic, chat, and game without music, select **Stream (B1)** as
the audio input in OBS. In the setup above, recording **B1 + B3** adds the
music from **Soundtrack (B3)** to the local copy only.

## Route audio

1. Choose a microphone under **Hardware**. For app audio, set the app's output
   to a **Virtual** input such as **Music**. **DEFAULT OUT** sends desktop
   audio to the first virtual input.
2. Use the buttons below each input to choose its destinations. **A** buses
   feed hardware outputs. **B** buses appear as microphones in apps such as
   Discord and OBS.
3. Add inputs with **+** and buses with **+A** or **+B**. Click a name to
   rename or remove it. Resize the window to fit your mixer.

Each input has a four-band **EQ**, a voice color pad, and **DYN** controls
for the compressor and gate. Each bus has its own fader, mute, and limiter.

<p align="center">
  <img src="docs/screenshot-eq.png" alt="Microphone EQ with four adjustable bands" width="48%">
  <img src="docs/screenshot-dyn.png" alt="Microphone compressor and gate settings" width="48%">
</p>

## Record and play

The **Recorder** above the bus faders shares one set of **I/O** buttons for
recording and playback. Click to combine buses or **Shift-click** to switch
to one bus, even while recording.

- Choose a folder once. **Record** starts a new timestamped WAV immediately
  (48 kHz, 16-bit stereo). **Stop** saves it.
- **Open file…** or **Last recording** loads a track. Press **Play** to start.
- Clear all routes to record silence. Playback keeps advancing silently
  until you select a bus again.

The recorder sums the selected buses after their limiters, including any
playback. Duplicate signals add together and can clip. Each WAV is limited
to just under 4 GiB (about 6 hours).

Closing the window keeps the mixer running in the tray. **Quit** finalizes
any recording and removes the virtual devices. Settings persist in
`~/.config/linuxmeeter/`. Older releases cannot load profiles with buses
beyond A2 or B2.

## Build and install

- **Runtime** — PipeWire 1.0+, WirePlumber, `pw-record`, `pw-play`,
  [LSP LV2 plugins](https://lsp-plug.in/), GTK 3, WebKitGTK 4.1, and libayatana-appindicator.
- **Build tools** — Rust, Cargo, Node.js, pnpm, pkg-config, Make, and the
  development headers for the native libraries.

```sh
pnpm install --frozen-lockfile
make install-app
~/.local/bin/linuxmeeter
```

Use `make build` to build without installing. For development, `pnpm dev` runs
a browser preview with simulated audio. `pnpm tauri dev` uses the live PipeWire
session. `make test-all` includes audio tests on a private PipeWire instance.

## Credits and license

Fork of [dslapelis/linuxmeeter](https://github.com/dslapelis/linuxmeeter).
The resizable layout adapts [KianJRoss's window changes](https://github.com/dslapelis/linuxmeeter/pull/10).

[GPL-3.0-or-later](LICENSE). Inter and JetBrains Mono use the SIL Open Font License.
