// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::{
  errors::{ButtplugError, ButtplugHandshakeError, ButtplugMessageError},
  message::{
    self,
    ButtplugClientMessageV4,
    ButtplugMessageFinalizer,
    ButtplugMessageSpecVersion,
    ButtplugMessageValidator,
    ButtplugServerMessageCurrent,
    ButtplugServerMessageV4,
    serializer::{
      ButtplugMessageSerializer,
      ButtplugSerializedMessage,
      ButtplugSerializerError,
      json_serializer::{deserialize_to_message, msg_to_protocol_json, vec_to_protocol_json},
    },
  },
};
use once_cell::sync::OnceCell;
use serde::Deserialize;

use super::{
  ButtplugClientMessageV0,
  ButtplugClientMessageV1,
  ButtplugClientMessageV2,
  ButtplugClientMessageV3,
  ButtplugClientMessageVariant,
  ButtplugServerMessageV0,
  ButtplugServerMessageV1,
  ButtplugServerMessageV2,
  ButtplugServerMessageV3,
  ButtplugServerMessageVariant,
};

#[derive(Deserialize, Clone, Debug)]
struct RequestServerInfoMessage {
  #[serde(rename = "RequestServerInfo")]
  rsi: RequestServerInfoVersion,
}

impl ButtplugMessageFinalizer for RequestServerInfoMessage {
}

impl ButtplugMessageValidator for RequestServerInfoMessage {
}

#[derive(Deserialize, Clone, Debug)]
struct RequestServerInfoVersion {
  #[serde(rename = "Id")]
  _id: u32,
  #[serde(rename = "ClientName")]
  _client_name: String,
  #[serde(default, rename = "MessageVersion")]
  message_version: Option<u32>,
  #[serde(default, rename = "ProtocolVersionMajor")]
  api_major_version: Option<u32>,
}

impl ButtplugMessageFinalizer for RequestServerInfoVersion {
}

#[derive(Default)]
pub struct ButtplugServerJSONSerializer {
  pub(super) message_version: OnceCell<message::ButtplugMessageSpecVersion>,
}

impl ButtplugServerJSONSerializer {
  pub fn force_message_version(&self, version: &ButtplugMessageSpecVersion) {
    self
      .message_version
      .set(*version)
      .expect("This should only ever be called once.");
  }
}

impl ButtplugMessageSerializer for ButtplugServerJSONSerializer {
  type Inbound = ButtplugClientMessageVariant;
  type Outbound = ButtplugServerMessageVariant;

  fn deserialize(
    &self,
    serialized_msg: &ButtplugSerializedMessage,
  ) -> Result<Vec<ButtplugClientMessageVariant>, ButtplugSerializerError> {
    let msg = if let ButtplugSerializedMessage::Text(text_msg) = serialized_msg {
      text_msg
    } else {
      return Err(ButtplugSerializerError::BinaryDeserializationError);
    };

    if let Some(version) = self.message_version.get() {
      return Ok(match version {
        ButtplugMessageSpecVersion::Version0 => {
          deserialize_to_message::<ButtplugClientMessageV0>(msg)?
            .iter()
            .cloned()
            .map(|m| m.into())
            .collect()
        }
        ButtplugMessageSpecVersion::Version1 => {
          deserialize_to_message::<ButtplugClientMessageV1>(msg)?
            .iter()
            .cloned()
            .map(|m| m.into())
            .collect()
        }
        ButtplugMessageSpecVersion::Version2 => {
          deserialize_to_message::<ButtplugClientMessageV2>(msg)?
            .iter()
            .cloned()
            .map(|m| m.into())
            .collect()
        }
        ButtplugMessageSpecVersion::Version3 => {
          deserialize_to_message::<ButtplugClientMessageV3>(msg)?
            .iter()
            .cloned()
            .map(|m| m.into())
            .collect()
        }
        ButtplugMessageSpecVersion::Version4 => {
          deserialize_to_message::<ButtplugClientMessageV4>(msg)?
            .iter()
            .cloned()
            .map(|m| m.into())
            .collect()
        }
      });
    }
    // If we don't have a message version yet, we need to parse this as a RequestServerInfo message
    // to get the version. As of v4, RequestServerInfo is of a different layout than RSI v0-v3,
    // therefore we need to step through versions for compatibility sake.
    info!("{:?}", msg);
    let msg_version = if let Ok(msg_union) = deserialize_to_message::<RequestServerInfoMessage>(msg)
    {
      if msg_union.is_empty() {
        Err(ButtplugSerializerError::MessageSpecVersionNotReceived)
      } else if let Some(v) = msg_union[0].rsi.api_major_version {
        ButtplugMessageSpecVersion::try_from(v as i32)
          .map_err(|_| ButtplugSerializerError::MessageSpecVersionNotReceived)
      } else if let Some(v) = msg_union[0].rsi.message_version {
        ButtplugMessageSpecVersion::try_from(v as i32)
          .map_err(|_| ButtplugSerializerError::MessageSpecVersionNotReceived)
      } else {
        Ok(ButtplugMessageSpecVersion::Version0)
      }
    } else {
      Err(ButtplugSerializerError::MessageSpecVersionNotReceived)
    }?;

    info!("Setting JSON Wrapper message version to {}", msg_version);
    self
      .message_version
      .set(msg_version)
      .expect("This should only ever be called once.");
    // Now that we know our version, parse the message again.
    self.deserialize(serialized_msg)
  }

