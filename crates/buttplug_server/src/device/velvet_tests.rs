use super::{
  device_handle::{DeviceHandle, build_device_handle},
  hardware::{
    GenericHardwareSpecializer,
    Hardware,
    HardwareConnector,
    HardwareEvent,
    HardwareInternal,
    HardwareReadCmd,
    HardwareReading,
    HardwareSpecializer,
    HardwareSubscribeCmd,
    HardwareUnsubscribeCmd,
    HardwareWriteCmd,
  },
  protocol::ProtocolSpecializer,
  protocol_impl::velvet::VelvetIdentifier,
};
use crate::message::{
  checked_input_cmd::CheckedInputCmdV4,
  checked_output_cmd::CheckedOutputCmdV4,
  spec_enums::ButtplugDeviceCommandMessageUnionV4,
};
use async_trait::async_trait;
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputCommandType, InputType, OutputCommand, OutputValue, StopCmdV4},
};
use buttplug_server_device_config::{
  BluetoothLESpecifier,
  Endpoint,
  ProtocolCommunicationSpecifier,
  load_protocol_configs,
};
use futures::future::BoxFuture;
use std::time::{Duration, Instant};
use tokio::{
  sync::{broadcast, mpsc},
  time::timeout,
};

const MOTORS_OFF: &[u8] = &[0xb0, 3, 0, 0, 0, 0, 0xaa];
const HEAT_HIGH: &[u8] = &[0xb0, 4, 1, 0, 2, 0];
const TIMEOUT: Duration = Duration::from_secs(3);
type Write = (Instant, HardwareWriteCmd);

#[derive(Debug, Clone)]
struct MockVelvet {
  name: &'static str,
  fail_zero: bool,
  events: broadcast::Sender<HardwareEvent>,
  writes: mpsc::UnboundedSender<Write>,
}

#[async_trait]
impl HardwareConnector for MockVelvet {
  fn specifier(&self) -> ProtocolCommunicationSpecifier {
    ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      self.name,
      &Default::default(),
      &[],
    ))
  }

  async fn connect(&mut self) -> Result<Box<dyn HardwareSpecializer>, ButtplugDeviceError> {
    Ok(Box::new(GenericHardwareSpecializer::new(Hardware::new(
      self.name,
      "test",
      &[Endpoint::Tx, Endpoint::Rx],
      &None,
      false,
      Box::new(self.clone()),
    ))))
  }
}

impl HardwareInternal for MockVelvet {
  fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    Box::pin(async { Ok(()) })
  }

  fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
    self.events.subscribe()
  }

  fn write_value(
    &self,
    cmd: &HardwareWriteCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    self.writes.send((Instant::now(), cmd.clone())).unwrap();
    if self.fail_zero && cmd.data().as_slice() == MOTORS_OFF {
      return Box::pin(async {
        Err(ButtplugDeviceError::DeviceNotConnected(
          "injected failure".into(),
        ))
      });
    }
    if cmd.data().as_slice() == [0xb0, 0] {
      self
        .events
        .send(HardwareEvent::Notification(
          "test".into(),
          Endpoint::Rx,
          vec![0xb0, 0, 0, 0, 0, 75],
        ))
        .unwrap();
    }
    Box::pin(async { Ok(()) })
  }

  fn read_value(
    &self,
    _: &HardwareReadCmd,
  ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
    unreachable!()
  }

  fn subscribe(
    &self,
    _: &HardwareSubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    Box::pin(async { Ok(()) })
  }

  fn unsubscribe(
    &self,
    _: &HardwareUnsubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    Box::pin(async { Ok(()) })
  }
}

async fn velvet(name: &'static str) -> (DeviceHandle, mpsc::UnboundedReceiver<Write>) {
  build_velvet(name, false).await
}

