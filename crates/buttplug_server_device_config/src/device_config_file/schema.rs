// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use schemars::{Schema, schema_for};

use super::{BaseConfigFile, UserConfigFile};

/// Generate the JSON Schema (Draft 2020-12) for the base device configuration file (`BaseConfigFile`).
pub fn base_device_config_schema() -> Schema {
  schema_for!(BaseConfigFile)
}

/// Generate the JSON Schema (Draft 2020-12) for the user device configuration file (`UserConfigFile`).
pub fn user_device_config_schema() -> Schema {
  schema_for!(UserConfigFile)
}

#[cfg(test)]
mod tests {
  use std::path::PathBuf;

  use buttplug_core::message::{InputCommandType, InputType};
  use serde_json::{Value, json};

  use super::*;
  use crate::{
    ProtocolCommunicationSpecifier,
    ServerDeviceDefinitionBuilder,
    SimulatedDeviceConfigEntry,
    UserDeviceIdentifier,
    WebsocketSpecifier,
    device_config_file::DEVICE_CONFIGURATION_JSON,
    load_protocol_configs,
    save_user_config,
  };

  fn device_config_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("device-config")
  }

  fn render_schema(schema: &Schema) -> String {
    format!(
      "{}\n",
      serde_json::to_string_pretty(schema).expect("Schema should serialize to pretty JSON")
    )
  }

  fn assert_or_update_schema(filename: &str, generated: &str) {
    let path = device_config_dir().join(filename);
    if std::env::var("UPDATE_SCHEMAS").is_ok() {
      std::fs::write(&path, generated)
        .unwrap_or_else(|e| panic!("Failed to write schema {}: {e}", path.display()));
      return;
    }

    let committed = std::fs::read_to_string(&path).unwrap_or_else(|e| {
      panic!(
        "Failed to read committed schema {} ({e}). Run `UPDATE_SCHEMAS=1 cargo test -p buttplug_server_device_config --features schema-gen` to generate it.",
        path.display()
      )
    });

    assert_eq!(
      committed,
      generated,
      "Committed schema {} is out of date with Rust types. Run `UPDATE_SCHEMAS=1 cargo test -p buttplug_server_device_config --features schema-gen` to regenerate.",
      path.display()
    );
  }

  fn build_validator(schema: &Schema) -> jsonschema::Validator {
    let schema_val: Value =
      serde_json::to_value(schema).expect("Schema should serialize to serde_json::Value");
    jsonschema::draft202012::options()
      .should_validate_formats(true)
      .build(&schema_val)
      .expect("Generated schema should be a valid JSON Schema Draft 2020-12 document")
  }

  fn assert_valid(validator: &jsonschema::Validator, instance: &Value, label: &str) {
    let errors: Vec<String> = validator
      .iter_errors(instance)
      .map(|e| format!("  {}: {}", e.instance_path(), e))
      .collect();
    assert!(
      errors.is_empty(),
      "{label} failed schema validation:\n{}",
      errors.join("\n")
    );
  }

  #[test]
  fn test_base_device_config_schema_snapshot() {
    let generated = render_schema(&base_device_config_schema());
    assert_or_update_schema("buttplug-device-config-schema-v5.json", &generated);
  }

  #[test]
  fn test_user_device_config_schema_snapshot() {
    let generated = render_schema(&user_device_config_schema());
    assert_or_update_schema("buttplug-user-device-config-schema-v5.json", &generated);
  }

  #[test]
  fn test_compiled_base_device_config_validates_against_schema() {
    let validator = build_validator(&base_device_config_schema());
    let config: Value = serde_json::from_str(DEVICE_CONFIGURATION_JSON)
      .expect("Compiled base device config should be valid JSON");
    assert_valid(&validator, &config, "buttplug-device-config-v5.json");
  }

  #[test]
  fn test_fixture_configs_validate_against_schemas() {
    let base_validator = build_validator(&base_device_config_schema());
    let user_validator = build_validator(&user_device_config_schema());
    let fixtures_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/test_configs");

    for file in [
      "version_only.json",
      "base_aneros_protocol.json",
      "base_tcode_protocol.json",
    ] {
      let content = std::fs::read_to_string(fixtures_dir.join(file)).unwrap();
      let value: Value = serde_json::from_str(&content).unwrap();
      assert_valid(&base_validator, &value, file);
    }

    let user_content =
      std::fs::read_to_string(fixtures_dir.join("user_tcode_protocol.json")).unwrap();
    let user_value: Value = serde_json::from_str(&user_content).unwrap();
    assert_valid(&user_validator, &user_value, "user_tcode_protocol.json");
  }

  #[test]
  fn test_saved_user_config_round_trip_validates_against_schema() {
    let validator = build_validator(&user_device_config_schema());

    let mut builder = load_protocol_configs(&None, &None, false).unwrap();
    builder.user_communication_specifier(
      "tcode-v03",
      &[ProtocolCommunicationSpecifier::Websocket(
        WebsocketSpecifier::new("custom-ws"),
      )],
    );
    builder.add_simulated_devices(vec![
      SimulatedDeviceConfigEntry::new("simulated-1vibe", None),
      SimulatedDeviceConfigEntry::new("simulated-2vibe", Some("Custom 2-Vibe".to_owned())),
    ]);

    let dcm = builder.finish().unwrap();

    // Create a real user device customization entry via DCM lookup + add_user_device_definition.
    let base_ident = UserDeviceIdentifier::new("AA:BB:CC:DD:EE:FF", "lovense", &Some("Z".into()));
    let existing_def = dcm
      .device_definition(&base_ident)
      .expect("Lovense Z should resolve in base config");
    let mut user_def_builder = ServerDeviceDefinitionBuilder::from_user(&existing_def);
    user_def_builder
      .display_name(&Some("My Hush".to_owned()))
      .message_gap_ms(Some(50));
    dcm.add_user_device_definition(&base_ident, &user_def_builder.finish());

    let saved_json = save_user_config(&dcm).expect("save_user_config should succeed");
    let saved_value: Value = serde_json::from_str(&saved_json).unwrap();
    assert_valid(&validator, &saved_value, "save_user_config() output");

    // Round-trip: reload the saved user config and re-save it.
    let reloaded_dcm = load_protocol_configs(&None, &Some(saved_json), false)
      .unwrap()
      .finish()
      .unwrap();
    let resaved_json = save_user_config(&reloaded_dcm).unwrap();
    let resaved_value: Value = serde_json::from_str(&resaved_json).unwrap();
    assert_valid(
      &validator,
      &resaved_value,
      "reloaded save_user_config() output",
    );
  }

  #[test]
  fn test_communication_specifier_forward_compatibility_and_strictness() {
    let validator = build_validator(&base_device_config_schema());

    // Unknown connector type with a single key is allowed for forward compatibility.
    let unknown_connector = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "future-protocol": {
          "communication": [
            { "future_connector": { "some": "value" } }
          ]
        }
      }
    });
    assert_valid(&validator, &unknown_connector, "unknown connector");

    // Malformed known connector type must be rejected.
    let malformed_known = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "bad-ws": {
          "communication": [
            { "websocket": { "unexpected": "field" } }
          ]
        }
      }
    });
    assert!(
      !validator.is_valid(&malformed_known),
      "Malformed known communication specifier should fail schema validation"
    );

    // Empty communication specifier object must be rejected.
    let empty_specifier = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "empty": {
          "communication": [{}]
        }
      }
    });
    assert!(
      !validator.is_valid(&empty_specifier),
      "Empty communication specifier object should fail schema validation"
    );

    // Multi-key communication specifier object must be rejected.
    let multi_key_specifier = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "multi": {
          "communication": [
            { "future_a": {}, "future_b": {} }
          ]
        }
      }
    });
    assert!(
      !validator.is_valid(&multi_key_specifier),
      "Multi-key communication specifier object should fail schema validation"
    );
  }

  #[test]
  fn test_endpoint_keys_validated_in_btle_services() {
    let validator = build_validator(&base_device_config_schema());

    let valid_btle = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "test-btle": {
          "communication": [
            {
              "btle": {
                "names": ["TestDevice"],
                "services": {
                  "00001800-0000-1000-8000-00805f9b34fb": {
                    "tx": "00001801-0000-1000-8000-00805f9b34fb",
                    "rxblebattery": "00001802-0000-1000-8000-00805f9b34fb",
                    "generic0": "00001803-0000-1000-8000-00805f9b34fb"
                  }
                }
              }
            }
          ]
        }
      }
    });
    assert_valid(&validator, &valid_btle, "valid BTLE endpoints");

    let invalid_endpoint = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "test-btle": {
          "communication": [
            {
              "btle": {
                "names": ["TestDevice"],
                "services": {
                  "00001800-0000-1000-8000-00805f9b34fb": {
                    "not_a_real_endpoint": "00001801-0000-1000-8000-00805f9b34fb"
                  }
                }
              }
            }
          ]
        }
      }
    });
    assert!(
      !validator.is_valid(&invalid_endpoint),
      "Unknown endpoint name should fail schema validation"
    );
  }

  #[test]
  fn test_lowercase_input_commands_validate_and_deserialize() {
    let validator = build_validator(&base_device_config_schema());

    let config = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "test-input-lowercase": {
          "defaults": {
            "id": "11111111-1111-1111-1111-111111111111",
            "name": "Test Input Lowercase",
            "features": [
              {
                "index": 0,
                "id": "22222222-2222-2222-2222-222222222222",
                "input": {
                  "battery": {
                    "value": [[0, 100]],
                    "command": ["read"]
                  },
                  "button": {
                    "value": [[0, 1]],
                    "command": ["subscribe", "unsubscribe"]
                  }
                }
              }
            ]
          }
        }
      }
    });

    assert_valid(&validator, &config, "lowercase input commands");

    let dcm = load_protocol_configs(&Some(config.to_string()), &None, false)
      .expect("Base config with lowercase input commands should deserialize")
      .finish()
      .expect("DCM should build from base config with lowercase input commands");
    let def = dcm
      .device_definition(&UserDeviceIdentifier::new(
        "addr",
        "test-input-lowercase",
        &None,
      ))
      .expect("Device definition should resolve");
    let feature = def.features().get(&0).expect("Feature 0 should exist");
    let battery_cmd = feature
      .get_input(InputType::Battery)
      .expect("Battery input should exist")
      .properties()
      .command;
    assert_eq!(
      battery_cmd,
      enumflags2::BitFlags::from(InputCommandType::Read)
    );

    let button_cmd = feature
      .get_input(InputType::Button)
      .expect("Button input should exist")
      .properties()
      .command;
    assert_eq!(
      button_cmd,
      InputCommandType::Subscribe | InputCommandType::Unsubscribe
    );
  }

  #[test]
  fn test_duplicate_input_commands_validate_and_deserialize() {
    let schema = base_device_config_schema();
    let schema_val: Value =
      serde_json::to_value(&schema).expect("Schema should serialize to serde_json::Value");
    let command_schema =
      &schema_val["$defs"]["ServerDeviceFeatureInputProperties"]["properties"]["command"];
    assert!(
      command_schema.get("uniqueItems").is_none(),
      "ServerDeviceFeatureInputProperties.command must not set uniqueItems, got: {command_schema}"
    );

    let validator = build_validator(&schema);

    let config = json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "test-input-duplicate": {
          "defaults": {
            "id": "33333333-3333-3333-3333-333333333333",
            "name": "Test Input Duplicate",
            "features": [
              {
                "index": 0,
                "id": "44444444-4444-4444-4444-444444444444",
                "input": {
                  "battery": {
                    "value": [[0, 100]],
                    "command": ["Read", "Read"]
                  }
                }
              }
            ]
          }
        }
      }
    });

    assert_valid(&validator, &config, "duplicate input commands");

    let dcm = load_protocol_configs(&Some(config.to_string()), &None, false)
      .expect("Base config with duplicate input commands should deserialize")
      .finish()
      .expect("DCM should build from base config with duplicate input commands");
    let def = dcm
      .device_definition(&UserDeviceIdentifier::new(
        "addr",
        "test-input-duplicate",
        &None,
      ))
      .expect("Device definition should resolve");
    let battery_cmd = def
      .features()
      .get(&0)
      .expect("Feature 0 should exist")
      .get_input(InputType::Battery)
      .expect("Battery input should exist")
      .properties()
      .command;
    assert_eq!(
      battery_cmd,
      enumflags2::BitFlags::from(InputCommandType::Read)
    );
  }
}
