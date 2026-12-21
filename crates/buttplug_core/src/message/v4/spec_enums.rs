// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::message::{
  ButtplugMessageFinalizer,
  ErrorV0,
  OkV0,
  OutputCmdV4,
  PingV0,
  RequestDeviceListV0,
  RequestServerInfoV4,
  ScanningFinishedV0,
  ServerInfoV4,
  StartScanningV0,
  StopCmdV4,
  StopScanningV0,
  v4::disconnect::DisconnectV4,
  v4::input_cmd::InputCmdV4,
};
use enum_dispatch::enum_dispatch;
use serde::{Deserialize, Serialize};

use super::{DeviceListV4, InputReadingV4};

/// Represents all client-to-server messages in v4 of the Buttplug Spec
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
#[enum_dispatch(ButtplugMessage, ButtplugMessageValidator)]
pub enum ButtplugClientMessageV4 {
  // Handshake messages
  RequestServerInfo(RequestServerInfoV4),
  Ping(PingV0),
  // Device enumeration messages
  StartScanning(StartScanningV0),
  StopScanning(StopScanningV0),
  RequestDeviceList(RequestDeviceListV0),
  // Generic commands
  StopCmd(StopCmdV4),
  OutputCmd(OutputCmdV4),
  InputCmd(InputCmdV4),
  // Connection lifecycle
  Disconnect(DisconnectV4),
}

impl ButtplugMessageFinalizer for ButtplugClientMessageV4 {
}

/// Represents all server-to-client messages in v4 of the Buttplug Spec
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema-gen", derive(schemars::JsonSchema))]
#[enum_dispatch(ButtplugMessage, ButtplugMessageValidator)]
pub enum ButtplugServerMessageV4 {
  // Status messages
  Ok(OkV0),
  Error(ErrorV0),
  // Handshake messages
  ServerInfo(ServerInfoV4),
  // Device enumeration messages
  DeviceList(DeviceListV4),
  ScanningFinished(ScanningFinishedV0),
  // Sensor commands
  InputReading(InputReadingV4),
}

impl ButtplugMessageFinalizer for ButtplugServerMessageV4 {
  fn finalize(&mut self) {
    if let ButtplugServerMessageV4::DeviceList(dl) = self {
      dl.finalize()
    }
  }
}

#[derive(Copy, Debug, Clone, PartialEq, Eq, Hash, Display)]
pub enum ButtplugDeviceMessageNameV4 {
  StopCmd,
  InputCmd,
  OutputCmd,
}

#[cfg(all(test, feature = "schema-gen"))]
mod schema_tests {
  use super::*;
  use crate::message::DeviceRemovedV0;
  use serde_json::Value;

  #[test]
  fn test_v4_client_message_schema_gen() {
    let schema = schemars::schema_for!(Vec<ButtplugClientMessageV4>);
    let val: Value = serde_json::to_value(&schema).expect("Schema should serialize to JSON");
    assert_eq!(val["type"], "array");

    let defs = val["$defs"].as_object().expect("$defs should be an object");
    assert!(defs.contains_key("ButtplugClientMessageV4"));
    assert!(defs.contains_key("RequestServerInfoV4"));
    assert!(defs.contains_key("OutputCmdV4"));
    assert!(defs.contains_key("InputCmdV4"));
    assert!(defs.contains_key("StopCmdV4"));
    assert!(defs.contains_key("DisconnectV4"));

    // ButtplugMessageSpecVersion uses JsonSchema_repr -> integer enum [0..=4]
    let spec_ver = &defs["ButtplugMessageSpecVersion"];
    assert_eq!(spec_ver["type"], "integer");
    let enum_vals = spec_ver["enum"]
      .as_array()
      .expect("ButtplugMessageSpecVersion should have enum values");
    assert_eq!(enum_vals.len(), 5);
    assert_eq!(enum_vals[0], 0);
    assert_eq!(enum_vals[4], 4);

    // InputCommandType must include both PascalCase variants and lowercase serde aliases
    let input_cmd_type = &defs["InputCommandType"];
    assert_eq!(input_cmd_type["type"], "string");
    let cmd_enum: Vec<&str> = input_cmd_type["enum"]
      .as_array()
      .expect("InputCommandType should have enum values")
      .iter()
      .map(|v| v.as_str().expect("enum value should be string"))
      .collect();
    assert_eq!(
      cmd_enum,
      vec![
        "Read",
        "Subscribe",
        "Unsubscribe",
        "read",
        "subscribe",
        "unsubscribe"
      ]
    );

    // All v4 client messages enforce is_not_system_id -> Id minimum: 1
    for msg_name in [
      "StartScanningV0",
      "StopScanningV0",
      "RequestDeviceListV0",
      "PingV0",
      "DisconnectV4",
      "RequestServerInfoV4",
      "OutputCmdV4",
      "InputCmdV4",
      "StopCmdV4",
    ] {
      let id_prop = &defs[msg_name]["properties"]["Id"];
      assert_eq!(
        id_prop["minimum"], 1,
        "{msg_name}.Id should have minimum: 1"
      );
      assert!(
        id_prop.get("maximum").is_none(),
        "{msg_name}.Id should not have maximum"
      );
    }
  }

