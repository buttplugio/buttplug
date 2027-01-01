// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use tokio::select;
use tokio::sync::broadcast::{self, error::RecvError};
use uuid::{Uuid, uuid};

use futures_util::future::BoxFuture;
use futures_util::{FutureExt, future};

use buttplug_core::errors::ButtplugDeviceError;
use buttplug_core::message::{InputReadingV4, InputType, InputTypeReading, InputValue};
use buttplug_core::util::async_manager;
use buttplug_server_device_config::Endpoint;

use buttplug_server_device_config::{
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};

use crate::device::{
  hardware::{
    Hardware,
    HardwareCommand,
    HardwareEvent,
    HardwareSubscribeCmd,
    HardwareUnsubscribeCmd,
    HardwareWriteCmd,
  },
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    generic_protocol_initializer_setup,
  },
};

static KEY_TAB: [[u32; 12]; 4] = [
  [0, 24, 152, 247, 165, 61, 13, 41, 37, 80, 68, 70],
  [0, 69, 110, 106, 111, 120, 32, 83, 45, 49, 46, 55],
  [0, 101, 120, 32, 84, 111, 121, 115, 10, 142, 157, 163],
  [0, 197, 214, 231, 248, 10, 50, 32, 111, 98, 13, 10],
];

fn get_tab_key(r: usize, t: usize) -> u32 {
  let e = 3 & r;
  KEY_TAB[e][t]
}

fn encrypt(data: Vec<u32>) -> Vec<u32> {
  let mut new_data = vec![data[0]];
  for i in 1..data.len() {
    let a = get_tab_key(new_data[i - 1] as usize, i);
    let u = (a ^ data[0] ^ data[i]) + a;
    new_data.push(u);
  }
  new_data
}

fn send_bytes(data: Vec<u32>) -> Vec<u8> {
  let mut new_data = vec![35];
  new_data.extend(data);
  new_data.push(new_data.iter().sum());
  let mut uint8_array: Vec<u8> = Vec::new();
  for value in encrypt(new_data) {
    uint8_array.push(value as u8);
  }
  uint8_array
}

const GALAKU_PROTOCOL_UUID: Uuid = uuid!("766d15d5-0f43-4768-a73a-96ff48bc389e");
const GALAKU_BATTERY_TIMEOUT: Duration = Duration::from_secs(5);
generic_protocol_initializer_setup!(Galaku, "galaku");

#[derive(Default)]
pub struct GalakuInitializer {}

#[async_trait]
impl ProtocolInitializer for GalakuInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    def: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let mut protocol = Galaku {
      is_caiping_pump_device: false,
      ..Default::default()
    };
    if hardware.name() == "AC695X_1(BLE)" {
      protocol.is_caiping_pump_device = true;
    }
    for _ in 0..def.features().values().filter(|f| f.has_output()).count() {
      protocol.speeds.push(AtomicU8::new(0));
    }
    Ok(Arc::new(protocol))
  }
}

#[derive(Default)]
pub struct Galaku {
  is_caiping_pump_device: bool,
  speeds: Vec<AtomicU8>,
}

impl Galaku {
  fn handle_local_output_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    if self.speeds.len() == 1 {
      if self.is_caiping_pump_device {
        let data: Vec<u8> = vec![
          0xAA,
          1,
          10,
          3,
          speed as u8,
          if speed == 0 { 0 } else { 1 },
          0,
          0,
          0,
          0,
          0,
          0,
          0,
          0,
          0,
          0,
        ];
        Ok(vec![
          HardwareWriteCmd::new(&[GALAKU_PROTOCOL_UUID], Endpoint::Tx, data, false).into(),
        ])
      } else {
        let data = vec![90, 0, 0, 1, 49, speed, 0, 0, 0, 0];

        Ok(vec![
          HardwareWriteCmd::new(
            &[GALAKU_PROTOCOL_UUID],
            Endpoint::Tx,
            send_bytes(data),
            false,
          )
          .into(),
        ])
      }
    } else {
      if feature_index < self.speeds.len() as u32 {
        self.speeds[feature_index as usize].store(speed as u8, Ordering::Relaxed);
      } else {
        error!(
          "Tried to set value on out-of-bounds index {} (size {})",
          feature_index,
          self.speeds.len()
        );
      }

      let data: Vec<u32> = vec![
        90,
        0,
        0,
        1,
        64,
        3,
        self.speeds[0].load(Ordering::Relaxed) as u32,
        self.speeds[1].load(Ordering::Relaxed) as u32,
        0,
        0,
      ];
      Ok(vec![
        HardwareWriteCmd::new(
          &[GALAKU_PROTOCOL_UUID],
          Endpoint::Tx,
          send_bytes(data),
          false,
        )
        .into(),
      ])
    }
  }
}

