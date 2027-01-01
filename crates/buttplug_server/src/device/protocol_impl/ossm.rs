// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2025 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::device::hardware::{HardwareEvent, HardwareSubscribeCmd};
use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareWriteCmd},
  protocol::{
    ProtocolHandler,
    ProtocolIdentifier,
    ProtocolInitializer,
    generic_protocol_initializer_setup,
  },
};
use async_trait::async_trait;
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use std::{
  collections::HashMap,
  sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
  },
};
use tokio::sync::broadcast::error::RecvError;
use uuid::{Uuid, uuid};

const OSSM_PROTOCOL_UUID: Uuid = uuid!("a817e40d-acda-439d-bebf-420badbabe69");
const OSSM_MODE_NONE: u8 = 0;
const OSSM_MODE_OSCILLATE: u8 = 1;
const OSSM_MODE_POSITION: u8 = 2;
generic_protocol_initializer_setup!(OSSM, "ossm");

#[derive(Default)]
pub struct OSSMInitializer {}

async fn ossm_statereader(hardware: Arc<Hardware>) {
  let mut event_receiver = hardware.event_stream();
  let mut last_state = "unknown".to_string();
  loop {
    match event_receiver.recv().await {
      Ok(HardwareEvent::Notification(_, _, payload)) => {
        if let Ok(json) = str::from_utf8(payload.as_slice()) {
          let smap: HashMap<&str, serde_json::Value> =
            serde_json::from_str(json).unwrap_or_default();
          if let Some(s) = smap.get("state")
            && let Some(s) = s.as_str()
          {
            let st = s[..s.find('.').unwrap_or(s.len())].to_string();
            if st != last_state {
              info!("OSSM state: {}", st);
              let mut write_failed = false;
              if st == "streaming" || st == "strokeEngine" {
                let mut cmds = vec![
                  (Endpoint::TxMode, "false"),
                  (Endpoint::Tx, "set:depth:100"),
                  (Endpoint::Tx, "set:stroke:100"),
                ];
                if st == "streaming" {
                  cmds.push((Endpoint::Tx, "set:speed:100"));
                }
                for (endpoint, data) in cmds {
                  if let Err(err) = hardware
                    .write_value(&HardwareWriteCmd::new(
                      &[OSSM_PROTOCOL_UUID],
                      endpoint,
                      data.as_bytes().to_vec(),
                      true,
                    ))
                    .await
                  {
                    warn!("OSSM state reader failed to write '{}': {}", data, err);
                    write_failed = true;
                    break;
                  }
                }
              }
              if !write_failed {
                last_state = st;
              }
            }
          }
        }
      }
      Ok(HardwareEvent::Disconnected(_)) | Err(RecvError::Closed) => {
        info!("OSSM device disconnected or event stream closed, exiting state reader.");
        break;
      }
      Err(RecvError::Lagged(skipped)) => {
        warn!(
          "OSSM state reader lagged, skipped {} hardware events.",
          skipped
        );
        continue;
      }
    }
  }
}

#[async_trait]
impl ProtocolInitializer for OSSMInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    hardware
      .subscribe(&HardwareSubscribeCmd::new(OSSM_PROTOCOL_UUID, Endpoint::Rx))
      .await?;

    buttplug_core::spawn!("OssmStateReader", ossm_statereader(hardware.clone(),));

    Ok(Arc::new(OSSM::new()))
  }
}

pub struct OSSM {
  mode: AtomicU8,
}

impl OSSM {
  fn new() -> OSSM {
    OSSM {
      mode: AtomicU8::new(OSSM_MODE_NONE),
    }
  }
}

impl ProtocolHandler for OSSM {
  fn handle_output_oscillate_cmd(
    &self,
    feature_index: u32,
    feature_id: Uuid,
    value: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let mut cmds = vec![];
    if self.mode.load(Ordering::Relaxed) != OSSM_MODE_OSCILLATE {
      if value == 0 {
        // Don't swap modes to stop
        return Ok(cmds);
      }

      cmds.push(
        HardwareWriteCmd::new(
          &[OSSM_PROTOCOL_UUID],
          Endpoint::Tx,
          "go:menu".to_string().into_bytes(),
          true,
        )
        .into(),
      );

      cmds.push(
        HardwareWriteCmd::new(
          &[OSSM_PROTOCOL_UUID],
          Endpoint::Tx,
          "go:strokeEngine".to_string().into_bytes(),
          true,
        )
        .into(),
      );
      self.mode.store(OSSM_MODE_OSCILLATE, Ordering::Relaxed);
    }

    let param = if feature_index == 0 {
      "speed"
    } else {
      return Err(ButtplugDeviceError::DeviceFeatureMismatch(format!(
        "OSSM command received for unknown feature index: {}",
        feature_index
      )));
    };
    cmds.push(
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        format!("set:{param}:{value}").into_bytes(),
        true,
      )
      .into(),
    );