async fn build_velvet(
  name: &'static str,
  fail_zero: bool,
) -> (DeviceHandle, mpsc::UnboundedReceiver<Write>) {
  let base = load_protocol_configs(&None, &None, false)
    .unwrap()
    .finish()
    .unwrap();
  let (writes, receiver) = mpsc::unbounded_channel();
  let mock = MockVelvet {
    name,
    fail_zero,
    events: broadcast::channel(8).0,
    writes,
  };
  let protocol = ProtocolSpecializer::new(
    vec![mock.specifier()],
    Box::new(VelvetIdentifier::default()),
  );
  let device = build_device_handle(
    base.into(),
    Box::new(mock),
    vec![protocol],
    mpsc::channel(1).0,
    None,
  )
  .await
  .unwrap();
  (device, receiver)
}

async fn output(device: &DeviceHandle, feature: u32, command: OutputCommand) {
  let cmd = CheckedOutputCmdV4::new(
    1,
    device.definition().index(),
    feature,
    device.definition().features()[&feature].id(),
    command,
  );
  device
    .parse_message(ButtplugDeviceCommandMessageUnionV4::OutputCmd(cmd))
    .await
    .unwrap();
}

async fn expect_write(writes: &mut mpsc::UnboundedReceiver<Write>, packet: &[u8]) -> Instant {
  let (at, cmd) = timeout(TIMEOUT, writes.recv())
    .await
    .expect("missing Velvet write")
    .unwrap();
  assert_eq!(cmd.endpoint(), Endpoint::Tx);
  assert!(!cmd.write_with_response());
  assert_eq!(cmd.data().as_slice(), packet);
  at
}

async fn start_switch(
  device: &DeviceHandle,
  writes: &mut mpsc::UnboundedReceiver<Write>,
) -> Instant {
  output(device, 0, OutputCommand::Vibrate(OutputValue::new(40))).await;
  let first = expect_write(writes, &[0xb0, 3, 0, 0, 0, 40, 0xaa]).await;
  output(device, 1, OutputCommand::Vibrate(OutputValue::new(80))).await;
  let zero = expect_write(writes, MOTORS_OFF).await;
  assert!(zero.duration_since(first) >= Duration::from_millis(60));
  zero
}

