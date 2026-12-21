// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

// Since all of the uses of this module are generated, dead code resolution doesn't work.
#![allow(dead_code)]
pub mod client;
pub mod connector;
use super::{TestDeviceIdentifier, TestHardwareEvent};
use buttplug_server::device::hardware::{HardwareCommand, HardwareWriteCmd};
use buttplug_server::message::{
  RotationSubcommandV1,
  ScalarSubcommandV3,
  VectorSubcommandV1,
  VibrateSubcommandV1,
};
use buttplug_server_device_config::Endpoint;
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::panic::AssertUnwindSafe;

#[derive(Default)]
pub struct DeviceTestCaseSource {
  pub file: Option<String>,
  pub devices_line: Option<usize>,
  pub device_init_lines: Vec<usize>,
  pub device_commands_lines: Vec<usize>,
}

impl DeviceTestCaseSource {
  pub fn from_yaml(file: &str, yaml: &str) -> Self {
    Self {
      file: Some(file.to_owned()),
      devices_line: section_sequence_line(yaml, "devices"),
      device_init_lines: command_lines(yaml, "device_init"),
      device_commands_lines: command_lines(yaml, "device_commands"),
    }
  }
}

fn section_sequence_line(yaml: &str, section: &str) -> Option<usize> {
  let mut in_section = false;
  for (index, line) in yaml.lines().enumerate() {
    let trimmed = line.trim();
    if !in_section {
      if !line.starts_with(' ') && !line.starts_with('\t') && trimmed == format!("{section}:") {
        in_section = true;
      }
      continue;
    }
    if trimmed.is_empty() || trimmed.starts_with('#') {
      continue;
    }
    if !line.starts_with(' ') && !line.starts_with('\t') {
      return None;
    }
    if trimmed.starts_with("- ") {
      return Some(index + 1);
    }
  }
  None
}

fn command_lines(yaml: &str, section: &str) -> Vec<usize> {
  let mut in_section = false;
  let mut lines = Vec::new();
  for (index, line) in yaml.lines().enumerate() {
    let trimmed = line.trim();
    if !in_section {
      if !line.starts_with(' ') && !line.starts_with('\t') && trimmed == format!("{section}:") {
        in_section = true;
      }
      continue;
    }
    if trimmed.is_empty() || trimmed.starts_with('#') {
      continue;
    }
    if !line.starts_with(' ') && !line.starts_with('\t') {
      break;
    }
    if ["- !Messages", "- !Commands", "- !Events", "- !VersionGated"]
      .iter()
      .any(|tag| trimmed.starts_with(tag))
    {
      lines.push(index + 1);
    }
  }
  lines
}

pub async fn with_yaml_location<F>(source: &DeviceTestCaseSource, line: Option<usize>, future: F)
where
  F: Future<Output = ()>,
{
  if let Err(payload) = AssertUnwindSafe(future).catch_unwind().await {
    let message = payload
      .downcast_ref::<String>()
      .map(String::as_str)
      .or_else(|| payload.downcast_ref::<&str>().copied())
      .unwrap_or("non-string panic");
    if let (Some(file), Some(line)) = (&source.file, line) {
      panic!("{file}:{line}: {message}");
    }
    panic!(
      "{}: {message}",
      source.file.as_deref().unwrap_or("YAML test")
    );
  }
}

pub fn assert_hardware_command_eq(expected: &HardwareCommand, actual: &HardwareCommand) {
  if expected != actual {
    panic!(
      "assertion failed: hardware command mismatch\n expected: {}\n   actual: {}",
      format_hardware_command(expected),
      format_hardware_command(actual)
    );
  }
}

fn format_hardware_command(command: &HardwareCommand) -> String {
  match command {
    HardwareCommand::Write(write) => format!(
      "Write {{ endpoint: {:?}, data: [{}], write_with_response: {} }}",
      write.endpoint(),
      write
        .data()
        .iter()
        .map(|byte| format!("0x{byte:02x}"))
        .collect::<Vec<_>>()
        .join(", "),
      write.write_with_response()
    ),
    _ => format!("{command:?}"),
  }
}

