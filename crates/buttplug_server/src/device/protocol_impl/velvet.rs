// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

//! Velvet Rituals toys (BLE names `VR-<Model>`). Same firmware family as Cupido (`B0 03 … AA`),
//! with Velvet's own service and these frames (verified on hardware by Velvet, Oct 2026):
//!
//! - Motors: `B0 03 00 00 <motor2> <motor1> AA`. Motor 1 is Eclipse's outer motor, motor 2 the
//!   insertable. Single-motor toys get motor 1 only (motor 2 = 0), as Cupido does: with the level
//!   in both bytes (what the Velvet apps send) Aurora's suction ignored strength changes
//!   (hardware test 18 Oct), while motor-1-only drives Pixie, Aurora and Ember correctly.
//! - Heat (Ember): `B0 04 <on> 00 <level 0–2> 00`, no `AA` trailer.
//! - Battery: write `B0 00`, the reply on rx is `B0 00 …` with the percentage at byte 5.
//! - All writes share the device gap. Heat and motor switches also need settling time.

use async_trait::async_trait;
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use std::{
  sync::{Arc, Mutex},
  time::Duration,
};
use uuid::{Uuid, uuid};

use buttplug_core::errors::ButtplugDeviceError;
use buttplug_core::message::{InputReadingV4, InputTypeReading, InputValue, OutputType};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};

use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareEvent, HardwareSubscribeCmd, HardwareWriteCmd},
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    generic_protocol_initializer_setup,
  },
};

/// Command id for motor frames. One frame carries both of Eclipse's motors, so they share it.
const MOTOR_COMMAND_ID: Uuid = uuid!("6c2f1c6e-3d53-4b2e-9c5a-5d0a6f2a7e11");
generic_protocol_initializer_setup!(Velvet, "velvet");

#[derive(Default)]
pub struct VelvetInitializer {}

#[async_trait]
impl ProtocolInitializer for VelvetInitializer {
  async fn initialize(
    &mut self,
    _hardware: Arc<Hardware>,
    def: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let dual = def
      .features()
      .values()
      .filter(|f| f.contains_output(OutputType::Vibrate))
      .count()
      >= 2;
    Ok(Arc::new(Velvet {
      dual,
      motors: Mutex::new([0; 2]),
    }))
  }
}

pub struct Velvet {
  dual: bool,
  motors: Mutex<[u8; 2]>,
}

fn motor_frame([outer, inner]: [u8; 2]) -> HardwareWriteCmd {
  HardwareWriteCmd::new(
    &[MOTOR_COMMAND_ID],
    Endpoint::Tx,
    vec![0xb0, 3, 0, 0, inner, outer, 0xaa],
    false,
  )
}

const SWITCH_DELAY: Duration = Duration::from_millis(300);

impl ProtocolHandler for Velvet {
  fn uses_paced_frames(&self) -> bool {
    true
  }

  fn write_before_change(
    &self,
    last: &HardwareWriteCmd,
    next: &HardwareWriteCmd,
  ) -> Option<HardwareWriteCmd> {
    if !self.dual {
      return None;
    }
    let active = |cmd: &HardwareWriteCmd| (cmd.data()[4] != 0, cmd.data()[5] != 0);
    let before = active(last);
    let after = active(next);
    if before != (false, false) && after != (false, false) && before != after {
      Some(motor_frame([0, 0]).with_post_delay(SWITCH_DELAY))
    } else {
      None
    }
  }

  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    _: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let mut motors = self.motors.lock().unwrap();
    motors[feature_index as usize] = speed.min(255) as u8;
    let mut frame = motor_frame(*motors);
    if self.dual && *motors == [0, 0] {
      // A restart on another motor can arrive immediately after an explicit stop.
      frame = frame.with_post_delay(SWITCH_DELAY);
    }
    Ok(vec![frame.into()])
  }

  fn handle_output_temperature_cmd(
    &self,
    _: u32,
    feature_id: Uuid,
    level: i32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let level = level.clamp(0, 2) as u8;
    let frame = HardwareWriteCmd::new(
      &[feature_id],
      Endpoint::Tx,
      vec![0xb0, 4, u8::from(level != 0), 0, level, 0],
      false,
    )
    .with_post_delay(Duration::from_millis(250));
    Ok(vec![frame.into()])
  }

  fn handle_battery_level_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
  ) -> BoxFuture<'_, Result<InputReadingV4, ButtplugDeviceError>> {
    let mut events = device.event_stream();
    async move {
      device
        .subscribe(&HardwareSubscribeCmd::new(feature_id, Endpoint::Rx))
        .await?;
      device
        .write_value(&HardwareWriteCmd::new(
          &[feature_id],
          Endpoint::Tx,
          vec![0xb0, 0x00],
          false,
        ))
        .await?;
      // The toy also pushes its battery unprompted (~every 15 s); either reply will do.
      while let Ok(event) = events.recv().await {
        match event {
          HardwareEvent::Notification(_, endpoint, data) => {
            if endpoint != Endpoint::Rx || data.len() < 6 || data[0] != 0xb0 || data[1] != 0x00 {
              continue;
            }
            let pct = data[5].min(100);
            return Ok(InputReadingV4::new(
              device_index,
              feature_index,
              InputTypeReading::Battery(InputValue::new(pct)),
            ));
          }
          HardwareEvent::Disconnected(_) => break,
        }
      }
      Err(ButtplugDeviceError::ProtocolSpecificError(
        "Velvet".to_owned(),
        "Velvet toy disconnected while reading the battery.".to_owned(),
      ))
    }
    .boxed()
  }
}
