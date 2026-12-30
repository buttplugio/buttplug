// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

mod base;
mod device;
mod feature;
pub(crate) use feature::ConfigUserDeviceFeature;
mod protocol;
mod user;

pub use user::{
  SimulatedDeviceArchetype,
  SimulatedDeviceConfigEntry,
  SimulatedDeviceFeatureSummary,
};

use base::BaseConfigFile;

use crate::device_config_file::{
  device::ConfigBaseDeviceDefinition,
  protocol::ProtocolDefinition,
  user::{UserConfigDefinition, UserConfigFile, UserDeviceConfigPair},
};

use super::{
  BaseDeviceIdentifier,
  DeviceConfigurationManager,
  DeviceConfigurationManagerBuilder,
  ServerDeviceDefinition,
};
use buttplug_core::{
  errors::{ButtplugDeviceError, ButtplugError},
  util::json::JSONValidator,
};
use dashmap::DashMap;
use getset::CopyGetters;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fmt::Display, sync::Arc};

pub static DEVICE_CONFIGURATION_JSON: &str =
  include_str!("../../build-config/buttplug-device-config-v5.json");
static DEVICE_CONFIGURATION_JSON_SCHEMA: &str =
  include_str!("../../device-config/buttplug-device-config-schema-v5.json");

#[derive(Deserialize, Serialize, Debug, CopyGetters, Clone, Copy)]
#[getset(get_copy = "pub", get_mut = "pub")]
struct ConfigVersion {
  pub major: u32,
  pub minor: u32,
}

impl Display for ConfigVersion {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}.{}", self.major, self.minor)
  }
}

trait ConfigVersionGetter {
  fn version(&self) -> ConfigVersion;
}

fn get_internal_config_version() -> ConfigVersion {
  let config: BaseConfigFile = serde_json::from_str(DEVICE_CONFIGURATION_JSON)
    .expect("If this fails, the whole library goes with it.");
  config.version()
}

fn load_protocol_config_from_json<'a, T>(
  config_str: &'a str,
  skip_version_check: bool,
) -> Result<T, ButtplugDeviceError>
where
  T: ConfigVersionGetter + Deserialize<'a>,
{
  let config_validator = JSONValidator::new(DEVICE_CONFIGURATION_JSON_SCHEMA);
  match config_validator.validate(config_str) {
    Ok(_) => match serde_json::from_str::<T>(config_str) {
      Ok(protocol_config) => {
        let internal_config_version = get_internal_config_version();
        if !skip_version_check && protocol_config.version().major != internal_config_version.major {
          Err(ButtplugDeviceError::DeviceConfigurationError(format!(
            "Device configuration file major version {} is different than internal major version {}. Cannot load external files that do not have matching major version numbers.",
            protocol_config.version(),
            internal_config_version
          )))
        } else {
          Ok(protocol_config)
        }
      }
      Err(err) => Err(ButtplugDeviceError::DeviceConfigurationError(format!(
        "{err}"
      ))),
    },
    Err(err) => Err(ButtplugDeviceError::DeviceConfigurationError(format!(
      "{err}"
    ))),
  }
}

fn load_main_config(
  main_config_str: &Option<String>,
  skip_version_check: bool,
) -> Result<
  (
    DeviceConfigurationManagerBuilder,
    HashMap<String, ConfigBaseDeviceDefinition>,
  ),
  ButtplugDeviceError,
> {
  if main_config_str.is_some() {
    info!("Loading from custom base device configuration...")
  } else {
    info!("Loading from internal base device configuration...")
  }
  // Start by loading the main config
  let main_config = load_protocol_config_from_json::<BaseConfigFile>(
    main_config_str
      .as_ref()
      .unwrap_or(&DEVICE_CONFIGURATION_JSON.to_owned()),
    skip_version_check,
  )?;

  info!("Loaded config version {:?}", main_config.version());

  let mut dcm_builder = DeviceConfigurationManagerBuilder::default();
  let mut protocol_defaults = HashMap::new();

  for (protocol_name, protocol_def) in main_config.protocols().clone().unwrap_or_default() {
    if let Some(specifiers) = protocol_def.communication() {
      dcm_builder.communication_specifier(&protocol_name, specifiers);
    }

    let mut default = None;
    if let Some(features) = protocol_def.defaults() {
      default = Some(features.clone());
      protocol_defaults.insert(protocol_name.clone(), features.clone());
      dcm_builder.base_device_definition(
        &BaseDeviceIdentifier::new_default(&protocol_name),
        Arc::new(ServerDeviceDefinition::from(features.clone())),
      );
    }

    for config in protocol_def.configurations() {
      if let Some(idents) = config.identifier() {
        let definition: Arc<ServerDeviceDefinition> =
          Arc::new(config.clone().with_defaults(default.as_ref()).into());
        for config_ident in idents {
          let ident = BaseDeviceIdentifier::new_with_identifier(&protocol_name, config_ident);
          dcm_builder.base_device_definition(&ident, definition.clone());
        }
      }
    }
  }

  Ok((dcm_builder, protocol_defaults))
}

