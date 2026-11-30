// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use uuid::{Uuid, uuid};

use crate::device::protocol::ProtocolKeepaliveStrategy;
use crate::device::{
  hardware::{HardwareCommand, HardwareWriteCmd},
  protocol::{ProtocolHandler, generic_protocol_setup},
};
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server_device_config::Endpoint;

generic_protocol_setup!(SexverseV6, "sexverse-v6");

const SEXVERSE_PROTOCOL_UUID: Uuid = uuid!("f38ceb5e-84b4-4475-9119-6e48f163c4ec");
const SEXVERSE_REPEAT_DELAY: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct SexverseV6 {
  speeds: [AtomicU8; 3],
}

impl SexverseV6 {
  fn generate_command(
    &self,
    feature_index: u32,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    if feature_index <= 2 {
      self.speeds[feature_index as usize].store(speed as u8, Ordering::Relaxed);
    } else {
      return Err(ButtplugDeviceError::DeviceFeatureIndexError(
        3,
        feature_index,
      ));
    }

    let feat0 = self.speeds[0].load(Ordering::Relaxed);
    let feat1 = self.speeds[1].load(Ordering::Relaxed);
    let feat2 = self.speeds[2].load(Ordering::Relaxed);
    Ok(vec![
      HardwareWriteCmd::new(
        &[SEXVERSE_PROTOCOL_UUID],
        Endpoint::Tx,
        vec![0xaa, 0x03, 0x03, feat0, feat1, feat2],
        false,
      )
      .into(),
    ])
  }
}

impl ProtocolHandler for SexverseV6 {
  fn keepalive_strategy(&self) -> ProtocolKeepaliveStrategy {
    ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(SEXVERSE_REPEAT_DELAY)
  }

  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.generate_command(feature_index, speed)
  }

  fn handle_output_oscillate_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.generate_command(feature_index, speed)
  }

  fn handle_output_constrict_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.generate_command(feature_index, speed)
  }

  fn handle_output_rotate_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: i32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.generate_command(feature_index, i32::abs(speed) as u32)
  }
}
