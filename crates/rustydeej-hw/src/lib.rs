use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::time::{Duration, Instant};

use rustydeej_core::{
    DeviceHello, DevicePacket, DeviceState,
    protocol::{DEFAULT_BAUD_RATE, PROBE_COMMAND, parse_line},
};
use serialport::{SerialPort, SerialPortInfo, SerialPortType};
use thiserror::Error;
use tracing::{debug, info, warn};

/// Known USB-to-Serial vendor IDs (CH340, FTDI, CP210x, Arduino).
const KNOWN_USB_SERIAL_VIDS: &[u16] = &[
    0x1A86, // QinHeng CH340 / CH341 (TenstarRobot Nano & most Nano clones)
    0x0403, // FTDI FT232R
    0x10C4, // Silicon Labs CP210x
    0x2341, // Official Arduino
    0x2A03, // Arduino.org
];

/// Time window to wait for an AVR Nano (CH340 DTR reset) to boot and answer handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(2800);
const PROBE_INTERVAL: Duration = Duration::from_millis(300);
const READ_TIMEOUT: Duration = Duration::from_millis(200);

/// If no packet (including 500ms heartbeat) arrives within this window, assume disconnected.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_millis(2500);

#[derive(Debug, Error)]
pub enum HwError {
    #[error("serial port error: {0}")]
    Serial(#[from] serialport::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("no RustyDeej device found")]
    NotFound,
    #[error("device timed out (heartbeat lost)")]
    HeartbeatTimeout,
}

#[derive(Debug, Clone)]
pub struct ConnectedDeviceInfo {
    pub port_name: String,
    pub hello: DeviceHello,
}

pub struct SerialDevice {
    pub info: ConnectedDeviceInfo,
    reader: BufReader<Box<dyn SerialPort>>,
    last_packet_at: Instant,
}

impl SerialDevice {
    /// Scan all available serial ports and connect to the first responding RustyDeej device.
    pub fn discover() -> Result<Self, HwError> {
        let mut ports = serialport::available_ports()?;
        // Prioritize known USB-serial chips (CH340, FTDI, CP210x, Arduino) first.
        ports.sort_by_key(|p| port_priority(p));

        for port_info in ports {
            let port_name = &port_info.port_name;
            // Skip non-USB legacy TTYs unless nothing else is present?
            // We only probe USB ports by default to avoid touching system serial consoles.
            if !matches!(port_info.port_type, SerialPortType::UsbPort(_)) {
                debug!(port = %port_name, "Skipping non-USB serial port");
                continue;
            }

            debug!(port = %port_name, "Probing USB serial port for RustyDeej");
            match probe_port(port_name) {
                Ok(device) => {
                    info!(
                        port = %device.info.port_name,
                        sliders = device.info.hello.num_sliders,
                        buttons = device.info.hello.num_buttons,
                        version = device.info.hello.protocol_version,
                        "Connected to RustyDeej device"
                    );
                    return Ok(device);
                }
                Err(err) => {
                    debug!(port = %port_name, error = %err, "Port did not identify as RustyDeej");
                }
            }
        }

        Err(HwError::NotFound)
    }

    /// Block until the next `DeviceState` arrives, or return an error on disconnect/timeout.
    pub fn read_next_state(&mut self) -> Result<DeviceState, HwError> {
        let mut line = String::new();
        loop {
            line.clear();
            match self.reader.read_line(&mut line) {
                Ok(0) => {
                    return Err(HwError::Io(std::io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "serial port closed",
                    )));
                }
                Ok(_) => {
                    match parse_line(&line) {
                        Ok(DevicePacket::State(state)) => {
                            self.last_packet_at = Instant::now();
                            return Ok(state);
                        }
                        Ok(DevicePacket::Hello(hello)) => {
                            self.last_packet_at = Instant::now();
                            debug!(?hello, "Received unexpected HELLO (board may have reset)");
                        }
                        Err(err) => {
                            debug!(raw = %line.trim(), error = %err, "Ignoring unparseable serial line");
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::TimedOut => {
                    if self.last_packet_at.elapsed() > HEARTBEAT_TIMEOUT {
                        warn!(port = %self.info.port_name, "Device heartbeat timed out");
                        return Err(HwError::HeartbeatTimeout);
                    }
                }
                Err(e) => return Err(HwError::Io(e)),
            }
        }
    }
}

fn port_priority(info: &SerialPortInfo) -> u8 {
    match &info.port_type {
        SerialPortType::UsbPort(usb) if KNOWN_USB_SERIAL_VIDS.contains(&usb.vid) => 0,
        SerialPortType::UsbPort(_) => 1,
        _ => 2,
    }
}

fn probe_port(port_name: &str) -> Result<SerialDevice, HwError> {
    let port = serialport::new(port_name, DEFAULT_BAUD_RATE)
        .timeout(READ_TIMEOUT)
        .open()?;

    // Clone handle for writing probes while BufReader owns the read side.
    let mut writer = port.try_clone()?;
    let mut reader = BufReader::new(port);

    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let mut last_probe = Instant::now() - PROBE_INTERVAL;
    let mut line = String::new();

    while Instant::now() < deadline {
        if last_probe.elapsed() >= PROBE_INTERVAL {
            let _ = writer.write_all(PROBE_COMMAND.as_bytes());
            let _ = writer.flush();
            last_probe = Instant::now();
        }

        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if let Ok(DevicePacket::Hello(hello)) = parse_line(&line) {
                    return Ok(SerialDevice {
                        info: ConnectedDeviceInfo {
                            port_name: port_name.to_string(),
                            hello,
                        },
                        reader,
                        last_packet_at: Instant::now(),
                    });
                }
            }
            Err(e) if e.kind() == ErrorKind::TimedOut => continue,
            Err(e) => return Err(HwError::Io(e)),
        }
    }

    Err(HwError::NotFound)
}