fn load_user_config(
  user_config_str: &str,
  skip_version_check: bool,
  protocol_defaults: &HashMap<String, ConfigBaseDeviceDefinition>,
  dcm_builder: &mut DeviceConfigurationManagerBuilder,
) -> Result<(), ButtplugDeviceError> {
  info!("Loading user configuration from string.");
  let user_config_file =
    load_protocol_config_from_json::<UserConfigFile>(user_config_str, skip_version_check)?;

  if user_config_file.user_configs().is_none() {
    info!("No user configurations provided in user config.");
    return Ok(());
  }

  let user_config = user_config_file
    .user_configs()
    .clone()
    .expect("Just checked validity");

  for (protocol_name, protocol_def) in user_config.protocols().clone().unwrap_or_default() {
    if let Some(specifiers) = protocol_def.communication() {
      dcm_builder.user_communication_specifier(&protocol_name, specifiers);
    }

    // User config files cannot declare their own protocol-level defaults, but user-defined
    // device configurations still inherit unset fields from the base protocol's defaults.
    let default = protocol_defaults.get(&protocol_name);
    for config in protocol_def.configurations() {
      if let Some(idents) = config.identifier() {
        let definition: Arc<ServerDeviceDefinition> =
          Arc::new(config.clone().with_defaults(default).into());
        for config_ident in idents {
          let ident = BaseDeviceIdentifier::new_with_identifier(&protocol_name, config_ident);
          dcm_builder.base_device_definition(&ident, definition.clone());
        }
      }
    }
  }

  // Snapshot taken after user-defined configurations are added so that user device config pairs
  // whose base_id refers to a configuration defined in the same user config file can be resolved.
  let base_dcm = dcm_builder.clone().finish().unwrap();

  for user_device_config_pair in user_config
    .user_device_configs()
    .clone()
    .unwrap_or_default()
  {
    // Use device UUID instead of identifier to match here, otherwise we have to do really weird stuff with identifier hashes.
    if let Some(base_config) = base_dcm
      .base_device_definitions()
      .iter()
      .find(|x| x.1.id() == user_device_config_pair.config().base_id())
    {
      match user_device_config_pair
        .config()
        .build_from_base_definition(base_config.1)
      {
        Ok(loaded_user_config) => {
          if let Err(e) = dcm_builder
            .user_device_definition(user_device_config_pair.identifier(), &loaded_user_config)
          {
            error!(
              "Device definition for {:?} not valid, skipping: {:?}",
              user_device_config_pair.identifier(),
              e
            );
          }
        }
        Err(e) => {
          error!(
            "User device configuration for {:?} does not match base definition, skipping and falling back to base config: {:?}",
            user_device_config_pair.identifier(),
            e
          );
        }
      }
    } else {
      error!(
        "Device identifier {:?} does not have a match base identifier that matches anything in the base config, removing from database.",
        user_device_config_pair.identifier()
      );
    }
  }

  if let Some(simulated_devices) = user_config.simulated_devices().clone() {
    dcm_builder.simulated_devices(simulated_devices);
  }

  Ok(())
}

pub fn load_protocol_configs(
  main_config_str: &Option<String>,
  user_config_str: &Option<String>,
  skip_version_check: bool,
) -> Result<DeviceConfigurationManagerBuilder, ButtplugDeviceError> {
  let (mut dcm_builder, protocol_defaults) = load_main_config(main_config_str, skip_version_check)?;

  if let Some(config_str) = user_config_str {
    load_user_config(
      config_str,
      skip_version_check,
      &protocol_defaults,
      &mut dcm_builder,
    )?;
  } else {
    info!("No user configuration provided.");
  }

  Ok(dcm_builder)
}

