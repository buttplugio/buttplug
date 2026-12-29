// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareEvent, HardwareSubscribeCmd, HardwareWriteCmd},
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    generic_protocol_initializer_setup,
  },
};
use aes::Aes128;
use async_trait::async_trait;
use buttplug_core::{
  errors::ButtplugDeviceError,
  message::{InputReadingV4, InputTypeReading, InputValue},
  util::async_manager,
};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use ecb::cipher::block_padding::Pkcs7;
use ecb::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyInit};
use futures::{FutureExt, future::BoxFuture, select};
use instant::Instant;
use sha2::{Digest, Sha256};
use std::{
  sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
  },
  time::Duration,
};
use tokio::sync::broadcast::error::RecvError;
use uuid::{Uuid, uuid};

type Aes128EcbEnc = ecb::Encryptor<Aes128>;
type Aes128EcbDec = ecb::Decryptor<Aes128>;

const VIBESONLY_PROTOCOL_UUID: Uuid = uuid!("53300011-0050-4bd4-bbe5-a6920e4c5663");
const VIBESONLY_KEY: [u8; 16] = *b"jdk#ekl%y8aloiei";
const VIBESONLY_BATTERY_TIMEOUT: Duration = Duration::from_secs(2);
const VIBESONLY_AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const VIBESONLY_AUTH_MAX_RETRIES: u8 = 3;

generic_protocol_initializer_setup!(VibesOnly, "vibesonly");

#[derive(Default)]
pub struct VibesOnlyInitializer {}

fn command(plaintext: &str) -> Vec<u8> {
  let enc = Aes128EcbEnc::new(&VIBESONLY_KEY.into());
  let encrypted = enc.encrypt_padded_vec::<Pkcs7>(plaintext.as_bytes());
  debug!("Encoded {} to {:02x?}", plaintext, encrypted);
  encrypted
}

/// Decrypt raw AES-ECB ciphertext bytes. RX notifications arrive as raw bytes.
fn decrypt(data: &[u8]) -> Result<String, ButtplugDeviceError> {
  let dec = Aes128EcbDec::new(&VIBESONLY_KEY.into());
  let decrypted = dec.decrypt_padded_vec::<Pkcs7>(data).map_err(|_| {
    ButtplugDeviceError::DeviceCommunicationError(
      "VibesOnly sent invalid AES ciphertext".to_owned(),
    )
  })?;

  let plaintext = String::from_utf8(decrypted).map_err(|_| {
    ButtplugDeviceError::DeviceCommunicationError("VibesOnly sent non-UTF8 plaintext".to_owned())
  })?;
  debug!("Decoded {} from {} raw bytes", plaintext, data.len());
  Ok(plaintext)
}

fn battery_command() -> Vec<u8> {
  command("Battery;")
}

fn light_command(on: bool) -> Vec<u8> {
  command(if on { "Light:on;" } else { "Light:off;" })
}

fn stop_command(motor: u8) -> Vec<u8> {
  command(&format!("Stop{};", motor))
}

fn is_battery_response(plaintext: &str) -> Option<u8> {
  let digits = plaintext.strip_suffix(';')?;
  if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
    return None;
  }
  digits.parse::<u8>().ok().map(|level| level.min(100))
}

fn is_light_response(plaintext: &str) -> bool {
  plaintext.starts_with("Light:")
}

async fn receive_auth_event(
  event_receiver: &mut tokio::sync::broadcast::Receiver<HardwareEvent>,
  deadline: Instant,
) -> Option<Result<HardwareEvent, RecvError>> {
  let remaining = deadline.checked_duration_since(Instant::now())?;
  select! {
    res = event_receiver.recv().fuse() => Some(res),
    _ = async_manager::sleep(remaining).fuse() => None,
  }
}

async fn wait_for_battery_response(
  event_receiver: &mut tokio::sync::broadcast::Receiver<HardwareEvent>,
  device_index: u32,
  feature_index: u32,
  deadline: Instant,
) -> Result<InputReadingV4, ButtplugDeviceError> {
  loop {
    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
      return Err(ButtplugDeviceError::DeviceCommunicationError(
        "VibesOnly timed out while waiting for battery level".to_owned(),
      ));
    };
    let recv = select! {
      res = event_receiver.recv().fuse() => res,
      _ = async_manager::sleep(remaining).fuse() => {
        return Err(ButtplugDeviceError::DeviceCommunicationError(
          "VibesOnly timed out while waiting for battery level".to_owned(),
        ));
      }
    };
    match recv {
      Ok(HardwareEvent::Notification(_, Endpoint::Rx, data)) => {
        let decoded = decrypt(&data)?;
        if let Some(level) = is_battery_response(&decoded) {
          debug!("VibesOnly battery level: {}%", level);
          return Ok(InputReadingV4::new(
            device_index,
            feature_index,
            InputTypeReading::Battery(InputValue::new(level)),
          ));
        }
        if decoded == "OK;" || is_light_response(&decoded) {
          continue;
        }
      }
      Ok(HardwareEvent::Notification(_, _, _)) => continue,
      Ok(HardwareEvent::Disconnected(_)) => {
        return Err(ButtplugDeviceError::DeviceCommunicationError(
          "VibesOnly disconnected while waiting for battery level".to_owned(),
        ));
      }
      Err(RecvError::Lagged(skipped)) => {
        warn!(
          "VibesOnly lagged {} events while waiting for battery level",
          skipped
        );
        continue;
      }
      Err(RecvError::Closed) => {
        return Err(ButtplugDeviceError::DeviceCommunicationError(
          "VibesOnly event stream closed while waiting for battery level".to_owned(),
        ));
      }
    }
  }
}

