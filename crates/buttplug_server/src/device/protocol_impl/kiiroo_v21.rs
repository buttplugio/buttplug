// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use super::fleshlight_launch_helper::calculate_speed;
use crate::{
  device::{
    hardware::{Hardware, HardwareCommand, HardwareReadCmd, HardwareWriteCmd},
    protocol::{ProtocolHandler, generic_protocol_setup},
  },
  message::ButtplugServerDeviceMessage,
};
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputReadingV4, InputTypeReading, InputValue},
  util::stream::convert_broadcast_receiver_to_stream,
};
use buttplug_server_device_config::Endpoint;
// use dashmap::DashSet;
use futures::{FutureExt, StreamExt, future::BoxFuture};
use std::{
  default::Default,
  pin::Pin,
  sync::{
    Arc,
    atomic::{AtomicU8, Ordering::Relaxed},
  },
};
use tokio::sync::broadcast;
use uuid::Uuid;

generic_protocol_setup!(KiirooV21, "kiiroo-v21");

pub struct KiirooV21 {
  previous_position: Arc<AtomicU8>,
  // Set of sensors we've subscribed to for updates.
  // subscribed_sensors: Arc<DashSet<u32>>,
  event_stream: broadcast::Sender<ButtplugServerDeviceMessage>,
}

impl Default for KiirooV21 {
  fn default() -> Self {
    let (sender, _) = broadcast::channel(256);
    Self {
      previous_position: Default::default(),
      // subscribed_sensors: Arc::new(DashSet::new()),
      event_stream: sender,
    }
  }
}

impl ProtocolHandler for KiirooV21 {
  fn handle_output_vibrate_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    Ok(vec![
      HardwareWriteCmd::new(&[feature_id], Endpoint::Tx, vec![0x01, speed as u8], false).into(),
    ])
  }

  fn handle_hw_position_with_duration_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    position: u32,
    duration: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    // In the protocol, we know max speed is 99, so convert here. We have to
    // use AtomicU8 because there's no AtomicF64 yet.
    let previous_position = self.previous_position.load(Relaxed);
    let position = position.min(99) as u8;
    let distance = (previous_position as f64 - (position as f64)).abs() / 99f64;
    let speed = ((calculate_speed(distance, duration) * 99f64) as u8).min(99);
    self.previous_position.store(position, Relaxed);
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        [0x03, 0x00, speed, position].to_vec(),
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
    debug!("Trying to get battery reading.");
    // Reading the "whitelist" endpoint for this device retrieves the battery level,
    // which is byte 5. All other bytes of the 20-byte result are unknown.
    let msg = HardwareReadCmd::new(feature_id, Endpoint::Whitelist, 20, 0);
    let fut = device.read_value(&msg);
    async move {
      let hw_msg = fut.await?;
      let data = hw_msg.data();
      if data.len() != 20 {
        // Maybe not the Kiiroo Pearl 2.1?
        return Err(ButtplugDeviceError::DeviceCommunicationError(
          "Kiiroo battery data not expected length!".to_owned(),
        ));
      }
      let battery_level = data[5];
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

  fn event_stream(
    &self,
  ) -> Pin<Box<dyn futures::Stream<Item = ButtplugServerDeviceMessage> + Send>> {
    convert_broadcast_receiver_to_stream(self.event_stream.subscribe()).boxed()
  }

  /*
  fn handle_input_subscribe_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
    _sensor_type: InputType,
  ) -> BoxFuture<Result<(), ButtplugDeviceError>> {
    if self.subscribed_sensors.contains(&feature_index) {
      return future::ready(Ok(())).boxed();
    }
    let sensors = self.subscribed_sensors.clone();
    // Format for the Kiiroo Pearl 2.1:
    // Byte 0-1: Raw u16be pressure sensor, smaller values indicate more pressure, channel 1.
    //           Zero values differ even between sensors on same device.
    //           Legal range is not known (might even be i16le),
    //           actual range on one device is around 850±50.
    // Byte 2-3: Same, channel 2.
    // Byte 4-5: Same, channel 3.
    // Byte 6-7: Same, channel 4.
    // Byte 8: Flags corresponding to pressure regions, thresholded on device:
    //         LSB is channel 1 pressed, next least significant bit is channel 2, etc.
    async move {
      // If we have no sensors we're currently subscribed to, we'll need to bring up our BLE
      // characteristic subscription.
      if sensors.is_empty() {
        device
          .subscribe(&HardwareSubscribeCmd::new(feature_id, Endpoint::Rx))
          .await?;
        let sender = self.event_stream.clone();
        let mut hardware_stream = device.event_stream();
        let stream_sensors = sensors.clone();
        // If we subscribe successfully, we need to set up our event handler.
        buttplug_core::spawn!("KiirooV21EventHandler", async move {
          while let Ok(info) = hardware_stream.recv().await {
            // If we have no receivers, quit.
            if sender.receiver_count() == 0 || stream_sensors.is_empty() {
              return;
            }
            if let HardwareEvent::Notification(_, endpoint, data) = info {
              if endpoint == Endpoint::Rx {
                if data.len() != 9 {
                  // Maybe not the Kiiroo Pearl 2.1?
                  error!("Kiiroo sensor data not expected length!");
                  continue;
                }
                // Extract our pressure values.
                // Invert analog values so that the value increases with pressure.
                let analog: Vec<i32> = (0..4)
                  .map(|i| {
                    (u16::MAX as i32) - ((data[2 * i] as i32) << 8 | (data[2 * i + 1] as i32))
                  })
                  .collect();
                let digital: Vec<i32> = (0..4).map(|i| ((data[8] as i32) >> i) & 1).collect();
                for ((sensor_index, sensor_type), sensor_data) in (0u32..)
                  .zip([InputType::Pressure, InputType::Button])
                  .zip([analog, digital])
                {
                  if stream_sensors.contains(&sensor_index)
                    && sender
                      .send(
                        InputReadingV4::new(device_index, sensor_index, sensor_type, sensor_data)
                          .into(),
                      )
                      .is_err()
                  {
                    debug!(
                    "Hardware device listener for Kiiroo 2.1 device shut down, returning from task."
                  );
                    return;
                  }
                }
              }
            }
          }
        });
      }
      sensors.insert(feature_index);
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
  ) -> BoxFuture<Result<(), ButtplugDeviceError>> {
    if !self.subscribed_sensors.contains(&feature_index) {
      return future::ready(Ok(())).boxed();
    }
    let sensors = self.subscribed_sensors.clone();
    async move {
      // If we have no sensors we're currently subscribed to, we'll need to end our BLE
      // characteristic subscription.
      sensors.remove(&feature_index);
      if sensors.is_empty() {
        device
          .unsubscribe(&HardwareUnsubscribeCmd::new(feature_id, Endpoint::Rx))
          .await?;
      }
      Ok(())
    }
    .boxed()
  }
  */
}