pub fn save_user_config(dcm: &DeviceConfigurationManager) -> Result<String, ButtplugError> {
  let user_specifiers = dcm.user_communication_specifiers();
  let user_definitions_vec: Vec<_> = dcm
    .user_device_definitions()
    .iter()
    .map(|kv| {
      Ok(UserDeviceConfigPair {
        identifier: kv.key().clone(),
        config: kv.value().try_into().map_err(|e| {
          ButtplugError::from(ButtplugDeviceError::DeviceConfigurationError(format!(
            "Cannot convert device definition to user config: {e:?}",
          )))
        })?,
      })
    })
    .collect::<Result<_, ButtplugError>>()?;
  let user_protos = DashMap::new();
  for spec in user_specifiers {
    user_protos.insert(
      spec.key().clone(),
      ProtocolDefinition {
        communication: Some(spec.value().clone()),
        ..Default::default()
      },
    );
  }
  let simulated_devices = dcm.simulated_devices();
  let simulated_devices = if simulated_devices.is_empty() {
    None
  } else {
    Some(simulated_devices)
  };
  let user_config_definition = UserConfigDefinition {
    protocols: Some(user_protos.clone()),
    user_device_configs: Some(user_definitions_vec),
    simulated_devices,
  };
  let config_version = get_internal_config_version();
  let mut user_config_file = UserConfigFile::new(config_version.major, config_version.minor);
  user_config_file.set_user_configs(Some(user_config_definition));
  serde_json::to_string_pretty(&user_config_file).map_err(|e| {
    ButtplugError::from(ButtplugDeviceError::DeviceConfigurationError(format!(
      "Cannot save device configuration file: {e:?}",
    )))
  })
}

#[cfg(test)]
mod test {
  use crate::device_config_file::load_main_config;

  use super::{DEVICE_CONFIGURATION_JSON, base::BaseConfigFile, load_protocol_config_from_json};
  use serde_json::json;

  #[test]
  fn test_config_file_parsing() {
    load_protocol_config_from_json::<BaseConfigFile>(DEVICE_CONFIGURATION_JSON, true).unwrap();
  }

  #[test]
  fn test_main_file_parsing() {
    load_main_config(&None, false).unwrap();
  }

  #[test]
  fn test_unknown_communication_specifier_is_ignored_on_config_load() {
    let mut config: serde_json::Value = serde_json::from_str(DEVICE_CONFIGURATION_JSON).unwrap();
    config["protocols"]["future-protocol"] = json!({
      "communication": [
        {
          "future_connector": {
            "some": "value"
          }
        }
      ]
    });

    load_protocol_config_from_json::<BaseConfigFile>(&config.to_string(), true).unwrap();
  }

  #[test]
  fn test_user_protocol_configuration_inherits_base_defaults() {
    use super::{BaseDeviceIdentifier, get_internal_config_version, load_protocol_configs};
    use uuid::Uuid;

    let version = get_internal_config_version();
    let custom_id = Uuid::new_v4();
    let legacy_ident = crate::UserDeviceIdentifier::new(
      "AA:BB:CC:DD:EE:FF",
      "lovense",
      &Some("CustomLovenseTest".to_owned()),
    );
    let user_config = json!({
      "version": { "major": version.major(), "minor": version.minor() },
      "user_configs": {
        "protocols": {
          "lovense": {
            "configurations": [
              {
                "identifier": ["CustomLovenseTest"],
                "name": "Custom Lovense Inheriting Defaults",
                "id": custom_id
              }
            ]
          }
        },
        "devices": [{
          "identifier": legacy_ident,
          "config": {
            "id": Uuid::new_v4(),
            "base_id": custom_id,
            "features": [],
            "user_config": { "index": 7, "display_name": "Legacy Lovense", "allow": false, "deny": true }
          }
        }]
      }
    });

    let dcm = load_protocol_configs(&None, &Some(user_config.to_string()), false)
      .unwrap()
      .finish()
      .unwrap();

    let default_def = dcm
      .base_device_definitions()
      .get(&BaseDeviceIdentifier::new_default("lovense"))
      .expect("lovense default exists");
    let custom_def = dcm
      .base_device_definitions()
      .get(&BaseDeviceIdentifier::new_with_identifier(
        "lovense",
        "CustomLovenseTest",
      ))
      .expect("custom user configuration exists");
    let legacy_def = dcm
      .user_device_definitions()
      .get(&legacy_ident)
      .expect("legacy user configuration exists");

    assert!(!default_def.features().is_empty());
    assert_eq!(custom_def.features().len(), default_def.features().len());
    assert_eq!(custom_def.name(), "Custom Lovense Inheriting Defaults");
    assert_eq!(legacy_def.index(), 7);
    assert_eq!(legacy_def.display_name().as_deref(), Some("Legacy Lovense"));
    assert!(!dcm.address_allowed(legacy_ident.address()));
    assert_eq!(legacy_def.features().len(), default_def.features().len());
  }

