// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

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
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use std::sync::Arc;
use uuid::{Uuid, uuid};

const KIIROO_POWERBLOW_PROTOCOL_UUID: Uuid = uuid!("93458b1f-4ed5-4744-9c88-e30ab46c601f");
// The stop path writes two commands (suction off, then solenoid release) in one
// batch. The device task's batch dedupe (HardwareCommand::overlaps) treats
// writes sharing a command_id as replacements for each other and keeps only
// the last, so the release write needs its own identity to survive batching.
const KIIROO_POWERBLOW_RELEASE_UUID: Uuid = uuid!("0f4e0a4c-0fc6-4b3a-96a5-a83e35a44783");

generic_protocol_initializer_setup!(KiirooPowerBlow, "kiiroo-powerblow");

#[derive(Default)]
pub struct KiirooPowerBlowInitializer {}

#[async_trait]
impl ProtocolInitializer for KiirooPowerBlowInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    // The LED stays blue until this init is written. It turns on the LED
    // channel enables, which live in RAM only, so it has to go out on every
    // connect or no color command will do anything.
    hardware
      .write_value(&HardwareWriteCmd::new(
        &[KIIROO_POWERBLOW_PROTOCOL_UUID],
        Endpoint::TxVendorControl,
        vec![0x00u8, 0x32u8, 0x00u8, 0x00u8, 0x00u8],
        true,
      ))
      .await?;
    Ok(Arc::new(KiirooPowerBlow::default()))
  }
}

#[derive(Default)]
pub struct KiirooPowerBlow {}

impl ProtocolHandler for KiirooPowerBlow {
  // PowerBlow R1 (the official app also matches the name "Xontrol C2").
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
  // outputs to the minimum value. Any other level runs the pump at that level
  // for the longest single command (0xff). Suction is documented to hold after
  // that, so no re-pump timer is sent.
  //
  // Checked on a PowerBlow R1 (firmware 30.0): the services and
  // characteristics, that both list write with response only, and that
  // suction stays after the pump stops. It also stays after a lost connection,
  // where its up, down and power buttons do not release it.
  //
  // Reads of the official firmware (30.0, an ESP32-C3 running NimBLE) line up
  // with the above: byte 0 of both commands is a PWM duty (pump for suction,
  // solenoid for release) and byte 1 only arms the run timer. A write while
  // the pump is already running changes the duty and restarts the timer, it
  // does not stop the motor, so overlapping writes ramp cleanly.
  //
  // Not yet verified on hardware:
  // - the official app re-writes suction on a 2 s cycle while controlling;
  //   how long suction holds at a useful level after a single write is
  //   untested.
  // - the release write's time byte (0xff) may keep the valve open for up to
  //   12.75 s, so suction requested soon after a release may not build.
  // - the app caps intensity at 80% of the device maximum by default; this
  //   handler exposes the full range.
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
}