  fn serialize(&self, msgs: &[ButtplugServerMessageVariant]) -> ButtplugSerializedMessage {
    if let Some(version) = self.message_version.get() {
      let msg = match version {
        ButtplugMessageSpecVersion::Version0 => {
          let msg_vec: Vec<ButtplugServerMessageV0> = msgs
            .iter()
            .map(|msg| match msg {
              ButtplugServerMessageVariant::V0(msgv0) => msgv0.clone(),
              _ => ButtplugServerMessageV0::Error(message::ErrorV0::from(ButtplugError::from(
                ButtplugMessageError::MessageConversionError(format!(
                  "Message {msg:?} not in Spec V0! This is a server bug."
                )),
              ))),
            })
            .collect();
          vec_to_protocol_json(&msg_vec)
            .map_err(|e| vec_to_protocol_json(&[ButtplugServerMessageV0::Error(e)]))
        }
        ButtplugMessageSpecVersion::Version1 => {
          let msg_vec: Vec<ButtplugServerMessageV1> = msgs
            .iter()
            .map(|msg| match msg {
              ButtplugServerMessageVariant::V1(msgv1) => msgv1.clone(),
              _ => ButtplugServerMessageV1::Error(message::ErrorV0::from(ButtplugError::from(
                ButtplugMessageError::MessageConversionError(format!(
                  "Message {msg:?} not in Spec V1! This is a server bug."
                )),
              ))),
            })
            .collect();
          vec_to_protocol_json(&msg_vec)
            .map_err(|e| vec_to_protocol_json(&[ButtplugServerMessageV1::Error(e)]))
        }
        ButtplugMessageSpecVersion::Version2 => {
          let msg_vec: Vec<ButtplugServerMessageV2> = msgs
            .iter()
            .map(|msg| match msg {
              ButtplugServerMessageVariant::V2(msgv2) => msgv2.clone(),
              _ => ButtplugServerMessageV2::Error(message::ErrorV0::from(ButtplugError::from(
                ButtplugMessageError::MessageConversionError(format!(
                  "Message {msg:?} not in Spec V2! This is a server bug."
                )),
              ))),
            })
            .collect();
          vec_to_protocol_json(&msg_vec)
            .map_err(|e| vec_to_protocol_json(&[ButtplugServerMessageV2::Error(e)]))
        }
        ButtplugMessageSpecVersion::Version3 => {
          let msg_vec: Vec<ButtplugServerMessageV3> = msgs
            .iter()
            .map(|msg| match msg {
              ButtplugServerMessageVariant::V3(msgv3) => msgv3.clone(),
              _ => ButtplugServerMessageV3::Error(message::ErrorV0::from(ButtplugError::from(
                ButtplugMessageError::MessageConversionError(format!(
                  "Message {msg:?} not in Spec V3! This is a server bug."
                )),
              ))),
            })
            .collect();
          vec_to_protocol_json(&msg_vec)
            .map_err(|e| vec_to_protocol_json(&[ButtplugServerMessageV3::Error(e)]))
        }
        ButtplugMessageSpecVersion::Version4 => {
          let msg_vec: Vec<ButtplugServerMessageV4> = msgs
            .iter()
            .map(|msg| match msg {
              ButtplugServerMessageVariant::V4(msgv4) => msgv4.clone(),
              _ => ButtplugServerMessageV4::Error(message::ErrorV0::from(ButtplugError::from(
                ButtplugMessageError::MessageConversionError(format!(
                  "Message {msg:?} not in Spec V4! This is a server bug."
                )),
              ))),
            })
            .collect();
          vec_to_protocol_json(&msg_vec)
            .map_err(|e| vec_to_protocol_json(&[ButtplugServerMessageV4::Error(e)]))
        }
      };
      ButtplugSerializedMessage::Text(match msg {
        Ok(m) => m,
        Err(e) => match e {
          Ok(e) => {
            error!("Error serializing message: {:?}", e);
            e
          }
          Err(e) => {
            error!(
              "SERIALIZER SEEMS COMPLETELY BROKEN, SENDING BACK NULL. ERROR: {:?}",
              e
            );
            String::new()
          }
        },
      })
    } else {
      // If we don't even have enough info to know which message
      // version to convert to, consider this a handshake error.
      ButtplugSerializedMessage::Text(msg_to_protocol_json(ButtplugServerMessageCurrent::Error(
        ButtplugError::from(ButtplugHandshakeError::RequestServerInfoExpected).into(),
      )))
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  #[test]
  fn test_correct_message_version() {
    let json = r#"[{
            "RequestServerInfo": {
                "Id": 1,
                "ClientName": "Test Client",
                "ProtocolVersionMajor": 4,
                "ProtocolVersionMinor": 0
            }
        }]"#;
    let serializer = ButtplugServerJSONSerializer::default();
    serializer
      .deserialize(&ButtplugSerializedMessage::Text(json.to_owned()))
      .expect("Infallible deserialization");
    assert_eq!(
      *serializer.message_version.get().unwrap(),
      ButtplugMessageSpecVersion::Version4
    );
  }

