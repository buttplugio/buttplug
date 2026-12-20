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

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  enum Expected {
    Accept,
    Reject,
  }

  struct DualPathCase {
    name: &'static str,
    fixture: Value,
    expected: Expected,
  }

  impl DualPathCase {
    fn accept(name: &'static str, fixture: Value) -> Self {
      Self {
        name,
        fixture,
        expected: Expected::Accept,
      }
    }

    fn reject(name: &'static str, fixture: Value) -> Self {
      Self {
        name,
        fixture,
        expected: Expected::Reject,
      }
    }
  }

  fn assert_dual_path_cases(
    validator: &jsonschema::Validator,
    cases: &[DualPathCase],
    loader: impl Fn(
      &str,
    ) -> Result<
      crate::DeviceConfigurationManager,
      buttplug_core::errors::ButtplugDeviceError,
    >,
  ) {
    for case in cases {
      let schema_errors: Vec<String> = validator
        .iter_errors(&case.fixture)
        .map(|e| format!("  {}: {}", e.instance_path(), e))
        .collect();
      let schema_ok = schema_errors.is_empty();

      let json_str = serde_json::to_string(&case.fixture)
        .unwrap_or_else(|e| panic!("[{}] failed to serialize fixture JSON: {e}", case.name));
      let loader_res = loader(&json_str);
      let loader_ok = loader_res.is_ok();

      match case.expected {
        Expected::Accept => {
          assert!(
            schema_ok,
            "[{}] expected schema ACCEPT, but schema validation failed:\n{}",
            case.name,
            schema_errors.join("\n")
          );
          if let Err(err) = loader_res {
            panic!(
              "[{}] expected loader ACCEPT, but loader failed: {err}",
              case.name
            );
          }
        }
        Expected::Reject => {
          assert!(
            !schema_ok,
            "[{}] expected schema REJECT, but schema validation accepted fixture:\n{}",
            case.name, case.fixture
          );
          assert!(
            !loader_ok,
            "[{}] expected loader REJECT, but loader accepted fixture:\n{}",
            case.name, case.fixture
          );
        }
      }
    }
  }

  fn load_base_config(
    json: &str,
  ) -> Result<crate::DeviceConfigurationManager, buttplug_core::errors::ButtplugDeviceError> {
    load_protocol_configs(&Some(json.to_owned()), &None, false).and_then(|mut b| b.finish())
  }

  fn load_user_config_with_base(
    json: &str,
  ) -> Result<crate::DeviceConfigurationManager, buttplug_core::errors::ButtplugDeviceError> {
    load_protocol_configs(&None, &Some(json.to_owned()), false).and_then(|mut b| b.finish())
  }

  fn base_with_feature(feature: Value) -> Value {
    json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "test-proto": {
          "defaults": {
            "id": "11111111-1111-1111-1111-111111111111",
            "name": "Test Device",
            "features": [feature]
          }
        }
      }
    })
  }

  fn base_with_comm(comm: Value) -> Value {
    json!({
      "version": { "major": 5, "minor": 0 },
      "protocols": {
        "test-proto": {
          "communication": comm
        }
      }
    })
  }

  #[test]
  fn test_dcf_dual_path_field_handling() {
    let validator = build_validator(&base_device_config_schema());
    let cases = [
      DualPathCase::accept(
        "dcf_minimal_version_only",
        json!({ "version": { "major": 5, "minor": 0 } }),
      ),
      DualPathCase::reject("dcf_missing_required_version", json!({ "protocols": {} })),
      DualPathCase::reject(
        "dcf_missing_required_device_name",
        json!({
          "version": { "major": 5, "minor": 0 },
          "protocols": {
            "test-proto": {
              "defaults": {
                "id": "11111111-1111-1111-1111-111111111111"
              }
            }
          }
        }),
      ),
      DualPathCase::reject(
        "dcf_missing_required_feature_id",
        base_with_feature(json!({ "index": 0 })),
      ),
      DualPathCase::reject(
        "dcf_missing_required_output_value",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "vibrate": { "disabled": false } }
        })),
      ),
      DualPathCase::reject(
        "dcf_wrong_type_version_major_string",
        json!({ "version": { "major": "5", "minor": 0 } }),
      ),
      DualPathCase::reject(
        "dcf_wrong_type_feature_index_string",
        base_with_feature(json!({
          "index": "0",
          "id": "22222222-2222-2222-2222-222222222222"
        })),
      ),
      DualPathCase::reject(
        "dcf_wrong_type_range_string",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "vibrate": { "value": "0..100" } }
        })),
      ),
      DualPathCase::accept(
        "dcf_unknown_top_level_and_nested_fields",
        json!({
          "version": { "major": 5, "minor": 0, "extra_ver": true },
          "extra_top_level": { "future": 1 },
          "protocols": {
            "test-proto": {
              "extra_protocol_field": "ignored",
              "defaults": {
                "id": "11111111-1111-1111-1111-111111111111",
                "name": "Test Device",
                "extra_device_field": 42,
                "features": [
                  {
                    "index": 0,
                    "id": "22222222-2222-2222-2222-222222222222",
                    "extra_feature_field": ["a", "b"],
                    "output": {
                      "vibrate": {
                        "value": [0, 100],
                        "extra_output_prop": "future"
                      }
                    }
                  }
                ]
              }
            }
          }
        }),
      ),
    ];

    assert_dual_path_cases(&validator, &cases, load_base_config);
  }

  #[test]
  fn test_dcf_dual_path_custom_serde() {
    let validator = build_validator(&base_device_config_schema());
    let cases = [
      DualPathCase::accept(
        "input_command_lowercase_aliases",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "input": {
            "battery": { "value": [[0, 100]], "command": ["read"] },
            "button": { "value": [[0, 1]], "command": ["subscribe", "unsubscribe"] }
          }
        })),
      ),
      DualPathCase::reject(
        "input_command_unknown_variant",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "input": {
            "battery": { "value": [[0, 100]], "command": ["notify"] }
          }
        })),
      ),
      DualPathCase::accept(
        "input_command_duplicate_bitflags",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "input": {
            "battery": { "value": [[0, 100]], "command": ["Read", "Read"] }
          }
        })),
      ),
      DualPathCase::accept(
        "endpoint_valid_lowercase_keys",
        base_with_comm(json!([{
          "btle": {
            "names": ["TestBLE"],
            "services": {
              "00001800-0000-1000-8000-00805f9b34fb": {
                "tx": "00001801-0000-1000-8000-00805f9b34fb",
                "rx": "00001802-0000-1000-8000-00805f9b34fb"
              }
            }
          }
        }])),
      ),
      DualPathCase::reject(
        "endpoint_malformed_key",
        base_with_comm(json!([{
          "btle": {
            "names": ["TestBLE"],
            "services": {
              "00001800-0000-1000-8000-00805f9b34fb": {
                "not_an_endpoint": "00001801-0000-1000-8000-00805f9b34fb"
              }
            }
          }
        }])),
      ),
      DualPathCase::reject(
        "endpoint_uppercase_key",
        base_with_comm(json!([{
          "btle": {
            "names": ["TestBLE"],
            "services": {
              "00001800-0000-1000-8000-00805f9b34fb": {
                "Tx": "00001801-0000-1000-8000-00805f9b34fb"
              }
            }
          }
        }])),
      ),
      DualPathCase::accept(
        "range_inclusive_valid",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "vibrate": { "value": [0, 100] } }
        })),
      ),
      DualPathCase::accept(
        "range_inclusive_negative_valid",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "rotate": { "value": [-127, 127] } }
        })),
      ),
      DualPathCase::reject(
        "range_inclusive_too_short",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "vibrate": { "value": [0] } }
        })),
      ),
      DualPathCase::reject(
        "range_inclusive_too_long",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "vibrate": { "value": [0, 1, 2] } }
        })),
      ),
      DualPathCase::accept(
        "small_vec_enum_map_valid_output_and_input_keys",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "vibrate": { "value": [0, 100] } },
          "input": { "battery": { "value": [[0, 100]], "command": ["Read"] } }
        })),
      ),
      DualPathCase::reject(
        "small_vec_enum_map_unknown_output_key",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "output": { "not_an_output": { "value": [0, 100] } }
        })),
      ),
      DualPathCase::reject(
        "small_vec_enum_map_unknown_input_key",
        base_with_feature(json!({
          "index": 0,
          "id": "22222222-2222-2222-2222-222222222222",
          "input": { "not_an_input": { "value": [[0, 100]], "command": ["Read"] } }
        })),
      ),
    ];

    assert_dual_path_cases(&validator, &cases, load_base_config);
  }

  #[test]
  fn test_dcf_dual_path_connectors() {
    let validator = build_validator(&base_device_config_schema());
    let cases = [
      DualPathCase::accept(
        "connector_valid_btle_serial_hid",
        base_with_comm(json!([
          {
            "btle": {
              "names": ["TestBLE"],
              "services": {
                "00001800-0000-1000-8000-00805f9b34fb": {
                  "tx": "00001801-0000-1000-8000-00805f9b34fb"
                }
              }
            }
          },
          {
            "serial": {
              "baud_rate": 115200,
              "data_bits": 8,
              "stop_bits": 1,
              "parity": "N",
              "port": "COM1"
            }
          },
          {
            "hid": {
              "pairs": [{ "vendor_id": 4660, "product_id": 22136 }]
            }
          }
        ])),
      ),
      DualPathCase::reject(
        "connector_malformed_known_btle",
        base_with_comm(json!([{ "btle": { "names": 123, "services": "bad" } }])),
      ),
      DualPathCase::reject(
        "connector_malformed_known_serial",
        base_with_comm(json!([{ "serial": { "baud_rate": "fast" } }])),
      ),
      DualPathCase::accept(
        "connector_unknown_future_bus",
        base_with_comm(json!([{ "future-bus": { "foo": 1 } }])),
      ),
      DualPathCase::reject("connector_empty_object", base_with_comm(json!([{}]))),
      DualPathCase::reject(
        "connector_multi_key_unknown_object",
        base_with_comm(json!([{ "future-a": {}, "future-b": {} }])),
      ),
      DualPathCase::reject(
        "connector_multi_key_known_plus_extra",
        base_with_comm(json!([{ "websocket": { "name": "ws" }, "extra": 1 }])),
      ),
      DualPathCase::reject(
        "connector_non_object_entry",
        base_with_comm(json!(["btle"])),
      ),
    ];

    assert_dual_path_cases(&validator, &cases, load_base_config);
  }

  #[test]
  fn test_udcf_dual_path_boundary_matrix() {
    let validator = build_validator(&user_device_config_schema());
    let valid_user_config = json!({
      "version": { "major": 5, "minor": 0 },
      "user_configs": {
        "protocols": {
          "tcode-v03": {
            "communication": [
              { "websocket": { "name": "custom-tcode-ws" } }
            ]
          }
        },
        "devices": [
          {
            "identifier": {
              "protocol": "aneros",
              "identifier": null,
              "address": "AA:BB:CC:DD:EE:01"
            },
            "config": {
              "id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
              "base_id": "f023f0f4-6629-469e-84c4-171ed4939f3d",
              "features": [
                {
                  "id": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
                  "base_id": "a980bc1a-5554-4293-a75f-6d17bf25ebee",
                  "output": {
                    "vibrate": {
                      "value": [10, 100],
                      "disabled": false
                    }
                  }
                },
                {
                  "id": "cccccccc-cccc-cccc-cccc-cccccccccccc",
                  "base_id": "811d7d6e-6a75-4925-943a-a06042223e3a"
                }
              ],
              "user_config": {
                "display_name": "My Aneros",
                "allow": true,
                "deny": false,
                "index": 0,
                "message_gap_ms": 25
              }
            }
          }
        ],
        "simulated_devices": [
          {
            "identifier": "simulated-1vibe"
          },
          {
            "identifier": "simulated-2vibe",
            "display_name": "Explicit Addr 2-Vibe",
            "address": "simulated:11111111-1111-1111-1111-111111111111"
          }
        ]
      }
    });

    let cases = [
      DualPathCase::accept(
        "udcf_valid_protocol_device_and_simulated",
        valid_user_config.clone(),
      ),
      DualPathCase::accept(
        "udcf_minimal_version_only",
        json!({ "version": { "major": 5, "minor": 0 } }),
      ),
      DualPathCase::accept(
        "udcf_unknown_top_level_and_nested_fields",
        json!({
          "version": { "major": 5, "minor": 0 },
          "extra_top_level": "future",
          "user_configs": {
            "extra_user_configs": 123,
            "simulated_devices": [
              {
                "identifier": "simulated-1vibe",
                "extra_sim_field": true
              }
            ]
          }
        }),
      ),
      DualPathCase::reject(
        "udcf_missing_required_version",
        json!({ "user_configs": {} }),
      ),
      DualPathCase::reject(
        "udcf_wrong_type_simulated_identifier",
        json!({
          "version": { "major": 5, "minor": 0 },
          "user_configs": {
            "simulated_devices": [{ "identifier": 12345 }]
          }
        }),
      ),
      DualPathCase::reject(
        "udcf_wrong_type_user_device_index",
        json!({
          "version": { "major": 5, "minor": 0 },
          "user_configs": {
            "devices": [{
              "identifier": { "protocol": "aneros", "address": "AA:BB:CC:DD:EE:01" },
              "config": {
                "id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                "base_id": "f023f0f4-6629-469e-84c4-171ed4939f3d",
                "features": [],
                "user_config": { "index": "0" }
              }
            }]
          }
        }),
      ),
      DualPathCase::reject(
        "udcf_unknown_user_feature_output_key",
        json!({
          "version": { "major": 5, "minor": 0 },
          "user_configs": {
            "devices": [{
              "identifier": { "protocol": "aneros", "address": "AA:BB:CC:DD:EE:01" },
              "config": {
                "id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                "base_id": "f023f0f4-6629-469e-84c4-171ed4939f3d",
                "features": [{
                  "id": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
                  "base_id": "a980bc1a-5554-4293-a75f-6d17bf25ebee",
                  "output": { "not_an_output": { "value": [0, 50] } }
                }],
                "user_config": { "index": 0 }
              }
            }]
          }
        }),
      ),
      DualPathCase::reject(
        "udcf_negative_range_in_user_feature",
        json!({
          "version": { "major": 5, "minor": 0 },
          "user_configs": {
            "devices": [{
              "identifier": { "protocol": "aneros", "address": "AA:BB:CC:DD:EE:01" },
              "config": {
                "id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                "base_id": "f023f0f4-6629-469e-84c4-171ed4939f3d",
                "features": [{
                  "id": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
                  "base_id": "a980bc1a-5554-4293-a75f-6d17bf25ebee",
                  "output": { "vibrate": { "value": [-1, 50] } }
                }],
                "user_config": { "index": 0 }
              }
            }]
          }
        }),
      ),
    ];

    assert_dual_path_cases(&validator, &cases, load_user_config_with_base);

    // Verify the valid UDCF fixture actually applied its protocol override, device customization,
    // and simulated devices (including auto-generated address when omitted).
    let dcm = load_user_config_with_base(&valid_user_config.to_string()).unwrap();
    assert!(
      dcm
        .user_communication_specifiers()
        .contains_key("tcode-v03")
    );
    let dev = dcm
      .device_definition(&UserDeviceIdentifier::new(
        "AA:BB:CC:DD:EE:01",
        "aneros",
        &None,
      ))
      .expect("Customized aneros device should resolve");
    assert_eq!(dev.display_name(), &Some("My Aneros".to_owned()));
    let customized_feature = dev
      .features()
      .values()
      .find(|f| f.base_id == Some(uuid::uuid!("a980bc1a-5554-4293-a75f-6d17bf25ebee")))
      .expect("Customized vibrate feature should be present");
    match customized_feature.get_output(buttplug_core::message::OutputType::Vibrate) {
      Some(crate::ServerDeviceFeatureOutput::Vibrate(props)) => {
        assert_eq!(
          props.value.internal(),
          buttplug_core::util::range::RangeInclusive::new(10, 100)
        );
      }
      other => panic!("Expected vibrate output with user range [10, 100], got {other:?}"),
    }
    let sim = dcm.simulated_devices();
    assert_eq!(sim.len(), 2);
    assert!(sim[0].address.starts_with("simulated:"));
    assert_eq!(
      sim[1].address,
      "simulated:11111111-1111-1111-1111-111111111111"
    );
  }
}
