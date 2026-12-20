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
use std::sync::atomic::{AtomicU8, Ordering};
use std::{default::Default, sync::Arc};
use uuid::{Uuid, uuid};
const KIIROO_POWERSHUOT_PROTOCOL_UUID: Uuid = uuid!("06f49eb9-0dca-42a8-92f0-58634cc017d0");

generic_protocol_setup!(KiirooPowerShot, "kiiroo-powershot");

#[derive(Default)]
pub struct KiirooPowerShot {
  last_cmds: [AtomicU8; 2],
}

// The motors do not start below roughly 40% (observed by KiirooLabs'
// Tri_Player, which maps the same way), so 1-100 maps onto wire values
// 40-100 and 0 stays off. Not yet confirmed on hardware here.
fn wire_level(speed: u32) -> u8 {
  match speed {
    0 => 0,
    s => (40 + ((s.min(100) - 1) * 60 + 49) / 99) as u8,
  }
}

impl KiirooPowerShot {
  fn form_hardware_command(
    &self,
    index: u32,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.last_cmds[index as usize].store(wire_level(speed), Ordering::Relaxed);
    Ok(vec![
      HardwareWriteCmd::new(
        &[KIIROO_POWERSHUOT_PROTOCOL_UUID],
        Endpoint::Tx,
        vec![
          0x01,
          0x00,
          0x00,
          self.last_cmds[0].load(Ordering::Relaxed),
          self.last_cmds[1].load(Ordering::Relaxed),
          0x00,
        ],
        true,
      )
      .into(),
    ])
  }
}

impl ProtocolHandler for KiirooPowerShot {
  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.form_hardware_command(feature_index, speed)
  }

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
