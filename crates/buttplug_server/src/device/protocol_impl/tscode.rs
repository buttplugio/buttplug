// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use std::sync::{
  Arc,
  atomic::{AtomicU32, Ordering},
};

use async_trait::async_trait;
use tokio::sync::broadcast::error::RecvError;
use uuid::{Uuid, uuid};

use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareEvent, HardwareSubscribeCmd, HardwareWriteCmd},
  protocol::{ProtocolHandler, ProtocolIdentifier, ProtocolInitializer},
};
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};

const TSCODE_PROTOCOL_UUID: Uuid = uuid!("9e509237-9609-4bd8-aec1-1fabe37efd39");
const NONCE_MODULUS: u32 = 1000;
const MAX_SERIAL_REPLY_LENGTH: usize = 4096;

// TS-Code command configuration.
const SPEED_COMMAND: &str = "T00 BV";
const SOFT_STOP_COMMAND: &str = "S01";
const HARD_STOP_COMMAND: &str = "S00";
// Change this to HARD_STOP_COMMAND if an immediate stop is preferred.
const STOP_COMMAND: &str = SOFT_STOP_COMMAND;
const AIR_OUT_OPEN_COMMAND: &str = "S10";
const AIR_IN_OPEN_COMMAND: &str = "S11";
const AIR_CLOSE_COMMAND: &str = "S12";

// Register the protocol with the device configuration.
pub mod setup {
  use crate::device::protocol::{ProtocolIdentifier, ProtocolIdentifierFactory};

  #[derive(Default)]
  pub struct TSCodeIdentifierFactory {}

  impl ProtocolIdentifierFactory for TSCodeIdentifierFactory {
    fn identifier(&self) -> &str {
      "tscode"
    }

    fn create(&self) -> Box<dyn ProtocolIdentifier> {
      Box::new(super::TSCodeIdentifier::default())
    }
  }
}

#[derive(Clone, Copy)]
enum Transport {
  Ble,
  Serial,
}

#[derive(Default)]
pub struct TSCodeIdentifier {}

// Keep the transport so commands and replies can use the appropriate format.
#[async_trait]
impl ProtocolIdentifier for TSCodeIdentifier {
  async fn identify(
    &mut self,
    hardware: Arc<Hardware>,
    specifier: ProtocolCommunicationSpecifier,
  ) -> Result<(UserDeviceIdentifier, Box<dyn ProtocolInitializer>), ButtplugDeviceError> {
    let transport = match specifier {
      ProtocolCommunicationSpecifier::BluetoothLE(_) => Transport::Ble,
      ProtocolCommunicationSpecifier::Serial(_) => Transport::Serial,
      _ => {
        return Err(ButtplugDeviceError::ProtocolSpecificError(
          "TS-Code".to_owned(),
          "Unsupported transport".to_owned(),
        ));
      }
    };
    Ok((
      UserDeviceIdentifier::new(
        hardware.address(),
        "tscode",
        &Some(hardware.name().to_owned()),
      ),
      Box::new(TSCodeInitializer { transport }),
    ))
  }
}

pub struct TSCodeInitializer {
  transport: Transport,
}

// Reply handling: serial output can contain terminal formatting, unlike BLE replies.
fn strip_ansi(line: &str) -> String {
  let mut output = String::with_capacity(line.len());
  let mut chars = line.chars();
  while let Some(c) = chars.next() {
    if c == '\x1b' {
      if chars.next() == Some('[') {
        for c in chars.by_ref() {
          if c.is_ascii_alphabetic() {
            break;
          }
        }
      }
    } else {
      output.push(c);
    }
  }
  output
}

fn log_reply(reply: &str, transport: Transport) {
  let cleaned;
  let reply = match transport {
    Transport::Ble => reply,
    Transport::Serial => {
      cleaned = strip_ansi(reply);
      &cleaned
    }
  }
  .trim_matches(|c: char| c == '\0' || c.is_whitespace());
  // BLE reports a nonce and status; serial also emits informational text, so
  // only uppercase status-like serial replies are treated as command failures.
  match transport {
    Transport::Ble => {
      if let Some((nonce, status)) = reply.split_once(';')
        && nonce.starts_with('Q')
        && status != "OK"
      {
        warn!("TS-Code command failed: {reply}");
      } else {
        debug!("TS-Code reply: {reply}");
      }
    }
    Transport::Serial => {
      if reply != "OK"
        && reply.starts_with(|c: char| c.is_ascii_uppercase())
        && reply
          .chars()
          .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
      {
        warn!("TS-Code command failed: {reply}");
      } else {
        debug!("TS-Code reply: {reply}");
      }
    }
  }
}

