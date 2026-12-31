// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use getset::{CopyGetters, Getters, MutGetters};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ButtplugDeviceConfigError, ServerDeviceDefinition, ServerDeviceDefinitionBuilder};

use super::feature::{ConfigBaseDeviceFeature, ConfigUserDeviceFeature};

#[derive(Debug, Clone, Getters, CopyGetters, Serialize, Deserialize)]
pub struct ConfigBaseDeviceDefinition {
  #[getset(get = "pub")]
  identifier: Option<Vec<String>>,
  #[getset(get = "pub")]
  /// Given name of the device this instance represents.
  name: String,
  #[getset(get_copy = "pub")]
  id: Uuid,
  #[getset(get = "pub")]
  protocol_variant: Option<String>,
  #[getset(get_copy = "pub")]
  message_gap_ms: Option<u32>,
  #[getset(get = "pub")]
  features: Option<Vec<ConfigBaseDeviceFeature>>,
}

impl ConfigBaseDeviceDefinition {
  /// Consume `self` (a device-specific config) and fill any unset optional fields from
  /// `defaults` (the protocol-level defaults). `self` always wins; defaults are only used where
  /// `self` has `None`.
  pub fn with_defaults(self, defaults: Option<&ConfigBaseDeviceDefinition>) -> Self {
    Self {
      identifier: self.identifier,
      name: self.name,
      id: self.id,
      protocol_variant: self
        .protocol_variant
        .or_else(|| defaults.and_then(|d| d.protocol_variant.clone())),
      message_gap_ms: self
        .message_gap_ms
        .or_else(|| defaults.and_then(|d| d.message_gap_ms)),
      features: self
        .features
        .or_else(|| defaults.and_then(|d| d.features.clone())),
    }
  }
}

impl From<ConfigBaseDeviceDefinition> for ServerDeviceDefinition {
  fn from(val: ConfigBaseDeviceDefinition) -> Self {
    let mut builder = ServerDeviceDefinitionBuilder::new(&val.name, &val.id);
    if let Some(variant) = val.protocol_variant {
      builder.protocol_variant(&variant);
    }
    if let Some(gap) = val.message_gap_ms {
      builder.message_gap_ms(Some(gap));
    }
    if let Some(features) = val.features {
      for feature in features {
        builder.add_feature(&feature.into());
      }
    }
    builder.finish()
  }
}

#[derive(Serialize, Deserialize, Debug, Getters, CopyGetters, Default, Clone, MutGetters)]
pub struct ConfigUserDeviceCustomization {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[getset(get = "pub")]
  display_name: Option<String>,
  #[serde(default)]
  #[getset(get_copy = "pub")]
  allow: bool,
  #[serde(default)]
  #[getset(get_copy = "pub")]
  deny: bool,
  #[getset(get_copy = "pub", get_mut = "pub")]
  index: u32,
  #[getset(get_copy = "pub")]
  #[serde(default, skip_serializing_if = "Option::is_none")]
  message_gap_ms: Option<u32>,
}

impl From<&ServerDeviceDefinition> for ConfigUserDeviceCustomization {
  fn from(value: &ServerDeviceDefinition) -> Self {
    Self {
      display_name: value.display_name().clone(),
      allow: value.allow(),
      deny: value.deny(),
      index: value.index(),
      message_gap_ms: value.message_gap_override_ms(),
    }
  }
}

#[derive(Debug, Clone, Getters, MutGetters, Serialize, Deserialize, CopyGetters)]
pub struct ConfigUserDeviceDefinition {
  #[getset(get_copy = "pub")]
  id: Uuid,
  #[getset(get_copy = "pub")]
  base_id: Uuid,
  #[getset(get = "pub")]
  /// Message attributes for this device instance.
  #[getset(get = "pub", get_mut = "pub")]
  features: Vec<ConfigUserDeviceFeature>,
  #[getset(get = "pub", get_mut = "pub")]
  /// Per-user configurations specific to this device instance.
  user_config: ConfigUserDeviceCustomization,
}

impl ConfigUserDeviceDefinition {
  pub fn build_from_base_definition(
    &self,
    base: &ServerDeviceDefinition,
  ) -> Result<ServerDeviceDefinition, ButtplugDeviceConfigError> {
    let inherit_features = self.features.is_empty();
    let mut builder = ServerDeviceDefinitionBuilder::from_base(base, self.id, inherit_features);
    builder.display_name(&self.user_config.display_name);
    builder.message_gap_ms(self.user_config.message_gap_ms);
    self.user_config.allow.then(|| builder.allow(true));
    self.user_config.deny.then(|| builder.deny(true));
    builder.index(self.user_config.index);
    if !inherit_features && self.features().len() != base.features().len() {
      return Err(ButtplugDeviceConfigError::UserFeatureMismatch);
    }
    for feature in self.features() {
      if let Some(base_feature) = base
        .features()
        .values()
        .find(|x| x.id() == feature.base_id())
      {
        builder.add_feature(&feature.with_base_feature(base_feature)?);
      } else {
        return Err(ButtplugDeviceConfigError::UserFeatureMismatch);
      }
    }
    Ok(builder.finish())
  }
}

impl TryFrom<&ServerDeviceDefinition> for ConfigUserDeviceDefinition {
  type Error = ButtplugDeviceConfigError;

  fn try_from(value: &ServerDeviceDefinition) -> Result<Self, Self::Error> {
    Ok(Self {
      id: value.id(),
      base_id: value
        .base_id()
        .ok_or(ButtplugDeviceConfigError::MissingBaseId)?,
      features: value
        .features()
        .values()
        .map(|x| x.try_into())
        .collect::<Result<Vec<_>, _>>()?,
      user_config: value.into(),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn user_config_only_saves_explicit_message_gaps() {
    let base = ServerDeviceDefinitionBuilder::new("base", &Uuid::new_v4())
      .message_gap_ms(Some(20))
      .finish();
    for gap in [None, Some(0), Some(20), Some(42)] {
      let user = ServerDeviceDefinitionBuilder::from_base(&base, Uuid::new_v4(), true)
        .message_gap_ms(gap)
        .finish();
      let saved =
        serde_json::to_value(ConfigUserDeviceDefinition::try_from(&user).unwrap()).unwrap();
      assert_eq!(
        saved["user_config"].get("message_gap_ms"),
        gap.map(serde_json::Value::from).as_ref()
      );
      let loaded: ConfigUserDeviceDefinition = serde_json::from_value(saved).unwrap();
      let restored = loaded.build_from_base_definition(&base).unwrap();
      assert_eq!(restored.message_gap_ms(), gap.or(Some(20)));
      assert_eq!(restored.message_gap_override_ms(), gap);
    }
  }
}
