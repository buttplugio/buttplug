// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use async_trait::async_trait;
use futures::{
  FutureExt,
  StreamExt,
  future::{self, BoxFuture},
};
use std::pin::Pin;
use std::sync::{
  Arc,
  atomic::{AtomicU8, AtomicU64, Ordering},
};
use std::time::Duration;
use tokio::sync::broadcast::{self, error::RecvError};
use uuid::{Uuid, uuid};

use crate::{
  device::{
    hardware::{
      Hardware,
      HardwareCommand,
      HardwareEvent,
      HardwareSubscribeCmd,
      HardwareUnsubscribeCmd,
      HardwareWriteCmd,
    },
    protocol::{ProtocolHandler, ProtocolIdentifier, ProtocolInitializer},
  },
  generic_protocol_initializer_setup,
  message::ButtplugServerDeviceMessage,
};
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputReadingV4, InputType, InputValue},
  util::{async_manager, stream::convert_broadcast_receiver_to_stream},
};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};

const DGLAB_PROTOCOL_UUID: Uuid = uuid!("3621e028-1af9-4bb3-8524-bded1fa5dc6a");
const DGLAB_DISPALY_UUID: Uuid = uuid!("70b44cf0-d77c-4b4f-8427-07ee5d5409f9");
const DGLAB_WAVEFORM_UUID: Uuid = uuid!("77a75680-92f2-4fda-b2b0-c5599384e660");
const DGLAB_WAVEFORM_INTERVAL: u64 = 100;

generic_protocol_initializer_setup!(DGLab, "dglab");

async fn dglab_waveform(device: Arc<Hardware>) {
  loop {
    if device
      .write_value(&HardwareWriteCmd::new(
        &[DGLAB_WAVEFORM_UUID],
        Endpoint::Tx,
        vec![
          0xb0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x64, 0x64, 0x64, 0x64, 0x00, 0x00, 0x00,
          0x00, 0x64, 0x64, 0x64, 0x64,
        ],
        false,
      ))
      .await
      .is_err()
    {
      return;
    }
    async_manager::sleep(Duration::from_millis(DGLAB_WAVEFORM_INTERVAL)).await;
  }
}

#[derive(Default)]
pub struct DGLabInitializer {}

#[async_trait]
impl ProtocolInitializer for DGLabInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    device_definition: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let has_pressure = device_definition
      .features()
      .values()
      .any(|x| x.contains_input(InputType::Pressure));
    let has_outputs = device_definition
      .features()
      .values()
      .any(|x| x.has_output());
    let msg = HardwareWriteCmd::new(
      &[DGLAB_PROTOCOL_UUID],
      Endpoint::Tx,
      vec![0x50, 0x01, if has_pressure { 0xd0 } else { 0x00 }],
      false,
    );
    hardware.write_value(&msg).await?;

    if has_outputs {
      buttplug_core::spawn!("DGLabWaveform", dglab_waveform(hardware.clone(),));
    }
    Ok(Arc::new(DGLab::default()))
  }
}

pub struct DGLab {
  speeds: [AtomicU8; 2],
  // Set of sensors we've subscribed to for updates.
  subscribed_sensors: Arc<AtomicU8>,
  subscription_epoch: Arc<AtomicU64>,
  event_stream: broadcast::Sender<ButtplugServerDeviceMessage>,
}

impl Default for DGLab {
  fn default() -> Self {
    let (sender, _) = broadcast::channel(256);
    Self {
      speeds: [AtomicU8::new(0), AtomicU8::new(0)],
      subscribed_sensors: Arc::new(AtomicU8::new(0)),
      subscription_epoch: Arc::new(AtomicU64::new(0)),
      event_stream: sender,
    }
  }
}

impl ProtocolHandler for DGLab {
  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.speeds[feature_index as usize].store(speed as u8, Ordering::Relaxed);

    let s1 = self.speeds[0].load(Ordering::Relaxed);
    let s2 = self.speeds[1].load(Ordering::Relaxed);

