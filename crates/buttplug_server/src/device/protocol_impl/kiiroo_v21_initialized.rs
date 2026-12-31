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
    ProtocolKeepaliveStrategy,
    generic_protocol_initializer_setup,
  },
};
use async_trait::async_trait;
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server_device_config::Endpoint;
use buttplug_server_device_config::{
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use std::sync::{
  Arc,
  atomic::{AtomicU8, Ordering},
};
use std::time::Duration;
use uuid::{Uuid, uuid};

const KIIROO_V21_INITIALIZED_PROTOCOL_UUID: Uuid = uuid!("22329023-5464-41b6-a0de-673d7e993055");
const KIIROO_V21_INITIALIZED_KEEPALIVE_INTERVAL: Duration = Duration::from_millis(2000);

generic_protocol_initializer_setup!(KiirooV21Initialized, "kiiroo-v21-initialized");

#[derive(Default)]
pub struct KiirooV21InitializedInitializer {}

#[async_trait]
impl ProtocolInitializer for KiirooV21InitializedInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    debug!("calling Onyx+ init");
    hardware
      .write_value(&HardwareWriteCmd::new(
        &[KIIROO_V21_INITIALIZED_PROTOCOL_UUID],
        Endpoint::Tx,
        vec![0x03u8, 0x00u8, 0x64u8, 0x19u8],
        true,
      ))
      .await?;
    hardware
      .write_value(&HardwareWriteCmd::new(
        &[KIIROO_V21_INITIALIZED_PROTOCOL_UUID],
        Endpoint::Tx,
        vec![0x03u8, 0x00u8, 0x64u8, 0x00u8],
        true,
      ))
      .await?;
    Ok(Arc::new(KiirooV21Initialized::default()))
  }
}

#[derive(Default)]
pub struct KiirooV21Initialized {
  previous_position: Arc<AtomicU8>,
}

impl ProtocolHandler for KiirooV21Initialized {
  fn keepalive_strategy(&self) -> ProtocolKeepaliveStrategy {
    ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(
      KIIROO_V21_INITIALIZED_KEEPALIVE_INTERVAL,
    )
  }

  fn handle_output_vibrate_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    Ok(vec![
      HardwareWriteCmd::new(&[feature_id], Endpoint::Tx, vec![0x01, speed as u8], false).into(),
    ])
  }

  fn handle_hw_position_with_duration_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    position: u32,
    duration: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    // In the protocol, we know max speed is 99, so convert here. We have to
    // use AtomicU8 because there's no AtomicF64 yet.
    let previous_position = self.previous_position.load(Ordering::Relaxed);
    let position = position.min(99) as u8;
    let distance = (previous_position as f64 - (position as f64)).abs() / 99f64;
    let calculated_speed = ((calculate_speed(distance, duration) * 99f64) as u8).min(99);

    self.previous_position.store(position, Ordering::Relaxed);
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        [0x03, 0x00, calculated_speed, position].to_vec(),
        false,
      )
      .into(),
    ])
  }
}

#[cfg(test)]
mod tests {
  use super::KiirooV21Initialized;
  use crate::device::{hardware::HardwareCommand, protocol::ProtocolHandler};
  use uuid::Uuid;

  fn position_packet(protocol: &KiirooV21Initialized, position: u32, duration: u32) -> Vec<u8> {
    let cmds = protocol
      .handle_hw_position_with_duration_cmd(0, Uuid::nil(), position, duration)
      .expect("command should be valid");
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
      HardwareCommand::Write(write_cmd) => write_cmd.data().clone(),
      _ => panic!("Expected a write command"),
    }
  }

  #[test]
  fn clamps_speed_and_position_to_99() {
    let protocol = KiirooV21Initialized::default();
    assert_eq!(position_packet(&protocol, 0, 500), vec![0x03, 0x00, 0, 0]);
    assert_eq!(position_packet(&protocol, 99, 0), vec![0x03, 0x00, 99, 99]);
    assert_eq!(position_packet(&protocol, 0, 200), vec![0x03, 0x00, 99, 0]);
    let clamped = position_packet(&protocol, 300, 500);
    assert_eq!(clamped[0..2], [0x03, 0x00]);
    assert!(clamped[2] > 0 && clamped[2] <= 99);
    assert_eq!(clamped[3], 99);
  }
}
