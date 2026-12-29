// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::{
  device::{
    hardware::{Hardware, HardwareEvent, HardwareSubscribeCmd, HardwareUnsubscribeCmd},
    protocol::{ProtocolHandler, generic_protocol_setup},
  },
  message::ButtplugServerDeviceMessage,
};
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputReadingV4, InputType, InputValue},
  util::stream::convert_broadcast_receiver_to_stream,
};
use buttplug_server_device_config::Endpoint;
use futures::{
  FutureExt,
  StreamExt,
  future::{self, BoxFuture},
};
use std::{
  pin::Pin,
  sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
  },
};
use tokio::sync::broadcast::{self, error::RecvError};
use uuid::Uuid;

generic_protocol_setup!(KGoalBoost, "kgoal-boost");

pub struct KGoalBoost {
  // Set of sensors we've subscribed to for updates.
  subscribed_sensors: Arc<AtomicU8>,
  event_stream: broadcast::Sender<ButtplugServerDeviceMessage>,
}

impl Default for KGoalBoost {
  fn default() -> Self {
    let (sender, _) = broadcast::channel(256);
    Self {
      subscribed_sensors: Arc::new(AtomicU8::new(0)),
      event_stream: sender,
    }
  }
}

impl ProtocolHandler for KGoalBoost {
  fn event_stream(
    &self,
  ) -> Pin<Box<dyn futures::Stream<Item = ButtplugServerDeviceMessage> + Send>> {
    convert_broadcast_receiver_to_stream(self.event_stream.subscribe()).boxed()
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
      info!("Kgoal already subscribed, skipping");
      return future::ready(Ok(())).boxed();
    }
    // Readout value: 0x000104000005d3
    // Byte 0: Always 0x00
    // Byte 1: Always 0x01
    // Byte 2: Always 0x04
    // Byte 3-4: Normalized u16 Reading
    // Byte 5-6: Raw u16 Reading
    let stream_sensors = self.subscribed_sensors.clone();
    async move {
      // If we have no sensors we're currently subscribed to, we'll need to bring up our BLE
      // characteristic subscription.
      if sensors == 0 {
        device
          .subscribe(&HardwareSubscribeCmd::new(feature_id, Endpoint::RxPressure))
          .await?;
      }
      stream_sensors.fetch_or(1 << feature_index, Ordering::AcqRel);
      if sensors == 0 {
        let sender = self.event_stream.clone();
        let mut hardware_stream = device.event_stream();
        let stream_sensors = stream_sensors.clone();
        info!("Starting Kgoal subscription");
        // If we subscribe successfully, we need to set up our event handler.
        buttplug_core::spawn!("Kgoal subscription event handler", async move {
          let mut cached_values = vec![0i32, 0i32];
          loop {
            let info = match hardware_stream.recv().await {
              Ok(info) => info,
              Err(RecvError::Lagged(n)) => {
                warn!("Kgoal subscription lagged, dropped {} messages", n);
                continue;
              }
              Err(RecvError::Closed) => break,
            };
            let subscribed_sensors = stream_sensors.load(Ordering::Acquire);
            // If we have no receivers, quit.
            if sender.receiver_count() == 0 || subscribed_sensors == 0 {
              return;
            }
            if let HardwareEvent::Notification(_, endpoint, data) = info
              && endpoint == Endpoint::RxPressure
            {
              if data.len() < 7 {
                // Not even sure how this would happen, error and continue on.
                error!("KGoal Boost data not expected length!");
                continue;
              }
              // Extract our two pressure values.
              let normalized = (data[3] as i32) << 8 | data[4] as i32;
              let unnormalized = (data[5] as i32) << 8 | data[6] as i32;
              info!(
                "Kgoal Reading {} {} {}",
                subscribed_sensors, normalized, unnormalized
              );
              if (subscribed_sensors & (1 << 0)) > 0
                && cached_values[0] != normalized
                && sender
                  .send(
                    InputReadingV4::new(
                      device_index,
                      0,
                      buttplug_core::message::InputTypeReading::Pressure(InputValue::new(
                        normalized,
                      )),
                    )
                    .into(),
                  )
                  .is_err()
              {
                debug!("Hardware device listener for KGoal Boost shut down, returning from task.");
                return;
              }
              if (subscribed_sensors & (1 << 1)) > 0
                && cached_values[1] != unnormalized
                && sender
                  .send(
                    InputReadingV4::new(
                      device_index,
                      1,
                      buttplug_core::message::InputTypeReading::Pressure(InputValue::new(
                        unnormalized,
                      )),
                    )
                    .into(),
                  )
                  .is_err()
              {
                debug!("Hardware device listener for KGoal Boost shut down, returning from task.");
                return;
              }
              cached_values = vec![normalized, unnormalized];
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
    async move {
      let prev = sensors.fetch_and(!(1 << feature_index), Ordering::AcqRel);
      let remaining = prev & !(1 << feature_index);
      info!("Sensor before: {}", prev);
      info!("Sensor after: {}", remaining);
      if remaining == 0 {
        device
          .unsubscribe(&HardwareUnsubscribeCmd::new(
            feature_id,
            Endpoint::RxPressure,
          ))
          .await?;
      }
      Ok(())
    }
    .boxed()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::hardware::{
    HardwareInternal,
    HardwareReadCmd,
    HardwareReading,
    HardwareWriteCmd,
  };
  use std::time::Duration;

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
      future::ready(Ok(HardwareReading::new(Endpoint::RxPressure, &[]))).boxed()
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
  async fn immediate_notification_on_subscribe_is_not_dropped() {
    let (events, _) = broadcast::channel(16);
    let handler = KGoalBoost::default();
    let observed_mask = Arc::new(AtomicU8::new(0));
    let hardware = Arc::new(Hardware::new(
      "KGoal Boost",
      "test-address",
      &[Endpoint::RxPressure],
      &None,
      false,
      Box::new(PressureHardware {
        events: events.clone(),
        initial_notification: Some(HardwareEvent::Notification(
          "test-address".to_owned(),
          Endpoint::RxPressure,
          vec![0x00, 0x01, 0x04, 0x00, 0x2A, 0x01, 0x00],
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
        buttplug_core::message::InputTypeReading::Pressure(InputValue::new(0x002A)),
      ))
    );

    events
      .send(HardwareEvent::Notification(
        "test-address".to_owned(),
        Endpoint::RxPressure,
        vec![0x00, 0x01, 0x04, 0x00, 0x55, 0x02, 0x00],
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
        buttplug_core::message::InputTypeReading::Pressure(InputValue::new(0x0055)),
      ))
    );
  }
}