impl ProtocolHandler for Galaku {
  fn handle_output_oscillate_cmd(
    &self,
    feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.handle_local_output_cmd(feature_index, feature_id, speed)
  }
  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.handle_local_output_cmd(feature_index, feature_id, speed)
  }
  fn handle_output_constrict_cmd(
    &self,
    feature_index: u32,
    feature_id: Uuid,
    level: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.handle_local_output_cmd(feature_index, feature_id, level)
  }

  fn handle_input_subscribe_cmd(
    &self,
    _device_index: u32,
    device: Arc<Hardware>,
    _feature_index: u32,
    feature_id: Uuid,
    sensor_type: InputType,
  ) -> BoxFuture<'_, Result<(), ButtplugDeviceError>> {
    match sensor_type {
      InputType::Battery => {
        async move {
          device
            .subscribe(&HardwareSubscribeCmd::new(
              feature_id,
              Endpoint::RxBLEBattery,
            ))
            .await?;
          Ok(())
        }
      }
      .boxed(),
      _ => future::ready(Err(ButtplugDeviceError::UnhandledCommand(
        "Command not implemented for this sensor".to_string(),
      )))
      .boxed(),
    }
  }

  fn handle_input_unsubscribe_cmd(
    &self,
    device: Arc<Hardware>,
    _feature_index: u32,
    feature_id: Uuid,
    sensor_type: InputType,
  ) -> BoxFuture<'_, Result<(), ButtplugDeviceError>> {
    match sensor_type {
      InputType::Battery => {
        async move {
          device
            .unsubscribe(&HardwareUnsubscribeCmd::new(
              feature_id,
              Endpoint::RxBLEBattery,
            ))
            .await?;
          Ok(())
        }
      }
      .boxed(),
      _ => future::ready(Err(ButtplugDeviceError::UnhandledCommand(
        "Command not implemented for this sensor".to_string(),
      )))
      .boxed(),
    }
  }

  fn handle_battery_level_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
  ) -> BoxFuture<'_, Result<InputReadingV4, ButtplugDeviceError>> {
    let data: Vec<u32> = vec![90, 0, 0, 1, 19, 0, 0, 0, 0, 0];
    let device_notification_receiver = device.event_stream();
    async move {
      device
        .subscribe(&HardwareSubscribeCmd::new(
          feature_id,
          Endpoint::RxBLEBattery,
        ))
        .await?;
      device
        .write_value(&HardwareWriteCmd::new(
          &[feature_id],
          Endpoint::Tx,
          send_bytes(data),
          true,
        ))
        .await?;
      let level = read_battery_reply(device_notification_receiver, GALAKU_BATTERY_TIMEOUT).await?;
      Ok(InputReadingV4::new(
        device_index,
        feature_index,
        InputTypeReading::Battery(InputValue::new(level)),
      ))
    }
    .boxed()
  }
}

async fn read_battery_reply(
  mut device_notification_receiver: broadcast::Receiver<HardwareEvent>,
  timeout: Duration,
) -> Result<u8, ButtplugDeviceError> {
  let deadline = async_manager::sleep(timeout);
  tokio::pin!(deadline);
  loop {
    let event = select! {
      biased;
      _ = &mut deadline => {
        warn!("Galaku Device timed out while getting Battery info.");
        return Err(ButtplugDeviceError::ProtocolSpecificError(
          "Galaku".to_owned(),
          "Galaku Device timed out while getting Battery info.".to_owned(),
        ));
      }
      event = device_notification_receiver.recv() => event,
    };
    match event {
      Ok(HardwareEvent::Notification(_, endpoint, data)) => {
        if endpoint != Endpoint::RxBLEBattery {
          continue;
        }
        let level = decrypt_battery_level(&data).ok_or_else(|| {
          ButtplugDeviceError::ProtocolSpecificError(
            "Galaku".to_owned(),
            "Invalid Galaku battery reply".to_owned(),
          )
        })?;
        return Ok(level);
      }
      Ok(HardwareEvent::Disconnected(_)) | Err(RecvError::Closed) => {
        return Err(ButtplugDeviceError::ProtocolSpecificError(
          "Galaku".to_owned(),
          "Galaku Device disconnected while getting Battery info.".to_owned(),
        ));
      }
      Err(RecvError::Lagged(skipped)) => {
        warn!(
          "Galaku lagged {} events while getting Battery info.",
          skipped
        );
      }
    }
  }
}

fn decrypt_battery_level(packet: &[u8]) -> Option<u8> {
  let mut decoded = [0u8; 12];
  if packet.len() != decoded.len() {
    return None;
  }
  decoded[0] = packet[0];
  for i in 1..decoded.len() {
    let key = get_tab_key(packet[i - 1] as usize, i) as u8;
    decoded[i] = packet[i].wrapping_sub(key) ^ packet[0] ^ key;
  }
  let checksum = decoded[..11].iter().copied().fold(0u8, u8::wrapping_add);
  (decoded[1..4] == [0xa0, 0xb1, 1] && decoded[4] <= 100 && checksum == decoded[11])
    .then_some(decoded[4])
}