#[async_trait]
impl ProtocolInitializer for VibesOnlyInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let mut event_receiver = hardware.event_stream();
    info!("VibesOnly subscribing to {VIBESONLY_PROTOCOL_UUID} on Rx");
    hardware
      .subscribe(&HardwareSubscribeCmd::new(
        VIBESONLY_PROTOCOL_UUID,
        Endpoint::Rx,
      ))
      .await?;
    info!("VibesOnly subscribed, waiting 200ms for CCCD to settle");
    async_manager::sleep(Duration::from_millis(200)).await;
    info!("VibesOnly sending initial Auth");

    hardware
      .write_value(&HardwareWriteCmd::new(
        &[VIBESONLY_PROTOCOL_UUID],
        Endpoint::Tx,
        command("Auth:ABCD1234;"),
        false,
      ))
      .await?;
    info!("VibesOnly initial Auth sent (write-without-response)");

    let mut retries: u8 = 0;
    let mut deadline = Instant::now() + VIBESONLY_AUTH_TIMEOUT;

    loop {
      debug!("VibesOnly waiting for auth response...");
      let recv = receive_auth_event(&mut event_receiver, deadline).await;
      match recv {
        Some(Ok(HardwareEvent::Notification(_, Endpoint::Rx, data))) => {
          debug!("VibesOnly raw RX: {:?} ({} bytes)", data, data.len());
          // RX notifications are raw AES ciphertext bytes (not hex-encoded).
          let decoded = decrypt(&data)?;
          debug!("VibesOnly decoded RX: {decoded}");
          if decoded == "OK;" {
            info!("VibesOnly authenticated!");
            return Ok(Arc::new(VibesOnly::default()));
          }
          // These are unrelated notifications that can arrive while the
          // handshake is in flight. They must not be mistaken for a challenge.
          if is_light_response(&decoded) || is_battery_response(&decoded).is_some() {
            info!("VibesOnly skipping non-auth RX: {decoded}");
            continue;
          }
          if let Some((_, challenge)) = decoded.split_once(':') {
            let challenge = challenge.trim_end_matches(';');
            if challenge.is_empty() {
              debug!("VibesOnly empty challenge after colon in: {decoded}");
              continue;
            }
            info!("VibesOnly challenge detected: {challenge}");
            let digest = Sha256::digest(challenge.as_bytes());
            let mut response = String::with_capacity(8);
            for byte in digest.iter().take(4) {
              response.push_str(&format!("{:02x}", byte));
            }
            debug!("VibesOnly sending challenge response: Auth:{response};");
            hardware
              .write_value(&HardwareWriteCmd::new(
                &[VIBESONLY_PROTOCOL_UUID],
                Endpoint::Tx,
                command(&format!("Auth:{response};")),
                false,
              ))
              .await?;
          } else {
            info!("VibesOnly no colon in response: {decoded}");
          }
        }
        Some(Ok(HardwareEvent::Notification(_, _, _))) => continue,
        Some(Ok(HardwareEvent::Disconnected(_))) => {
          return Err(ButtplugDeviceError::DeviceCommunicationError(
            "VibesOnly disconnected during authentication".to_owned(),
          ));
        }
        Some(Err(RecvError::Lagged(skipped))) => {
          warn!("VibesOnly lagged {} events during authentication", skipped);
          continue;
        }
        Some(Err(RecvError::Closed)) => {
          return Err(ButtplugDeviceError::DeviceCommunicationError(
            "VibesOnly event stream closed during authentication".to_owned(),
          ));
        }
        None => {
          if retries >= VIBESONLY_AUTH_MAX_RETRIES {
            return Err(ButtplugDeviceError::DeviceCommunicationError(
              "VibesOnly timed out during authentication".to_owned(),
            ));
          }
          retries += 1;
          warn!(
            "VibesOnly auth timeout (retry {}/{}) — resending Auth:ABCD1234;",
            retries, VIBESONLY_AUTH_MAX_RETRIES
          );
          event_receiver = hardware.event_stream();
          hardware
            .write_value(&HardwareWriteCmd::new(
              &[VIBESONLY_PROTOCOL_UUID],
              Endpoint::Tx,
              command("Auth:ABCD1234;"),
              false,
            ))
            .await?;
          deadline = Instant::now() + VIBESONLY_AUTH_TIMEOUT;
        }
      }
    }
  }
}

