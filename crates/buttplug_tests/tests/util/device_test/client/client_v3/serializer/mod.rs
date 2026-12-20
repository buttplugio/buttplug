// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::message::{
  ButtplugMessage,
  ButtplugMessageFinalizer,
  ButtplugMessageValidator,
  serializer::{
    ButtplugMessageSerializer,
    ButtplugSerializedMessage,
    ButtplugSerializerError,
    json_serializer::{deserialize_to_message, vec_to_protocol_json},
  },
};
use buttplug_server::message::{ButtplugClientMessageV3, ButtplugServerMessageV3};

use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use tracing::error;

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
      Err(e) => {
        error!(
          "SERIALIZER SEEMS COMPLETELY BROKEN, SENDING BACK NULL. ERROR: {:?}",
          e
        );
        String::new()
      }
    })
  }
}

#[derive(Default)]
pub struct ButtplugClientJSONSerializer {
  serializer_impl: ButtplugClientJSONSerializerImpl,
}

impl ButtplugMessageSerializer for ButtplugClientJSONSerializer {
  type Inbound = ButtplugServerMessageV3;
  type Outbound = ButtplugClientMessageV3;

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