  #[test]
  fn test_v4_server_message_schema_gen() {
    let schema = schemars::schema_for!(Vec<ButtplugServerMessageV4>);
    let val: Value = serde_json::to_value(&schema).expect("Schema should serialize to JSON");
    assert_eq!(val["type"], "array");

    let defs = val["$defs"].as_object().expect("$defs should be an object");
    assert!(defs.contains_key("ButtplugServerMessageV4"));
    assert!(defs.contains_key("DeviceListV4"));
    assert!(defs.contains_key("DeviceFeature"));
    assert!(defs.contains_key("InputReadingV4"));

    // ErrorCode uses JsonSchema_repr -> integer enum [0..=4]
    let error_code = &defs["ErrorCode"];
    assert_eq!(error_code["type"], "integer");
    let err_vals = error_code["enum"]
      .as_array()
      .expect("ErrorCode should have enum values");
    assert_eq!(err_vals.len(), 5);
    assert_eq!(err_vals[0], 0);
    assert_eq!(err_vals[4], 4);

    // SmallVecEnumMap<DeviceFeatureOutput, 1> -> object with variant-name properties
    let output_map = &defs["SmallVecEnumMap_DeviceFeatureOutput"];
    assert_eq!(output_map["type"], "object");
    assert_eq!(output_map["additionalProperties"], false);
    let output_props = output_map["properties"]
      .as_object()
      .expect("SmallVecEnumMap_DeviceFeatureOutput should have properties");
    assert!(output_props.contains_key("Vibrate"));
    assert!(output_props.contains_key("Rotate"));
    assert!(output_props.contains_key("HwPositionWithDuration"));
    assert!(output_props.contains_key("Spray"));

    // SmallVecEnumMap<DeviceFeatureInput, 1> -> object with variant-name properties
    let input_map = &defs["SmallVecEnumMap_DeviceFeatureInput"];
    assert_eq!(input_map["type"], "object");
    assert_eq!(input_map["additionalProperties"], false);
    let input_props = input_map["properties"]
      .as_object()
      .expect("SmallVecEnumMap_DeviceFeatureInput should have properties");
    assert!(input_props.contains_key("Battery"));
    assert!(input_props.contains_key("Rssi"));
    assert!(input_props.contains_key("Button"));

    // bitflags_seq on DeviceFeatureInputProperties.Command -> array without uniqueItems
    let input_feat_props = &defs["DeviceFeatureInputProperties"]["properties"];
    let cmd_schema = &input_feat_props["Command"];
    assert_eq!(cmd_schema["type"], "array");
    assert!(
      cmd_schema.get("uniqueItems").is_none(),
      "DeviceFeatureInputProperties.Command should not require uniqueItems"
    );

    // Server messages that enforce is_not_system_id -> Id minimum: 1
    for msg_name in ["OkV0", "ServerInfoV4"] {
      let id_prop = &defs[msg_name]["properties"]["Id"];
      assert_eq!(
        id_prop["minimum"], 1,
        "{msg_name}.Id should have minimum: 1"
      );
      assert!(
        id_prop.get("maximum").is_none(),
        "{msg_name}.Id should not have maximum"
      );
    }

    // System messages that enforce is_system_id -> Id minimum: 0, maximum: 0
    let scanning_finished_id = &defs["ScanningFinishedV0"]["properties"]["Id"];
    assert_eq!(scanning_finished_id["minimum"], 0);
    assert_eq!(scanning_finished_id["maximum"], 0);

    let device_removed_schema = serde_json::to_value(schemars::schema_for!(DeviceRemovedV0))
      .expect("Schema should serialize");
    let device_removed_id = &device_removed_schema["properties"]["Id"];
    assert_eq!(device_removed_id["minimum"], 0);
    assert_eq!(device_removed_id["maximum"], 0);

    // Messages that accept both system (0) and non-system (>= 1) Ids -> minimum: 0, no maximum
    for msg_name in ["ErrorV0", "DeviceListV4", "InputReadingV4"] {
      let id_prop = &defs[msg_name]["properties"]["Id"];
      assert_eq!(
        id_prop["minimum"], 0,
        "{msg_name}.Id should have minimum: 0"
      );
      assert!(
        id_prop.get("maximum").is_none(),
        "{msg_name}.Id should not have maximum"
      );
    }

    // RangeInclusive<i32> on DeviceFeatureOutputValueProperties.Value -> $ref to 2-element array
    let value_prop = &defs["DeviceFeatureOutputValueProperties"]["properties"]["Value"];
    let range_ref = value_prop["$ref"]
      .as_str()
      .expect("Value should be a $ref to RangeInclusive");
    let range_def_name = range_ref
      .strip_prefix("#/$defs/")
      .expect("$ref should point into $defs");
    let range_schema = &defs[range_def_name];
    assert_eq!(range_schema["type"], "array");
    assert_eq!(range_schema["minItems"], 2);
    assert_eq!(range_schema["maxItems"], 2);
    assert_eq!(range_schema["items"]["type"], "integer");
  }
}
