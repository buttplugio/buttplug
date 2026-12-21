// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use super::ButtplugSerializerError;
use crate::{
  errors::{ButtplugError, ButtplugMessageError},
  message::{ButtplugMessage, ButtplugMessageFinalizer, ButtplugMessageValidator, ErrorV0},
};
use serde::{Deserialize, Serialize};
use serde_json::Deserializer;
use std::fmt::Debug;

struct TrackedMessageBatch<T>(Result<Vec<T>, String>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for TrackedMessageBatch<T> {
  fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
  where
    D: serde::Deserializer<'de>,
  {
    let mut track = serde_path_to_error::Track::new();
    let path_de = serde_path_to_error::Deserializer::new(deserializer, &mut track);
    match Vec::<T>::deserialize(path_de) {
      Ok(msgs) => Ok(TrackedMessageBatch(Ok(msgs))),
      Err(err) => Ok(TrackedMessageBatch(Err(format!("{}: {err}", track.path())))),
    }
  }
}

/// Returns the message as a string in Buttplug JSON Protocol format.
pub fn msg_to_protocol_json<T>(msg: T) -> String
where
  T: ButtplugMessage + Serialize + Deserialize<'static>,
{
  // SAFETY: T is bounded by Serialize and all ButtplugMessage types contain only serializable
  // fields. Serialization failure would indicate a bug in the type definition, not a runtime
  // condition.
  serde_json::to_string(&[&msg]).expect("ButtplugMessage types are always serializable")
}

pub fn vec_to_protocol_json<T>(msg: &[T]) -> Result<String, ErrorV0>
where
  T: ButtplugMessage + Serialize + Deserialize<'static> + Debug,
{
  serde_json::to_string(msg).map_err(|e| {
    let err = ButtplugMessageError::MessageSerializationError(
      ButtplugSerializerError::JsonSerializerError(e.to_string()),
    );
    // Just return the error message. For the server, we'll need to wrap it. For the client, we'll just die.
    ErrorV0::from(ButtplugError::from(err))
  })
}

pub fn deserialize_to_message<T>(msg_str: &str) -> Result<Vec<T>, ButtplugSerializerError>
where
  T: serde::de::DeserializeOwned
    + ButtplugMessageFinalizer
    + ButtplugMessageValidator
    + Clone
    + Debug,
{
  let stream = Deserializer::from_str(msg_str).into_iter::<TrackedMessageBatch<T>>();
  let mut result = vec![];

  for batch in stream {
    let mut msg_vec = match batch {
      Ok(TrackedMessageBatch(Ok(msg_vec))) => msg_vec,
      Ok(TrackedMessageBatch(Err(e))) => {
        return Err(ButtplugSerializerError::JsonSerializerError(format!(
          "Message: {msg_str} - Error: {e}"
        )));
      }
      Err(e) => {
        return Err(ButtplugSerializerError::JsonSerializerError(format!(
          "Message: {msg_str} - Error: {e}"
        )));
      }
    };

    if msg_vec.is_empty() {
      return Err(ButtplugSerializerError::JsonSerializerError(format!(
        "Message: {msg_str} - Error: Message array cannot be empty"
      )));
    }

    for msg in msg_vec.iter_mut() {
      msg.finalize();
      msg.is_valid().map_err(|e| {
        ButtplugSerializerError::JsonSerializerError(format!("Message: {msg_str} - Error: {e}"))
      })?;
    }

    result.append(&mut msg_vec);
  }

  if result.is_empty() {
    return Err(ButtplugSerializerError::JsonSerializerError(format!(
      "Message: {msg_str} - Error: Message array cannot be empty"
    )));
  }

  Ok(result)
}
