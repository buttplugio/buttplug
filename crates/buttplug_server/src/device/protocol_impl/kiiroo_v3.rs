// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use super::fleshlight_launch_helper::calculate_speed;
use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareReadCmd, HardwareWriteCmd},
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    generic_protocol_initializer_setup,
  },
};
use async_trait::async_trait;
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputReadingV4, InputTypeReading, InputValue, OutputType},
};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  ServerDeviceFeatureOutput,
  UserDeviceIdentifier,
};
use futures::{
  FutureExt,
  future::{self, BoxFuture},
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

  fn handle_battery_level_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
  ) -> BoxFuture<'_, Result<InputReadingV4, ButtplugDeviceError>> {
    if !device.endpoints().contains(&Endpoint::RxBLEBattery) {
      return future::ready(Err(ButtplugDeviceError::UnhandledCommand(
        "Command not implemented for this protocol: SensorReadCmd".to_string(),
      )))
      .boxed();
    }
    debug!("Trying to get battery reading.");
    let msg = HardwareReadCmd::new(feature_id, Endpoint::RxBLEBattery, 1, 0);
    let fut = device.read_value(&msg);
    async move {
      let hw_msg = fut.await?;
      let Some(&battery_level) = hw_msg.data().first() else {
        return Err(ButtplugDeviceError::DeviceCommunicationError(
          "Kiiroo battery data is empty!".to_owned(),
        ));
      };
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
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::hardware::{
    HardwareEvent,
    HardwareInternal,
    HardwareReading,
    HardwareSubscribeCmd,
    HardwareUnsubscribeCmd,
  };
  use buttplug_core::message::ButtplugDeviceMessage;
  use buttplug_server_device_config::{
    BluetoothLESpecifier,
    ServerDeviceDefinitionBuilder,
    load_protocol_configs,
  };
  use std::collections::HashMap;
  use tokio::sync::broadcast;

  struct StubBatteryHardware {
    battery_bytes: Vec<u8>,
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl StubBatteryHardware {
    fn new(battery_bytes: Vec<u8>) -> Self {
      let (event_sender, _) = broadcast::channel(1);
      Self {
        battery_bytes,
        event_sender,
      }
    }
  }

  impl HardwareInternal for StubBatteryHardware {
    fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      self.event_sender.subscribe()
    }

    fn read_value(
      &self,
      msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
      let endpoint = msg.endpoint();
      let bytes = self.battery_bytes.clone();
      future::ready(Ok(HardwareReading::new(endpoint, &bytes))).boxed()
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

  fn position_packet(handler: &dyn ProtocolHandler, position: u32, duration: u32) -> Vec<u8> {
    let cmds = handler
      .handle_hw_position_with_duration_cmd(0, Uuid::nil(), position, duration)
      .expect("command should be valid");
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
      HardwareCommand::Write(write_cmd) => {
        assert_eq!(write_cmd.endpoint(), Endpoint::Tx);
        assert!(!write_cmd.write_with_response());
        write_cmd.data().clone()
      }
      _ => panic!("Expected a write command"),
    }
  }

  fn make_hardware(name: &str, endpoints: &[Endpoint], battery_bytes: Vec<u8>) -> Arc<Hardware> {
    Arc::new(Hardware::new(
      name,
      "test-address",
      endpoints,
      &None,
      false,
      Box::new(StubBatteryHardware::new(battery_bytes)),
    ))
  }

  async fn initialize_from_config(name: &str) -> Arc<dyn ProtocolHandler> {
    let dcm = load_protocol_configs(&None, &None, false)
      .expect("protocol configs should load")
      .finish()
      .expect("device config manager should build");
    let spec = ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      name,
      &HashMap::new(),
      &[],
    ));
    let hardware = make_hardware(
      name,
      &[Endpoint::Tx, Endpoint::Rx, Endpoint::RxBLEBattery],
      vec![85],
    );
    let (user_id, mut initializer) = KiirooV3Identifier::default()
      .identify(hardware.clone(), spec)
      .await
      .expect("identify should succeed");
    let definition = dcm
      .device_definition(&user_id)
      .expect("device definition should exist for Kiiroo V3 device");
    initializer
      .initialize(hardware, &definition)
      .await
      .expect("initialize should succeed")
  }

  #[tokio::test]
  async fn initializes_keon1_and_encodes_0_to_99() {
    let handler = initialize_from_config("KEON WIFI").await;

    assert_eq!(
      position_packet(handler.as_ref(), 0, 500),
      vec![0x03, 0x00, 0, 0]
    );
    let slow = position_packet(handler.as_ref(), 99, 500);
    assert_eq!(slow[0..2], [0x03, 0x00]);
    assert!(slow[2] > 0 && slow[2] < 99, "500ms speed was {}", slow[2]);
    assert_eq!(slow[3], 99);

    assert_eq!(
      position_packet(handler.as_ref(), 99, 500),
      vec![0x03, 0x00, 0, 99]
    );
    assert_eq!(
      position_packet(handler.as_ref(), 0, 0),
      vec![0x03, 0x00, 99, 0]
    );

    let mut target = 99;
    for duration in [210, 200, 150, 110] {
      let pkt = position_packet(handler.as_ref(), target, duration);
      assert_eq!(pkt[0..2], [0x03, 0x00]);
      assert_eq!(pkt[2], 99, "duration {duration}ms speed was {}", pkt[2]);
      assert_eq!(pkt[3], target as u8);
      target = if target == 99 { 0 } else { 99 };
    }

    let clamped = position_packet(handler.as_ref(), 150, 500);
    assert!(clamped[2] <= 99);
    assert_eq!(clamped[3], 99);
  }

  #[tokio::test]
  async fn initializes_keon2_and_encodes_0_to_100() {
    for name in ["KEON2", "Wild Life Limited Edition"] {
      let handler = initialize_from_config(name).await;

      assert_eq!(
        position_packet(handler.as_ref(), 0, 500),
        vec![0x03, 0x00, 0, 0]
      );

      let slow = position_packet(handler.as_ref(), 100, 500);
      assert_eq!(slow[0..2], [0x03, 0x00]);
      assert!(
        slow[2] > 0 && slow[2] < 100,
        "{name} 500ms speed was {}",
        slow[2]
      );
      assert_eq!(slow[3], 100);

      assert_eq!(
        position_packet(handler.as_ref(), 100, 500),
        vec![0x03, 0x00, 0, 100]
      );
      assert_eq!(
        position_packet(handler.as_ref(), 0, 0),
        vec![0x03, 0x00, 100, 0]
      );

      let mut target = 100;
      for duration in [210, 200, 150, 110] {
        let pkt = position_packet(handler.as_ref(), target, duration);
        assert_eq!(pkt[0..2], [0x03, 0x00]);
        assert!(
          pkt[2] <= 100,
          "{name} duration {duration}ms produced out-of-range speed {}",
          pkt[2]
        );
        assert_eq!(
          pkt[2], 100,
          "{name} duration {duration}ms speed was {}",
          pkt[2]
        );
        assert_eq!(pkt[3], target as u8);
        target = if target == 100 { 0 } else { 100 };
      }

      let clamped = position_packet(handler.as_ref(), 250, 500);
      assert!(clamped[2] <= 100);
      assert_eq!(clamped[3], 100);
    }
  }

  #[tokio::test]
  async fn initialize_defaults_to_99_without_position_feature() {
    let hardware = make_hardware("Unknown Kiiroo", &[Endpoint::Tx], vec![]);
    let definition = ServerDeviceDefinitionBuilder::new("Unknown Kiiroo", &Uuid::new_v4()).finish();
    let handler = KiirooV3Initializer::default()
      .initialize(hardware, &definition)
      .await
      .expect("initialize should succeed");

    let pkt = position_packet(handler.as_ref(), 150, 0);
    assert_eq!(pkt, vec![0x03, 0x00, 99, 99]);
  }

  #[tokio::test]
  async fn reads_battery_level_via_rx_ble_battery() {
    let handler = initialize_from_config("KEON2").await;
    let hardware = make_hardware(
      "KEON2",
      &[Endpoint::Tx, Endpoint::Rx, Endpoint::RxBLEBattery],
      vec![85],
    );
    let reading = handler
      .handle_battery_level_cmd(1, hardware, 1, Uuid::new_v4())
      .await
      .expect("battery read should succeed");

    assert_eq!(reading.device_index(), 1);
    assert_eq!(reading.feature_index(), 1);
    assert_eq!(
      reading.reading(),
      InputTypeReading::Battery(InputValue::new(85))
    );
  }

  #[tokio::test]
  async fn battery_read_errors_on_empty_response_or_missing_endpoint() {
    let handler = KiirooV3::default();

    let empty_hw = make_hardware("KEON2", &[Endpoint::Tx, Endpoint::RxBLEBattery], vec![]);
    let empty_err = handler
      .handle_battery_level_cmd(0, empty_hw, 1, Uuid::new_v4())
      .await
      .expect_err("empty battery response should return error");
    assert!(matches!(
      empty_err,
      ButtplugDeviceError::DeviceCommunicationError(_)
    ));

    let missing_endpoint_hw = make_hardware("KEON2", &[Endpoint::Tx], vec![85]);
    let missing_err = handler
      .handle_battery_level_cmd(0, missing_endpoint_hw, 1, Uuid::new_v4())
      .await
      .expect_err("missing RxBLEBattery endpoint should return error");
    assert!(matches!(
      missing_err,
      ButtplugDeviceError::UnhandledCommand(_)
    ));
  }
}
