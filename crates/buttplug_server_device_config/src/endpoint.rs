// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use serde::{
  Deserialize,
  Deserializer,
  Serialize,
  Serializer,
  de::{self, Visitor},
};
use std::{
  fmt::{self, Debug},
  str::FromStr,
  string::ToString,
};

use core::hash::Hash;

/// Endpoint names for device communication.
///
/// Endpoints denote different contextual communication targets on a device. For instance, for a
/// device that uses UART style communication (serial, a lot of Bluetooth LE devices, etc...) most
/// devices will just have a Tx and Rx endpoint. However, on other devices that can have varying
/// numbers of endpoints and configurations (USB, Bluetooth LE, etc...) we add some names with more
/// context. These names are used in device configuration and device configuration files, and are expected to
/// de/serialize to lowercase versions of their names.
#[repr(u8)]
#[derive(EnumString, EnumIter, Clone, Debug, PartialEq, Eq, Hash, Display, Copy, FromRepr)]
#[strum(serialize_all = "lowercase")]
pub enum Endpoint {
  /// Expect to take commands, when multiple receive endpoints may be available
  Command,
  /// Firmware updates (Buttplug does not update firmware, but some firmware endpoints are used for
  /// mode setting)
  Firmware,
  /// Common receive endpoint name
  Rx,
  /// Receive endpoint for accelerometer data
  RxAccel,
  /// Receive endpoint for battery levels (usually expected to be BLE standard profile)
  RxBLEBattery,
  /// Receive endpoint for BLE model (usually expected to be BLE standard profile)
  RxBLEModel,
  /// Receive endpoint for pressure sensors
  RxPressure,
  /// Receive endpoint for touch sensors
  RxTouch,
  /// Common transmit endpoint name
  Tx,
  /// Transmit endpoint for hardware mode setting.
  TxMode,
  /// Transmit endpoint for shock setting (unused)
  TxShock,
  /// Transmit endpoint for vibration setting
  TxVibrate,
  /// Transmit endpoint for vendor (proprietary) control
  TxVendorControl,
  /// Transmit endpoint for whitelist updating
  Whitelist,
  /// Generic endpoint (available for user configurations)
  Generic0,
  /// Generic endpoint (available for user configurations)
  Generic1,
  /// Generic endpoint (available for user configurations)
  Generic2,
  /// Generic endpoint (available for user configurations)
  Generic3,
  /// Generic endpoint (available for user configurations)
  Generic4,
  /// Generic endpoint (available for user configurations)
  Generic5,
  /// Generic endpoint (available for user configurations)
  Generic6,
  /// Generic endpoint (available for user configurations)
  Generic7,
  /// Generic endpoint (available for user configurations)
  Generic8,
  /// Generic endpoint (available for user configurations)
  Generic9,
  /// Generic endpoint (available for user configurations)
  Generic10,
  /// Generic endpoint (available for user configurations)
  Generic11,
  /// Generic endpoint (available for user configurations)
  Generic12,
  /// Generic endpoint (available for user configurations)
  Generic13,
  /// Generic endpoint (available for user configurations)
  Generic14,
  /// Generic endpoint (available for user configurations)
  Generic15,
  /// Generic endpoint (available for user configurations)
  Generic16,
  /// Generic endpoint (available for user configurations)
  Generic17,
  /// Generic endpoint (available for user configurations)
  Generic18,
  /// Generic endpoint (available for user configurations)
  Generic19,
  /// Generic endpoint (available for user configurations)
  Generic20,
  /// Generic endpoint (available for user configurations)
  Generic21,
  /// Generic endpoint (available for user configurations)
  Generic22,
  /// Generic endpoint (available for user configurations)
  Generic23,
  /// Generic endpoint (available for user configurations)
  Generic24,
  /// Generic endpoint (available for user configurations)
  Generic25,
  /// Generic endpoint (available for user configurations)
  Generic26,
  /// Generic endpoint (available for user configurations)
  Generic27,
  /// Generic endpoint (available for user configurations)
  Generic28,
  /// Generic endpoint (available for user configurations)
  Generic29,
  /// Generic endpoint (available for user configurations)
  Generic30,
  /// Generic endpoint (available for user configurations)
  Generic31,
}

// Implement to/from string serialization for Endpoint struct
impl Serialize for Endpoint {
  fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
  where
    S: Serializer,
  {
    if serializer.is_human_readable() {
      serializer.serialize_str(&self.to_string())
    } else {
      serializer.serialize_u8(*self as u8)
    }
  }
}

struct EndpointStrVisitor;

impl Visitor<'_> for EndpointStrVisitor {
  type Value = Endpoint;

  fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
    formatter.write_str("a string representing an endpoint")
  }

  fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
  where
    E: de::Error,
  {
    Endpoint::from_str(value).map_err(|e| E::custom(format!("{e}")))
  }
}

impl<'de> Deserialize<'de> for Endpoint {
  fn deserialize<D>(deserializer: D) -> Result<Endpoint, D::Error>
  where
    D: Deserializer<'de>,
  {
    if deserializer.is_human_readable() {
      Ok(deserializer.deserialize_str(EndpointStrVisitor)?)
    } else {
      let value = u8::deserialize(deserializer)?;
      Endpoint::from_repr(value)
        .ok_or_else(|| de::Error::custom(format!("invalid endpoint value: {value}")))
    }
  }
}

#[cfg(feature = "schema-gen")]
impl schemars::JsonSchema for Endpoint {
  fn schema_name() -> std::borrow::Cow<'static, str> {
    "Endpoint".into()
  }

  fn schema_id() -> std::borrow::Cow<'static, str> {
    concat!(module_path!(), "::Endpoint").into()
  }

  fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    use strum::IntoEnumIterator;
    let variants: Vec<String> = Endpoint::iter().map(|e| e.to_string()).collect();
    schemars::json_schema!({
      "type": "string",
      "enum": variants
    })
  }
}
