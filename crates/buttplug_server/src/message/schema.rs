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

fn is_integer_schema(map: &serde_json::Map<String, Value>) -> bool {
  match map.get("type") {
    Some(Value::String(s)) => s == "integer",
    Some(Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some("integer")),
    _ => false,
  }
}

fn tighten_int_bounds(obj: &mut serde_json::Map<String, Value>, min: i64, max: i64) {
  let effective_min = match obj.get("minimum").and_then(Value::as_i64) {
    Some(existing) => existing.max(min),
    None => min,
  };
  let effective_max = match obj.get("maximum").and_then(Value::as_i64) {
    Some(existing) => existing.min(max),
    None => max,
  };
  obj.insert("minimum".to_owned(), Value::from(effective_min));
  obj.insert("maximum".to_owned(), Value::from(effective_max));
}

fn apply_integer_bit_bounds(val: &mut Value) {
  match val {
    Value::Object(map) => {
      if is_integer_schema(map)
        && let Some(format) = map.get("format").and_then(Value::as_str)
      {
        match format {
          "uint8" => tighten_int_bounds(map, i64::from(u8::MIN), i64::from(u8::MAX)),
          "uint16" => tighten_int_bounds(map, i64::from(u16::MIN), i64::from(u16::MAX)),
          "uint32" => tighten_int_bounds(map, i64::from(u32::MIN), i64::from(u32::MAX)),
          "int8" => tighten_int_bounds(map, i64::from(i8::MIN), i64::from(i8::MAX)),
          "int16" => tighten_int_bounds(map, i64::from(i16::MIN), i64::from(i16::MAX)),
          "int32" => tighten_int_bounds(map, i64::from(i32::MIN), i64::from(i32::MAX)),
          _ => {}
        }
      }
      for child in map.values_mut() {
        apply_integer_bit_bounds(child);
      }
    }
    Value::Array(items) => {
      for item in items {
        apply_integer_bit_bounds(item);
      }
    }
    _ => {}
  }
}

