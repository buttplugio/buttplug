// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::message::{ButtplugClientMessageV4, ButtplugServerMessageV4};
use serde_json::Value;

use super::{
  ButtplugClientMessageV0,
  ButtplugClientMessageV1,
  ButtplugClientMessageV2,
  ButtplugClientMessageV3,
  ButtplugServerMessageV0,
  ButtplugServerMessageV1,
  ButtplugServerMessageV2,
  ButtplugServerMessageV3,
};

fn message_array_schema<T: schemars::JsonSchema>(title: &str) -> Value {
  let schema = schemars::schema_for!(Vec<T>);
  let mut val = serde_json::to_value(&schema).expect("Schema should serialize to JSON");
  let obj = val
    .as_object_mut()
    .expect("Root schema should be a JSON object");
  obj.insert("title".to_owned(), Value::String(title.to_owned()));
  obj.insert("minItems".to_owned(), Value::from(1));
  val
}

pub fn generate_protocol_schemas() -> Vec<(&'static str, Value)> {
  vec![
    (
      "buttplug-schema-v0-client.json",
      message_array_schema::<ButtplugClientMessageV0>("Buttplug Protocol v0 Client Messages"),
    ),
    (
      "buttplug-schema-v0-server.json",
      message_array_schema::<ButtplugServerMessageV0>("Buttplug Protocol v0 Server Messages"),
    ),
    (
      "buttplug-schema-v1-client.json",
      message_array_schema::<ButtplugClientMessageV1>("Buttplug Protocol v1 Client Messages"),
    ),
    (
      "buttplug-schema-v1-server.json",
      message_array_schema::<ButtplugServerMessageV1>("Buttplug Protocol v1 Server Messages"),
    ),
    (
      "buttplug-schema-v2-client.json",
      message_array_schema::<ButtplugClientMessageV2>("Buttplug Protocol v2 Client Messages"),
    ),
    (
      "buttplug-schema-v2-server.json",
      message_array_schema::<ButtplugServerMessageV2>("Buttplug Protocol v2 Server Messages"),
    ),
    (
      "buttplug-schema-v3-client.json",
      message_array_schema::<ButtplugClientMessageV3>("Buttplug Protocol v3 Client Messages"),
    ),
    (
      "buttplug-schema-v3-server.json",
      message_array_schema::<ButtplugServerMessageV3>("Buttplug Protocol v3 Server Messages"),
    ),
    (
      "buttplug-schema-v4-client.json",
      message_array_schema::<ButtplugClientMessageV4>("Buttplug Protocol v4 Client Messages"),
    ),
    (
      "buttplug-schema-v4-server.json",
      message_array_schema::<ButtplugServerMessageV4>("Buttplug Protocol v4 Server Messages"),
    ),
  ]
}

#[cfg(test)]
mod test {
  use std::{collections::HashMap, fs, path::Path};

  use buttplug_core::{
    message::{
      ButtplugServerMessageV4,
      DeviceFeature,
      DeviceFeatureInput,
      DeviceFeatureInputProperties,
      DeviceFeatureOutput,
      DeviceFeatureOutputValueProperties,
      DeviceListV4,
      DeviceMessageInfoV4,
      InputCommandType,
      InputType,
      OutputType,
    },
    util::{range::RangeInclusive, small_vec_enum_map::SmallVecEnumMap},
  };
  use serde_json::{Value, json};

  use super::*;
  use crate::message::{
    ClientDeviceMessageAttributesV3,
    ClientGenericDeviceMessageAttributesV3,
    DeviceAddedV3,
    NullDeviceMessageAttributesV1,
    SensorDeviceMessageAttributesV3,
  };

  #[test]
  fn test_protocol_schemas_match_snapshots() {
    let schema_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../buttplug_core/schema");
    let update = std::env::var("UPDATE_SCHEMAS").is_ok();

    for (filename, schema) in generate_protocol_schemas() {
      let mut rendered =
        serde_json::to_string_pretty(&schema).expect("Schema should pretty-print to JSON");
      rendered.push('\n');

      let path = schema_dir.join(filename);
      if update {
        fs::create_dir_all(&schema_dir).expect("Should create schema directory");
        fs::write(&path, &rendered)
          .unwrap_or_else(|e| panic!("Failed to write {}: {e}", path.display()));
      } else {
        let committed = fs::read_to_string(&path).unwrap_or_else(|e| {
          panic!(
            "Failed to read committed schema {}: {e}. Run `UPDATE_SCHEMAS=1 cargo test -p buttplug_server --features schema-gen` to generate.",
            path.display()
          )
        });
        assert_eq!(
          committed,
          rendered,
          "Committed schema {} is out of date. Run `UPDATE_SCHEMAS=1 cargo test -p buttplug_server --features schema-gen` to update.",
          path.display()
        );
      }
    }
  }