#[cfg(test)]
mod tests {
  use super::KiirooV21;
  use crate::device::{hardware::HardwareCommand, protocol::ProtocolHandler};
  use uuid::Uuid;

  fn position_packet(protocol: &KiirooV21, position: u32, duration: u32) -> Vec<u8> {
    let cmds = protocol
      .handle_hw_position_with_duration_cmd(0, Uuid::nil(), position, duration)
      .expect("command should be valid");
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
      HardwareCommand::Write(write_cmd) => write_cmd.data().clone(),
      _ => panic!("Expected a write command"),
    }
  }

  #[test]
  fn zero_distance_encodes_zero_speed() {
    let protocol = KiirooV21::default();
    assert_eq!(position_packet(&protocol, 0, 500), vec![0x03, 0x00, 0, 0]);
    let _ = position_packet(&protocol, 50, 500);
    assert_eq!(position_packet(&protocol, 50, 500), vec![0x03, 0x00, 0, 50]);
  }

  #[test]
  fn zero_duration_encodes_max_speed_99() {
    let protocol = KiirooV21::default();
    assert_eq!(position_packet(&protocol, 99, 0), vec![0x03, 0x00, 99, 99]);
  }

  #[test]
  fn normal_speed_strokes_encode_expected_range() {
    let protocol = KiirooV21::default();
    let slow = position_packet(&protocol, 99, 500);
    assert_eq!(slow[0..2], [0x03, 0x00]);
    assert_eq!(slow[3], 99);
    assert!(slow[2] > 0 && slow[2] < 99, "500ms speed was {}", slow[2]);

    let fast = position_packet(&protocol, 0, 250);
    assert_eq!(fast[0..2], [0x03, 0x00]);
    assert_eq!(fast[3], 0);
    assert!(
      fast[2] > slow[2] && fast[2] < 99,
      "250ms speed was {}",
      fast[2]
    );
  }

  #[test]
  fn overspeed_strokes_clamp_speed_byte_to_99() {
    let protocol = KiirooV21::default();
    let mut target = 99;
    for duration in [210, 209, 200, 195, 150, 110] {
      let pkt = position_packet(&protocol, target, duration);
      assert_eq!(pkt[0..2], [0x03, 0x00]);
      assert!(
        pkt[2] <= 99,
        "duration {duration}ms produced out-of-range speed byte {}",
        pkt[2]
      );
      assert_eq!(pkt[2], 99);
      assert_eq!(pkt[3], target as u8);
      target = if target == 99 { 0 } else { 99 };
    }
  }

  #[test]
  fn position_is_clamped_to_99() {
    let protocol = KiirooV21::default();
    let pkt = position_packet(&protocol, 300, 500);
    assert_eq!(pkt[0..2], [0x03, 0x00]);
    assert!(pkt[2] > 0 && pkt[2] <= 99);
    assert_eq!(pkt[3], 99);
  }
}