// Mercury Readings telemetry decoding, ready for a future sensor subscription.
const TELEMETRY_MIN_LEN: usize = 14;
const PRESSURE_CURRENT: usize = 0;
const PRESSURE_SEEK_TARGET: usize = 1;
const PRESSURE_STROKE_MEAN: usize = 2;
const PRESSURE_STROKE_LENGTH: usize = 3;
const PRESSURE_FEATURE_COUNT: usize = 4;

// Map the device's 0-65535 pressure scale linearly to -90 through +20 PSI.
// To use another unit, change the conversion and update its callers, labels,
// and any future client-facing ranges and integer representation accordingly.
fn pressure_psi(raw: u16) -> f64 {
  (raw as f64 / 65535.0) * 110.0 - 90.0
}

// Pressure fields remain in the device's raw scale until converted.
struct Telemetry {
  // Bits indicate fault, stop requested, running, moving up, moving down, and seeking pressure.
  status: u8,
  // Current motor speed on the device's 0-255 scale.
  speed_raw: u8,
  // Target pressure for pressure-seeking mode.
  seek_target: u16,
  // Average pressure during the current stroke.
  stroke_mean: u16,
  // Pressure swing across the current stroke.
  stroke_length: u16,
  // Device time to which the sample offsets are relative.
  time_base_ms: u32,
  // Millisecond offsets and raw pressure readings; the latest is the current pressure.
  samples: Vec<(u16, u16)>,
}

impl Telemetry {
  fn parse(data: &[u8]) -> Option<Self> {
    if data.len() < TELEMETRY_MIN_LEN {
      debug!(
        "TS-Code telemetry: short frame ({} bytes): {:02x?}",
        data.len(),
        data
      );
      return None;
    }

    let sample_count = data[13] as usize;
    let sample_data = &data[TELEMETRY_MIN_LEN..];
    if sample_data.len() / 4 < sample_count {
      warn!("TS-Code telemetry: frame is missing pressure samples");
      return None;
    }

    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let samples = sample_data
      .chunks_exact(4)
      .take(sample_count)
      .map(|sample| {
        (
          u16::from_le_bytes([sample[0], sample[1]]),
          u16::from_le_bytes([sample[2], sample[3]]),
        )
      })
      .collect();
    Some(Self {
      status: data[0],
      speed_raw: data[2],
      seek_target: u16_at(3),
      stroke_mean: u16_at(5),
      stroke_length: u16_at(7),
      time_base_ms: u32::from_le_bytes([data[9], data[10], data[11], data[12]]),
      samples,
    })
  }

  // Return pressures in PSI; a frame without samples has no current value.
  fn pressures(&self) -> [Option<f64>; PRESSURE_FEATURE_COUNT] {
    let mut values = [None; PRESSURE_FEATURE_COUNT];
    values[PRESSURE_CURRENT] = self.samples.last().map(|(_, raw)| pressure_psi(*raw));
    values[PRESSURE_SEEK_TARGET] = Some(pressure_psi(self.seek_target));
    values[PRESSURE_STROKE_MEAN] = Some(pressure_psi(self.stroke_mean));
    values[PRESSURE_STROKE_LENGTH] = Some(pressure_psi(self.stroke_length));
    values
  }

  fn log(&self) {
    let status = self.status;
    let readings: Vec<String> = self
      .samples
      .iter()
      .map(|(delta_ms, raw)| format!("+{delta_ms}ms {:.2}", pressure_psi(*raw)))
      .collect();
    debug!(
      "TS-Code telemetry: status={status:#04x} (fault={} stop_req={} running={} up={} down={} seek={}) speed_raw={} seek_target={:.2}psi stroke_mean={:.2}psi stroke_length={:.2}psi time_base={}ms readings[{}]=[{}]",
      status & 0x01 != 0,
      status & 0x02 != 0,
      status & 0x04 != 0,
      status & 0x08 != 0,
      status & 0x10 != 0,
      status & 0x20 != 0,
      self.speed_raw,
      pressure_psi(self.seek_target),
      pressure_psi(self.stroke_mean),
      pressure_psi(self.stroke_length),
      self.time_base_ms,
      readings.len(),
      readings.join(", "),
    );
  }
}

