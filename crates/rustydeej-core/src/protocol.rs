use thiserror::Error;

/// Default baud rate for RustyDeej firmware.
pub const DEFAULT_BAUD_RATE: u32 = 115_200;

/// Probe message sent by host to identify a RustyDeej device.
pub const PROBE_COMMAND: &str = "RDEEJ?\n";

/// Maximum raw 10-bit ADC value from an AVR Arduino.
pub const RAW_MAX: u16 = 1023;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceHello {
    pub protocol_version: u8,
    pub num_sliders: usize,
    pub num_buttons: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceState {
    /// Raw slider readings in `0..=1023`.
    pub sliders: Vec<u16>,
    /// Button states (`true` = pressed). Empty if `num_buttons == 0`.
    pub buttons: Vec<bool>,
}

impl DeviceState {
    /// Normalize raw slider values to `0.0..=1.0`.
    pub fn normalized_sliders(&self) -> Vec<f32> {
        self.sliders
            .iter()
            .map(|&v| (v.min(RAW_MAX) as f32) / (RAW_MAX as f32))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePacket {
    Hello(DeviceHello),
    State(DeviceState),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("empty line")]
    Empty,
    #[error("unrecognized packet prefix: {0}")]
    UnknownPrefix(String),
    #[error("malformed hello packet: {0}")]
    MalformedHello(String),
    #[error("malformed data packet: {0}")]
    MalformedData(String),
}

/// Parse a single newline-stripped line from a RustyDeej device.
pub fn parse_line(raw: &str) -> Result<DevicePacket, ProtocolError> {
    let line = raw.trim();
    if line.is_empty() {
        return Err(ProtocolError::Empty);
    }

    if let Some(rest) = line.strip_prefix("RDEEJ:HELLO:") {
        return parse_hello(rest).map(DevicePacket::Hello);
    }

    if let Some(rest) = line.strip_prefix("RDEEJ:D:") {
        return parse_data(rest).map(DevicePacket::State);
    }

    Err(ProtocolError::UnknownPrefix(line.to_string()))
}

fn parse_hello(rest: &str) -> Result<DeviceHello, ProtocolError> {
    // Expected: v1:S=5:B=0
    let mut protocol_version = None;
    let mut num_sliders = None;
    let mut num_buttons = None;

    for part in rest.split(':') {
        if let Some(v) = part.strip_prefix('v') {
            protocol_version = v.parse::<u8>().ok();
        } else if let Some(s) = part.strip_prefix("S=") {
            num_sliders = s.parse::<usize>().ok();
        } else if let Some(b) = part.strip_prefix("B=") {
            num_buttons = b.parse::<usize>().ok();
        }
    }

    match (protocol_version, num_sliders, num_buttons) {
        (Some(protocol_version), Some(num_sliders), Some(num_buttons)) if num_sliders > 0 => {
            Ok(DeviceHello {
                protocol_version,
                num_sliders,
                num_buttons,
            })
        }
        _ => Err(ProtocolError::MalformedHello(rest.to_string())),
    }
}

fn parse_data(rest: &str) -> Result<DeviceState, ProtocolError> {
    // Expected: 0|512|1023|240|800  OR  0|512|1023;B:0|1
    let (sliders_part, buttons_part) = match rest.split_once(";B:") {
        Some((s, b)) => (s, Some(b)),
        None => (rest, None),
    };

    if sliders_part.is_empty() {
        return Err(ProtocolError::MalformedData(rest.to_string()));
    }

    let mut sliders = Vec::new();
    for token in sliders_part.split('|') {
        let val = token
            .parse::<u16>()
            .map_err(|_| ProtocolError::MalformedData(rest.to_string()))?;
        sliders.push(val.min(RAW_MAX));
    }

    let mut buttons = Vec::new();
    if let Some(b_part) = buttons_part
        && !b_part.is_empty()
    {
        for token in b_part.split('|') {
            match token {
                "0" => buttons.push(false),
                "1" => buttons.push(true),
                _ => return Err(ProtocolError::MalformedData(rest.to_string())),
            }
        }
    }

    Ok(DeviceState { sliders, buttons })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hello_packet() {
        let pkt = parse_line("RDEEJ:HELLO:v1:S=5:B=0\r\n").unwrap();
        assert_eq!(
            pkt,
            DevicePacket::Hello(DeviceHello {
                protocol_version: 1,
                num_sliders: 5,
                num_buttons: 0,
            })
        );
    }

    #[test]
    fn parses_data_sliders_only() {
        let pkt = parse_line("RDEEJ:D:0|512|1023|250|750\n").unwrap();
        assert_eq!(
            pkt,
            DevicePacket::State(DeviceState {
                sliders: vec![0, 512, 1023, 250, 750],
                buttons: vec![],
            })
        );
    }

    #[test]
    fn parses_data_with_buttons() {
        let pkt = parse_line("RDEEJ:D:100|900;B:0|1").unwrap();
        assert_eq!(
            pkt,
            DevicePacket::State(DeviceState {
                sliders: vec![100, 900],
                buttons: vec![false, true],
            })
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(
            parse_line("random noise"),
            Err(ProtocolError::UnknownPrefix(_))
        ));
        assert!(matches!(
            parse_line("RDEEJ:HELLO:v1:S=0:B=0"),
            Err(ProtocolError::MalformedHello(_))
        ));
        assert!(matches!(
            parse_line("RDEEJ:D:100|abc"),
            Err(ProtocolError::MalformedData(_))
        ));
    }
}
