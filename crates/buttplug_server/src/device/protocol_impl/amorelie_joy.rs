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
use tokio::sync::broadcast::{self, error::RecvError};
use uuid::{Uuid, uuid};

const AMORELIE_JOY_PROTOCOL_UUID: Uuid = uuid!("0968017b-96f8-44ae-b113-39080dd7ed5f");

const BATTERY_UNKNOWN: u8 = u8::MAX;

generic_protocol_initializer_setup!(AmorelieJoy, "amorelie-joy");

async fn listen_for_battery(mut events: broadcast::Receiver<HardwareEvent>, latest: Arc<AtomicU8>) {
  loop {
    match events.recv().await {
      Ok(HardwareEvent::Notification(_, Endpoint::Rx, data)) => {
        debug!("Amorelie Joy notification: {data:02X?}");
        if let [0x03, level] = data[..] {
          latest.store(level.min(100), Ordering::Relaxed);
        }
      }
      Ok(HardwareEvent::Notification(_, _, _)) => continue,
      Ok(HardwareEvent::Disconnected(_)) | Err(RecvError::Closed) => break,
      Err(RecvError::Lagged(skipped)) => {
        warn!(
          "Amorelie Joy lagged {} events while listening for battery updates",
          skipped
        );
      }
    }
  }
}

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
    let events = hardware.event_stream();
    hardware
      .subscribe(&HardwareSubscribeCmd::new(
        AMORELIE_JOY_PROTOCOL_UUID,
        Endpoint::Rx,
      ))
      .await?;
    buttplug_core::spawn!(
      "AmorelieJoyBattery",
      listen_for_battery(events, battery.clone())
    );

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

#[cfg(test)]
mod tests {
  use super::{AmorelieJoy, BATTERY_UNKNOWN, listen_for_battery};
  use crate::device::{
    hardware::{
      Hardware,
      HardwareEvent,
      HardwareInternal,
      HardwareReadCmd,
      HardwareReading,
      HardwareSubscribeCmd,
      HardwareUnsubscribeCmd,
      HardwareWriteCmd,
    },
    protocol::ProtocolHandler,
  };
  use buttplug_core::{
    errors::ButtplugDeviceError,
    message::{InputReadingV4, InputTypeReading, InputValue},
  };
  use buttplug_server_device_config::Endpoint;
  use futures::{FutureExt, future, future::BoxFuture};
  use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
  };
  use tokio::sync::broadcast;
  use uuid::Uuid;

  struct MockHardware {
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl HardwareInternal for MockHardware {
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
      future::ready(Ok(HardwareReading::new(msg.endpoint(), &[]))).boxed()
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

  fn mock_hardware(event_sender: broadcast::Sender<HardwareEvent>) -> Arc<Hardware> {
    Arc::new(Hardware::new(
      "4D01",
      "test-amorelie-addr",
      &[Endpoint::Tx, Endpoint::Rx],
      &None,
      false,
      Box::new(MockHardware { event_sender }),
    ))
  }

  #[tokio::test]
  async fn battery_errors_before_first_reading() {
    let (tx, _) = broadcast::channel(4);
    let hw = mock_hardware(tx);
    let protocol = AmorelieJoy {
      battery: Arc::new(AtomicU8::new(BATTERY_UNKNOWN)),
    };
    let err = protocol
      .handle_battery_level_cmd(0, hw, 1, Uuid::nil())
      .await;
    assert!(matches!(
      err,
      Err(ButtplugDeviceError::DeviceCommunicationError(_))
    ));
  }

  #[tokio::test]
  async fn battery_listener_clamps_ignores_noise_and_survives_lag() {
    let (tx, rx) = broadcast::channel(4);
    let battery = Arc::new(AtomicU8::new(BATTERY_UNKNOWN));
    let handle = tokio::spawn(listen_for_battery(rx, battery.clone()));

    // Overflow the 4-slot channel before the listener runs so the first recv returns Lagged.
    for byte in 0u8..4 {
      let _ = tx.send(HardwareEvent::Notification(
        "addr".to_owned(),
        Endpoint::Rx,
        vec![0x01, byte],
      ));
    }
    let _ = tx.send(HardwareEvent::Notification(
      "addr".to_owned(),
      Endpoint::Rx,
      vec![0x03, u8::MAX],
    ));

    tokio::time::timeout(std::time::Duration::from_secs(1), async {
      while battery.load(Ordering::Relaxed) == BATTERY_UNKNOWN {
        tokio::task::yield_now().await;
      }
    })
    .await
    .expect("listener should process reading after lag");

    let hw = mock_hardware(tx.clone());
    let protocol = AmorelieJoy {
      battery: battery.clone(),
    };
    let clamped = protocol
      .handle_battery_level_cmd(0, hw.clone(), 1, Uuid::nil())
      .await
      .expect("0xFF should clamp to 100, not collide with BATTERY_UNKNOWN");
    assert_eq!(
      clamped,
      InputReadingV4::new(0, 1, InputTypeReading::Battery(InputValue::new(100)))
    );

    // Valid reading followed by wrong-endpoint and non-battery packets that must be ignored.
    let _ = tx.send(HardwareEvent::Notification(
      "addr".to_owned(),
      Endpoint::Rx,
      vec![0x03, 64],
    ));
    let _ = tx.send(HardwareEvent::Notification(
      "addr".to_owned(),
      Endpoint::Tx,
      vec![0x03, 12],
    ));
    let _ = tx.send(HardwareEvent::Notification(
      "addr".to_owned(),
      Endpoint::Rx,
      vec![0x04, 12],
    ));
    let _ = tx.send(HardwareEvent::Disconnected("addr".to_owned()));

    handle
      .await
      .expect("listener should exit cleanly on disconnect");
    assert_eq!(battery.load(Ordering::Relaxed), 64);

    let reading = protocol
      .handle_battery_level_cmd(0, hw, 1, Uuid::nil())
      .await
      .expect("battery read should return latest reading");
    assert_eq!(
      reading,
      InputReadingV4::new(0, 1, InputTypeReading::Battery(InputValue::new(64)))
    );
  }
}
