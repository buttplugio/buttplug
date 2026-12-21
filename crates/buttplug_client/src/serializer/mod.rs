// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::message::{
  ButtplugClientMessageV4,
  ButtplugMessage,
  ButtplugMessageFinalizer,
  ButtplugMessageValidator,
  ButtplugServerMessageV4,
  serializer::{
    ButtplugMessageSerializer,
    ButtplugSerializedMessage,
    ButtplugSerializerError,
    json_serializer::{deserialize_to_message, vec_to_protocol_json},
  },
};
use serde::{Deserialize, Serialize};
use std::fmt::Debug;

#[derive(Default)]
pub struct ButtplugClientJSONSerializerImpl;

impl ButtplugClientJSONSerializerImpl {
  pub fn deserialize<T>(
    &self,
    msg: &ButtplugSerializedMessage,
  ) -> Result<Vec<T>, ButtplugSerializerError>
  where
    T: serde::de::DeserializeOwned
      + ButtplugMessageFinalizer
      + ButtplugMessageValidator
      + Clone
      + Debug,
  {
    if let ButtplugSerializedMessage::Text(text_msg) = msg {
      deserialize_to_message::<T>(text_msg)
    } else {
      Err(ButtplugSerializerError::BinaryDeserializationError)
    }
  }

  pub fn serialize<T>(&self, msg: &[T]) -> ButtplugSerializedMessage
  where
    T: ButtplugMessage + Serialize + Deserialize<'static> + Debug,
  {
    ButtplugSerializedMessage::Text(match vec_to_protocol_json(msg) {
      Ok(m) => m,
      Err(e) => match vec_to_protocol_json(&[e]) {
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
  }
}

#[derive(Default)]
pub struct ButtplugClientJSONSerializer {
  serializer_impl: ButtplugClientJSONSerializerImpl,
}

impl ButtplugMessageSerializer for ButtplugClientJSONSerializer {
  type Inbound = ButtplugServerMessageV4;
  type Outbound = ButtplugClientMessageV4;

  fn deserialize(
    &self,
    msg: &ButtplugSerializedMessage,
  ) -> Result<Vec<Self::Inbound>, ButtplugSerializerError> {
    self.serializer_impl.deserialize(msg)
  }

  fn serialize(&self, msg: &[Self::Outbound]) -> ButtplugSerializedMessage {
    self.serializer_impl.serialize(msg)
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use buttplug_core::message::{
    BUTTPLUG_CURRENT_API_MAJOR_VERSION,
    BUTTPLUG_CURRENT_API_MINOR_VERSION,
    RequestServerInfoV4,
  };

  #[test]
  fn test_client_incorrect_messages() {
    let incorrect_incoming_messages = vec![
      // Not valid JSON
      "not a json message",
      // Valid json object but no contents
      "{}",
      // Valid json but not an object
      "[]",
      // Not a message type
      "[{\"NotAMessage\":{}}]",
      // Valid json and message type but not in correct format
      "[{\"Ok\":[]}]",
      // Valid json and message type but not in correct format
      "[{\"Ok\":{}}]",
      // Valid json and message type but not an array.
      "{\"Ok\":{\"Id\":0}}",
      // Valid json and message type but invalid system Id for Ok.
      "[{\"Ok\":{\"Id\":0}}]",
      // Wrong field type.
      "[{\"Ok\":{\"Id\":\"not_a_number\"}}]",
    ];
    let serializer = ButtplugClientJSONSerializer::default();
    let _ = serializer.serialize(&[RequestServerInfoV4::new(
      "test client",
      BUTTPLUG_CURRENT_API_MAJOR_VERSION,
      BUTTPLUG_CURRENT_API_MINOR_VERSION,
    )
    .into()]);
    for msg in incorrect_incoming_messages {
      let res = serializer.deserialize(&ButtplugSerializedMessage::Text(msg.to_owned()));
      assert!(res.is_err(), "{} should be an error", msg);
      if let Err(ButtplugSerializerError::MessageSpecVersionNotReceived) = res {
        panic!("Wrong error!");
      }
    }
  }

  #[test]
  fn test_client_unknown_fields_are_ignored() {
    let serializer = ButtplugClientJSONSerializer::default();
    let res = serializer.deserialize(&ButtplugSerializedMessage::Text(
      "[{\"Ok\":{\"NotAField\":\"NotAValue\",\"Id\":1}}]".to_owned(),
    ));
    assert!(
      res.is_ok(),
      "Unknown fields should be ignored for forward compatibility: {res:?}"
    );
  }

  #[test]
  fn test_client_deserialization_error_includes_path() {
    let serializer = ButtplugClientJSONSerializer::default();
    let err = serializer
      .deserialize(&ButtplugSerializedMessage::Text(
        r#"[{"Ok":{"Id":"not_a_number"}}]"#.to_owned(),
      ))
      .expect_err("Expected deserialization error");
    let err_str = err.to_string();
    assert!(
      err_str.contains("[0].Ok.Id"),
      "Expected serde_path_to_error path '[0].Ok.Id' in error, got: {err_str}"
    );
  }
}