fn message_array_schema<T: schemars::JsonSchema>(title: &str) -> Value {
  let schema = schemars::schema_for!(Vec<T>);
  let mut val = serde_json::to_value(&schema).expect("Schema should serialize to JSON");
  apply_integer_bit_bounds(&mut val);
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
  use std::{collections::HashMap, fmt::Debug, fs, path::Path};

  use buttplug_core::{
    message::{
      ButtplugClientMessageV4,
      ButtplugMessage,
      ButtplugMessageFinalizer,
      ButtplugMessageSpecVersion,
      ButtplugMessageValidator,
      ButtplugServerMessageV4,
      DeviceFeature,
      DeviceFeatureInput,
      DeviceFeatureInputProperties,
      DeviceFeatureOutput,
      DeviceFeatureOutputValueProperties,
      DeviceListV4,
      DeviceMessageInfoV4,
      DeviceRemovedV0,
      DisconnectV4,
      ErrorCode,
      ErrorV0,
      InputCmdV4,
      InputCommandType,
      InputReadingV4,
      InputType,
      InputTypeReading,
      InputValue,
      OkV0,
      OutputCmdV4,
      OutputCommand,
      OutputType,
      OutputValue,
      PingV0,
      RequestServerInfoV4,
      ScanningFinishedV0,
      ServerInfoV4,
      StartScanningV0,
      StopCmdV4,
      serializer::json_serializer::{deserialize_to_message, vec_to_protocol_json},
    },
    util::{range::RangeInclusive, small_vec_enum_map::SmallVecEnumMap},
  };
  use serde::de::DeserializeOwned;
  use serde_json::{Value, json};

  use super::*;
  use crate::message::{
    BatteryLevelCmdV2,
    BatteryLevelReadingV2,
    ButtplugDeviceMessageNameV0,
    ClientDeviceMessageAttributesV1,
    ClientDeviceMessageAttributesV2,
    ClientDeviceMessageAttributesV3,
    ClientGenericDeviceMessageAttributesV3,
    DeviceAddedV0,
    DeviceAddedV1,
    DeviceAddedV2,
    DeviceAddedV3,
    DeviceListV0,
    DeviceListV1,
    DeviceListV2,
    DeviceListV3,
    DeviceMessageInfoV0,
    DeviceMessageInfoV1,
    DeviceMessageInfoV2,
    DeviceMessageInfoV3,
    FleshlightLaunchFW12CmdV0,
    GenericDeviceMessageAttributesV1,
    GenericDeviceMessageAttributesV2,
    LinearCmdV1,
    NullDeviceMessageAttributesV1,
    RequestServerInfoV1,
    RotateCmdV1,
    RotationSubcommandV1,
    ScalarCmdV3,
    ScalarSubcommandV3,
    SensorDeviceMessageAttributesV3,
    SensorReadCmdV3,
    SensorReadingV3,
    ServerInfoV0,
    ServerInfoV2,
    SingleMotorVibrateCmdV0,
    StopAllDevicesV0,
    StopDeviceCmdV0,
    VectorSubcommandV1,
    VibrateCmdV1,
    VibrateSubcommandV1,
    VorzeA10CycloneCmdV0,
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

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  enum Expected {
    Accept,
    Reject,
  }

  #[derive(Clone, Copy, Debug)]
  enum ProtocolTarget {
    V0Client,
    V0Server,
    V1Client,
    V1Server,
    V2Client,
    V2Server,
    V3Client,
    V3Server,
    V4Client,
    V4Server,
  }

  impl ProtocolTarget {
    fn schema_name(self) -> &'static str {
      match self {
        Self::V0Client => "buttplug-schema-v0-client.json",
        Self::V0Server => "buttplug-schema-v0-server.json",
        Self::V1Client => "buttplug-schema-v1-client.json",
        Self::V1Server => "buttplug-schema-v1-server.json",
        Self::V2Client => "buttplug-schema-v2-client.json",
        Self::V2Server => "buttplug-schema-v2-server.json",
        Self::V3Client => "buttplug-schema-v3-client.json",
        Self::V3Server => "buttplug-schema-v3-server.json",
        Self::V4Client => "buttplug-schema-v4-client.json",
        Self::V4Server => "buttplug-schema-v4-server.json",
      }
    }
  }

  fn check_dual_path<T>(
    validator: &jsonschema::Validator,
    schema_name: &str,
    fixture_name: &str,
    json_str: &str,
    expected: Expected,
  ) -> Result<(), String>
  where
    T: DeserializeOwned + ButtplugMessageFinalizer + ButtplugMessageValidator + Clone + Debug,
  {
    let instance: Value = serde_json::from_str(json_str).unwrap_or_else(|e| {
      panic!("[{fixture_name}] Invalid JSON literal for {schema_name}: {e}\n{json_str}")
    });

    let schema_res = validator.validate(&instance);
    let serde_res = deserialize_to_message::<T>(json_str);
    let mut errors = Vec::new();

    match expected {
      Expected::Accept => {
        if let Err(err) = schema_res {
          errors.push(format!(
            "[{fixture_name}] Schema validator ({schema_name}) rejected fixture expected to Accept: {err}"
          ));
        }
        if let Err(err) = serde_res {
          errors.push(format!(
            "[{fixture_name}] deserialize_to_message ({schema_name}) rejected fixture expected to Accept: {err}"
          ));
        }
      }
      Expected::Reject => {
        if schema_res.is_ok() {
          errors.push(format!(
            "[{fixture_name}] Schema validator ({schema_name}) accepted fixture expected to Reject"
          ));
        }
        if let Ok(msgs) = serde_res {
          errors.push(format!(
            "[{fixture_name}] deserialize_to_message ({schema_name}) accepted fixture expected to Reject: {msgs:?}"
          ));
        }
      }
    }

    if errors.is_empty() {
      Ok(())
    } else {
      Err(format!("{}\n  JSON: {json_str}", errors.join("\n  ")))
    }
  }

  fn run_dual_path(
    validators: &HashMap<&'static str, jsonschema::Validator>,
    target: ProtocolTarget,
    fixture_name: &str,
    json_str: &str,
    expected: Expected,
  ) -> Result<(), String> {
    let schema_name = target.schema_name();
    let validator = &validators[schema_name];
    match target {
      ProtocolTarget::V0Client => check_dual_path::<ButtplugClientMessageV0>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V0Server => check_dual_path::<ButtplugServerMessageV0>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V1Client => check_dual_path::<ButtplugClientMessageV1>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V1Server => check_dual_path::<ButtplugServerMessageV1>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V2Client => check_dual_path::<ButtplugClientMessageV2>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V2Server => check_dual_path::<ButtplugServerMessageV2>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V3Client => check_dual_path::<ButtplugClientMessageV3>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V3Server => check_dual_path::<ButtplugServerMessageV3>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V4Client => check_dual_path::<ButtplugClientMessageV4>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
      ProtocolTarget::V4Server => check_dual_path::<ButtplugServerMessageV4>(
        validator,
        schema_name,
        fixture_name,
        json_str,
        expected,
      ),
    }
  }

  fn assert_produced_valid<T>(
    validators: &HashMap<&'static str, jsonschema::Validator>,
    target: ProtocolTarget,
    label: &str,
    msgs: &[T],
  ) where
    T: ButtplugMessage + serde::Serialize + serde::de::DeserializeOwned + Debug,
  {
    let json_str = vec_to_protocol_json(msgs)
      .unwrap_or_else(|e| panic!("[{label}] vec_to_protocol_json failed: {e:?}"));
    let val: Value = serde_json::from_str(&json_str)
      .unwrap_or_else(|e| panic!("[{label}] Produced invalid JSON: {e}\n{json_str}"));
    let schema_name = target.schema_name();
    if let Err(err) = validators[schema_name].validate(&val) {
      panic!("[{label}] Produced JSON failed {schema_name} validation: {err}\nJSON: {json_str}");
    }
  }

  #[test]
  fn test_dual_path_boundary_matrix() {
    let validators = build_validators();

    let matrix: &[(ProtocolTarget, &str, &str, Expected)] = &[
      // 1. IDs: non-system commands/replies (0 rejected, 1 accepted)
      (
        ProtocolTarget::V0Client,
        "v0 StartScanning Id:0",
        r#"[{"StartScanning":{"Id":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 StartScanning Id:1",
        r#"[{"StartScanning":{"Id":1}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 StartScanning Id:0",
        r#"[{"StartScanning":{"Id":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 StartScanning Id:1",
        r#"[{"StartScanning":{"Id":1}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd Id:0",
        r#"[{"VibrateCmd":{"Id":0,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.5}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd Id:1",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.5}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 ServerInfo Id:0",
        r#"[{"ServerInfo":{"Id":0,"MajorVersion":0,"MinorVersion":0,"BuildVersion":0,"MessageVersion":0,"MaxPingTime":0,"ServerName":"S"}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 ServerInfo Id:1",
        r#"[{"ServerInfo":{"Id":1,"MajorVersion":0,"MinorVersion":0,"BuildVersion":0,"MessageVersion":0,"MaxPingTime":0,"ServerName":"S"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 ServerInfo Id:0",
        r#"[{"ServerInfo":{"Id":0,"ProtocolVersionMajor":4,"ProtocolVersionMinor":0,"MaxPingTime":0,"ServerName":"S"}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 ServerInfo Id:1",
        r#"[{"ServerInfo":{"Id":1,"ProtocolVersionMajor":4,"ProtocolVersionMinor":0,"MaxPingTime":0,"ServerName":"S"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 Ok Id:0",
        r#"[{"Ok":{"Id":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 Ok Id:1",
        r#"[{"Ok":{"Id":1}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 Ok Id:0",
        r#"[{"Ok":{"Id":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 Ok Id:1",
        r#"[{"Ok":{"Id":1}}]"#,
        Expected::Accept,
      ),
      // 1b. IDs: system-only events (0 accepted, 1 rejected)
      (
        ProtocolTarget::V0Server,
        "v0 ScanningFinished Id:0",
        r#"[{"ScanningFinished":{"Id":0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 ScanningFinished Id:1",
        r#"[{"ScanningFinished":{"Id":1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 ScanningFinished Id:0",
        r#"[{"ScanningFinished":{"Id":0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 ScanningFinished Id:1",
        r#"[{"ScanningFinished":{"Id":1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 DeviceRemoved Id:0",
        r#"[{"DeviceRemoved":{"Id":0,"DeviceIndex":0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 DeviceRemoved Id:1",
        r#"[{"DeviceRemoved":{"Id":1,"DeviceIndex":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 DeviceRemoved Id:0",
        r#"[{"DeviceRemoved":{"Id":0,"DeviceIndex":0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 DeviceRemoved Id:1",
        r#"[{"DeviceRemoved":{"Id":1,"DeviceIndex":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 DeviceAdded Id:0",
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"D","DeviceMessages":["StopDeviceCmd"]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 DeviceAdded Id:1",
        r#"[{"DeviceAdded":{"Id":1,"DeviceIndex":0,"DeviceName":"D","DeviceMessages":["StopDeviceCmd"]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Server,
        "v1 DeviceAdded Id:0",
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"D","DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Server,
        "v1 DeviceAdded Id:1",
        r#"[{"DeviceAdded":{"Id":1,"DeviceIndex":0,"DeviceName":"D","DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V2Server,
        "v2 DeviceAdded Id:0",
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"D","DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V2Server,
        "v2 DeviceAdded Id:1",
        r#"[{"DeviceAdded":{"Id":1,"DeviceIndex":0,"DeviceName":"D","DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 DeviceAdded Id:0",
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"D","DeviceMessageTimingGap":0,"DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 DeviceAdded Id:1",
        r#"[{"DeviceAdded":{"Id":1,"DeviceIndex":0,"DeviceName":"D","DeviceMessageTimingGap":0,"DeviceMessages":{"StopDeviceCmd":{}}}}]"#,
        Expected::Reject,
      ),
      // 1c. IDs: dual-purpose messages (0 and 1 both accepted)
      (
        ProtocolTarget::V0Server,
        "v0 Error Id:0",
        r#"[{"Error":{"Id":0,"ErrorCode":3,"ErrorMessage":"err"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 Error Id:1",
        r#"[{"Error":{"Id":1,"ErrorCode":3,"ErrorMessage":"err"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 SensorReading Id:0",
        r#"[{"SensorReading":{"Id":0,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Battery","Data":[50]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 SensorReading Id:1",
        r#"[{"SensorReading":{"Id":1,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Battery","Data":[50]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Id:0",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Battery":{"Value":50}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Id:1",
        r#"[{"InputReading":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Battery":{"Value":50}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 DeviceList Id:0",
        r#"[{"DeviceList":{"Id":0,"Devices":{}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 DeviceList Id:1",
        r#"[{"DeviceList":{"Id":1,"Devices":{}}}]"#,
        Expected::Accept,
      ),
      // 1d. IDs: negative (-1) and u32 overflow (4294967296) rejected
      (
        ProtocolTarget::V0Client,
        "v0 Ping Id:-1",
        r#"[{"Ping":{"Id":-1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Ping Id:u32_overflow",
        r#"[{"Ping":{"Id":4294967296}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 Ping Id:-1",
        r#"[{"Ping":{"Id":-1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 Ping Id:u32_overflow",
        r#"[{"Ping":{"Id":4294967296}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 Error Id:-1",
        r#"[{"Error":{"Id":-1,"ErrorCode":3,"ErrorMessage":"err"}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 Error Id:u32_overflow",
        r#"[{"Error":{"Id":4294967296,"ErrorCode":3,"ErrorMessage":"err"}}]"#,
        Expected::Reject,
      ),
      // 2. Numeric bounds: float [0.0, 1.0]
      (
        ProtocolTarget::V0Client,
        "v0 SingleMotorVibrateCmd Speed:-0.1",
        r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":-0.1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 SingleMotorVibrateCmd Speed:0.0",
        r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":0.0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 SingleMotorVibrateCmd Speed:1.0",
        r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":1.0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 SingleMotorVibrateCmd Speed:1.1",
        r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":1.1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd Speed:-0.1",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":-0.1}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd Speed:0.0",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.0}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd Speed:1.0",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":1.0}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd Speed:1.1",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":1.1}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 RotateCmd Speed:-0.1",
        r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":-0.1,"Clockwise":true}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 RotateCmd Speed:0.0",
        r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":0.0,"Clockwise":true}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 RotateCmd Speed:1.0",
        r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":1.0,"Clockwise":false}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 RotateCmd Speed:1.1",
        r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":1.1,"Clockwise":true}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 LinearCmd Position:-0.1",
        r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":100,"Position":-0.1}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 LinearCmd Position:0.0",
        r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":100,"Position":0.0}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 LinearCmd Position:1.0",
        r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":100,"Position":1.0}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 LinearCmd Position:1.1",
        r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":100,"Position":1.1}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V2Server,
        "v2 BatteryLevelReading:-0.1",
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":-0.1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V2Server,
        "v2 BatteryLevelReading:0.0",
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":0.0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V2Server,
        "v2 BatteryLevelReading:1.0",
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":1.0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V2Server,
        "v2 BatteryLevelReading:1.1",
        r#"[{"BatteryLevelReading":{"Id":1,"DeviceIndex":0,"BatteryLevel":1.1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Client,
        "v3 ScalarCmd Scalar:-0.1",
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":-0.1,"ActuatorType":"Vibrate"}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Client,
        "v3 ScalarCmd Scalar:0.0",
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":0.0,"ActuatorType":"Vibrate"}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Client,
        "v3 ScalarCmd Scalar:1.0",
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":1.0,"ActuatorType":"Vibrate"}]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Client,
        "v3 ScalarCmd Scalar:1.1",
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":1.1,"ActuatorType":"Vibrate"}]}}]"#,
        Expected::Reject,
      ),
      // 2b. Numeric bounds: integer [0, 99]
      (
        ProtocolTarget::V0Client,
        "v0 Fleshlight Position:-1",
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":-1,"Speed":50}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Fleshlight Speed:-1",
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":50,"Speed":-1}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Fleshlight 0/0",
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":0,"Speed":0}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Fleshlight 99/99",
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":99,"Speed":99}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Fleshlight Position:100",
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":100,"Speed":50}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Fleshlight Speed:100",
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":50,"Speed":100}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Vorze Speed:-1",
        r#"[{"VorzeA10CycloneCmd":{"Id":1,"DeviceIndex":0,"Speed":-1,"Clockwise":true}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Vorze Speed:0",
        r#"[{"VorzeA10CycloneCmd":{"Id":1,"DeviceIndex":0,"Speed":0,"Clockwise":true}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Vorze Speed:99",
        r#"[{"VorzeA10CycloneCmd":{"Id":1,"DeviceIndex":0,"Speed":99,"Clockwise":false}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Vorze Speed:100",
        r#"[{"VorzeA10CycloneCmd":{"Id":1,"DeviceIndex":0,"Speed":100,"Clockwise":true}}]"#,
        Expected::Reject,
      ),
      // 2b. Signed integer bit-width bounds (i8 and i32)
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Rssi i8 underflow",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Rssi":{"Value":-129}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Rssi i8 min",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Rssi":{"Value":-128}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Rssi i8 max",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Rssi":{"Value":127}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Rssi i8 overflow",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Rssi":{"Value":128}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Pressure i32 underflow",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Pressure":{"Value":-2147483649}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Pressure i32 min",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Pressure":{"Value":-2147483648}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Pressure i32 max",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Pressure":{"Value":2147483647}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 InputReading Pressure i32 overflow",
        r#"[{"InputReading":{"Id":0,"DeviceIndex":0,"FeatureIndex":0,"Reading":{"Pressure":{"Value":2147483648}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 SensorReading Data i32 underflow",
        r#"[{"SensorReading":{"Id":1,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Pressure","Data":[-2147483649]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 SensorReading Data i32 extrema",
        r#"[{"SensorReading":{"Id":1,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Pressure","Data":[-2147483648,2147483647]}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 SensorReading Data i32 overflow",
        r#"[{"SensorReading":{"Id":1,"DeviceIndex":0,"SensorIndex":0,"SensorType":"Pressure","Data":[2147483648]}}]"#,
        Expected::Reject,
      ),
      // 3. Arrays: empty top-level [] rejected across all versions
      (
        ProtocolTarget::V0Client,
        "v0 client empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Server,
        "v0 server empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 client empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Server,
        "v1 server empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V2Client,
        "v2 client empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V2Server,
        "v2 server empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Client,
        "v3 client empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 server empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 client empty array",
        "[]",
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 server empty array",
        "[]",
        Expected::Reject,
      ),
      // 3b. Arrays: empty subcommand arrays rejected
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd Speeds:[]",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 RotateCmd Rotations:[]",
        r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 LinearCmd Vectors:[]",
        r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Client,
        "v3 ScalarCmd Scalars:[]",
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[]}}]"#,
        Expected::Reject,
      ),
      // 3c. Arrays: multi-element array with invalid second element rejected
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd second speed 1.5",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":0.5},{"Index":1,"Speed":1.5}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Client,
        "v3 ScalarCmd second scalar -0.1",
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":0.5,"ActuatorType":"Vibrate"},{"Index":1,"Scalar":-0.1,"ActuatorType":"Vibrate"}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 batch second message Id:0",
        r#"[{"Ping":{"Id":1}},{"StartScanning":{"Id":0}}]"#,
        Expected::Reject,
      ),
      // 4. Field handling: missing required, wrong type, unknown payload field accepted
      (
        ProtocolTarget::V0Client,
        "v0 SingleMotorVibrateCmd missing Speed",
        r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 ServerInfo missing ServerName",
        r#"[{"ServerInfo":{"Id":1,"ProtocolVersionMajor":4,"ProtocolVersionMinor":0,"MaxPingTime":0}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 OutputCmd wrong Value type",
        r#"[{"OutputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Command":{"Vibrate":{"Value":"fast"}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V1Client,
        "v1 VibrateCmd wrong Speed type",
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":"half"}]}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V0Client,
        "v0 Ping unknown payload field accepted",
        r#"[{"Ping":{"Id":1,"FutureField":"hello"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 OutputCmd unknown payload field accepted",
        r#"[{"OutputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Command":{"Vibrate":{"Value":50}},"FutureField":123}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 Ok unknown payload field accepted",
        r#"[{"Ok":{"Id":1,"ExtraInfo":true}}]"#,
        Expected::Accept,
      ),
      // 5. Custom serde: lowercase InputCommandType aliases, duplicate bitflags, SensorRange
      (
        ProtocolTarget::V4Client,
        "v4 InputCmd lowercase read",
        r#"[{"InputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Type":"Battery","Command":"read"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 InputCmd lowercase subscribe",
        r#"[{"InputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Type":"Button","Command":"subscribe"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Client,
        "v4 InputCmd lowercase unsubscribe",
        r#"[{"InputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Type":"Button","Command":"unsubscribe"}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 DeviceList lowercase commands",
        r#"[{"DeviceList":{"Id":0,"Devices":{"0":{"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceFeatures":{"0":{"FeatureIndex":0,"FeatureDescription":"Battery","Input":{"Battery":{"Value":[[0,100]],"Command":["read","subscribe","unsubscribe"]}}}}}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V4Server,
        "v4 DeviceList duplicate bitflags",
        r#"[{"DeviceList":{"Id":1,"Devices":{"0":{"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceFeatures":{"0":{"FeatureIndex":0,"FeatureDescription":"Battery","Input":{"Battery":{"Value":[[0,100]],"Command":["Read","Read"]}}}}}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 DeviceAdded valid SensorRange",
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceMessages":{"SensorReadCmd":[{"FeatureDescriptor":"Battery","SensorType":"Battery","SensorRange":[[0,100]]}],"StopDeviceCmd":{}}}}]"#,
        Expected::Accept,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 DeviceAdded SensorRange 1-element tuple rejected",
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceMessages":{"SensorReadCmd":[{"FeatureDescriptor":"Battery","SensorType":"Battery","SensorRange":[[0]]}],"StopDeviceCmd":{}}}}]"#,
        Expected::Reject,
      ),
      (
        ProtocolTarget::V3Server,
        "v3 DeviceAdded SensorRange 3-element tuple rejected",
        r#"[{"DeviceAdded":{"Id":0,"DeviceIndex":0,"DeviceName":"Test","DeviceMessageTimingGap":0,"DeviceMessages":{"SensorReadCmd":[{"FeatureDescriptor":"Battery","SensorType":"Battery","SensorRange":[[0,1,2]]}],"StopDeviceCmd":{}}}}]"#,
        Expected::Reject,
      ),
    ];

    let mut failures = Vec::new();
    for (target, name, json_str, expected) in matrix {
      if let Err(err) = run_dual_path(&validators, *target, name, json_str, *expected) {
        failures.push(err);
      }
    }
    assert!(
      failures.is_empty(),
      "Dual-path matrix failures ({}):\n{}",
      failures.len(),
      failures.join("\n")
    );
  }

  #[test]
  fn test_representative_producer_messages_validate_against_schemas() {
    let validators = build_validators();

    // v0 client
    assert_produced_valid(
      &validators,
      ProtocolTarget::V0Client,
      "v0 client producers",
      &[
        ButtplugClientMessageV0::RequestServerInfo(RequestServerInfoV1::new(
          "Test Client",
          ButtplugMessageSpecVersion::Version0,
        )),
        ButtplugClientMessageV0::Ping(PingV0::default()),
        ButtplugClientMessageV0::StartScanning(StartScanningV0::default()),
        ButtplugClientMessageV0::SingleMotorVibrateCmd(SingleMotorVibrateCmdV0::new(0, 0.5)),
        ButtplugClientMessageV0::FleshlightLaunchFW12Cmd(FleshlightLaunchFW12CmdV0::new(0, 50, 90)),
        ButtplugClientMessageV0::VorzeA10CycloneCmd(VorzeA10CycloneCmdV0::new(0, 50, true)),
        ButtplugClientMessageV0::StopDeviceCmd(StopDeviceCmdV0::new(0)),
        ButtplugClientMessageV0::StopAllDevices(StopAllDevicesV0::default()),
      ],
    );

    // v0 server
    let mut dl_v0 = DeviceListV0 {
      id: 1,
      devices: vec![DeviceMessageInfoV0 {
        device_index: 0,
        device_name: "Test V0".to_owned(),
        device_messages: vec![ButtplugDeviceMessageNameV0::SingleMotorVibrateCmd],
      }],
    };
    dl_v0.set_id(1);
    assert_produced_valid(
      &validators,
      ProtocolTarget::V0Server,
      "v0 server producers",
      &[
        ButtplugServerMessageV0::ServerInfo(ServerInfoV0::new(
          "Buttplug Server",
          ButtplugMessageSpecVersion::Version0,
          0,
        )),
        ButtplugServerMessageV0::DeviceAdded(DeviceAddedV0 {
          id: 0,
          device_index: 0,
          device_name: "Test V0".to_owned(),
          device_messages: vec![ButtplugDeviceMessageNameV0::StopDeviceCmd],
        }),
        ButtplugServerMessageV0::DeviceList(dl_v0),
        ButtplugServerMessageV0::DeviceRemoved(DeviceRemovedV0::new(0)),
        ButtplugServerMessageV0::ScanningFinished(ScanningFinishedV0::default()),
        ButtplugServerMessageV0::Ok(OkV0::new(1)),
        ButtplugServerMessageV0::Error(ErrorV0::new(ErrorCode::ErrorMessage, "err", None)),
      ],
    );

    // v1 client
    assert_produced_valid(
      &validators,
      ProtocolTarget::V1Client,
      "v1 client producers",
      &[
        ButtplugClientMessageV1::RequestServerInfo(RequestServerInfoV1::new(
          "Test Client",
          ButtplugMessageSpecVersion::Version1,
        )),
        ButtplugClientMessageV1::VibrateCmd(VibrateCmdV1::new(
          0,
          vec![VibrateSubcommandV1::new(0, 0.5)],
        )),
        ButtplugClientMessageV1::RotateCmd(RotateCmdV1::new(
          0,
          vec![RotationSubcommandV1::new(0, 0.5, true)],
        )),
        ButtplugClientMessageV1::LinearCmd(LinearCmdV1::new(
          0,
          vec![VectorSubcommandV1::new(0, 500, 0.75)],
        )),
      ],
    );

    // v1 server
    let v1_attrs = ClientDeviceMessageAttributesV1 {
      vibrate_cmd: Some(GenericDeviceMessageAttributesV1::new(2)),
      rotate_cmd: None,
      linear_cmd: None,
      stop_device_cmd: NullDeviceMessageAttributesV1::default(),
      single_motor_vibrate_cmd: None,
      fleshlight_launch_fw12_cmd: None,
      vorze_a10_cyclone_cmd: None,
    };
    assert_produced_valid(
      &validators,
      ProtocolTarget::V1Server,
      "v1 server producers",
      &[
        ButtplugServerMessageV1::ServerInfo(ServerInfoV0::new(
          "Buttplug Server",
          ButtplugMessageSpecVersion::Version1,
          0,
        )),
        ButtplugServerMessageV1::DeviceAdded(DeviceAddedV1 {
          id: 0,
          device_index: 0,
          device_name: "Test V1".to_owned(),
          device_messages: v1_attrs.clone(),
        }),
        ButtplugServerMessageV1::DeviceList(DeviceListV1 {
          id: 1,
          devices: vec![DeviceMessageInfoV1 {
            device_index: 0,
            device_name: "Test V1".to_owned(),
            device_messages: v1_attrs,
          }],
        }),
        ButtplugServerMessageV1::Ok(OkV0::new(1)),
        ButtplugServerMessageV1::Error(ErrorV0::new(ErrorCode::ErrorDevice, "err", None)),
      ],
    );

    // v2 client
    assert_produced_valid(
      &validators,
      ProtocolTarget::V2Client,
      "v2 client producers",
      &[
        ButtplugClientMessageV2::RequestServerInfo(RequestServerInfoV1::new(
          "Test Client",
          ButtplugMessageSpecVersion::Version2,
        )),
        ButtplugClientMessageV2::VibrateCmd(VibrateCmdV1::new(
          0,
          vec![VibrateSubcommandV1::new(0, 0.5)],
        )),
        ButtplugClientMessageV2::RotateCmd(RotateCmdV1::new(
          0,
          vec![RotationSubcommandV1::new(0, 0.5, true)],
        )),
        ButtplugClientMessageV2::LinearCmd(LinearCmdV1::new(
          0,
          vec![VectorSubcommandV1::new(0, 500, 0.75)],
        )),
        ButtplugClientMessageV2::BatteryLevelCmd(BatteryLevelCmdV2::new(0)),
      ],
    );

    // v2 server
    let v2_attrs = ClientDeviceMessageAttributesV2 {
      vibrate_cmd: Some(GenericDeviceMessageAttributesV2 {
        feature_count: 1,
        step_count: vec![20],
      }),
      rotate_cmd: None,
      linear_cmd: None,
      battery_level_cmd: Some(NullDeviceMessageAttributesV1::default()),
      rssi_level_cmd: None,
      stop_device_cmd: NullDeviceMessageAttributesV1::default(),
      fleshlight_launch_fw12_cmd: None,
      vorze_a10_cyclone_cmd: None,
    };
    assert_produced_valid(
      &validators,
      ProtocolTarget::V2Server,
      "v2 server producers",
      &[
        ButtplugServerMessageV2::ServerInfo(ServerInfoV2::new(
          "Buttplug Server",
          ButtplugMessageSpecVersion::Version2,
          0,
        )),
        ButtplugServerMessageV2::DeviceAdded(DeviceAddedV2 {
          id: 0,
          device_index: 0,
          device_name: "Test V2".to_owned(),
          device_messages: v2_attrs.clone(),
        }),
        ButtplugServerMessageV2::DeviceList(DeviceListV2 {
          id: 1,
          devices: vec![DeviceMessageInfoV2 {
            device_index: 0,
            device_name: "Test V2".to_owned(),
            device_messages: v2_attrs,
          }],
        }),
        ButtplugServerMessageV2::BatteryLevelReading(BatteryLevelReadingV2::new(0, 0.85)),
        ButtplugServerMessageV2::Ok(OkV0::new(1)),
        ButtplugServerMessageV2::Error(ErrorV0::new(ErrorCode::ErrorMessage, "err", None)),
      ],
    );

    // v3 client
    assert_produced_valid(
      &validators,
      ProtocolTarget::V3Client,
      "v3 client producers",
      &[
        ButtplugClientMessageV3::RequestServerInfo(RequestServerInfoV1::new(
          "Test Client",
          ButtplugMessageSpecVersion::Version3,
        )),
        ButtplugClientMessageV3::ScalarCmd(ScalarCmdV3::new(
          0,
          vec![ScalarSubcommandV3::new(0, 0.5, OutputType::Vibrate)],
        )),
        ButtplugClientMessageV3::RotateCmd(RotateCmdV1::new(
          0,
          vec![RotationSubcommandV1::new(0, 0.5, true)],
        )),
        ButtplugClientMessageV3::LinearCmd(LinearCmdV1::new(
          0,
          vec![VectorSubcommandV1::new(0, 500, 0.75)],
        )),
        ButtplugClientMessageV3::SensorReadCmd(SensorReadCmdV3::new(0, 0, InputType::Battery)),
      ],
    );

    // v3 server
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
    assert_produced_valid(
      &validators,
      ProtocolTarget::V3Server,
      "v3 server producers",
      &[
        ButtplugServerMessageV3::ServerInfo(ServerInfoV2::new(
          "Buttplug Server",
          ButtplugMessageSpecVersion::Version3,
          0,
        )),
        ButtplugServerMessageV3::DeviceAdded(DeviceAddedV3::new(
          0,
          "Test V3",
          &Some("Display V3".to_owned()),
          100,
          &v3_attrs,
        )),
        ButtplugServerMessageV3::DeviceList(DeviceListV3::new(vec![DeviceMessageInfoV3::new(
          0, "Test V3", &None, 50, v3_attrs,
        )])),
        ButtplugServerMessageV3::SensorReading(SensorReadingV3::new(
          0,
          0,
          InputType::Battery,
          vec![85],
        )),
        ButtplugServerMessageV3::Ok(OkV0::new(1)),
        ButtplugServerMessageV3::Error(ErrorV0::new(ErrorCode::ErrorMessage, "err", None)),
      ],
    );

    // v4 client
    assert_produced_valid(
      &validators,
      ProtocolTarget::V4Client,
      "v4 client producers",
      &[
        ButtplugClientMessageV4::RequestServerInfo(RequestServerInfoV4::new(
          "Test Client",
          ButtplugMessageSpecVersion::Version4,
          0,
        )),
        ButtplugClientMessageV4::OutputCmd(OutputCmdV4::new(
          0,
          0,
          OutputCommand::Vibrate(OutputValue::new(50)),
        )),
        ButtplugClientMessageV4::InputCmd(InputCmdV4::new(
          0,
          1,
          InputType::Battery,
          InputCommandType::Read,
        )),
        ButtplugClientMessageV4::StopCmd(StopCmdV4::new(Some(0), Some(0), true, true)),
        ButtplugClientMessageV4::Disconnect(DisconnectV4::default()),
      ],
    );

    // v4 server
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
    let mut features = std::collections::BTreeMap::new();
    features.insert(0, DeviceFeature::new(0, "Main Vibrator", &output, &input));
    assert_produced_valid(
      &validators,
      ProtocolTarget::V4Server,
      "v4 server producers",
      &[
        ButtplugServerMessageV4::ServerInfo(ServerInfoV4::new(
          "Buttplug Server",
          ButtplugMessageSpecVersion::Version4,
          0,
          0,
        )),
        ButtplugServerMessageV4::DeviceList(DeviceListV4::new(vec![DeviceMessageInfoV4::new(
          0,
          "Test V4",
          &Some("Display V4".to_owned()),
          50,
          &features,
        )])),
        ButtplugServerMessageV4::InputReading(InputReadingV4::new(
          0,
          1,
          InputTypeReading::Battery(InputValue::new(85)),
        )),
        ButtplugServerMessageV4::ScanningFinished(ScanningFinishedV0::default()),
        ButtplugServerMessageV4::Ok(OkV0::new(1)),
        ButtplugServerMessageV4::Error(ErrorV0::new(ErrorCode::ErrorMessage, "err", None)),
      ],
    );
  }
}