  fn build_validators() -> HashMap<&'static str, jsonschema::Validator> {
    generate_protocol_schemas()
      .into_iter()
      .map(|(name, schema)| {
        let validator = jsonschema::validator_for(&schema)
          .unwrap_or_else(|e| panic!("Schema {name} failed to compile with jsonschema: {e}"));
        (name, validator)
      })
      .collect()
  }

  fn assert_valid(
    validators: &HashMap<&'static str, jsonschema::Validator>,
    schema_name: &str,
    fixtures: &[&str],
  ) {
    let validator = &validators[schema_name];
    for fixture in fixtures {
      let instance: Value = serde_json::from_str(fixture)
        .unwrap_or_else(|e| panic!("Invalid fixture JSON for {schema_name}: {e}\n{fixture}"));
      if let Err(err) = validator.validate(&instance) {
        panic!("Fixture failed validation against {schema_name}:\n{fixture}\nError: {err}");
      }
    }
  }

  fn assert_invalid(
    validators: &HashMap<&'static str, jsonschema::Validator>,
    schema_name: &str,
    fixtures: &[&str],
  ) {
    let validator = &validators[schema_name];
    for fixture in fixtures {
      let instance: Value = serde_json::from_str(fixture)
        .unwrap_or_else(|e| panic!("Invalid fixture JSON for {schema_name}: {e}\n{fixture}"));
      assert!(
        !validator.is_valid(&instance),
        "Expected fixture to fail validation against {schema_name}, but it passed:\n{fixture}"
      );
    }
  }

  #[test]
  fn test_v0_wire_fixtures() {
    let validators = build_validators();
    assert_valid(
      &validators,
      "buttplug-schema-v0-client.json",
      &[
        r#"[{"RequestServerInfo":{"Id":1,"ClientName":"Test Client"}}]"#,
        r#"[{"Ping":{"Id":1}}]"#,
        r#"[{"StartScanning":{"Id":1}},{"StopScanning":{"Id":2}}]"#,
        r#"[{"RequestDeviceList":{"Id":1}}]"#,
        r#"[{"StopAllDevices":{"Id":1}}]"#,
        r#"[{"StopDeviceCmd":{"Id":1,"DeviceIndex":0}}]"#,
        r#"[{"SingleMotorVibrateCmd":{"Id":2,"DeviceIndex":0,"Speed":0.5}}]"#,
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":3,"DeviceIndex":0,"Position":50,"Speed":90}}]"#,
        r#"[{"VorzeA10CycloneCmd":{"Id":4,"DeviceIndex":0,"Speed":50,"Clockwise":true}}]"#,
      ],
    );
    assert_valid(
      &validators,
      "buttplug-schema-v0-server.json",
      &[
        r#"[{"Ok":{"Id":2}}]"#,
        r#"[{"Error":{"Id":1,"ErrorMessage":"Bad message","ErrorCode":3}}]"#,
        r#"[{"ServerInfo":{"Id":1,"MajorVersion":0,"MinorVersion":0,"BuildVersion":0,"MessageVersion":0,"MaxPingTime":0,"ServerName":"Buttplug Server"}}]"#,
        r#"[{"ScanningFinished":{"Id":0}}]"#,
        r#"[{"DeviceRemoved":{"Id":0,"DeviceIndex":0}}]"#,
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Aneros Vivi","DeviceMessages":["SingleMotorVibrateCmd","StopDeviceCmd"]}}]"#,
        r#"[{"DeviceList":{"Id":1,"Devices":[{"DeviceIndex":0,"DeviceName":"Aneros Vivi","DeviceMessages":["SingleMotorVibrateCmd","StopDeviceCmd"]}]}}]"#,
      ],
    );
    assert_invalid(
      &validators,
      "buttplug-schema-v0-client.json",
      &[
        r#"[]"#,
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.5}]}}]"#,
        r#"[{"OutputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Command":{"Vibrate":{"Value":50}}}}]"#,
      ],
    );
    assert_invalid(
      &validators,
      "buttplug-schema-v0-server.json",
      &[
        r#"[]"#,
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Test","DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
      ],
    );
  }

  #[test]
  fn test_v1_wire_fixtures() {
    let validators = build_validators();
    assert_valid(
      &validators,
      "buttplug-schema-v1-client.json",
      &[
        r#"[{"RequestServerInfo":{"Id":1,"ClientName":"Test Client","MessageVersion":1}}]"#,
        r#"[{"VibrateCmd":{"Id":2,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.5}]}}]"#,
        r#"[{"RotateCmd":{"Id":3,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":0.5,"Clockwise":true}]}}]"#,
        r#"[{"LinearCmd":{"Id":4,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":500,"Position":0.75}]}}]"#,
        r#"[{"SingleMotorVibrateCmd":{"Id":5,"DeviceIndex":0,"Speed":0.5}}]"#,
      ],
    );
    assert_valid(
      &validators,
      "buttplug-schema-v1-server.json",
      &[
        r#"[{"ServerInfo":{"Id":1,"MajorVersion":0,"MinorVersion":0,"BuildVersion":0,"MessageVersion":1,"MaxPingTime":0,"ServerName":"Buttplug Server"}}]"#,
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Aneros Vivi","DeviceMessages":{"VibrateCmd":{"FeatureCount":2},"StopDeviceCmd":{},"SingleMotorVibrateCmd":{}}}}]"#,
        r#"[{"DeviceList":{"Id":1,"Devices":[{"DeviceIndex":0,"DeviceName":"MagicMotion Xone","DeviceMessages":{"StopDeviceCmd":{}}}]}}]"#,
      ],
    );
    assert_invalid(
      &validators,
      "buttplug-schema-v1-server.json",
      &[
        r#"[]"#,
        // Regression check for issue #900: snake_case keys are invalid in v1 DeviceMessages
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Test","DeviceMessages":{"stop_device_cmd":{}}}}]"#,
      ],
    );
  }

  #[test]
  fn test_v2_wire_fixtures() {
    let validators = build_validators();
    assert_valid(
      &validators,
      "buttplug-schema-v2-client.json",
      &[
        r#"[{"RequestServerInfo":{"Id":1,"ClientName":"Test Client","MessageVersion":2}}]"#,
        r#"[{"VibrateCmd":{"Id":2,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.5}]}}]"#,
        r#"[{"BatteryLevelCmd":{"Id":3,"DeviceIndex":0}}]"#,
      ],
    );
    assert_valid(
      &validators,
      "buttplug-schema-v2-server.json",
      &[
        r#"[{"ServerInfo":{"Id":1,"MessageVersion":2,"MaxPingTime":0,"ServerName":"Buttplug Server"}}]"#,
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Lovense Lush","DeviceMessages":{"VibrateCmd":{"FeatureCount":1,"StepCount":[20]},"BatteryLevelCmd":{},"StopDeviceCmd":{}}}}]"#,
        r#"[{"BatteryLevelReading":{"Id":3,"DeviceIndex":0,"BatteryLevel":0.85}}]"#,
      ],
    );
    assert_invalid(
      &validators,
      "buttplug-schema-v2-client.json",
      &[
        r#"[]"#,
        r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":0.5}}]"#,
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":0.5,"ActuatorType":"Vibrate"}]}}]"#,
      ],
    );
  }

  #[test]
  fn test_v3_wire_fixtures() {
    let validators = build_validators();
    assert_valid(
      &validators,
      "buttplug-schema-v3-client.json",
      &[
        r#"[{"RequestServerInfo":{"Id":1,"ClientName":"Test Client","MessageVersion":3}}]"#,
        r#"[{"ScalarCmd":{"Id":2,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":0.5,"ActuatorType":"Vibrate"}]}}]"#,
        r#"[{"SensorReadCmd":{"Id":3,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Battery"}}]"#,
        r#"[{"SensorSubscribeCmd":{"Id":4,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Battery"}}]"#,
        r#"[{"SensorUnsubscribeCmd":{"Id":5,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Battery"}}]"#,
      ],
    );
    assert_valid(
      &validators,
      "buttplug-schema-v3-server.json",
      &[
        r#"[{"ServerInfo":{"Id":1,"MessageVersion":3,"MaxPingTime":0,"ServerName":"Buttplug Server"}}]"#,
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Lovense Lush","DeviceDisplayName":"My Lush","DeviceMessageTimingGap":100,"DeviceMessages":{"ScalarCmd":[{"FeatureDescriptor":"Vibrator","ActuatorType":"Vibrate","StepCount":20}],"SensorReadCmd":[{"FeatureDescriptor":"Battery","SensorType":"Battery","SensorRange":[[0,100]]}],"StopDeviceCmd":{}}}}]"#,
        r#"[{"SensorReading":{"Id":3,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Battery","Data":[85]}}]"#,
      ],
    );

    // Round-trip a real DeviceAddedV3 containing SensorRange (custom range_sequence_serialize)
    let v3_attrs = ClientDeviceMessageAttributesV3 {
      scalar_cmd: Some(vec![ClientGenericDeviceMessageAttributesV3::new(
        "Vibrator",
        20,
        OutputType::Vibrate,
      )]),
      rotate_cmd: None,
      linear_cmd: None,
      sensor_read_cmd: Some(vec![SensorDeviceMessageAttributesV3 {
        feature_descriptor: "Battery".to_owned(),
        sensor_type: InputType::Battery,
        sensor_range: vec![0..=100],
        index: 0,
        feature: DeviceFeature::default(),
      }]),
      sensor_subscribe_cmd: None,
      stop_device_cmd: NullDeviceMessageAttributesV1::default(),
      fleshlight_launch_fw12_cmd: None,
      vorze_a10_cyclone_cmd: None,
    };
    let msg = vec![ButtplugServerMessageV3::DeviceAdded(DeviceAddedV3::new(
      0,
      "Lovense Lush",
      &Some("My Lush".to_owned()),
      100,
      &v3_attrs,
    ))];
    let serialized = serde_json::to_value(&msg).expect("DeviceAddedV3 should serialize");
    validators["buttplug-schema-v3-server.json"]
      .validate(&serialized)
      .unwrap_or_else(|e| panic!("Serialized DeviceAddedV3 failed v3 server schema: {e}"));

    assert_invalid(
      &validators,
      "buttplug-schema-v3-client.json",
      &[
        r#"[]"#,
        r#"[{"BatteryLevelCmd":{"Id":1,"DeviceIndex":0}}]"#,
        r#"[{"Disconnect":{"Id":1}}]"#,
      ],
    );
  }

  #[test]
  fn test_v4_wire_fixtures() {
    let validators = build_validators();
    assert_valid(
      &validators,
      "buttplug-schema-v4-client.json",
      &[
        r#"[{"RequestServerInfo":{"Id":1,"ClientName":"Test Client","ProtocolVersionMajor":4,"ProtocolVersionMinor":0}}]"#,
        r#"[{"Ping":{"Id":2}}]"#,
        r#"[{"StartScanning":{"Id":3}},{"StopScanning":{"Id":4}},{"RequestDeviceList":{"Id":5}}]"#,
        r#"[{"OutputCmd":{"Id":6,"DeviceIndex":0,"FeatureIndex":0,"Command":{"Vibrate":{"Value":50}}}}]"#,
        r#"[{"OutputCmd":{"Id":7,"DeviceIndex":0,"FeatureIndex":0,"Command":{"HwPositionWithDuration":{"Value":100,"Duration":500}}}}]"#,
        r#"[{"InputCmd":{"Id":8,"DeviceIndex":0,"FeatureIndex":1,"Type":"Battery","Command":"Read"}}]"#,
        r#"[{"InputCmd":{"Id":8,"DeviceIndex":0,"FeatureIndex":1,"Type":"Battery","Command":"read"}}]"#,
        r#"[{"InputCmd":{"Id":8,"DeviceIndex":0,"FeatureIndex":1,"Type":"Battery","Command":"subscribe"}}]"#,
        r#"[{"InputCmd":{"Id":8,"DeviceIndex":0,"FeatureIndex":1,"Type":"Battery","Command":"unsubscribe"}}]"#,
        r#"[{"StopCmd":{"Id":9,"DeviceIndex":0,"FeatureIndex":0,"Inputs":true,"Outputs":true}}]"#,
        r#"[{"Disconnect":{"Id":10}}]"#,
      ],
    );
    assert_valid(
      &validators,
      "buttplug-schema-v4-server.json",
      &[
        r#"[{"ServerInfo":{"Id":1,"ProtocolVersionMajor":4,"ProtocolVersionMinor":0,"MaxPingTime":0,"ServerName":"Buttplug Server"}}]"#,
        r#"[{"Ok":{"Id":2}}]"#,
        r#"[{"Error":{"Id":1,"ErrorMessage":"Invalid command","ErrorCode":3}}]"#,
        r#"[{"ScanningFinished":{"Id":0}}]"#,
        r#"[{"InputReading":{"Id":8,"DeviceIndex":0,"FeatureIndex":1,"Reading":{"Battery":{"Value":85}}}}]"#,
        r#"[{"DeviceList":{"Id":0,"Devices":{"0":{"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceFeatures":{"0":{"FeatureIndex":0,"FeatureDescription":"Battery","Input":{"Battery":{"Value":[[0,100]],"Command":["read"]}}}}}}}}]"#,
        r#"[{"DeviceList":{"Id":1,"Devices":{"0":{"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceFeatures":{"0":{"FeatureIndex":0,"FeatureDescription":"Battery","Input":{"Battery":{"Value":[[0,100]],"Command":["Read","Read"]}}}}}}}}]"#,
      ],
    );

    // Round-trip a real DeviceListV4 exercising SmallVecEnumMap, bitflags_seq, and RangeInclusive
    let mut output = SmallVecEnumMap::default();
    output.push(DeviceFeatureOutput::Vibrate(
      DeviceFeatureOutputValueProperties::new(RangeInclusive::new(0, 20)),
    ));
    let mut input = SmallVecEnumMap::default();
    input.push(DeviceFeatureInput::Battery(
      DeviceFeatureInputProperties::new(
        &[RangeInclusive::new(0, 100)],
        &InputCommandType::Read.into(),
      ),
    ));
    let feature = DeviceFeature::new(0, "Main Vibrator", &output, &input);
    let mut features = std::collections::BTreeMap::new();
    features.insert(0, feature);
    let dl = vec![ButtplugServerMessageV4::DeviceList(DeviceListV4::new(
      vec![DeviceMessageInfoV4::new(
        0,
        "Test Device",
        &Some("Display".to_owned()),
        50,
        &features,
      )],
    ))];
    let serialized = serde_json::to_value(&dl).expect("DeviceListV4 should serialize");
    validators["buttplug-schema-v4-server.json"]
      .validate(&serialized)
      .unwrap_or_else(|e| panic!("Serialized DeviceListV4 failed v4 server schema: {e}"));

    assert_invalid(
      &validators,
      "buttplug-schema-v4-client.json",
      &[
        r#"[]"#,
        r#"[{"OutputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Command":{"Vibrate":{"Value":"bad"}}}}]"#,
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":0.5,"ActuatorType":"Vibrate"}]}}]"#,
      ],
    );

    // Verify all 10 schemas reject empty arrays
    let empty = json!([]);
    for (name, validator) in &validators {
      assert!(
        !validator.is_valid(&empty),
        "Schema {name} should reject empty message array"
      );
    }
  }

  #[test]
  fn test_schema_validator_constraints() {
    let validators = build_validators();

    // StartScanning with Id: 0 is rejected across v0-v4 client schemas
    for schema_name in [
      "buttplug-schema-v0-client.json",
      "buttplug-schema-v1-client.json",
      "buttplug-schema-v2-client.json",
      "buttplug-schema-v3-client.json",
      "buttplug-schema-v4-client.json",
    ] {
      assert_invalid(
        &validators,
        schema_name,
        &[r#"[{"StartScanning":{"Id":0}}]"#],
      );
    }

    // System messages (ScanningFinished, DeviceRemoved) with Id: 1 are rejected across v0-v4 server schemas
    for schema_name in [
      "buttplug-schema-v0-server.json",
      "buttplug-schema-v1-server.json",
      "buttplug-schema-v2-server.json",
      "buttplug-schema-v3-server.json",
      "buttplug-schema-v4-server.json",
    ] {
      assert_invalid(
        &validators,
        schema_name,
        &[
          r#"[{"ScanningFinished":{"Id":1}}]"#,
          r#"[{"DeviceRemoved":{"Id":1,"DeviceIndex":0}}]"#,
          r#"[{"Ok":{"Id":0}}]"#,
        ],
      );
    }

    // DeviceAdded with Id: 1 is rejected across v0-v3 server schemas
    assert_invalid(
      &validators,
      "buttplug-schema-v0-server.json",
      &[
        r#"[{"DeviceAdded":{"Id":1,"DeviceIndex":0,"DeviceName":"Test","DeviceMessages":["StopDeviceCmd"]}}]"#,
      ],
    );
    for schema_name in [
      "buttplug-schema-v1-server.json",
      "buttplug-schema-v2-server.json",
    ] {
      assert_invalid(
        &validators,
        schema_name,
        &[
          r#"[{"DeviceAdded":{"Id":1,"DeviceIndex":0,"DeviceName":"Test","DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
        ],
      );
    }
    assert_invalid(
      &validators,
      "buttplug-schema-v3-server.json",
      &[
        r#"[{"DeviceAdded":{"Id":1,"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
      ],
    );

    // Legacy v0/v1 commands: SingleMotorVibrateCmd, FleshlightLaunchFW12Cmd, VorzeA10CycloneCmd
    for schema_name in [
      "buttplug-schema-v0-client.json",
      "buttplug-schema-v1-client.json",
    ] {
      assert_invalid(
        &validators,
        schema_name,
        &[
          r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":1.5}}]"#,
          r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":-0.1}}]"#,
          r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":100,"Speed":50}}]"#,
          r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":50,"Speed":100}}]"#,
          r#"[{"VorzeA10CycloneCmd":{"Id":1,"DeviceIndex":0,"Speed":100,"Clockwise":true}}]"#,
        ],
      );
      assert_valid(
        &validators,
        schema_name,
        &[
          r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":0.0}}]"#,
          r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":1.0}}]"#,
          r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":0,"Speed":0}}]"#,
          r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":99,"Speed":99}}]"#,
          r#"[{"VorzeA10CycloneCmd":{"Id":1,"DeviceIndex":0,"Speed":99,"Clockwise":false}}]"#,
        ],
      );
    }

    // v1-v3 VibrateCmd, RotateCmd, LinearCmd bounds and non-empty subcommand arrays
    for schema_name in [
      "buttplug-schema-v1-client.json",
      "buttplug-schema-v2-client.json",
      "buttplug-schema-v3-client.json",
    ] {
      assert_invalid(
        &validators,
        schema_name,
        &[
          r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":-0.1}]}}]"#,
          r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":1.1}]}}]"#,
          r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[]}}]"#,
          r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":-0.1,"Clockwise":true}]}}]"#,
          r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":1.1,"Clockwise":true}]}}]"#,
          r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[]}}]"#,
          r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":100,"Position":-0.1}]}}]"#,
          r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":100,"Position":1.5}]}}]"#,
          r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[]}}]"#,
        ],
      );
      assert_valid(
        &validators,
        schema_name,
        &[
          r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.0},{"Index":1,"Speed":1.0}]}}]"#,
          r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":0.0,"Clockwise":true},{"Index":1,"Speed":1.0,"Clockwise":false}]}}]"#,
          r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":0,"Position":0.0},{"Index":1,"Duration":100,"Position":1.0}]}}]"#,
        ],
      );
    }

    // v3 ScalarCmd bounds and non-empty subcommand array
    assert_invalid(
      &validators,
      "buttplug-schema-v3-client.json",
      &[
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":-0.1,"ActuatorType":"Vibrate"}]}}]"#,
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":1.1,"ActuatorType":"Vibrate"}]}}]"#,
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[]}}]"#,
      ],
    );

    // v2 BatteryLevelReading bounds and Id
    assert_invalid(
      &validators,
      "buttplug-schema-v2-server.json",
      &[
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":1.1}}]"#,
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":-0.1}}]"#,
        r#"[{"BatteryLevelReading":{"Id":0,"DeviceIndex":0,"BatteryLevel":0.5}}]"#,
      ],
    );
    assert_valid(
      &validators,
      "buttplug-schema-v2-server.json",
      &[
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":0.0}}]"#,
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":1.0}}]"#,
      ],
    );
  }
}
