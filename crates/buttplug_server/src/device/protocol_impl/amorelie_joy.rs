// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputReadingV4, InputTypeReading, InputValue},
};
use buttplug_server_device_config::Endpoint;
use buttplug_server_device_config::{ServerDeviceDefinition, UserDeviceIdentifier};

use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareEvent, HardwareSubscribeCmd, HardwareWriteCmd},
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    generic_protocol_initializer_setup,
  },
};
use async_trait::async_trait;
use buttplug_server_device_config::ProtocolCommunicationSpecifier;
use futures::{FutureExt, future::BoxFuture};
use std::sync::{
  Arc,
  atomic::{AtomicU8, Ordering},
};
use uuid::{Uuid, uuid};

const AMORELIE_JOY_PROTOCOL_UUID: Uuid = uuid!("0968017b-96f8-44ae-b113-39080dd7ed5f");

const BATTERY_UNKNOWN: u8 = u8::MAX;

generic_protocol_initializer_setup!(AmorelieJoy, "amorelie-joy");

#[derive(Default)]
pub struct AmorelieJoyInitializer {}

#[async_trait]
impl ProtocolInitializer for AmorelieJoyInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let battery = Arc::new(AtomicU8::new(BATTERY_UNKNOWN));
    let latest = battery.clone();
    let mut events = hardware.event_stream();
    hardware
      .subscribe(&HardwareSubscribeCmd::new(
        AMORELIE_JOY_PROTOCOL_UUID,
        Endpoint::Rx,
      ))
      .await?;
    buttplug_core::spawn!("AmorelieJoyBattery", async move {
      while let Ok(event) = events.recv().await {
        match event {
          HardwareEvent::Notification(_, _, data) => {
            debug!("Amorelie Joy notification: {data:02X?}");
            if let [0x03, level] = data[..] {
              latest.store(level, Ordering::Relaxed);
            }
          }
          HardwareEvent::Disconnected(_) => break,
        }
      }
    });

    hardware
      .write_value(&HardwareWriteCmd::new(
        &[AMORELIE_JOY_PROTOCOL_UUID],
        Endpoint::Tx,
        vec![0x03],
        false,
      ))
      .await?;
    Ok(Arc::new(AmorelieJoy { battery }))
  }
}

pub struct AmorelieJoy {
  battery: Arc<AtomicU8>,
}

impl ProtocolHandler for AmorelieJoy {
  fn handle_output_vibrate_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        [
          0x01,        // static header
          0x01,        // pattern (1 = steady),
          speed as u8, // speed 0-100
        ]
        .to_vec(),
        false,
      )
      .into(),
    ])
  }

  fn handle_battery_level_cmd(
    &self,
    device_index: u32,
    _device: Arc<Hardware>,
    feature_index: u32,
    _feature_id: Uuid,
  ) -> BoxFuture<'_, Result<InputReadingV4, ButtplugDeviceError>> {
    let level = self.battery.load(Ordering::Relaxed);
    async move {
      if level == BATTERY_UNKNOWN {
        return Err(ButtplugDeviceError::DeviceCommunicationError(
          "No battery level received yet".to_owned(),
        ));
      }
      Ok(InputReadingV4::new(
        device_index,
        feature_index,
        InputTypeReading::Battery(InputValue::new(level)),
      ))
    }
    .boxed()
  }
}