#[derive(Default)]
pub struct VibesOnly {
  speeds: [AtomicU8; 2],
}

impl VibesOnly {
  fn motor_intensity_command(&self) -> Vec<u8> {
    command(&format!(
      "MtInt:{:02}{:02};",
      self.speeds[0].load(Ordering::Relaxed),
      self.speeds[1].load(Ordering::Relaxed)
    ))
  }
}

impl ProtocolHandler for VibesOnly {
  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    if feature_index >= self.speeds.len() as u32 {
      return Err(ButtplugDeviceError::DeviceFeatureIndexError(
        self.speeds.len() as u32,
        feature_index,
      ));
    }

    let payload = if speed == 0 {
      self.speeds[feature_index as usize].store(0, Ordering::Relaxed);
      stop_command(feature_index as u8)
    } else {
      self.speeds[feature_index as usize].store(speed as u8, Ordering::Relaxed);
      self.motor_intensity_command()
    };

    Ok(vec![
      HardwareWriteCmd::new(&[feature_id], Endpoint::Tx, payload, false).into(),
    ])
  }

  fn handle_output_led_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    level: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    Ok(vec![
      HardwareWriteCmd::new(&[feature_id], Endpoint::Tx, light_command(level > 0), false).into(),
    ])
  }

  fn handle_battery_level_cmd(
    &self,
    device_index: u32,
    device: Arc<Hardware>,
    feature_index: u32,
    feature_id: Uuid,
  ) -> BoxFuture<'_, Result<InputReadingV4, ButtplugDeviceError>> {
    let mut event_receiver = device.event_stream();
    let subscribe = device.subscribe(&HardwareSubscribeCmd::new(feature_id, Endpoint::Rx));
    let write = device.write_value(&HardwareWriteCmd::new(
      &[feature_id],
      Endpoint::Tx,
      battery_command(),
      false,
    ));

    async move {
      subscribe.await?;
      write.await?;
      let deadline = Instant::now() + VIBESONLY_BATTERY_TIMEOUT;
      wait_for_battery_response(&mut event_receiver, device_index, feature_index, deadline).await
    }
    .boxed()
  }
}

#[cfg(test)]
mod tests {
  use super::{command, decrypt, is_battery_response, is_light_response, receive_auth_event};
  use crate::device::hardware::HardwareEvent;
  use buttplug_core::util::async_manager;
  use buttplug_server_device_config::Endpoint;
  use instant::Instant;
  use std::time::Duration;
  use tokio::sync::broadcast;

  #[tokio::test]
  async fn auth_deadline_expires_with_queued_notifications() {
    let (sender, mut receiver) = broadcast::channel(512);
    for _ in 0..256 {
      sender
        .send(HardwareEvent::Notification(
          String::new(),
          Endpoint::Rx,
          command("Light:on;"),
        ))
        .unwrap();
    }

    let deadline = Instant::now() + Duration::from_millis(30);
    let received = tokio::time::timeout(Duration::from_millis(250), async {
      let mut received = 0;
      while receive_auth_event(&mut receiver, deadline).await.is_some() {
        received += 1;
        async_manager::sleep(Duration::from_millis(1)).await;
      }
      received
    })
    .await
    .expect("authentication deadline must expire despite queued notifications");
    assert!(received > 0);
    assert!(
      received < 256,
      "queued notifications must not extend the deadline"
    );
  }

  #[test]
  fn command_and_decrypt_round_trip() {
    for msg in [
      "Auth:ABCD1234;",
      "MtInt:5025;",
      "Stop0;",
      "Battery;",
      "Light:off;",
    ] {
      let ciphertext = command(msg);
      assert_eq!(decrypt(&ciphertext).unwrap(), msg);
    }
    assert!(decrypt(&[0u8; 7]).is_err());
  }

  #[test]
  fn response_parsers() {
    assert_eq!(is_battery_response("50;"), Some(50));
    assert_eq!(is_battery_response("120;"), Some(100));
    assert_eq!(is_battery_response(";"), None);
    assert_eq!(is_battery_response("OK;"), None);
    assert!(is_light_response("Light:on;"));
    assert!(!is_light_response("OK;"));
  }
}
