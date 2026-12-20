// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareReadCmd, HardwareWriteCmd},
  protocol::{ProtocolHandler, generic_protocol_setup},
};
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{self, InputReadingV4, InputTypeReading, InputValue},
};
use buttplug_server_device_config::Endpoint;
use futures::{FutureExt, future::BoxFuture};
use std::sync::Arc;
use uuid::{Uuid, uuid};

const KIIROO_POWERBLOW_PROTOCOL_UUID: Uuid = uuid!("93458b1f-4ed5-4744-9c88-e30ab46c601f");
// The stop path writes two commands (suction off, then solenoid release) in one
// batch. The device task's batch dedupe (HardwareCommand::overlaps) treats
// writes sharing a command_id as replacements for each other and keeps only
// the last, so the release write needs its own identity to survive batching.
const KIIROO_POWERBLOW_RELEASE_UUID: Uuid = uuid!("0f4e0a4c-0fc6-4b3a-96a5-a83e35a44783");

generic_protocol_setup!(KiirooPowerBlow, "kiiroo-powerblow");

#[derive(Default)]
pub struct KiirooPowerBlow {}

impl ProtocolHandler for KiirooPowerBlow {
  // PowerBlow R1 / Xontrol C2.
  //
  // Both motor commands are 2 bytes [intensity, time]: byte 0 is suction
  // intensity (1..=255, linear in percent of the device maximum), byte 1 is a
  // duration in 50 ms units (1..=255, so 0xff = 12.75s). Suction holds after
  // the duration expires until a release command is written to the solenoid
  // channel. Encoding verified against the official app; see
  // https://github.com/buttplugio/docs.buttplug.io/issues/9
  //
  // A constrict level of 0 releases (suction off, then a solenoid pulse, as
  // field-tested in https://github.com/LynxZizzle/Intiface-Central-PowerBlow-Support),
  // which also covers StopDeviceCmd, as the generic command manager resets
  // outputs to the minimum value. Any other level sucks at that level for the
  // longest single command, so no re-pump timer is needed.
  fn handle_output_constrict_cmd(
    &self,
    _feature_index: u32,
    _feature_id: Uuid,
    level: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let level = level.min(255) as u8;
    if level == 0 {
      Ok(vec![
        HardwareWriteCmd::new(
          &[KIIROO_POWERBLOW_PROTOCOL_UUID],
          Endpoint::Tx,
          vec![0x00, 0xff],
          true,
        )
        .into(),
        HardwareWriteCmd::new(
          &[KIIROO_POWERBLOW_RELEASE_UUID],
          Endpoint::TxMode,
          vec![0xff, 0xff],
          true,
        )
        .into(),
      ])
    } else {
      Ok(vec![
        HardwareWriteCmd::new(
          &[KIIROO_POWERBLOW_PROTOCOL_UUID],
          Endpoint::Tx,
          vec![level, 0xff],
          true,
        )
        .into(),
      ])
    }
  }

  // One-off timed suction event, exposed as a Position w/ Duration output:
  // position maps directly to the intensity byte, duration to the time byte
  // (round(ms / 50), clamped 1..=255, as the official app encodes it). This
  // gives clients the one-off pressure-event primitive discussed in #578 that
  // a constant Constrict level cannot express. Approach credited to an
  // anonymous developer whose earlier (unsupported) implementation used the
  // same position-plus-duration mapping.
  fn handle_hw_position_with_duration_cmd(
    &self,
    _feature_index: u32,
    _feature_id: Uuid,
    position: u32,
    duration: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let position = position.min(255) as u8;
    let time = ((duration + 25) / 50).clamp(1, 255) as u8;
    Ok(vec![
      HardwareWriteCmd::new(
        &[KIIROO_POWERBLOW_PROTOCOL_UUID],
        Endpoint::Tx,
        vec![position, time],
        true,
      )
      .into(),
    ])
  }

  // Standard Battery Service 0x180F / 0x2A19, also read by the official app.
  fn handle_battery_level_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
  ) -> BoxFuture<'_, Result<InputReadingV4, ButtplugDeviceError>> {
    debug!("Trying to get battery reading.");
    let msg = HardwareReadCmd::new(feature_id, Endpoint::RxBLEBattery, 20, 0);
    let fut = device.read_value(&msg);
    async move {
      let hw_msg = fut.await?;
      let data = hw_msg.data();
      let battery_reading = message::InputReadingV4::new(
        device_index,
        feature_index,
        InputTypeReading::Battery(InputValue::new(data[0])),
      );
      debug!("Got battery reading: {}", data[0]);
      Ok(battery_reading)
    }
    .boxed()
  }
}