  #[test]
  fn test_wrong_message_version() {
    let json = r#"[{
      "RequestServerInfo": {
          "Id": 1,
          "ClientName": "Test Client",
          "ProtocolVersionMajor": 100,
          "ProtocolVersionMinor": 0
      }
    }]"#;
    let serializer = ButtplugServerJSONSerializer::default();
    let msg = serializer.deserialize(&ButtplugSerializedMessage::Text(json.to_owned()));
    info!("{:?}", msg);
    assert!(msg.is_err());
  }

  #[test]
  fn test_message_array() {
    let json = r#"[
      {
        "RequestServerInfo": {
          "Id": 1,
          "ClientName": "Test Client",
          "ProtocolVersionMajor": 4,
          "ProtocolVersionMinor": 0
        }
      },
      {
        "RequestServerInfo": {
            "Id": 1,
            "ClientName": "Test Client",
            "ProtocolVersionMajor": 4,
            "ProtocolVersionMinor": 0
        }
      },
      {
        "RequestServerInfo": {
          "Id": 1,
          "ClientName": "Test Client",
          "ProtocolVersionMajor": 4,
          "ProtocolVersionMinor": 0
        }
      }
    ]"#;
    let serializer = ButtplugServerJSONSerializer::default();
    let messages = serializer
      .deserialize(&ButtplugSerializedMessage::Text(json.to_owned()))
      .expect("Infallible deserialization");
    assert_eq!(messages.len(), 3);
  }

  #[test]
  fn test_streamed_message_array() {
    let json = r#"[
        {
          "RequestServerInfo": {
            "Id": 1,
            "ClientName": "Test Client",
            "ProtocolVersionMajor": 4,
            "ProtocolVersionMinor": 0
          }
        }]
        [{
          "RequestServerInfo": {
            "Id": 1,
            "ClientName": "Test Client",
            "ProtocolVersionMajor": 4,
            "ProtocolVersionMinor": 0
          }
        }]
        [{
          "RequestServerInfo": {
            "Id": 1,
            "ClientName": "Test Client",
            "ProtocolVersionMajor": 4,
            "ProtocolVersionMinor": 0
          }
        }]
    "#;
    let serializer = ButtplugServerJSONSerializer::default();
    let messages = serializer
      .deserialize(&ButtplugSerializedMessage::Text(json.to_owned()))
      .expect("Infallible deserialization");
    assert_eq!(messages.len(), 3);
  }

  #[test]
  fn test_invalid_streamed_message_array() {
    // Missing a } in the second message.
    let json = r#"[
          "RequestServerInfo": {
            "Id": 1,
            "ClientName": "Test Client",
            "ProtocolVersionMajor": 4,
            "ProtocolVersionMinor": 0
          }
        }]
        [{
          "RequestServerInfo": {
            "Id": 1,
            "ClientName": "Test Client",
            "ProtocolVersionMajor": 4,
            "ProtocolVersionMinor": 0
        }]
        [{
          "RequestServerInfo": {
            "Id": 1,
            "ClientName": "Test Client",
            "ProtocolVersionMajor": 4,
            "ProtocolVersionMinor": 0
          }
        }]
    "#;
    let serializer = ButtplugServerJSONSerializer::default();
    assert!(
      serializer
        .deserialize(&ButtplugSerializedMessage::Text(json.to_owned()))
        .is_err()
    );
  }

  // Regression test for issue #900: legacy v1 DeviceList/DeviceAdded JSON must
  // serialize the DeviceMessages object with schema-valid PascalCase message
  // keys (StopDeviceCmd, SingleMotorVibrateCmd) rather than the snake_case Rust
  // field names. The fix (commit 0f0d7dd7) added the missing #[serde(rename)]
  // attributes; this test pins the correct behavior so a regression is caught at
  // the serializer/schema-validation seam.
  #[test]
  fn test_v1_device_messages_use_schema_valid_pascalcase_keys() {
    use crate::message::{
      ButtplugServerMessageV1,
      ButtplugServerMessageVariant,
      ClientDeviceMessageAttributesV1,
      DeviceAddedV1,
      GenericDeviceMessageAttributesV1,
      NullDeviceMessageAttributesV1,
    };

    let attributes = ClientDeviceMessageAttributesV1 {
      vibrate_cmd: Some(GenericDeviceMessageAttributesV1::new(2)),
      rotate_cmd: None,
      linear_cmd: None,
      stop_device_cmd: NullDeviceMessageAttributesV1::default(),
      single_motor_vibrate_cmd: Some(NullDeviceMessageAttributesV1::default()),
      fleshlight_launch_fw12_cmd: None,
      vorze_a10_cyclone_cmd: None,
    };

    let device_added = DeviceAddedV1 {
      id: 0,
      device_index: 0,
      device_name: "Test Device".to_owned(),
      device_messages: attributes,
    };

    let serializer = ButtplugServerJSONSerializer::default();
    serializer.force_message_version(&ButtplugMessageSpecVersion::Version1);
    let output = match serializer.serialize(&[ButtplugServerMessageVariant::V1(
      ButtplugServerMessageV1::DeviceAdded(device_added),
    )]) {
      ButtplugSerializedMessage::Text(text) => text,
      _ => panic!("expected text serialization"),
    };

    // serialize() runs schema validation; on failure it returns an Error
    // message instead of the requested DeviceAdded message.
    assert!(
      output.contains("DeviceAdded"),
      "serialization should produce a schema-valid DeviceAdded message, got: {output}"
    );
    assert!(
      output.contains("\"StopDeviceCmd\""),
      "expected PascalCase StopDeviceCmd key, got: {output}"
    );
    assert!(
      output.contains("\"SingleMotorVibrateCmd\""),
      "expected PascalCase SingleMotorVibrateCmd key, got: {output}"
    );
    assert!(
      !output.contains("stop_device_cmd"),
      "snake_case stop_device_cmd key leaked into v1 output: {output}"
    );
    assert!(
      !output.contains("single_motor_vibrate_cmd"),
      "snake_case single_motor_vibrate_cmd key leaked into v1 output: {output}"
    );
  }

  #[test]
  fn test_v4_disconnect_deserialization() {
    use buttplug_core::message::ButtplugMessage;

    let serializer = ButtplugServerJSONSerializer::default();
    serializer.force_message_version(&ButtplugMessageSpecVersion::Version4);
    let messages = serializer
      .deserialize(&ButtplugSerializedMessage::Text(
        r#"[{"Disconnect":{"Id":4}}]"#.to_owned(),
      ))
      .expect("v4 Disconnect message should deserialize");
    assert_eq!(messages.len(), 1);
    match &messages[0] {
      ButtplugClientMessageVariant::V4(ButtplugClientMessageV4::Disconnect(msg)) => {
        assert_eq!(msg.id(), 4);
      }
      other => panic!("expected v4 Disconnect message, got: {other:?}"),
    }
  }

  #[test]
  fn test_server_rejects_empty_message_array() {
    let serializer = ButtplugServerJSONSerializer::default();
    serializer.force_message_version(&ButtplugMessageSpecVersion::Version4);
    assert!(
      serializer
        .deserialize(&ButtplugSerializedMessage::Text("[]".to_owned()))
        .is_err()
    );
    assert!(
      serializer
        .deserialize(&ButtplugSerializedMessage::Text("".to_owned()))
        .is_err()
    );
  }

  #[test]
  fn test_server_rejects_invalid_id() {
    let serializer = ButtplugServerJSONSerializer::default();
    serializer.force_message_version(&ButtplugMessageSpecVersion::Version4);
    let err = serializer
      .deserialize(&ButtplugSerializedMessage::Text(
        r#"[{"StartScanning":{"Id":0}}]"#.to_owned(),
      ))
      .expect_err("Client message with system Id 0 should be rejected");
    assert!(
      err.to_string().contains("Id"),
      "Expected Id validation error, got: {err}"
    );
  }

  #[test]
  fn test_server_rejects_out_of_range_v0_to_v3_values() {
    let cases = [
      (
        ButtplugMessageSpecVersion::Version0,
        r#"[{"SingleMotorVibrateCmd":{"Id":1,"DeviceIndex":0,"Speed":1.5}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version0,
        r#"[{"FleshlightLaunchFW12Cmd":{"Id":1,"DeviceIndex":0,"Position":100,"Speed":50}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version1,
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[{"Index":0,"Speed":-0.1}]}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version1,
        r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[{"Index":0,"Speed":1.1,"Clockwise":true}]}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version1,
        r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[{"Index":0,"Duration":500,"Position":2.0}]}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version3,
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[{"Index":0,"Scalar":1.5,"ActuatorType":"Vibrate"}]}}]"#,
      ),
    ];

    for (version, json) in cases {
      let serializer = ButtplugServerJSONSerializer::default();
      serializer.force_message_version(&version);
      assert!(
        serializer
          .deserialize(&ButtplugSerializedMessage::Text(json.to_owned()))
          .is_err(),
        "Expected out-of-range error for {version}: {json}"
      );
    }
  }

  #[test]
  fn test_server_rejects_empty_v1_to_v3_subcommand_arrays() {
    let cases = [
      (
        ButtplugMessageSpecVersion::Version1,
        r#"[{"VibrateCmd":{"Id":1,"DeviceIndex":0,"Speeds":[]}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version1,
        r#"[{"RotateCmd":{"Id":1,"DeviceIndex":0,"Rotations":[]}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version1,
        r#"[{"LinearCmd":{"Id":1,"DeviceIndex":0,"Vectors":[]}}]"#,
      ),
      (
        ButtplugMessageSpecVersion::Version3,
        r#"[{"ScalarCmd":{"Id":1,"DeviceIndex":0,"Scalars":[]}}]"#,
      ),
    ];

    for (version, json) in cases {
      let serializer = ButtplugServerJSONSerializer::default();
      serializer.force_message_version(&version);
      assert!(
        serializer
          .deserialize(&ButtplugSerializedMessage::Text(json.to_owned()))
          .is_err(),
        "Expected empty subcommand array error for {version}: {json}"
      );
    }
  }

  #[test]
  fn test_server_deserialization_error_includes_path() {
    let serializer = ButtplugServerJSONSerializer::default();
    serializer.force_message_version(&ButtplugMessageSpecVersion::Version4);
    let err = serializer
      .deserialize(&ButtplugSerializedMessage::Text(
        r#"[{"OutputCmd":{"Id":1,"DeviceIndex":0,"FeatureIndex":0,"Command":{"Vibrate":{"Value":"bad"}}}}]"#.to_owned(),
      ))
      .expect_err("Expected type error");
    let err_str = err.to_string();
    assert!(
      err_str.contains("[0].OutputCmd.Command.Vibrate.Value"),
      "Expected serde_path_to_error path '[0].OutputCmd.Command.Vibrate.Value' in error, got: {err_str}"
    );
  }
}
