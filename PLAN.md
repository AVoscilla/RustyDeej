# RustyDeej — Project Plan Board

A fast, stable, cross-platform (Linux & Windows) hardware audio mixer written in **pure Rust**, with custom Arduino firmware for zero-config USB auto-recognition.

---

## 1. Hardware & Tech Stack Profile

| Component | Choice / Details |
| :--- | :--- |
| **Microcontroller** | TenstarRobot Nano (Arduino Nano clone — ATmega328P + CH340 USB-to-Serial), currently 5 dials / 0 buttons (scalable to arbitrary N sliders + M buttons) |
| **Auto-Recognition** | Software handshake over Serial (CH340 shares VID `0x1A86` / PID `0x7523` with many devices, so VID/PID alone isn't unique) |
| **Core & Audio** | Pure Rust (Cargo workspace) |
| **Linux Audio** | `libpulse-binding` (works natively on both **PipeWire** via `pipewire-pulse` and legacy PulseAudio) |
| **Windows Audio** | `windows` crate (WASAPI / Core Audio API) |
| **GUI** | Pure Rust using **`iced`** |
| **Config Format** | TOML in standard OS config dir (`~/.config/rustydeej` / `%APPDATA%\RustyDeej`) |

---

## 2. Architecture Overview

```text
RustyDeej/
├── PLAN.md                  # This plan board
├── Cargo.toml               # Cargo workspace root
├── firmware/
│   └── rustydeej_nano/      # Arduino sketch (handshake, ADC smoothing, heartbeat)
└── crates/
    ├── rustydeej-core/      # Protocol parser, config/profiles, mapping engine, volume curves
    ├── rustydeej-hw/        # Port scanner, handshake state machine, reconnect loop
    ├── rustydeej-audio/     # AudioBackend trait + Linux (Pulse/PipeWire) & Windows (WASAPI)
    └── rustydeej-app/       # Pure Rust GUI + system tray + autostart
```

**Key Design Principle:** Keep the **Engine** (`hw` + `audio` + `core`) completely decoupled from the **GUI**. The mixer runs continuously on a background thread/runtime even when the settings window is closed to the system tray.

---

## 3. Serial Protocol & Auto-Discovery Design (Draft)

Because the TenstarRobot Nano uses a CH340 chip and AVR bootloader:
* Opening a serial port toggles **DTR**, which resets the Nano (~1.5–2s bootloader pause before the sketch starts).
* Baud rate: `115200` (faster, lower latency than vanilla `deej`'s `9600`; we can keep `9600` fallback if vanilla compatibility is enabled).

### Handshake Flow
1. **Scan:** Host enumerates available serial ports (`serialport::available_ports()`), prioritizing USB-serial devices (e.g. CH340 `1A86:7523`, FTDI `0403:6001`, CP210x `10C4:EA60`, Arduino `2341:*`).
2. **Wait & Probe:** Host opens port, waits for boot/ready banner or sends `RDEEJ?\n` (with retries over ~2.5s to cover DTR reset).
3. **Identify:** Nano replies:
   ```text
   RDEEJ:HELLO:v1:S=5:B=0
   ```
   *(Declares protocol version `v1`, number of sliders `S`, and number of buttons `B`.)*
4. **Stream:** Nano sends updates whenever any slider moves beyond a deadzone threshold, plus a periodic heartbeat every ~500ms so the host detects unplugs and syncs initial state:
   ```text
   RDEEJ:D:0|512|1023|240|800
   ```
   *(If buttons are added later: `RDEEJ:D:0|512|1023|240|800;B:0|1`.)*
5. **Disconnect & Reconnect:** If no packet/heartbeat arrives for >2s or a serial I/O error occurs, the host transitions to `Disconnected` and resumes background scanning.

---

## 4. Open Decisions

- [x] **Hardware layout:** 5 dials (`A0`–`A4`), 0 buttons — firmware & app designed to scale dynamically to any `S` sliders and `B` buttons.
- [x] **GUI framework:** **`iced`** (pure Rust, Elm architecture, strong Linux/Wayland & Windows support).
- [ ] **Vanilla `deej` fallback:** Optional legacy mode for unflashed Arduinos (`0|512|1023\n` at `9600` baud).

---

## 5. Plan Board

### Phase 0 — Setup & Decisions
- [x] Finalize hardware pinout (5 dials on `A0`–`A4`, scalable) and GUI framework choice (`iced`)
- [x] Initialize Cargo workspace (`Cargo.toml` + crate skeletons)
- [x] Set up basic logging (`tracing`) and error handling (`thiserror` / `anyhow`)

### Phase 1 — Arduino Firmware & Auto-Discovery
- [x] Write `firmware/rustydeej_nano/rustydeej_nano.ino`
  - [x] Handshake (`RDEEJ?` → `RDEEJ:HELLO:v1:...`)
  - [x] Light ADC smoothing / oversampling + deadzone
  - [x] Send-on-change + 500ms heartbeat
- [x] Implement protocol parser & unit tests in `rustydeej-core`
- [x] Implement serial auto-discovery & reconnect state machine in `rustydeej-hw`
- [x] Verify auto-detection and unplug/replug recovery on Linux with the TenstarRobot Nano (verified auto-detection on `/dev/ttyUSB0`, 5 sliders / 0 buttons; FQBN: `arduino:avr:nano`)

### Phase 2 — Core Engine & Cross-Platform Audio
- [x] Define `AudioBackend` trait (list sessions, list devices, set volume/mute, session change events)
- [x] Implement **Linux backend** (`libpulse-binding` — PipeWire/PulseAudio)
  - [x] Master output & default mic control
  - [x] Per-app sink-input volume & mute matching
  - [x] Handle stream creation/destruction and default sink switches
- [x] Implement **Windows backend** (`windows` crate — WASAPI)
  - [x] Master output & default mic (`IAudioEndpointVolume`)
  - [x] Per-app sessions (`IAudioSessionManager2` / `ISimpleAudioVolume`)
  - [x] Multi-session app handling (e.g., Chrome, Discord) & default device notifications
- [x] Implement mapping engine & config loader in `rustydeej-core`
  - [x] Targets: `Master`, `Mic`, `Apps([..])`, `Unmapped`, `SystemSounds`, specific devices
  - [x] Noise hysteresis, slider inversion, and linear/logarithmic volume curve
  - [x] TOML config persistence + live reload
- [x] End-to-end headless CLI test controlling real OS audio from the Nano

### Phase 3 — Pure Rust GUI & System Tray
- [x] Build background runner + system tray icon (status indicator, quick profile switch, Open / Quit)
- [x] Build main configuration window (`iced`):
  - [x] Live hardware status (connected port, firmware version, live slider bars)
  - [x] Interactive channel mapper (pick from currently running audio apps + system targets + custom apps)
  - [x] Per-slider settings (invert, volume curve, custom label)
  - [x] Settings tab (theme, noise threshold, profile management, live audio inspector)
- [x] Implement clean window hide-to-tray lifecycle (closing window keeps mixer running) & autostart on boot (`--minimized`)

### Phase 4 — Polish & DeejNG-Level Features
- [ ] Multiple profiles (e.g. Gaming, Work, Calls) with instant switching
- [ ] Real-time VU / peak meters per channel
- [ ] Hardware button support (mute toggle, media play/pause/next, profile cycle)
- [ ] Optional floating on-screen volume overlay (OSD) when sliders move
- [ ] Packaging & OS integration:
  - [x] Linux `udev` rule (`packaging/linux/99-rustydeej.rules`) so no manual `dialout`/`uucp` group troubleshooting is needed
  - [x] Linux `.desktop` entry (`packaging/linux/rustydeej.desktop`) & optimized release profile (`target/release/rustydeej-app`)
  - [x] Windows single-binary `.exe` / GitHub Actions cross-platform CI (`.github/workflows/release.yml`)
- [x] In-app update checker: silent GitHub Releases check on startup + "Check for Updates" button in Settings with header badge when a newer version exists

---

## 6. Technical Notes & Gotchas

* **Linux Serial Permissions:** Access to `/dev/ttyUSB*` requires membership in `dialout` (Debian/Ubuntu/Fedora) or `uucp` (Arch), or a custom `udev` rule granting user access to the CH340 device.
* **CH340 Boot Delay:** Because opening `/dev/ttyUSB0` resets the Nano via DTR, the scanner must not immediately fail if the first probe times out — wait ~1.8s or retry `RDEEJ?` every 250ms for up to 3s.
* **Windows COM Threading:** WASAPI calls must run on a dedicated COM-initialized thread (`COINIT_MULTITHREADED`) with an internal command channel from the core engine.
* **PipeWire Compatibility:** Targeting PulseAudio's client API (`libpulse-binding`) works out of the box on PipeWire distros via `pipewire-pulse`, avoiding PipeWire's low-level C graph API complexity while maintaining full compatibility.
