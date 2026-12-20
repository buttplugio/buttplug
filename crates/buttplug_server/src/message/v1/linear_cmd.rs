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

/// Move device to a certain position in a certain amount of time
#[derive(Debug, PartialEq, Clone, CopyGetters, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
#[getset(get_copy = "pub")]
pub struct VectorSubcommandV1 {
  #[serde(rename = "Index")]
  index: u32,
  #[serde(rename = "Duration")]
  duration: u32,
  #[serde(rename = "Position")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 0.0, max = 1.0)))]
  position: f64,
}

impl VectorSubcommandV1 {
  pub fn new(index: u32, duration: u32, position: f64) -> Self {
    Self {
      index,
      duration,
      position,
    }
  }
}

#[derive(Debug, PartialEq, Clone, Getters, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
pub struct LinearCmdV1 {
  #[serde(rename = "Id")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 1)))]
  id: u32,
  #[serde(rename = "DeviceIndex")]
  device_index: u32,
  #[serde(rename = "Vectors")]
  #[getset(get = "pub")]
  #[cfg_attr(feature = "schema-gen", schemars(length(min = 1)))]
  vectors: Vec<VectorSubcommandV1>,
}

impl LinearCmdV1 {
  pub fn new(device_index: u32, vectors: Vec<VectorSubcommandV1>) -> Self {
    Self {
      id: 1,
      device_index,
      vectors,
    }
  }
}

impl ButtplugMessage for LinearCmdV1 {
  fn id(&self) -> u32 {
    self.id
  }
  fn set_id(&mut self, id: u32) {
    self.id = id;
  }
}

impl ButtplugDeviceMessage for LinearCmdV1 {
  fn device_index(&self) -> u32 {
    self.device_index
  }
  fn set_device_index(&mut self, device_index: u32) {
    self.device_index = device_index;
  }
}

impl ButtplugMessageValidator for LinearCmdV1 {
  fn is_valid(&self) -> Result<(), ButtplugMessageError> {
    self.is_not_system_id(self.id)?;
    if self.vectors.is_empty() {
      return Err(ButtplugMessageError::InvalidMessageContents(
        "LinearCmd must contain at least one vector subcommand.".to_owned(),
      ));
    }
    for vec in &self.vectors {
      self.is_in_command_range(
        vec.position,
        format!(
          "VectorSubcommand position {} for index {} is invalid, should be between 0.0 and 1.0",
          vec.position, vec.index
        ),
      )?;
    }
    Ok(())
  }
}
