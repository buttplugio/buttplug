// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::{
  errors::ButtplugMessageError,
  message::{ButtplugDeviceMessage, ButtplugMessage, ButtplugMessageValidator},
};
use getset::CopyGetters;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, PartialEq, Eq, Clone, CopyGetters, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
pub struct VorzeA10CycloneCmdV0 {
  #[serde(rename = "Id")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 1)))]
  id: u32,
  #[serde(rename = "DeviceIndex")]
  device_index: u32,
  #[serde(rename = "Speed")]
  #[getset(get_copy = "pub")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 0, max = 99)))]
  speed: u32,
  #[serde(rename = "Clockwise")]
  #[getset(get_copy = "pub")]
  clockwise: bool,
}

impl ButtplugMessage for VorzeA10CycloneCmdV0 {
  fn id(&self) -> u32 {
    self.id
  }
  fn set_id(&mut self, id: u32) {
    self.id = id;
  }
}

impl ButtplugDeviceMessage for VorzeA10CycloneCmdV0 {
  fn device_index(&self) -> u32 {
    self.device_index
  }
  fn set_device_index(&mut self, device_index: u32) {
    self.device_index = device_index;
  }
}

impl VorzeA10CycloneCmdV0 {
  pub fn new(device_index: u32, speed: u32, clockwise: bool) -> Self {
    Self {
      id: 1,
      device_index,
      speed,
      clockwise,
    }
  }
}

impl ButtplugMessageValidator for VorzeA10CycloneCmdV0 {
  fn is_valid(&self) -> Result<(), ButtplugMessageError> {
    self.is_not_system_id(self.id)?;
    if self.speed > 99 {
      Err(ButtplugMessageError::InvalidMessageContents(format!(
        "Speed {} for VorzeA10CycloneCmd is invalid. Speed should be a value between 0.0 and 1.0",
        self.speed
      )))
    } else {
      Ok(())
    }
  }
}