  #[test]
  fn test_user_device_config_with_stale_output_is_ignored_without_failing_load() {
    use super::{BaseDeviceIdentifier, get_internal_config_version, load_protocol_configs};
    use crate::UserDeviceIdentifier;
    use uuid::Uuid;

    let base_dcm = load_protocol_configs(&None, &None, false)
      .unwrap()
      .finish()
      .unwrap();
    let lovense_default = base_dcm
      .base_device_definitions()
      .get(&BaseDeviceIdentifier::new_default("lovense"))
      .expect("lovense default exists");
    let features: Vec<_> = lovense_default
      .features()
      .values()
      .map(|f| {
        if f.index() == 0 {
          json!({
            "id": Uuid::new_v4(),
            "base_id": f.id(),
            "output": {
              "vibrate": { "value": [0, 10], "disabled": true },
              "oscillate": { "value": [0, 10], "disabled": false }
            }
          })
        } else {
          json!({
            "id": Uuid::new_v4(),
            "base_id": f.id()
          })
        }
      })
      .collect();

    let version = get_internal_config_version();
    let allow_ident =
      UserDeviceIdentifier::new("AA:BB:CC:DD:EE:FF", "lovense", &Some("default".to_owned()));
    let deny_ident =
      UserDeviceIdentifier::new("11:22:33:44:55:66", "lovense", &Some("default".to_owned()));
    let user_config = json!({
      "version": { "major": version.major(), "minor": version.minor() },
      "user_configs": {
        "devices": [
          {
            "identifier": allow_ident,
            "config": {
              "id": Uuid::new_v4(),
              "base_id": lovense_default.id(),
              "features": features,
              "user_config": {
                "display_name": "Retained Allow Device",
                "allow": true,
                "deny": false,
                "index": 7
              }
            }
          },
          {
            "identifier": deny_ident,
            "config": {
              "id": Uuid::new_v4(),
              "base_id": lovense_default.id(),
              "features": features.clone(),
              "user_config": {
                "display_name": "Retained Deny Device",
                "allow": false,
                "deny": true,
                "index": 8
              }
            }
          }
        ]
      }
    });

    let dcm = load_protocol_configs(&None, &Some(user_config.to_string()), false)
      .unwrap()
      .finish()
      .unwrap();

    let allow_def = dcm
      .user_device_definitions()
      .get(&allow_ident)
      .expect("allow-listed device config retained");
    let deny_def = dcm
      .user_device_definitions()
      .get(&deny_ident)
      .expect("deny-listed device config retained");
    let feature = allow_def
      .features()
      .values()
      .next()
      .expect("vibrate feature retained");
    let vibrate = feature
      .get_output(buttplug_core::message::OutputType::Vibrate)
      .expect("vibrate output retained");

    assert!(
      feature
        .get_output(buttplug_core::message::OutputType::Oscillate)
        .is_none()
    );
    assert!(allow_def.allow());
    assert!(!allow_def.deny());
    assert_eq!(allow_def.index(), 7);
    assert_eq!(
      allow_def.display_name().as_deref(),
      Some("Retained Allow Device")
    );
    assert!(deny_def.deny());
    assert!(!dcm.address_allowed(deny_ident.address()));
    assert!(dcm.address_allowed(allow_ident.address()));
    assert!(vibrate.is_disabled());
    assert!(!dcm.address_allowed("unlisted-device"));
    let properties = vibrate.as_value_properties().unwrap();
    assert_eq!(
      properties.value.step_limit(),
      buttplug_core::util::range::RangeInclusive::new(0, 10)
    );
  }

  #[test]
  fn test_save_user_config_omits_none_device_identifier_and_roundtrips() {
    use super::{load_protocol_configs, save_user_config};
    use crate::UserDeviceIdentifier;

    let dcm = load_protocol_configs(&None, &None, false)
      .unwrap()
      .finish()
      .unwrap();

    let ident = UserDeviceIdentifier::new("AA:BB:CC:DD:EE:FF", "lovense", &None);
    let def = dcm
      .device_definition(&ident)
      .expect("lovense default definition should resolve for None identifier");

    let saved = save_user_config(&dcm).unwrap();
    let saved_json: serde_json::Value = serde_json::from_str(&saved).unwrap();
    let ident_obj = saved_json["user_configs"]["devices"][0]["identifier"]
      .as_object()
      .unwrap();
    assert!(!ident_obj.contains_key("identifier"));

    let reloaded = load_protocol_configs(&None, &Some(saved), false)
      .unwrap()
      .finish()
      .unwrap();
    let reloaded_def = reloaded
      .user_device_definitions()
      .get(&ident)
      .expect("device with None identifier should reload cleanly");
    assert_eq!(reloaded_def.id(), def.id());
    assert_eq!(reloaded_def.base_id(), def.base_id());
  }
}
