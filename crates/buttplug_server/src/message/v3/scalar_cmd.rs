// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::{
  errors::ButtplugMessageError,
  message::{ButtplugDeviceMessage, ButtplugMessage, ButtplugMessageValidator, OutputType},
};
use getset::{CopyGetters, Getters};
use serde::{Deserialize, Serialize};

/// Generic command for setting a level (single magnitude value) of a device feature.
#[derive(Debug, PartialEq, Clone, CopyGetters, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
#[getset(get_copy = "pub")]
pub struct ScalarSubcommandV3 {
  #[serde(rename = "Index")]
  index: u32,
  #[serde(rename = "Scalar")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 0.0, max = 1.0)))]
  scalar: f64,
  #[serde(rename = "ActuatorType")]
  actuator_type: OutputType,
}

impl ScalarSubcommandV3 {
  pub fn new(index: u32, scalar: f64, actuator_type: OutputType) -> Self {
    Self {
      index,
      scalar,
      actuator_type,
    }
  }
}

#[derive(Debug, Default, PartialEq, Clone, Getters, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
pub struct ScalarCmdV3 {
  #[serde(rename = "Id")]
  #[cfg_attr(feature = "schema-gen", schemars(range(min = 1)))]
  id: u32,
  #[serde(rename = "DeviceIndex")]
  device_index: u32,
  #[serde(rename = "Scalars")]
  #[getset(get = "pub")]
  #[cfg_attr(feature = "schema-gen", schemars(length(min = 1)))]
  scalars: Vec<ScalarSubcommandV3>,
}

impl ScalarCmdV3 {
  pub fn new(device_index: u32, scalars: Vec<ScalarSubcommandV3>) -> Self {
    Self {
      id: 1,
      device_index,
      scalars,
    }
  }
}

impl ButtplugMessage for ScalarCmdV3 {
  fn id(&self) -> u32 {
    self.id
  }
  fn set_id(&mut self, id: u32) {
    self.id = id;
  }
}

impl ButtplugDeviceMessage for ScalarCmdV3 {
  fn device_index(&self) -> u32 {
    self.device_index
  }
  fn set_device_index(&mut self, device_index: u32) {
    self.device_index = device_index;
  }
}

impl ButtplugMessageValidator for ScalarCmdV3 {
  fn is_valid(&self) -> Result<(), ButtplugMessageError> {
    self.is_not_system_id(self.id)?;
    if self.scalars.is_empty() {
      return Err(ButtplugMessageError::InvalidMessageContents(
        "ScalarCmd must contain at least one scalar subcommand.".to_owned(),
      ));
    }
    for level in &self.scalars {
      self.is_in_command_range(
        level.scalar,
        format!(
          "Level {} for ScalarCmd index {} is invalid. Level should be a value between 0.0 and 1.0",
          level.scalar, level.index
        ),
      )?;
    }
    Ok(())
  }
}
