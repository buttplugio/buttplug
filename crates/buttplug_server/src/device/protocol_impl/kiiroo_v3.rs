// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::{
  device::{
    hardware::{Hardware, HardwareCommand, HardwareReadCmd},
    protocol::{
      ProtocolHandler,
      ProtocolIdentifier,
      ProtocolInitializer,
      generic_protocol_initializer_setup,
    },
    protocol_impl::kiiroo_v21::KiirooV21,
  },
  message::ButtplugServerDeviceMessage,
};
use async_trait::async_trait;
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputReadingV4, InputTypeReading, InputValue},
};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use futures::{FutureExt, Stream, future::BoxFuture};
use std::{pin::Pin, sync::Arc};
use uuid::Uuid;

generic_protocol_initializer_setup!(KiirooV3, "kiiroo-v3");

#[derive(Default)]
pub struct KiirooV3Initializer {}

#[async_trait]
impl ProtocolInitializer for KiirooV3Initializer {
  async fn initialize(
    &mut self,
    _: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    Ok(Arc::new(KiirooV3::default()))
  }
}

#[derive(Default)]
pub struct KiirooV3 {
  inner: KiirooV21,
}

impl ProtocolHandler for KiirooV3 {
  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self
      .inner
      .handle_output_vibrate_cmd(feature_index, feature_id, speed)
  }

  fn handle_hw_position_with_duration_cmd(
    &self,
    feature_index: u32,
    feature_id: Uuid,
    position: u32,
    duration: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self
      .inner
      .handle_hw_position_with_duration_cmd(feature_index, feature_id, position, duration)
  }

  fn handle_battery_level_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
  ) -> BoxFuture<'_, Result<InputReadingV4, ButtplugDeviceError>> {
    debug!("Trying to get battery reading.");
    // kiiroo-v3 maps Endpoint::Whitelist to the standard BLE Battery Level characteristic (0x2A19).
    let msg = HardwareReadCmd::new(feature_id, Endpoint::Whitelist, 1, 0);
    let fut = device.read_value(&msg);
    async move {
      let hw_msg = fut.await?;
      let data = hw_msg.data();
      if data.is_empty() {
        return Err(ButtplugDeviceError::DeviceCommunicationError(
          "Kiiroo battery data empty!".to_owned(),
        ));
      }
      let battery_level = data[0];
      let battery_reading = InputReadingV4::new(
        device_index,
        feature_index,
        InputTypeReading::Battery(InputValue::new(battery_level)),
      );
      debug!("Got battery reading: {}", battery_level);
      Ok(battery_reading)
    }
    .boxed()
  }

  fn event_stream(&self) -> Pin<Box<dyn Stream<Item = ButtplugServerDeviceMessage> + Send>> {
    self.inner.event_stream()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::hardware::{
    HardwareCommand,
    HardwareEvent,
    HardwareInternal,
    HardwareReadCmd,
    HardwareReading,
    HardwareSubscribeCmd,
    HardwareUnsubscribeCmd,
    HardwareWriteCmd,
  };
  use buttplug_core::message::{InputTypeReading, InputValue};
  use buttplug_server_device_config::{Endpoint, ServerDeviceDefinitionBuilder};
  use futures::{FutureExt, future, future::BoxFuture};
  use tokio::sync::broadcast;
  use uuid::Uuid;

  struct BatteryHardware(Vec<u8>);

  impl HardwareInternal for BatteryHardware {
    fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      broadcast::channel(1).0.subscribe()
    }

    fn read_value(
      &self,
      _msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
      future::ready(Ok(HardwareReading::new(Endpoint::Whitelist, &self.0))).boxed()
    }

    fn write_value(
      &self,
      _msg: &HardwareWriteCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn subscribe(
      &self,
      _msg: &HardwareSubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn unsubscribe(
      &self,
      _msg: &HardwareUnsubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }
  }

  fn mock_hardware(data: Vec<u8>) -> Arc<Hardware> {
    Arc::new(Hardware::new(
      "KEON2",
      "keon2-test",
      &[Endpoint::Tx, Endpoint::Whitelist],
      &None,
      false,
      Box::new(BatteryHardware(data)),
    ))
  }

  #[tokio::test]
  async fn kiiroo_v3_fast_stroke_clamps_speed_byte() {
    let hw = mock_hardware(vec![75]);
    let def = ServerDeviceDefinitionBuilder::new("Kiiroo Keon 2", &Uuid::new_v4()).finish();
    let handler = KiirooV3Initializer::default()
      .initialize(hw, &def)
      .await
      .expect("init should succeed");
    let cmds = handler
      .handle_hw_position_with_duration_cmd(0, Uuid::new_v4(), 100, 200)
      .expect("command should build");
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
      HardwareCommand::Write(write) => {
        let data = write.data();
        assert_eq!(data[0], 0x03);
        assert_eq!(data[1], 0x00);
        assert!(
          data[2] <= 99,
          "expected clamped speed byte <= 99, got {}",
          data[2]
        );
        assert_eq!(data[3], 100);
      }
      _ => panic!("expected write command"),
    }
  }

  #[tokio::test]
  async fn kiiroo_v3_battery_read_accepts_single_byte_ble_battery_level() {
    let hw = mock_hardware(vec![77]);
    let def = ServerDeviceDefinitionBuilder::new("Kiiroo Keon 2", &Uuid::new_v4()).finish();
    let handler = KiirooV3Initializer::default()
      .initialize(hw.clone(), &def)
      .await
      .expect("init should succeed");
    let reading = handler
      .handle_battery_level_cmd(0, hw, 1, Uuid::new_v4())
      .await
      .expect("1-byte BLE battery read should succeed");
    assert_eq!(
      reading.reading(),
      InputTypeReading::Battery(InputValue::new(77))
    );
  }

  #[tokio::test]
  async fn kiiroo_v3_battery_read_rejects_empty_payload() {
    let hw = mock_hardware(vec![]);
    let def = ServerDeviceDefinitionBuilder::new("Kiiroo Keon 2", &Uuid::new_v4()).finish();
    let handler = KiirooV3Initializer::default()
      .initialize(hw.clone(), &def)
      .await
      .expect("init should succeed");
    assert!(
      handler
        .handle_battery_level_cmd(0, hw, 1, Uuid::new_v4())
        .await
        .is_err()
    );
  }
}
