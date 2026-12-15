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
