# RustyDeej

A fast, cross-platform (**Linux & Windows**) hardware audio mixer written in **pure Rust**, paired with scalable **Arduino firmware** for zero-config USB auto-recognition.

Build your own physical volume mixer with potentiometers or slide faders, plug it in over USB, and control master volume, microphone gain, specific applications, or audio devices in real time.

> **Note:** This project is completely AI-assisted and was created **mainly for personal use**, but it is open-sourced here so anyone can build, customize, and use their own hardware audio mixer.

---

## Features

- **Zero-Config USB Auto-Discovery:** Automatically scans USB-serial ports (CH340, FTDI, CP210x, official Arduino) and identifies the controller via a lightweight serial handshake—no manual COM/TTY port configuration required.
- **Hot-Plug & Reconnect:** Detects unplugs via a 500 ms heartbeat and automatically reconnects when plugged back in.
- **Cross-Platform Native Audio:**
  - **Linux:** Native PulseAudio client (`libpulse-binding`), compatible with both **PipeWire** (via `pipewire-pulse`) and legacy PulseAudio.
  - **Windows:** Native **WASAPI** / Core Audio API (`windows` crate).
- **Pure Rust GUI & System Tray:** Built with [`iced`](https://iced.rs/). Closing the window minimizes to the system tray while keeping the mixer running in the background.
- **Flexible Channel Mapping:** Map any slider to:
  - `Master` (default output)
  - `Mic` (default input)
  - `SystemSounds`
  - `Unmapped` (all active apps not explicitly assigned to another slider)
  - Specific **Applications** (e.g., Firefox, Discord, Spotify)
  - Specific **Audio Devices**
- **Per-Slider Tuning:** Custom labels, slider inversion, and **Linear** or **Logarithmic (`x²`)** volume curves (great for linear potentiometers), plus configurable noise hysteresis.
- **Profiles & Themes:** Up to 5 switchable profiles and built-in themes (`Tokyo Night`, `Catppuccin Mocha`, `Dark`, `Light`, or a custom hex theme).
- **Autostart & Headless Modes:** Supports launching minimized to tray (`--minimized`), running without a GUI (`--headless`), or inspecting audio devices/sessions (`--list`).
- **Update Checker:** Silently checks GitHub Releases on startup and via a **Check for Updates** button in Settings; when a newer version exists, a badge appears in the header and one click opens the download page.

---

## 1. Hardware & Wiring

### What You Need
- **Microcontroller:** Arduino Nano (including **TenstarRobot / CH340** clones), Uno, Pro Mini, Mega, or compatible AVR board.
- **Potentiometers:** `N` linear potentiometers or slide pots (10 kΩ recommended). The default firmware is configured for **5 sliders**, and scales to any number of analog pins.
- **Wiring:** Jumper wires, breadboard or protoboard/PCB, and a USB cable.

### Default Wiring (5 Sliders)

Wire each potentiometer in parallel to **5V** and **GND**, and connect each center wiper pin to an analog input:

| Slider | Arduino Pin |
| :--- | :--- |
| Slider 0 | `A0` |
| Slider 1 | `A1` |
| Slider 2 | `A2` |
| Slider 3 | `A3` |
| Slider 4 | `A4` |

```text
  5V  ──┬── [Pot 0] ──┬── GND      Wiper 0 ──> A0
        ├── [Pot 1] ──┤            Wiper 1 ──> A1
        ├── [Pot 2] ──┤            Wiper 2 ──> A2
        ├── [Pot 3] ──┤            Wiper 3 ──> A3
        └── [Pot 4] ──┘            Wiper 4 ──> A4
```

> **Tip:** To use a different number of sliders or add physical buttons, edit `SLIDER_PINS[]` and `NUM_BUTTONS` at the top of [`firmware/rustydeej_nano/rustydeej_nano.ino`](firmware/rustydeej_nano/rustydeej_nano.ino).

---

## 2. Flashing the Firmware

The Arduino sketch is located at [`firmware/rustydeej_nano/rustydeej_nano.ino`](firmware/rustydeej_nano/rustydeej_nano.ino).

### Using Arduino IDE
1. Open `firmware/rustydeej_nano/rustydeej_nano.ino` in the **Arduino IDE**.
2. Adjust `SLIDER_PINS[]` if your wiring differs from `A0`–`A4`.
3. Select your board (e.g., **Arduino Nano**) and processor (**ATmega328P**, or **ATmega328P (Old Bootloader)** for some clones).
4. Select your serial port and click **Upload**.

### Using `arduino-cli`
```bash
# Compile and upload for an Arduino Nano
arduino-cli compile --fqbn arduino:avr:nano firmware/rustydeej_nano
arduino-cli upload -p /dev/ttyUSB0 --fqbn arduino:avr:nano firmware/rustydeej_nano
```
*(If upload fails on an older Nano clone, try `arduino:avr:nano:cpu=atmega328old`.)*

---

## 3. Building & Installing RustyDeej

### Prerequisites
- **[Rust toolchain](https://rustup.rs/)** (Edition 2024 / latest stable)
- **Linux system libraries** (for PulseAudio, serial/udev, and GUI/tray):
  - **Debian / Ubuntu:**
    ```bash
    sudo apt install build-essential pkg-config libpulse-dev libudev-dev libdbus-1-dev
    ```
  - **Arch Linux:**
    ```bash
    sudo pacman -S base-devel pkgconf libpulse systemd-libs dbus
    ```
  - **Fedora:**
    ```bash
    sudo dnf install gcc pkg-config pulseaudio-libs-devel systemd-devel dbus-devel
    ```
- **Windows:** Rust toolchain with the MSVC target (Visual Studio Build Tools).

### Build & Run
```bash
git clone https://github.com/your-username/RustyDeej.git
cd RustyDeej

# Build optimized release binary
cargo build --release

# Run the app
./target/release/rustydeej-app
```

### Linux USB Serial Permissions (`udev` rule)
On Linux, normal users need permission to access `/dev/ttyUSB*` or `/dev/ttyACM*`. Install the included `udev` rule so your user gets automatic access to CH340, FTDI, CP210x, and Arduino boards without needing manual `dialout`/`uucp` group changes:

```bash
sudo cp packaging/linux/99-rustydeej.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```
Unplug and replug your Arduino after applying the rule.

### Linux Desktop Entry (Optional)
To add RustyDeej to your application launcher (assuming `rustydeej-app` is in your `PATH`, e.g. copied to `~/.local/bin/rustydeej-app` or `/usr/local/bin/rustydeej-app`):
```bash
install -Dm755 target/release/rustydeej-app ~/.local/bin/rustydeej-app
install -Dm644 packaging/linux/rustydeej.desktop ~/.local/share/applications/rustydeej.desktop
```

---

## 4. Usage & CLI Options

Launch `rustydeej-app` normally to open the configuration window and system tray icon.

| Flag | Description |
| :--- | :--- |
| `--minimized` | Start minimized in the system tray (used for autostart on boot) |
| `--headless` | Run the mixer engine in the terminal without opening the GUI |
| `--list` / `--list-sessions` | Print all detected audio devices and active playback streams, then exit |

### Configuration File
Settings and channel mappings are saved automatically in TOML format:
- **Linux:** `~/.config/rustydeej/config.toml`
- **Windows:** `%APPDATA%\RustyDeej\config.toml`

---

## 5. Serial Protocol

For custom microcontrollers or firmware, RustyDeej speaks a simple newline-terminated protocol at **115200 baud**:

- **Host → Board:** `RDEEJ?`
- **Board → Host (Handshake):** `RDEEJ:HELLO:v1:S=<num_sliders>:B=<num_buttons>`
- **Board → Host (State):**
  - Sliders only: `RDEEJ:D:<s0>|<s1>|...` *(values `0`–`1023`)*
  - With buttons: `RDEEJ:D:<s0>|<s1>|...;B:<b0>|<b1>` *(values `0` or `1`)*

The firmware sends updates on change (outside a small deadzone) and emits a heartbeat every **500 ms** for disconnect detection.

---

## Project Structure

```text
RustyDeej/
├── Cargo.toml                  # Cargo workspace root
├── firmware/
│   └── rustydeej_nano/         # Arduino sketch (handshake, ADC smoothing, heartbeat)
├── packaging/
│   └── linux/                  # udev rules & .desktop entry
└── crates/
    ├── rustydeej-core/         # Protocol parser, TOML config, mapping engine, volume curves
    ├── rustydeej-hw/           # USB-serial auto-discovery & reconnect state machine
    ├── rustydeej-audio/        # AudioBackend trait + Linux (Pulse/PipeWire) & Windows (WASAPI)
    └── rustydeej-app/          # iced GUI, system tray, and autostart
```

---

## License

This project is licensed under the **MIT License**.