#[derive(Serialize, Deserialize)]
struct TestDevice {
  identifier: TestDeviceIdentifier,
  expected_name: Option<String>,
  expected_display_name: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
enum TestCommand {
  Messages {
    device_index: u32,
    messages: Vec<TestClientCommand>,
  },
  Commands {
    device_index: u32,
    commands: Vec<HardwareCommand>,
  },
  Events {
    device_index: u32,
    events: Vec<TestHardwareEvent>,
  },
  VersionGated {
    min_spec_version: u32,
    commands: Vec<TestCommand>,
  },
}

#[derive(Serialize, Deserialize, Debug)]
enum TestClientCommand {
  Scalar(Vec<ScalarSubcommandV3>),
  Vibrate(Vec<VibrateSubcommandV1>),
  Rotate(Vec<RotationSubcommandV1>),
  Linear(Vec<VectorSubcommandV1>),
  Battery {
    expected_power: f64,
    run_async: bool,
  },
  Stop,
  #[allow(clippy::upper_case_acronyms)]
  RSSI,
}

#[derive(Serialize, Deserialize)]
pub struct DeviceTestCase {
  devices: Vec<TestDevice>,
  device_config_file: Option<String>,
  user_device_config_file: Option<String>,
  device_init: Option<Vec<TestCommand>>,
  device_commands: Vec<TestCommand>,
  #[serde(skip)]
  pub source: DeviceTestCaseSource,
}

/// Flattens `device_commands` for a given spec version, expanding `VersionGated` groups only
/// when `spec_version >= min_spec_version`. Skipped groups (and their nested commands) are
/// dropped entirely, so version-specific `Messages`+`Commands` pairs never get separated.
fn filter_commands<'a>(
  commands: &'a [TestCommand],
  spec_version: u32,
  lines: &[usize],
) -> Vec<(&'a TestCommand, Option<usize>)> {
  fn filter_commands_inner<'a>(
    commands: &'a [TestCommand],
    spec_version: u32,
    lines: &[usize],
    line_index: &mut usize,
    include: bool,
    result: &mut Vec<(&'a TestCommand, Option<usize>)>,
  ) {
    for cmd in commands {
      let line = lines.get(*line_index).copied();
      *line_index += 1;
      match cmd {
        TestCommand::VersionGated {
          min_spec_version,
          commands: nested,
        } => {
          filter_commands_inner(
            nested,
            spec_version,
            lines,
            line_index,
            include && spec_version >= *min_spec_version,
            result,
          );
        }
        _ if include => result.push((cmd, line)),
        _ => {}
      }
    }
  }

  let mut result = vec![];
  filter_commands_inner(commands, spec_version, lines, &mut 0, true, &mut result);
  result
}

#[cfg(test)]
mod tests {
  use super::{
    DeviceTestCaseSource,
    Endpoint,
    HardwareCommand,
    HardwareWriteCmd,
    assert_hardware_command_eq,
    command_lines,
  };

  #[test]
  fn hardware_command_mismatch_reports_write_bytes_in_hex() {
    let expected = HardwareCommand::Write(HardwareWriteCmd::new(
      &[],
      Endpoint::Tx,
      vec![0x00, 0x0a, 0xff],
      false,
    ));
    let actual = HardwareCommand::Write(HardwareWriteCmd::new(
      &[],
      Endpoint::Tx,
      vec![0x00, 0x0a, 0xfe],
      false,
    ));
    let panic =
      std::panic::catch_unwind(|| assert_hardware_command_eq(&expected, &actual)).unwrap_err();
    let message = panic
      .downcast_ref::<String>()
      .expect("assertion failure should have a string message");

    assert_eq!(
      message,
      "assertion failed: hardware command mismatch\n expected: Write { endpoint: Tx, data: [0x00, 0x0a, 0xff], write_with_response: false }\n   actual: Write { endpoint: Tx, data: [0x00, 0x0a, 0xfe], write_with_response: false }"
    );
  }

  #[test]
  fn yaml_source_lines_include_nested_commands() {
    let yaml = "devices:\n  - identifier: test\ndevice_init:\n  - !Commands\n    commands: []\ndevice_commands:\n  - !VersionGated\n    min_spec_version: 3\n    commands:\n      - !Messages\n        messages: []\n  - !Commands\n    commands: []\n";

    assert_eq!(command_lines(yaml, "device_init"), vec![4]);
    assert_eq!(command_lines(yaml, "device_commands"), vec![7, 10, 12]);
    assert_eq!(
      DeviceTestCaseSource::from_yaml("case.yaml", yaml).devices_line,
      Some(2)
    );
  }

  #[tokio::test]
  #[should_panic(expected = "case.yaml:12: Timeout while waiting for device output!")]
  async fn timeout_reports_yaml_source_line() {
    let source = DeviceTestCaseSource {
      file: Some("case.yaml".to_owned()),
      ..Default::default()
    };

    super::with_yaml_location(&source, Some(12), async {
      panic!("Timeout while waiting for device output!");
    })
    .await;
  }
}