    Ok(cmds)
  }

  fn handle_hw_position_with_duration_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    position: u32,
    duration: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let mut cmds = vec![];
    if self.mode.load(Ordering::Relaxed) != OSSM_MODE_POSITION {
      cmds.push(
        HardwareWriteCmd::new(
          &[OSSM_PROTOCOL_UUID],
          Endpoint::Tx,
          "go:menu".to_string().into_bytes(),
          true,
        )
        .into(),
      );
      cmds.push(
        HardwareWriteCmd::new(
          &[OSSM_PROTOCOL_UUID],
          Endpoint::Tx,
          "go:streaming".to_string().into_bytes(),
          true,
        )
        .into(),
      );
      self.mode.store(OSSM_MODE_POSITION, Ordering::Relaxed);
    }

    cmds.push(
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        format!("stream:{position}:{duration}").into_bytes(),
        true,
      )
      .into(),
    );

    Ok(cmds)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::hardware::{
    HardwareInternal,
    HardwareReadCmd,
    HardwareReading,
    HardwareUnsubscribeCmd,
  };
  use futures::{
    FutureExt,
    future::{self, BoxFuture},
  };
  use std::{
    sync::{Mutex, atomic::AtomicBool},
    time::Duration,
  };
  use tokio::sync::{Notify, broadcast, mpsc};

  struct OssmTestHardware {
    events: Arc<Mutex<Option<broadcast::Sender<HardwareEvent>>>>,
    initial_events: Vec<HardwareEvent>,
    subscribed: Arc<Notify>,
    writes: mpsc::UnboundedSender<(Endpoint, Vec<u8>)>,
    fail_writes: Arc<AtomicBool>,
    write_failed: Arc<Notify>,
  }

  impl HardwareInternal for OssmTestHardware {
    fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      let guard = self.events.lock().unwrap();
      let tx = guard
        .as_ref()
        .expect("event sender should be available when subscribing");
      let rx = tx.subscribe();
      for event in &self.initial_events {
        let _ = tx.send(event.clone());
      }
      self.subscribed.notify_one();
      rx
    }

    fn read_value(
      &self,
      _msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
      future::ready(Ok(HardwareReading::new(Endpoint::Rx, &[]))).boxed()
    }

    fn write_value(
      &self,
      msg: &HardwareWriteCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      if self.fail_writes.load(Ordering::SeqCst) {
        self.write_failed.notify_one();
        return future::ready(Err(ButtplugDeviceError::DeviceCommunicationError(
          "simulated disconnect during write".to_owned(),
        )))
        .boxed();
      }
      let _ = self.writes.send((msg.endpoint(), msg.data().clone()));
      future::ready(Ok(())).boxed()
    }

    fn subscribe(
      &self,
      _msg: &HardwareSubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn unsubscribe(
      &self,
      _msg: &HardwareUnsubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }
  }

  fn notification(payload: &str) -> HardwareEvent {
    HardwareEvent::Notification(
      "ossm-test".to_owned(),
      Endpoint::Rx,
      payload.as_bytes().to_vec(),
    )
  }

  #[tokio::test]
  async fn statereader_survives_lag_and_exits_on_disconnect() {
    let (tx, _) = broadcast::channel(4);
    let events = Arc::new(Mutex::new(Some(tx)));
    let subscribed = Arc::new(Notify::new());
    let (writes_tx, mut writes_rx) = mpsc::unbounded_channel();

    // Push more notifications than the channel capacity (4) while event_stream() has not yet
    // returned, deterministically forcing RecvError::Lagged on the first recv().
    let mut initial_events = Vec::new();
    for _ in 0..8 {
      initial_events.push(notification(r#"{"state":"menu"}"#));
    }
    initial_events.push(notification(r#"{"state":"streaming.idle"}"#));

    let hardware = Arc::new(Hardware::new(
      "OSSM",
      "ossm-test",
      &[Endpoint::Rx, Endpoint::Tx, Endpoint::TxMode],
      &None,
      false,
      Box::new(OssmTestHardware {
        events: events.clone(),
        initial_events,
        subscribed,
        writes: writes_tx,
        fail_writes: Arc::new(AtomicBool::new(false)),
        write_failed: Arc::new(Notify::new()),
      }),
    ));

    let task = tokio::spawn(ossm_statereader(hardware));

    let expected_streaming = [
      (Endpoint::TxMode, b"false".to_vec()),
      (Endpoint::Tx, b"set:depth:100".to_vec()),
      (Endpoint::Tx, b"set:stroke:100".to_vec()),
      (Endpoint::Tx, b"set:speed:100".to_vec()),
    ];
    for expected in expected_streaming {
      let actual = tokio::time::timeout(Duration::from_secs(1), writes_rx.recv())
        .await
        .expect("timed out waiting for OSSM streaming setup write after lag")
        .expect("write channel closed unexpectedly");
      assert_eq!(actual, expected);
    }

    // Verify subsequent live notifications continue to be processed after lag recovery.
    events
      .lock()
      .unwrap()
      .as_ref()
      .unwrap()
      .send(notification(r#"{"state":"strokeEngine.running"}"#))
      .expect("statereader should still be subscribed");

    let expected_stroke = [
      (Endpoint::TxMode, b"false".to_vec()),
      (Endpoint::Tx, b"set:depth:100".to_vec()),
      (Endpoint::Tx, b"set:stroke:100".to_vec()),
    ];
    for expected in expected_stroke {
      let actual = tokio::time::timeout(Duration::from_secs(1), writes_rx.recv())
        .await
        .expect("timed out waiting for OSSM strokeEngine setup write")
        .expect("write channel closed unexpectedly");
      assert_eq!(actual, expected);
    }

    events
      .lock()
      .unwrap()
      .as_ref()
      .unwrap()
      .send(HardwareEvent::Disconnected("ossm-test".to_owned()))
      .expect("statereader should still be subscribed before disconnect");

    tokio::time::timeout(Duration::from_secs(1), task)
      .await
      .expect("statereader did not exit on HardwareEvent::Disconnected")
      .expect("statereader task panicked");
  }

  #[tokio::test]
  async fn statereader_exits_on_channel_close() {
    let (tx, _) = broadcast::channel(4);
    let events = Arc::new(Mutex::new(Some(tx)));
    let subscribed = Arc::new(Notify::new());
    let (writes_tx, _writes_rx) = mpsc::unbounded_channel();

    let hardware = Arc::new(Hardware::new(
      "OSSM",
      "ossm-test",
      &[Endpoint::Rx, Endpoint::Tx, Endpoint::TxMode],
      &None,
      false,
      Box::new(OssmTestHardware {
        events: events.clone(),
        initial_events: vec![],
        subscribed: subscribed.clone(),
        writes: writes_tx,
        fail_writes: Arc::new(AtomicBool::new(false)),
        write_failed: Arc::new(Notify::new()),
      }),
    ));

    let task = tokio::spawn(ossm_statereader(hardware));
    subscribed.notified().await;

    // Drop the sole broadcast::Sender so event_receiver observes RecvError::Closed.
    events.lock().unwrap().take();

    tokio::time::timeout(Duration::from_secs(1), task)
      .await
      .expect("statereader did not exit when event channel closed")
      .expect("statereader task panicked");
  }

  #[tokio::test]
  async fn statereader_handles_write_failure_without_panicking() {
    let (tx, _) = broadcast::channel(8);
    let events = Arc::new(Mutex::new(Some(tx)));
    let subscribed = Arc::new(Notify::new());
    let write_failed = Arc::new(Notify::new());
    let fail_writes = Arc::new(AtomicBool::new(true));
    let (writes_tx, mut writes_rx) = mpsc::unbounded_channel();

    let hardware = Arc::new(Hardware::new(
      "OSSM",
      "ossm-test",
      &[Endpoint::Rx, Endpoint::Tx, Endpoint::TxMode],
      &None,
      false,
      Box::new(OssmTestHardware {
        events: events.clone(),
        initial_events: vec![],
        subscribed: subscribed.clone(),
        writes: writes_tx,
        fail_writes: fail_writes.clone(),
        write_failed: write_failed.clone(),
      }),
    ));

    let task = tokio::spawn(ossm_statereader(hardware));
    subscribed.notified().await;

    let send_event = |event: HardwareEvent| {
      events
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .send(event)
        .expect("statereader should still be subscribed");
    };

    send_event(notification(r#"{"state":"streaming.idle"}"#));
    tokio::time::timeout(Duration::from_secs(1), write_failed.notified())
      .await
      .expect("timed out waiting for failed write attempt");
    assert!(writes_rx.try_recv().is_err());

    fail_writes.store(false, Ordering::SeqCst);
    send_event(notification(r#"{"state":"streaming.idle"}"#));

    let expected_streaming = [
      (Endpoint::TxMode, b"false".to_vec()),
      (Endpoint::Tx, b"set:depth:100".to_vec()),
      (Endpoint::Tx, b"set:stroke:100".to_vec()),
      (Endpoint::Tx, b"set:speed:100".to_vec()),
    ];
    for expected in expected_streaming {
      let actual = tokio::time::timeout(Duration::from_secs(1), writes_rx.recv())
        .await
        .expect("timed out waiting for OSSM streaming setup write after retry")
        .expect("write channel closed unexpectedly");
      assert_eq!(actual, expected);
    }

    send_event(notification(r#"{"state":"streaming.idle"}"#));
    send_event(notification(r#"{"state":"strokeEngine.idle"}"#));
    send_event(HardwareEvent::Disconnected("ossm-test".to_owned()));

    tokio::time::timeout(Duration::from_secs(1), task)
      .await
      .expect("statereader did not exit after disconnect")
      .expect("statereader task panicked");

    let expected_stroke = [
      (Endpoint::TxMode, b"false".to_vec()),
      (Endpoint::Tx, b"set:depth:100".to_vec()),
      (Endpoint::Tx, b"set:stroke:100".to_vec()),
    ];
    for expected in expected_stroke {
      let actual = writes_rx
        .try_recv()
        .expect("expected OSSM strokeEngine setup write");
      assert_eq!(actual, expected);
    }
    assert!(
      writes_rx.try_recv().is_err(),
      "unexpected extra writes after duplicate streaming notification"
    );
  }
}