    Ok(vec![
      HardwareWriteCmd::new(
        &[DGLAB_PROTOCOL_UUID],
        Endpoint::Tx,
        vec![0xb3, s1, s2],
        false,
      )
      .into(),
      HardwareWriteCmd::new(
        &[DGLAB_DISPALY_UUID],
        Endpoint::Tx,
        vec![
          0xb2, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
          0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x08, 0x09, s1, s2,
        ],
        false,
      )
      .into(),
    ])
  }

  fn handle_input_subscribe_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
    _sensor_type: InputType,
  ) -> BoxFuture<'_, Result<(), ButtplugDeviceError>> {
    let sensors = self.subscribed_sensors.load(Ordering::Acquire);
    if (sensors & (1 << feature_index as u8)) > 0 {
      debug!("DGLab already subscribed, skipping");
      return future::ready(Ok(())).boxed();
    }
    // Readout value: 0xD001xxxxxxxxxxxx1603xxxxxxxxxx
    // Byte 7-8: i16 pressure in kPa * 100 (we don't do decimal, so * 10 to get Pa)
    let stream_sensors = self.subscribed_sensors.clone();
    let subscription_epoch = self.subscription_epoch.clone();
    async move {
      // If we have no sensors we're currently subscribed to, we'll need to bring up our BLE
      // characteristic subscription.
      if sensors == 0 {
        device
          .subscribe(&HardwareSubscribeCmd::new(feature_id, Endpoint::Rx))
          .await?;
      }
      stream_sensors.fetch_or(1 << feature_index, Ordering::AcqRel);
      if sensors == 0 {
        let sender = self.event_stream.clone();
        let mut hardware_stream = device.event_stream();
        let stream_sensors = stream_sensors.clone();
        let listener_epoch = subscription_epoch.load(Ordering::SeqCst);
        debug!("Starting DGLab subscription");
        // If we subscribe successfully, we need to set up our event handler.
        buttplug_core::spawn!("DGLab subscription event handler", async move {
          let mut cached_value = 0i32;
          loop {
            let info = match hardware_stream.recv().await {
              Ok(info) => info,
              Err(RecvError::Lagged(n)) => {
                warn!("DGLab subscription lagged, dropped {} messages", n);
                continue;
              }
              Err(RecvError::Closed) => break,
            };
            let subscribed_sensors = stream_sensors.load(Ordering::Acquire);
            // If we have no receivers or this subscription has ended, quit.
            if sender.receiver_count() == 0
              || subscribed_sensors == 0
              || subscription_epoch.load(Ordering::SeqCst) != listener_epoch
            {
              return;
            }
            if let HardwareEvent::Notification(_, endpoint, data) = info
              && endpoint == Endpoint::Rx
            {
              // Only 0xD0 reports carry pressure (int16 LE at bytes 8-9). The device also
              // notifies on this characteristic for other packets (status, acks to the
              // waveform writes), whose bytes 8-9 are not a pressure.
              if data.len() < 10 || data[0] != 0xD0 {
                debug!("DGLab non-pressure notification: {:?}", data);
                continue;
              }
              // Extract our two pressure values.
              let pressure: i32 = i16::from_le_bytes([data[8], data[9]]) as i32 * 10;
              debug!("DGLab Reading {} {}", subscribed_sensors, pressure);
              if (subscribed_sensors & (1 << 0)) > 0
                && cached_value != pressure
                && sender
                  .send(
                    InputReadingV4::new(
                      device_index,
                      0,
                      buttplug_core::message::InputTypeReading::Pressure(InputValue::new(pressure)),
                    )
                    .into(),
                  )
                  .is_err()
              {
                debug!("Hardware device listener for DGLab Boost shut down, returning from task.");
                return;
              }
              cached_value = pressure;
            }
          }
        });
      }
      Ok(())
    }
    .boxed()
  }

  fn handle_input_unsubscribe_cmd(
    &self,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
    _sensor_type: InputType,
  ) -> BoxFuture<'_, Result<(), ButtplugDeviceError>> {
    let sensors = self.subscribed_sensors.load(Ordering::Acquire);
    if (sensors & (1 << feature_index as u8)) == 0 {
      return future::ready(Ok(())).boxed();
    }
    let sensors = self.subscribed_sensors.clone();
    let subscription_epoch = self.subscription_epoch.clone();
    async move {
      let prev = sensors.fetch_and(!(1 << feature_index), Ordering::AcqRel);
      let remaining = prev & !(1 << feature_index);
      info!("Sensor before: {}", prev);
      info!("Sensor after: {}", remaining);
      if remaining == 0 {
        subscription_epoch.fetch_add(1, Ordering::SeqCst);
        device
          .unsubscribe(&HardwareUnsubscribeCmd::new(feature_id, Endpoint::Rx))
          .await?;
      }
      Ok(())
    }
    .boxed()
  }

  fn event_stream(
    &self,
  ) -> Pin<Box<dyn futures::Stream<Item = ButtplugServerDeviceMessage> + Send>> {
    convert_broadcast_receiver_to_stream(self.event_stream.subscribe()).boxed()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::hardware::{HardwareInternal, HardwareReadCmd, HardwareReading};

  struct PressureHardware {
    events: broadcast::Sender<HardwareEvent>,
    initial_notification: Option<HardwareEvent>,
    subscribed_sensors_on_listen: Option<(Arc<AtomicU8>, Arc<AtomicU8>)>,
  }

  impl HardwareInternal for PressureHardware {
    fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      if let Some((subscribed_sensors, observed)) = &self.subscribed_sensors_on_listen {
        observed.store(
          subscribed_sensors.load(Ordering::Acquire),
          Ordering::Release,
        );
      }
      let rx = self.events.subscribe();
      if let Some(event) = &self.initial_notification {
        let _ = self.events.send(event.clone());
      }
      rx
    }

    fn read_value(
      &self,
      _msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
      future::ready(Ok(HardwareReading::new(Endpoint::Rx, &[]))).boxed()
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

  #[tokio::test]
  async fn rapid_resubscribe_does_not_duplicate_pressure_readings() {
    let (events, _) = broadcast::channel(16);
    let hardware = Arc::new(Hardware::new(
      "DGLab Civet",
      "test-address",
      &[Endpoint::Rx],
      &None,
      false,
      Box::new(PressureHardware {
        events: events.clone(),
        initial_notification: None,
        subscribed_sensors_on_listen: None,
      }),
    ));
    let handler = DGLab::default();
    let mut readings = handler.event_stream();
    let feature_id = Uuid::new_v4();

    handler
      .handle_input_subscribe_cmd(1, hardware.clone(), 0, feature_id, InputType::Pressure)
      .await
      .expect("first subscription should succeed");
    handler
      .handle_input_unsubscribe_cmd(hardware.clone(), 0, feature_id, InputType::Pressure)
      .await
      .expect("unsubscription should succeed");
    handler
      .handle_input_subscribe_cmd(1, hardware, 0, feature_id, InputType::Pressure)
      .await
      .expect("second subscription should succeed");

    let mut notification = vec![0xD0; 10];
    notification[8..10].copy_from_slice(&42i16.to_le_bytes());
    events
      .send(HardwareEvent::Notification(
        "test-address".to_owned(),
        Endpoint::Rx,
        notification,
      ))
      .expect("a listener should receive the notification");

    let reading = tokio::time::timeout(Duration::from_secs(1), readings.next())
      .await
      .expect("pressure reading should arrive")
      .expect("event stream should remain open");
    assert_eq!(
      reading,
      ButtplugServerDeviceMessage::SensorReading(InputReadingV4::new(
        1,
        0,
        buttplug_core::message::InputTypeReading::Pressure(InputValue::new(420)),
      ))
    );
    assert!(
      tokio::time::timeout(Duration::from_millis(100), readings.next())
        .await
        .is_err(),
      "an old listener must not emit a second reading"
    );
  }

  #[tokio::test]
  async fn immediate_notification_on_subscribe_is_not_dropped() {
    let mut initial = vec![0xD0; 10];
    initial[8..10].copy_from_slice(&15i16.to_le_bytes());
    let (events, _) = broadcast::channel(16);
    let handler = DGLab::default();
    let observed_mask = Arc::new(AtomicU8::new(0));
    let hardware = Arc::new(Hardware::new(
      "DGLab Civet",
      "test-address",
      &[Endpoint::Rx],
      &None,
      false,
      Box::new(PressureHardware {
        events: events.clone(),
        initial_notification: Some(HardwareEvent::Notification(
          "test-address".to_owned(),
          Endpoint::Rx,
          initial,
        )),
        subscribed_sensors_on_listen: Some((
          handler.subscribed_sensors.clone(),
          observed_mask.clone(),
        )),
      }),
    ));
    let mut readings = handler.event_stream();
    let feature_id = Uuid::new_v4();

    handler
      .handle_input_subscribe_cmd(1, hardware, 0, feature_id, InputType::Pressure)
      .await
      .expect("subscription should succeed");

    assert_ne!(
      observed_mask.load(Ordering::Acquire) & (1 << 0),
      0,
      "subscribed bit must be set before spawning the listener"
    );

    let first = tokio::time::timeout(Duration::from_secs(1), readings.next())
      .await
      .expect("initial pressure reading should arrive")
      .expect("event stream should remain open");
    assert_eq!(
      first,
      ButtplugServerDeviceMessage::SensorReading(InputReadingV4::new(
        1,
        0,
        buttplug_core::message::InputTypeReading::Pressure(InputValue::new(150)),
      ))
    );

    let mut follow_up = vec![0xD0; 10];
    follow_up[8..10].copy_from_slice(&30i16.to_le_bytes());
    events
      .send(HardwareEvent::Notification(
        "test-address".to_owned(),
        Endpoint::Rx,
        follow_up,
      ))
      .expect("listener should stay alive after initial notification");

    let second = tokio::time::timeout(Duration::from_secs(1), readings.next())
      .await
      .expect("follow-up pressure reading should arrive")
      .expect("event stream should remain open");
    assert_eq!(
      second,
      ButtplugServerDeviceMessage::SensorReading(InputReadingV4::new(
        1,
        0,
        buttplug_core::message::InputTypeReading::Pressure(InputValue::new(300)),
      ))
    );
  }
}