#[tokio::test]
async fn eclipse_vector_starts_both_motors_in_one_frame() {
  use crate::message::checked_output_vec_cmd::CheckedOutputVecCmdV4;
  let (device, mut writes) = velvet("VR-Eclipse").await;
  let index = device.definition().index();
  let outputs = (0..2)
    .map(|feature| {
      CheckedOutputCmdV4::new(
        1,
        index,
        feature,
        device.definition().features()[&feature].id(),
        OutputCommand::Vibrate(OutputValue::new(128)),
      )
    })
    .collect();
  device
    .parse_message(CheckedOutputVecCmdV4::new(1, index, outputs).into())
    .await
    .unwrap();
  expect_write(&mut writes, &[0xb0, 3, 0, 0, 128, 128, 0xaa]).await;
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn ember_heat_stop_does_not_wait_for_pending_motor() {
  let (device, mut writes) = velvet("VR-Ember").await;
  output(&device, 1, OutputCommand::Temperature(OutputValue::new(2))).await;
  expect_write(&mut writes, HEAT_HIGH).await;
  output(&device, 0, OutputCommand::Vibrate(OutputValue::new(40))).await;
  device
    .stop(&StopCmdV4::new(Some(0), Some(1), false, true))
    .await
    .unwrap();
  expect_write(&mut writes, &[0xb0, 4, 0, 0, 0, 0]).await;
  assert!(writes.is_empty());
  expect_write(&mut writes, &[0xb0, 3, 0, 0, 0, 40, 0xaa]).await;
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn pixie_spaces_consecutive_strength_changes() {
  let (device, mut writes) = velvet("VR-Pixie").await;
  output(&device, 0, OutputCommand::Vibrate(OutputValue::new(40))).await;
  let first = expect_write(&mut writes, &[0xb0, 3, 0, 0, 0, 40, 0xaa]).await;
  output(&device, 0, OutputCommand::Vibrate(OutputValue::new(80))).await;
  let second = expect_write(&mut writes, &[0xb0, 3, 0, 0, 0, 80, 0xaa]).await;
  assert!(second.duration_since(first) >= Duration::from_millis(60));
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn eclipse_failed_zero_never_starts_the_new_motor() {
  let (device, mut writes) = build_velvet("VR-Eclipse", true).await;
  start_switch(&device, &mut writes).await;
  assert!(
    timeout(Duration::from_millis(600), writes.recv())
      .await
      .is_err()
  );
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn eclipse_uses_latest_target_after_switch_delay() {
  let (device, mut writes) = velvet("VR-Eclipse").await;
  let zero = start_switch(&device, &mut writes).await;
  output(&device, 1, OutputCommand::Vibrate(OutputValue::new(120))).await;
  let resumed = expect_write(&mut writes, &[0xb0, 3, 0, 0, 120, 40, 0xaa]).await;
  assert!(resumed.duration_since(zero) >= Duration::from_millis(300));
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn eclipse_return_to_outer_motor_uses_the_existing_zero() {
  let (device, mut writes) = velvet("VR-Eclipse").await;
  let zero = start_switch(&device, &mut writes).await;
  output(&device, 1, OutputCommand::Vibrate(OutputValue::new(0))).await;
  let resumed = expect_write(&mut writes, &[0xb0, 3, 0, 0, 0, 40, 0xaa]).await;
  assert!(resumed.duration_since(zero) >= Duration::from_millis(300));
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn eclipse_stop_during_switch_cancels_pending_target() {
  let (device, mut writes) = velvet("VR-Eclipse").await;
  start_switch(&device, &mut writes).await;
  device.stop(&StopCmdV4::default()).await.unwrap();
  assert!(
    timeout(Duration::from_millis(600), writes.recv())
      .await
      .is_err()
  );
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn ember_combined_stop_observes_heat_then_motor_cooldowns() {
  let (device, mut writes) = velvet("VR-Ember").await;
  output(&device, 0, OutputCommand::Vibrate(OutputValue::new(40))).await;
  let motor = expect_write(&mut writes, &[0xb0, 3, 0, 0, 0, 40, 0xaa]).await;
  output(&device, 1, OutputCommand::Temperature(OutputValue::new(2))).await;
  let heat = expect_write(&mut writes, HEAT_HIGH).await;
  assert!(heat.duration_since(motor) >= Duration::from_millis(60));
  // An outstanding heat change must not put heat-off ahead of motor-off.
  output(&device, 1, OutputCommand::Temperature(OutputValue::new(1))).await;
  device.stop(&StopCmdV4::default()).await.unwrap();
  let motor_off = expect_write(&mut writes, MOTORS_OFF).await;
  let heat_off = expect_write(&mut writes, &[0xb0, 4, 0, 0, 0, 0]).await;
  assert!(motor_off.duration_since(heat) >= Duration::from_millis(250));
  assert!(heat_off.duration_since(motor_off) >= Duration::from_millis(60));
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn ember_battery_request_waits_for_heat_cooldown() {
  let (device, mut writes) = velvet("VR-Ember").await;
  output(&device, 1, OutputCommand::Temperature(OutputValue::new(2))).await;
  let heat = expect_write(&mut writes, HEAT_HIGH).await;
  let cmd = CheckedInputCmdV4::new(
    1,
    device.definition().index(),
    2,
    InputType::Battery,
    InputCommandType::Read,
    device.definition().features()[&2].id(),
  );
  timeout(
    TIMEOUT,
    device.parse_message(ButtplugDeviceCommandMessageUnionV4::InputCmd(cmd)),
  )
  .await
  .expect("missing battery response")
  .unwrap();
  let request = expect_write(&mut writes, &[0xb0, 0]).await;
  assert!(request.duration_since(heat) >= Duration::from_millis(250));
  device.disconnect().await.unwrap();
}
