// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use std::collections::BTreeMap;

use getset::{CopyGetters, Getters};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::server_device_feature::ServerDeviceFeature;

/// Neutral, protocol-agnostic metadata attached to connected hardware naming the base definition
/// selected by the connector and the device's canonical (hardware-reported) name. A `None`
/// `base_identifier` selects the protocol's default base definition. This value is never persisted
/// and is never part of device identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceDefinitionSelection {
  protocol: String,
  base_identifier: Option<String>,
  canonical_name: String,
}

impl DeviceDefinitionSelection {
  pub fn new(protocol: &str, base_identifier: Option<&str>, canonical_name: &str) -> Self {
    Self {
      protocol: protocol.to_owned(),
      base_identifier: base_identifier.map(str::to_owned),
      canonical_name: canonical_name.to_owned(),
    }
  }

  pub fn protocol(&self) -> &str {
    &self.protocol
  }

  pub fn base_identifier(&self) -> &Option<String> {
    &self.base_identifier
  }

  pub fn canonical_name(&self) -> &str {
    &self.canonical_name
  }
}

#[derive(Debug, Clone, Getters, CopyGetters, Serialize, Deserialize)]
pub struct ServerDeviceDefinition {
  #[getset(get = "pub")]
  /// Given name of the device this instance represents.
  name: String,
  #[getset(get_copy = "pub")]
  id: Uuid,
  #[getset(get_copy = "pub")]
  base_id: Option<Uuid>,
  #[getset(get = "pub")]
  protocol_variant: Option<String>,
  message_gap_ms: Option<u32>,
  #[serde(skip)]
  base_message_gap_ms: Option<u32>,
  #[getset(get = "pub")]
  display_name: Option<String>,
  #[getset(get_copy = "pub")]
  allow: bool,
  #[getset(get_copy = "pub")]
  deny: bool,
  #[getset(get_copy = "pub")]
  index: u32,
  // FEATURES MUST BE A BTREEMAP
  //
  // Older versions of the protocol expect specific ordering, so we need to make sure storage
  // adheres to that since we do a lot of value iteration elsewhere.
  #[getset(get = "pub")]
  features: BTreeMap<u32, ServerDeviceFeature>,
}

impl ServerDeviceDefinition {
  /// The configured gap, falling back to the selected base for user definitions.
  pub fn message_gap_ms(&self) -> Option<u32> {
    self.message_gap_ms.or(self.base_message_gap_ms)
  }

  /// The gap set directly on this definition, excluding inherited values.
  pub fn message_gap_override_ms(&self) -> Option<u32> {
    self.message_gap_ms
  }
}

#[derive(Debug)]
pub struct ServerDeviceDefinitionBuilder {
  def: ServerDeviceDefinition,
}

impl ServerDeviceDefinitionBuilder {
  pub fn new(name: &str, id: &Uuid) -> Self {
    Self {
      def: ServerDeviceDefinition {
        name: name.to_owned(),
        id: *id,
        base_id: None,
        protocol_variant: None,
        message_gap_ms: None,
        base_message_gap_ms: None,
        display_name: None,
        allow: false,
        deny: false,
        index: 0,
        features: BTreeMap::new(),
      },
    }
  }

  // Used to create new user definitions from a base definition.
  pub fn from_base(value: &ServerDeviceDefinition, id: Uuid, with_features: bool) -> Self {
    let mut value = value.clone();
    value.base_message_gap_ms = value.message_gap_ms();
    value.message_gap_ms = None;
    value.base_id = Some(value.id);
    value.id = id;
    if with_features {
      value.features = value
        .features()
        .iter()
        .map(|(index, x)| {
          let feat = x.as_new_user_feature();
          (*index, feat)
        })
        .collect();
    } else {
      value.features = BTreeMap::new();
    }
    ServerDeviceDefinitionBuilder { def: value }
  }

  pub fn from_user(value: &ServerDeviceDefinition) -> Self {
    ServerDeviceDefinitionBuilder { def: value.clone() }
  }

  pub fn id(&mut self, id: Uuid) -> &mut Self {
    self.def.id = id;
    self
  }

  pub fn base_id(&mut self, id: Uuid) -> &mut Self {
    self.def.base_id = Some(id);
    self
  }

  /// Sets the canonical (hardware-reported) device name; display_name is the user override and is set separately.
  pub fn name(&mut self, name: &str) -> &mut Self {
    self.def.name = name.to_owned();
    self
  }

  pub fn display_name(&mut self, name: &Option<String>) -> &mut Self {
    self.def.display_name = name.clone();
    self
  }

  pub fn protocol_variant(&mut self, variant: &str) -> &mut Self {
    self.def.protocol_variant = Some(variant.to_owned());
    self
  }

  pub fn message_gap_ms(&mut self, gap: Option<u32>) -> &mut Self {
    self.def.message_gap_ms = gap;
    self
  }

  pub fn allow(&mut self, allow: bool) -> &mut Self {
    self.def.allow = allow;
    self
  }

  pub fn deny(&mut self, deny: bool) -> &mut Self {
    self.def.deny = deny;
    self
  }

  pub fn index(&mut self, index: u32) -> &mut Self {
    self.def.index = index;
    self
  }

  pub fn add_feature(&mut self, feature: &ServerDeviceFeature) -> &mut Self {
    self.def.features.insert(feature.index(), feature.clone());
    self
  }

  pub fn replace_feature(&mut self, feature: &ServerDeviceFeature) -> &mut Self {
    if let Some((_, f)) = self
      .def
      .features
      .iter_mut()
      .find(|(_, x)| x.id() == feature.id())
    {
      *f = feature.clone();
    }
    self
  }

  pub fn finish(&self) -> ServerDeviceDefinition {
    self.def.clone()
  }
}
