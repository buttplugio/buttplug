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
use getset::{CopyGetters, Getters};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, PartialEq, Clone, CopyGetters, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
#[getset(get_copy = "pub")]
pub struct VibrateSubcommandV1 {
  #[serde(rename = "Index")]
  index: u32,
  #[serde(rename = "Speed")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 0.0, max = 1.0)))]
  speed: f64,
}

impl VibrateSubcommandV1 {
  pub fn new(index: u32, speed: f64) -> Self {
    Self { index, speed }
  }
}

#[derive(Debug, Default, PartialEq, Clone, Getters, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
pub struct VibrateCmdV1 {
  #[serde(rename = "Id")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 1)))]
  id: u32,
  #[serde(rename = "DeviceIndex")]
  device_index: u32,
  #[serde(rename = "Speeds")]
  #[getset(get = "pub")]
  #[cfg_attr(feature = "schema-gen", schemars(length(min = 1)))]
  speeds: Vec<VibrateSubcommandV1>,
}

impl ButtplugMessage for VibrateCmdV1 {
  fn id(&self) -> u32 {
    self.id
  }
  fn set_id(&mut self, id: u32) {
    self.id = id;
  }
}

impl ButtplugDeviceMessage for VibrateCmdV1 {
  fn device_index(&self) -> u32 {
    self.device_index
  }
  fn set_device_index(&mut self, device_index: u32) {
    self.device_index = device_index;
  }
}

impl VibrateCmdV1 {
  pub fn new(device_index: u32, speeds: Vec<VibrateSubcommandV1>) -> Self {
    Self {
      id: 1,
      device_index,
      speeds,
    }
  }
}

impl ButtplugMessageValidator for VibrateCmdV1 {
  fn is_valid(&self) -> Result<(), ButtplugMessageError> {
    self.is_not_system_id(self.id)?;
    if self.speeds.is_empty() {
      return Err(ButtplugMessageError::InvalidMessageContents(
        "VibrateCmd must contain at least one speed subcommand.".to_owned(),
      ));
    }
    for speed in &self.speeds {
      self.is_in_command_range(speed.speed, format!("Speed {} for VibrateCmd index {} is invalid. Speed should be a value between 0.0 and 1.0", speed.speed, speed.index))?;
    }
    Ok(())
  }
}