// Subscribe to command replies and keep the listener alive until disconnection.
#[async_trait]
impl ProtocolInitializer for TSCodeInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let mut events = hardware.event_stream();
    let transport = self.transport;
    hardware
      .subscribe(&HardwareSubscribeCmd::new(
        TSCODE_PROTOCOL_UUID,
        Endpoint::Rx,
      ))
      .await?;

    buttplug_core::spawn!("TS-Code replies", async move {
      let mut serial_buffer = Vec::new();
      loop {
        match events.recv().await {
          Ok(HardwareEvent::Notification(_, endpoint, data)) => match (transport, endpoint) {
            (Transport::Ble, Endpoint::Rx) => {
              log_reply(&String::from_utf8_lossy(&data), transport);
            }
            // Serial notifications use Tx and may contain partial or multiple lines.
            (Transport::Serial, Endpoint::Tx) => {
              serial_buffer.extend_from_slice(&data);
              while let Some(end) = serial_buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = serial_buffer.drain(..=end).collect();
                log_reply(&String::from_utf8_lossy(&line), transport);
              }
              // Bound an incomplete line so a missing newline cannot grow the buffer indefinitely.
              if serial_buffer.len() > MAX_SERIAL_REPLY_LENGTH {
                warn!("TS-Code serial reply exceeded {MAX_SERIAL_REPLY_LENGTH} bytes");
                serial_buffer.clear();
              }
            }
            _ => {}
          },
          Ok(HardwareEvent::Disconnected(_)) | Err(RecvError::Closed) => break,
          Err(RecvError::Lagged(count)) => {
            // A dropped fragment means the buffered serial line is no longer reliable.
            serial_buffer.clear();
            warn!("TS-Code reply listener dropped {count} messages");
          }
        }
      }
    });

    Ok(Arc::new(TSCode {
      transport,
      next_nonce: AtomicU32::new(0),
    }))
  }
}

pub struct TSCode {
  transport: Transport,
  next_nonce: AtomicU32,
}

// Command construction: BLE adds a cycling nonce; serial uses plain lines.
impl TSCode {
  fn write(&self, feature_id: Uuid, command: &str) -> HardwareCommand {
    let line = match self.transport {
      Transport::Ble => {
        let nonce = self.next_nonce.fetch_add(1, Ordering::Relaxed) % NONCE_MODULUS;
        format!("{command} Q{nonce}\n")
      }
      Transport::Serial => format!("{command}\n"),
    };
    HardwareWriteCmd::new(&[feature_id], Endpoint::Tx, line.into_bytes(), true).into()
  }

  fn speed_command(&self, feature_id: Uuid, speed: u32) -> HardwareCommand {
    self.write(feature_id, &format!("{SPEED_COMMAND}{speed}"))
  }

  fn stop_command(&self, feature_id: Uuid) -> HardwareCommand {
    self.write(feature_id, STOP_COMMAND)
  }

  // Air commands are defined for future use but are not exposed by the handler.
  fn air_in_command(&self, feature_id: Uuid) -> HardwareCommand {
    self.write(feature_id, AIR_IN_OPEN_COMMAND)
  }

  fn air_out_command(&self, feature_id: Uuid) -> HardwareCommand {
    self.write(feature_id, AIR_OUT_OPEN_COMMAND)
  }

  fn air_close_command(&self, feature_id: Uuid) -> HardwareCommand {
    self.write(feature_id, AIR_CLOSE_COMMAND)
  }
}

// Translate oscillation output into a speed command or the configured stop command.
impl ProtocolHandler for TSCode {
  fn handle_output_oscillate_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    Ok(vec![if speed == 0 {
      self.stop_command(feature_id)
    } else {
      self.speed_command(feature_id, speed)
    }])
  }
}
