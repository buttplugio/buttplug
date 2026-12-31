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
  protocol_impl::kiiroo_v3::KiirooV3Identifier,
};
use crate::message::{
  checked_output_cmd::CheckedOutputCmdV4,
  spec_enums::ButtplugDeviceCommandMessageUnionV4,
};
use async_trait::async_trait;
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{OutputCommand, OutputHwPositionWithDuration, StopCmdV4},
};
use buttplug_server_device_config::{
  BaseDeviceIdentifier,
  BluetoothLESpecifier,
  Endpoint,
  ProtocolCommunicationSpecifier,
  load_protocol_configs,
};
use futures::future::BoxFuture;
use std::time::Duration;
use tokio::{
  sync::{broadcast, mpsc, oneshot},
  time::timeout,
};

const GAP_MS: u32 = 20;
type Write = (Vec<u8>, oneshot::Sender<()>);

#[derive(Debug, Clone)]
struct MockKeon {
  requires_keepalive: bool,
  events: broadcast::Sender<HardwareEvent>,
  writes: mpsc::UnboundedSender<Write>,
}

#[async_trait]
impl HardwareConnector for MockKeon {
  fn specifier(&self) -> ProtocolCommunicationSpecifier {
    ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      "KEON2",
      &Default::default(),
      &[],
    ))
  }

  async fn connect(&mut self) -> Result<Box<dyn HardwareSpecializer>, ButtplugDeviceError> {
    Ok(Box::new(GenericHardwareSpecializer::new(Hardware::new(
      "KEON2",
      "test",
      &[Endpoint::Tx, Endpoint::Rx, Endpoint::RxBLEBattery],
      &None,
      self.requires_keepalive,
      Box::new(self.clone()),
    ))))
  }
}

impl HardwareInternal for MockKeon {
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
    assert_eq!(cmd.endpoint(), Endpoint::Tx);
    let (release, blocked) = oneshot::channel();
    self.writes.send((cmd.data().clone(), release)).unwrap();
    Box::pin(async move {
      blocked.await.unwrap();
      Ok(())
    })
  }

  fn read_value(
    &self,
    cmd: &HardwareReadCmd,
  ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
    assert_eq!(cmd.endpoint(), Endpoint::RxBLEBattery);
    Box::pin(async { Err(ButtplugDeviceError::DeviceNotConnected("idle read".into())) })
  }
  fn subscribe(
    &self,
    _: &HardwareSubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    unreachable!()
  }
  fn unsubscribe(
    &self,
    _: &HardwareUnsubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    unreachable!()
  }
}

async fn keon(requires_keepalive: bool) -> (DeviceHandle, mpsc::UnboundedReceiver<Write>) {
  keon_with_events(requires_keepalive, mpsc::channel(1).0).await
}

async fn keon_with_events(
  requires_keepalive: bool,
  events: mpsc::Sender<super::InternalDeviceEvent>,
) -> (DeviceHandle, mpsc::UnboundedReceiver<Write>) {
  let base = load_protocol_configs(&None, &None, false)
    .unwrap()
    .finish()
    .unwrap();
  let id = BaseDeviceIdentifier::new_with_identifier("kiiroo-v3", "KEON2");
  assert_eq!(
    base.base_device_definitions()[&id].message_gap_ms(),
    Some(GAP_MS)
  );
  let (writes, receiver) = mpsc::unbounded_channel();
  let mock = MockKeon {
    requires_keepalive,
    events: broadcast::channel(1).0,
    writes,
  };
  let protocol = ProtocolSpecializer::new(
    vec![mock.specifier()],
    Box::new(KiirooV3Identifier::default()),
  );
  let device = build_device_handle(base.into(), Box::new(mock), vec![protocol], events, None)
    .await
    .unwrap();
  (device, receiver)
}

async fn position(device: &DeviceHandle, target: u32) {
  let cmd = CheckedOutputCmdV4::new(
    1,
    device.definition().index(),
    0,
    device.definition().features()[&0].id(),
    OutputCommand::HwPositionWithDuration(OutputHwPositionWithDuration::new(target, 50)),
  );
  device
    .parse_message(ButtplugDeviceCommandMessageUnionV4::OutputCmd(cmd))
    .await
    .unwrap();
}

async fn expect_write(
  writes: &mut mpsc::UnboundedReceiver<Write>,
  packet: [u8; 4],
) -> oneshot::Sender<()> {
  let (data, release) = timeout(Duration::from_secs(2), writes.recv())
    .await
    .expect("missing position write")
    .unwrap();
  assert_eq!(data, packet);
  release
}

#[tokio::test]
async fn blocked_write_replaces_pending_position_without_advancing_speed_history() {
  verify_replacement(false).await;
  verify_replacement(true).await;
}

async fn verify_replacement(requires_keepalive: bool) {
  let (device, mut writes) = keon(requires_keepalive).await;
  assert_eq!(device.needs_keepalive(), requires_keepalive);
  position(&device, 100).await;
  let first = expect_write(&mut writes, [3, 0, 100, 100]).await;
  position(&device, 0).await;
  position(&device, 96).await;
  device
    .stop(&StopCmdV4::new(Some(0), Some(0), true, false))
    .await
    .unwrap();
  device
    .stop(&StopCmdV4::new(Some(0), Some(1), false, true))
    .await
    .unwrap();
  first.send(()).unwrap();
  expect_write(&mut writes, [3, 0, 15, 96])
    .await
    .send(())
    .unwrap();
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn feature_stop_cancels_pending_position_and_allows_identical_resume() {
  let (device, mut writes) = keon(false).await;
  position(&device, 100).await;
  let first = expect_write(&mut writes, [3, 0, 100, 100]).await;
  position(&device, 96).await;
  device
    .stop(&StopCmdV4::new(Some(0), Some(0), false, true))
    .await
    .unwrap();
  first.send(()).unwrap();
  assert!(
    timeout(Duration::from_millis(u64::from(GAP_MS) * 5), writes.recv())
      .await
      .is_err()
  );
  position(&device, 96).await;
  expect_write(&mut writes, [3, 0, 15, 96])
    .await
    .send(())
    .unwrap();
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn idle_battery_failure_notifies_manager_without_replaying_motion() {
  let (tx, mut events) = mpsc::channel(1);
  let (device, mut writes) = keon_with_events(true, tx).await;
  position(&device, 100).await;
  expect_write(&mut writes, [3, 0, 100, 100])
    .await
    .send(())
    .unwrap();
  let event = timeout(Duration::from_secs(7), events.recv())
    .await
    .unwrap()
    .unwrap();
  assert!(
    matches!(event, super::InternalDeviceEvent::Disconnected(id) if &id == device.identifier())
  );
  assert!(writes.is_empty());
  device.disconnect().await.unwrap();
}

#[tokio::test]
async fn disconnect_cancels_blocked_and_pending_positions() {
  let (device, mut writes) = keon(false).await;
  position(&device, 100).await;
  let first = expect_write(&mut writes, [3, 0, 100, 100]).await;
  position(&device, 96).await;
  timeout(Duration::from_secs(2), device.disconnect())
    .await
    .unwrap()
    .unwrap();
  assert!(first.is_closed());
  assert!(writes.is_empty());
}
