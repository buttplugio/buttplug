// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use async_trait::async_trait;
use uuid::{Uuid, uuid};

use buttplug_core::{errors::ButtplugDeviceError, message::OutputType};

use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareWriteCmd},
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    ProtocolKeepaliveStrategy,
    generic_protocol_initializer_setup,
  },
};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use std::sync::{
  Arc,
  atomic::{AtomicU8, Ordering},
};

const SVAKOM_V6_VIBRATOR_UUID: Uuid = uuid!("4cf33d95-a3d1-4ed4-9ac6-9ba6d6ccb091");

generic_protocol_initializer_setup!(SvakomV6, "svakom-v6");

#[derive(Default)]
pub struct SvakomV6Initializer {}

#[async_trait]
impl ProtocolInitializer for SvakomV6Initializer {
  async fn initialize(
    &mut self,
    _: Arc<Hardware>,
    def: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let num_vibrators = def
      .features()
      .values()
      .filter(|x| x.contains_output(OutputType::Vibrate))
      .count() as u8;
    Ok(Arc::new(SvakomV6::new(num_vibrators)))
  }
}

#[derive(Default)]
pub struct SvakomV6 {
  num_vibrators: u8,
  last_vibrator_speeds: [AtomicU8; 3],
}

impl SvakomV6 {
  fn new(num_vibrators: u8) -> Self {
    Self {
      num_vibrators,
      ..Default::default()
    }
  }
}

impl ProtocolHandler for SvakomV6 {
  fn keepalive_strategy(&self) -> ProtocolKeepaliveStrategy {
    ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy
  }

  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    feature_id: uuid::Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.last_vibrator_speeds[feature_index as usize].store(speed as u8, Ordering::Relaxed);
    if feature_index < 2 {
      let vibe1 = self.last_vibrator_speeds[0].load(Ordering::Relaxed);
      let vibe2 = self.last_vibrator_speeds[1].load(Ordering::Relaxed);
      Ok(vec![
        HardwareWriteCmd::new(
          &[SVAKOM_V6_VIBRATOR_UUID],
          Endpoint::Tx,
          [
            0x55,
            0x03,
            if self.num_vibrators == 1 || (vibe1 > 0 && vibe2 > 0) || vibe1 == vibe2 {
              0x00
            } else if vibe1 > 0 {
              0x01
            } else {
              0x02
            },
            0x00,
            if vibe1 == vibe2 && vibe1 == 0 {
              0x00
            } else {
              0x01
            },
            { vibe1.max(vibe2) },
            0x00,
          ]
          .to_vec(),
          false,
        )
        .into(),
      ])
    } else {
      let vibe3 = self.last_vibrator_speeds[2].load(Ordering::Relaxed);
      Ok(vec![
        HardwareWriteCmd::new(
          &[feature_id],
          Endpoint::Tx,
          [
            0x55,
            0x07,
            0x00,
            0x00,
            if vibe3 == 0 { 0x00 } else { 0x01 },
            { vibe3 },
            0x00,
          ]
          .to_vec(),
          false,
        )
        .into(),
      ])
    }
  }

  fn handle_output_constrict_cmd(
    &self,
    _feature_index: u32,
    feature_id: uuid::Uuid,
    level: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        [0x55, 0x09, 0x00, 0x00, level as u8, 0x00, 0x00].to_vec(),
        false,
      )
      .into(),
    ])
  }

  fn handle_output_rotate_cmd(
    &self,
    _feature_index: u32,
    feature_id: uuid::Uuid,
    speed: i32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let speed = speed.unsigned_abs() as u8;
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        [
          0x55,
          0x14,
          0x00,
          0x00,
          if speed == 0 { 0x00 } else { 0x01 },
          speed,
          0x00,
        ]
        .to_vec(),
        false,
      )
      .into(),
    ])
  }

  fn handle_output_led_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    level: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        [
          0x55,
          0xa0,
          if level == 0 { 0x02 } else { 0x01 },
          level as u8,
          0x00,
          0x00,
          0x00,
        ]
        .to_vec(),
        false,
      )
      .into(),
    ])
  }

  fn handle_output_oscillate_cmd(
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
          0x55,
          0x08,
          0x00,
          0x00,
          if speed == 0 { 0x00 } else { 0x01 },
          speed as u8,
          0x00,
        ]
        .to_vec(),
        false,
      )
      .into(),
    ])
  }
}
