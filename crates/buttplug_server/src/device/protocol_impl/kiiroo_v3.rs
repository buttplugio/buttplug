// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use super::fleshlight_launch_helper::calculate_speed;
use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareWriteCmd},
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    generic_protocol_initializer_setup,
  },
};
use async_trait::async_trait;
use buttplug_core::{errors::ButtplugDeviceError, message::OutputType};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  ServerDeviceFeatureOutput,
  UserDeviceIdentifier,
};
use std::sync::{
  Arc,
  atomic::{AtomicU8, Ordering::Relaxed},
};
use uuid::Uuid;

const DEFAULT_MAX_POSITION: u8 = 99;

generic_protocol_initializer_setup!(KiirooV3, "kiiroo-v3");

fn extract_max_position(device_definition: &ServerDeviceDefinition) -> u8 {
  device_definition
    .features()
    .values()
    .find_map(
      |feature| match feature.get_output(OutputType::HwPositionWithDuration)? {
        ServerDeviceFeatureOutput::HwPositionWithDuration(props) => {
          let end = props.value.base.end();
          (end > 0).then(|| end.min(u8::MAX as i32) as u8)
        }
        _ => None,
      },
    )
    .unwrap_or(DEFAULT_MAX_POSITION)
}

#[derive(Default)]
pub struct KiirooV3Initializer {}

#[async_trait]
impl ProtocolInitializer for KiirooV3Initializer {
  async fn initialize(
    &mut self,
    _: Arc<Hardware>,
    device_definition: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    Ok(Arc::new(KiirooV3::new(extract_max_position(
      device_definition,
    ))))
  }
}

pub struct KiirooV3 {
  max_position: u8,
  previous_position: Arc<AtomicU8>,
}

impl KiirooV3 {
  pub fn new(max_position: u8) -> Self {
    Self {
      max_position: max_position.max(1),
      previous_position: Arc::new(AtomicU8::new(0)),
    }
  }
}

impl Default for KiirooV3 {
  fn default() -> Self {
    Self::new(DEFAULT_MAX_POSITION)
  }
}

impl ProtocolHandler for KiirooV3 {
  fn supports_position_pacing(&self) -> bool {
    true
  }

  fn handle_hw_position_with_duration_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    position: u32,
    duration: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let previous_position = self.previous_position.load(Relaxed);
    let position = position.min(self.max_position as u32) as u8;
    let max_position = self.max_position as f64;
    let distance = (previous_position as f64 - position as f64).abs() / max_position;
    let speed = if distance <= 0.0 {
      0
    } else if duration == 0 {
      self.max_position
    } else {
      (calculate_speed(distance, duration) * max_position).clamp(0.0, max_position) as u8
    };
    self.previous_position.store(position, Relaxed);
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        vec![0x03, 0x00, speed, position],
        false,
      )
      .into(),
    ])
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use buttplug_server_device_config::{
    BaseDeviceIdentifier,
    ServerDeviceDefinitionBuilder,
    load_protocol_configs,
  };

  #[test]
  fn position_packets_use_configured_limits() {
    let config = load_protocol_configs(&None, &None, false)
      .unwrap()
      .finish()
      .unwrap();
    for (name, limit) in [
      ("KEON WIFI", 99),
      ("KEON2", 100),
      ("Wild Life Limited Edition", 100),
    ] {
      let id = BaseDeviceIdentifier::new_with_identifier("kiiroo-v3", name);
      let handler = KiirooV3::new(extract_max_position(&config.base_device_definitions()[&id]));
      let commands = handler
        .handle_hw_position_with_duration_cmd(0, Uuid::nil(), 150, 0)
        .unwrap();
      let [HardwareCommand::Write(write)] = commands.as_slice() else {
        panic!("expected one position write")
      };
      assert_eq!(write.endpoint(), Endpoint::Tx);
      assert!(!write.write_with_response());
      assert_eq!(write.data(), &[3, 0, limit, limit], "{name}");
    }
    let empty = ServerDeviceDefinitionBuilder::new("Unknown Kiiroo", &Uuid::new_v4()).finish();
    assert_eq!(extract_max_position(&empty), 99);
  }
}