#[cfg(test)]
mod tests {
  use super::{Galaku, decrypt_battery_level, encrypt, read_battery_reply};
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
  use futures_util::{FutureExt, future, future::BoxFuture};
  use std::{sync::Arc, time::Duration};
  use tokio::sync::broadcast;
  use uuid::Uuid;

  struct MockBatteryHardware {
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl HardwareInternal for MockBatteryHardware {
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

  fn encode_battery_reply(seed: u8, header: [u8; 3], level: u8) -> [u8; 12] {
    let mut plain = [
      seed, header[0], header[1], header[2], level, 0, 0, 0, 0, 0x81, 0, 0,
    ];
    plain[11] = plain[..11].iter().copied().fold(0u8, u8::wrapping_add);
    let encrypted: Vec<u8> = encrypt(plain.into_iter().map(u32::from).collect())
      .into_iter()
      .map(|v| v as u8)
      .collect();
    encrypted.try_into().unwrap()
  }

  #[test]
  fn battery_full_charge_replies() {
    for packet in [
      [
        0x07, 0x27, 0x36, 0x46, 0x8b, 0x17, 0x67, 0x47, 0xd7, 0x46, 0x37, 0x3d,
      ],
      [
        0x63, 0xcb, 0xda, 0x62, 0xa7, 0x73, 0x83, 0x63, 0x7b, 0xe2, 0x9b, 0xfd,
      ],
    ] {
      assert_eq!(decrypt_battery_level(&packet), Some(100));
      let mut corrupt = packet;
      corrupt[11] ^= 1;
      assert_eq!(decrypt_battery_level(&corrupt), None);
      assert_eq!(decrypt_battery_level(&packet[..11]), None);
    }
  }

  #[test]
  fn battery_round_trip_and_validation() {
    for (seed, level) in [(0x00, 0), (0x23, 50), (0xff, 100)] {
      let packet = encode_battery_reply(seed, [0xa0, 0xb1, 0x01], level);
      assert_eq!(decrypt_battery_level(&packet), Some(level));
    }

    assert_eq!(decrypt_battery_level(&[]), None);
    assert_eq!(decrypt_battery_level(&[0u8; 13]), None);

    let bad_header = encode_battery_reply(0x07, [0xa0, 0xb2, 0x01], 50);
    assert_eq!(decrypt_battery_level(&bad_header), None);

    let out_of_range = encode_battery_reply(0x07, [0xa0, 0xb1, 0x01], 101);
    assert_eq!(decrypt_battery_level(&out_of_range), None);
  }

  #[tokio::test]
  async fn battery_level_cmd_recovers_from_lagged_stream() {
    let (event_sender, _) = broadcast::channel(2);
    let hw = Arc::new(Hardware::new(
      "Galaku",
      "test-galaku-addr",
      &[Endpoint::Tx, Endpoint::RxBLEBattery],
      &None,
      false,
      Box::new(MockBatteryHardware {
        event_sender: event_sender.clone(),
      }),
    ));
    let protocol = Galaku::default();
    let fut = protocol.handle_battery_level_cmd(0, hw, 0, Uuid::nil());

    let _ = event_sender.send(HardwareEvent::Notification(
      "test-galaku-addr".to_owned(),
      Endpoint::Tx,
      vec![0],
    ));
    let _ = event_sender.send(HardwareEvent::Notification(
      "test-galaku-addr".to_owned(),
      Endpoint::Tx,
      vec![1],
    ));
    let battery_packet = encode_battery_reply(0x23, [0xa0, 0xb1, 0x01], 75).to_vec();
    let _ = event_sender.send(HardwareEvent::Notification(
      "test-galaku-addr".to_owned(),
      Endpoint::RxBLEBattery,
      battery_packet,
    ));

    let reading = fut.await.expect("battery read should succeed after lag");
    assert_eq!(
      reading,
      InputReadingV4::new(0, 0, InputTypeReading::Battery(InputValue::new(75)))
    );
  }

  #[tokio::test]
  async fn battery_reply_times_out_when_reply_dropped_by_lag() {
    let (tx, rx) = broadcast::channel(2);
    let battery_packet = encode_battery_reply(0x23, [0xa0, 0xb1, 0x01], 75).to_vec();
    tx.send(HardwareEvent::Notification(
      "test-galaku-addr".to_owned(),
      Endpoint::RxBLEBattery,
      battery_packet,
    ))
    .unwrap();
    for b in [0u8, 1u8] {
      tx.send(HardwareEvent::Notification(
        "test-galaku-addr".to_owned(),
        Endpoint::Tx,
        vec![b],
      ))
      .unwrap();
    }

    let err = read_battery_reply(rx, Duration::from_millis(20)).await;
    assert!(matches!(
      err,
      Err(ButtplugDeviceError::ProtocolSpecificError(proto, reason))
        if proto == "Galaku" && reason.contains("timed out")
    ));
  }
}
