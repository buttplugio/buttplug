// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

//! Device Task - Unified async task for device communication
//!
//! This module contains the main event loop that handles:
//! - Outgoing hardware commands (with optional batching/deduplication)
//! - Keepalive packet management
//! - Hardware disconnect detection

use std::{
  collections::VecDeque,
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  },
  time::Duration,
};

use buttplug_core::{errors::ButtplugDeviceError, util::async_manager};
use buttplug_server_device_config::UserDeviceIdentifier;
use futures::future;
use tokio::{
  select,
  sync::{
    mpsc::{Receiver, Sender},
    oneshot,
  },
  time::Instant,
};

use super::{
  InternalDeviceEvent,
  hardware::{Hardware, HardwareCommand, HardwareEvent, HardwareWriteCmd},
  protocol::{ProtocolHandler, ProtocolKeepaliveStrategy},
};

/// Bounded wait for a write-acknowledged command to reach hardware.
///
/// Stop commands (and therefore shutdown) resolve Ok after this elapses even if
/// the device io task never reports the write, so a wedged or dead device cannot
/// hang shutdown.
pub(crate) const WRITE_ACK_TIMEOUT: Duration = Duration::from_secs(1);

/// A unit of work handed to the device io task.
///
/// A message carrying an [`oneshot::Sender`] ack is *urgent*: the io task merges
/// it into any pending batch, flushes everything to hardware immediately
/// regardless of the batch deadline, then fires the ack. Messages without an ack
/// keep the exact prior batching behaviour, so normal output is unchanged.
pub struct DeviceTaskMessage {
  /// Hardware commands to write.
  pub commands: Vec<HardwareCommand>,
  /// When set, the io task flushes immediately and signals once the write has
  /// reached hardware.
  pub write_ack: Option<oneshot::Sender<()>>,
}

impl DeviceTaskMessage {
  /// Build a fire-and-forget message (normal output path).
  pub fn fire_and_forget(commands: Vec<HardwareCommand>) -> Self {
    Self {
      commands,
      write_ack: None,
    }
  }

  /// Build a write-acknowledged message and return the receiver its caller
  /// awaits to know the write reached hardware.
  pub fn acknowledged(commands: Vec<HardwareCommand>) -> (Self, oneshot::Receiver<()>) {
    let (tx, rx) = oneshot::channel();
    (
      Self {
        commands,
        write_ack: Some(tx),
      },
      rx,
    )
  }
}

/// Context for reporting a terminal disconnect from the device task when the
/// underlying hardware fails (e.g. keepalive write fails on a dropped BLE link)
/// without emitting a HardwareEvent::Disconnected.
#[derive(Clone)]
pub struct DeviceTaskDisconnectNotifier {
  pub device_event_sender: Sender<InternalDeviceEvent>,
  pub identifier: UserDeviceIdentifier,
  pub disconnect_notified: Arc<AtomicBool>,
}

/// Configuration for the device task
pub struct DeviceTaskConfig {
  /// Duration to wait before flushing batched commands (None = no batching)
  pub message_gap: Option<Duration>,
  /// Whether the hardware requires keepalive packets
  pub requires_keepalive: bool,
  /// The keepalive strategy from the protocol handler
  pub keepalive_strategy: ProtocolKeepaliveStrategy,
  /// Optional disconnect notifier used when keepalive failure terminates the task
  pub disconnect_notifier: Option<DeviceTaskDisconnectNotifier>,
}

type PositionReceiver =
  tokio::sync::watch::Receiver<Option<crate::message::checked_output_cmd::CheckedOutputCmdV4>>;

pub(super) enum OutputReceiver {
  Commands(Receiver<DeviceTaskMessage>),
  Position(PositionReceiver),
}

pub(super) async fn run_owned_device_task(
  hardware: Arc<Hardware>,
  handler: Arc<dyn ProtocolHandler>,
  config: DeviceTaskConfig,
  receiver: OutputReceiver,
) {
  let notifier = config.disconnect_notifier.clone();
  let result = match receiver {
    OutputReceiver::Commands(mut commands) if handler.uses_paced_frames() => {
      run_paced_frames(&hardware, handler.as_ref(), &mut commands, &config).await
    }
    OutputReceiver::Commands(mut commands) => {
      return run_device_task(hardware, config, &mut commands).await;
    }
    OutputReceiver::Position(positions) => {
      run_paced_positions(hardware.clone(), handler, positions, config).await
    }
  };
  if let Err(err) = result {
    warn!("Output dispatch failed: {err}");
    let _ = hardware.disconnect().await;
    if let Some(notifier) = notifier
      && !notifier.disconnect_notified.swap(true, Ordering::AcqRel)
    {
      let _ = notifier
        .device_event_sender
        .send(InternalDeviceEvent::Disconnected(notifier.identifier))
        .await;
    }
  }
}

async fn wait_for_disconnect(mut events: tokio::sync::broadcast::Receiver<HardwareEvent>) {
  use tokio::sync::broadcast::error::RecvError;
  loop {
    match events.recv().await {
      Ok(HardwareEvent::Notification(..)) => continue,
      Err(RecvError::Lagged(skipped)) => {
        warn!("Hardware event receiver lagged, skipped {skipped} events");
        continue;
      }
      Ok(HardwareEvent::Disconnected(_)) | Err(RecvError::Closed) => return,
    }
  }
}

impl DeviceTaskConfig {
  async fn paced_keepalive<'a>(
    &'a self,
    last: Option<&'a HardwareWriteCmd>,
  ) -> &'a HardwareWriteCmd {
    use ProtocolKeepaliveStrategy::*;
    let (interval, packet) = match &self.keepalive_strategy {
      RepeatLastPacketStrategyWithTiming(interval) => (*interval, last),
      _ if !self.requires_keepalive => return future::pending().await,
      HardwareRequiredRepeatPacketStrategy(packet) => (Duration::from_secs(5), Some(packet)),
      HardwareRequiredRepeatLastPacketStrategy => (Duration::from_secs(5), last),
    };
    let Some(packet) = packet else {
      return future::pending().await;
    };
    async_manager::sleep(interval).await;
    packet
  }
}

async fn run_paced_frames(
  hardware: &Hardware,
  handler: &dyn ProtocolHandler,
  receiver: &mut Receiver<DeviceTaskMessage>,
  config: &DeviceTaskConfig,
) -> Result<(), ButtplugDeviceError> {
  let mut pending = VecDeque::new();
  let mut required = VecDeque::new();
  let mut sent: Vec<HardwareWriteCmd> = Vec::new();
  let mut stop: Option<oneshot::Sender<()>> = None;
  let disconnected = wait_for_disconnect(hardware.event_stream());
  tokio::pin!(disconnected);
  loop {
    if required.is_empty()
      && let Some(ack) = stop.take()
    {
      let _ = ack.send(());
    }
    let mut replay = None;
    if pending.is_empty() && required.is_empty() {
      select! {
        biased;
        _ = &mut disconnected => return Ok(()),
        message = receiver.recv() => {
          let Some(message) = message else { return Ok(()); };
          stop = message.write_ack;
          merge_frames(if stop.is_some() { &mut required } else { &mut pending }, message.commands)?;
        }
        packet = config.paced_keepalive(sent.last()) => replay = Some(packet.clone()),
      }
    }
    let permit = select! {
      biased;
      _ = &mut disconnected => return Ok(()),
      permit = hardware.reserve_write() => permit,
    };
    // Only drain the snapshot present at grant. Later requests cannot replace a stop.
    for _ in 0..receiver.len() {
      if stop.is_some() {
        break;
      }
      let Ok(message) = receiver.try_recv() else {
        break;
      };
      stop = message.write_ack;
      if stop.is_some() {
        merge_frames(&mut required, message.commands)?;
        pending.retain(|frame| {
          required
            .iter()
            .all(|stop| stop.command_id().is_disjoint(frame.command_id()))
        });
      } else {
        merge_frames(&mut pending, message.commands)?;
      }
    }
    let queue = if stop.is_some() {
      &mut required
    } else {
      &mut pending
    };
    let Some(target) = queue.front() else {
      if let Some(packet) = replay {
        hardware.write_reserved(permit, &packet).await?;
      }
      continue;
    };
    // Keep successful output history independent of replay and unrelated feature writes.
    let previous = sent
      .iter()
      .find(|frame| !frame.command_id().is_disjoint(target.command_id()));
    let frame =
      if let Some(prefix) = previous.and_then(|prev| handler.write_before_change(prev, target)) {
        prefix
      } else {
        let frame = queue.pop_front().unwrap();
        if previous == Some(&frame) {
          continue;
        }
        frame
      };
    hardware.write_reserved(permit, &frame).await?;
    sent.retain(|old| old.command_id().is_disjoint(frame.command_id()));
    sent.push(frame);
  }
}

fn merge_frames(
  pending: &mut VecDeque<HardwareWriteCmd>,
  commands: Vec<HardwareCommand>,
) -> Result<(), ButtplugDeviceError> {
  for command in commands {
    let HardwareCommand::Write(frame) = command else {
      return Err(ButtplugDeviceError::DeviceConfigurationError(
        "Paced outputs require write frames".to_owned(),
      ));
    };
    if let Some(old) = pending
      .iter_mut()
      .find(|old| !old.command_id().is_disjoint(frame.command_id()))
    {
      *old = frame;
    } else {
      pending.push_back(frame);
    }
  }
  Ok(())
}

async fn run_paced_positions(
  hardware: Arc<Hardware>,
  handler: Arc<dyn ProtocolHandler>,
  mut positions: PositionReceiver,
  config: DeviceTaskConfig,
) -> Result<(), ButtplugDeviceError> {
  let disconnected = wait_for_disconnect(hardware.event_stream());
  tokio::pin!(disconnected);
  let mut last = None;
  // A submitted destination is not a position measurement. Prefer a GATT read
  // to replaying motion, even if the client never sent an explicit stop.
  let idle_read = config.requires_keepalive
    && matches!(
      config.keepalive_strategy,
      ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy
    )
    && hardware
      .endpoints()
      .contains(&buttplug_server_device_config::Endpoint::RxBLEBattery);
  loop {
    let replay = select! {
      biased;
      _ = &mut disconnected => return Ok(()),
      changed = positions.changed() => {
        if changed.is_err() { return Ok(()); }
        if positions.borrow().is_none() { last = None; continue; }
        None
      }
      packet = config.paced_keepalive(last.as_ref()), if !idle_read => Some(packet.clone()),
      result = async {
        async_manager::sleep(Duration::from_secs(5)).await;
        let read = super::hardware::HardwareReadCmd::new(
          uuid::Uuid::nil(), buttplug_server_device_config::Endpoint::RxBLEBattery, 1, 0,
        );
        hardware.read_value(&read).await
      }, if idle_read => {
        result?;
        continue;
      }
    };
    let permit = select! {
      biased;
      _ = &mut disconnected => return Ok(()),
      permit = hardware.reserve_write() => permit,
    };
    if positions.has_changed().is_err() {
      return Ok(());
    }
    let write = {
      let latest = positions.borrow_and_update();
      if let Some(packet) = replay
        && !latest.has_changed()
      {
        hardware.write_reserved(permit, &packet)
      } else {
        let Some(target) = latest.as_ref() else {
          last = None;
          continue;
        };
        let commands = handler.handle_output_cmd(target)?;
        let [HardwareCommand::Write(cmd)] = commands.as_slice() else {
          return Err(ButtplugDeviceError::DeviceConfigurationError(
            "Paced position handler must return one write".to_owned(),
          ));
        };
        last = Some(cmd.clone());
        hardware.write_reserved(permit, cmd)
      }
    };
    write.await?;
  }
}

/// Run the device communication task (internal implementation).
///
/// This is separated from spawn_device_task to allow for easier testing
/// and potential future use in non-spawned contexts.
/// Drain every pending command to hardware, returning the last write command so
/// the caller can record it for keepalive replay. Shared by the batch-deadline
/// and urgent-flush paths so neither duplicates the flush logic.
async fn flush_pending(
  hardware: &Hardware,
  pending: &mut VecDeque<HardwareCommand>,
  track_keepalive: bool,
) -> Option<HardwareWriteCmd> {
  let mut last_write: Option<HardwareWriteCmd> = None;
  while let Some(cmd) = pending.pop_front() {
    let _ = hardware.parse_message(&cmd).await;
    if track_keepalive && let HardwareCommand::Write(ref write_cmd) = cmd {
      last_write = Some(write_cmd.clone());
    }
  }
  last_write
}

async fn run_device_task(
  hardware: Arc<Hardware>,
  config: DeviceTaskConfig,
  command_receiver: &mut Receiver<DeviceTaskMessage>,
) {
  let disconnected = wait_for_disconnect(hardware.event_stream());
  tokio::pin!(disconnected);
  let device_wait_duration = config.message_gap;
  let requires_keepalive = config.requires_keepalive;
  let strategy = config.keepalive_strategy;

  let strategy_duration =
    if let ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(duration) = strategy {
      Some(duration)
    } else {
      None
    };

  // Track last write command for keepalive replay
  let track_keepalive = (requires_keepalive
    && matches!(
      strategy,
      ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy
    ))
    || matches!(
      strategy,
      ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(_)
    );
  let mut keepalive_packet: Option<HardwareWriteCmd> = None;

  // Batching state: pending commands and when to flush them
  let mut pending_commands: VecDeque<HardwareCommand> = VecDeque::new();
  let mut batch_deadline: Option<Instant> = None;

  loop {
    // Calculate keepalive timeout
    let keepalive_fut = async {
      if let Some(duration) = strategy_duration {
        async_manager::sleep(duration).await;
      } else if requires_keepalive {
        async_manager::sleep(Duration::from_secs(5)).await; // iOS Bluetooth default
      } else {
        future::pending::<()>().await;
      }
    };

    // Calculate batch flush timeout (only if we're batching)
    let batch_fut = async {
      match batch_deadline {
        Some(deadline) => {
          async_manager::sleep(deadline.saturating_duration_since(Instant::now())).await
        }
        None => future::pending::<()>().await,
      }
    };

    select! {
      biased;

      // Priority 1: Incoming commands
      msg = command_receiver.recv() => {
        let Some(message) = msg else {
          info!("No longer receiving messages from device parent, breaking");
          // Best-effort flush so a stop sitting in the batch window still lands
          // when our command channel closes (e.g. during shutdown teardown).
          // We are about to break, so keepalive tracking is unnecessary here.
          let _ = flush_pending(&hardware, &mut pending_commands, false).await;
          break;
        };
        let commands = message.commands;
        let write_ack = message.write_ack;

        if let Some(ack) = write_ack {
          // An acknowledged message is urgent (stop path): merge it into any
          // pending batch with the standard dedupe, flush everything to hardware
          // now regardless of the batch deadline, then signal the caller. The
          // dedupe must apply even with an empty pending queue: a multi-feature
          // stop accumulates one full-state write per feature in a single
          // message, and only the final state may reach hardware.
          for command in commands {
            pending_commands.retain(|existing| !command.overlaps(existing));
            pending_commands.push_back(command);
          }
          if let Some(write) =
            flush_pending(&hardware, &mut pending_commands, track_keepalive).await
          {
            keepalive_packet = Some(write);
          }
          batch_deadline = None;
          // Acknowledgement is best-effort: a dropped receiver means the caller
          // no longer cares (e.g. they raced ahead to disconnect).
          let _ = ack.send(());
        } else if let Some(device_wait_duration) = device_wait_duration {
          // Batching enabled
          if pending_commands.is_empty() {
            // First batch - add directly without deduplication (matches old behavior)
            pending_commands.extend(commands);
            batch_deadline = Some(Instant::now() + device_wait_duration);
          } else {
            // Subsequent batches - deduplicate each command against existing
            for command in commands {
              pending_commands.retain(|existing| !command.overlaps(existing));
              pending_commands.push_back(command);
            }
          }
        } else {
          // No batching - send immediately
          trace!("No wait duration, sending commands immediately: {:?}", commands);
          for cmd in commands {
            let _ = hardware.parse_message(&cmd).await;
            if track_keepalive
              && let HardwareCommand::Write(ref write_cmd) = cmd
            {
              keepalive_packet = Some(write_cmd.clone());
            }
          }
          if let Some(ack) = write_ack {
            let _ = ack.send(());
          }
        }
      }

      // Priority 2: Batch deadline reached - flush pending commands
      _ = batch_fut => {
        trace!("Batch deadline reached, sending {} commands", pending_commands.len());
        if let Some(write) =
          flush_pending(&hardware, &mut pending_commands, track_keepalive).await
        {
          keepalive_packet = Some(write);
        }
        batch_deadline = None;
      }

      // Priority 3: Keepalive timer
      _ = keepalive_fut => {
        let result = match &strategy {
          ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(duration) => {
            if hardware.time_since_last_write().await > *duration {
              if let Some(ref packet) = keepalive_packet {
                hardware.write_value(packet).await
              } else {
                warn!("No keepalive packet available, device may disconnect.");
                Ok(())
              }
            } else {
              Ok(())
            }
          }
          ProtocolKeepaliveStrategy::HardwareRequiredRepeatPacketStrategy(packet) => {
            hardware.write_value(packet).await
          }
          ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy => {
            if let Some(ref packet) = keepalive_packet {
              hardware.write_value(packet).await
            } else {
              Ok(())
            }
          }
        };
        if let Err(e) = result {
          warn!("Error writing keepalive packet: {:?}", e);
          let _ = hardware.disconnect().await;
          if let Some(notifier) = &config.disconnect_notifier
            && !notifier.disconnect_notified.swap(true, Ordering::AcqRel)
          {
            let _ = notifier
              .device_event_sender
              .send(InternalDeviceEvent::Disconnected(
                notifier.identifier.clone(),
              ))
              .await;
          }
          break;
        }
      }

      // Priority 4: Hardware events (disconnection)
      _ = &mut disconnected => {
        info!("Hardware disconnected, shutting down task");
        return;
      }
    }
  }
  info!("Leaving task for {}", hardware.name());
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::{
    hardware::{
      HardwareInternal,
      HardwareReadCmd,
      HardwareReading,
      HardwareSubscribeCmd,
      HardwareUnsubscribeCmd,
    },
    protocol::{ProtocolHandler, ProtocolKeepaliveStrategy},
  };
  use buttplug_server_device_config::Endpoint;
  use futures::future::{self, BoxFuture, FutureExt};
  use std::sync::Mutex as StdMutex;
  use tokio::sync::broadcast;
  use uuid::Uuid;

  struct RecordingHardwareInternal {
    writes: Arc<StdMutex<Vec<HardwareWriteCmd>>>,
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl RecordingHardwareInternal {
    fn new(writes: Arc<StdMutex<Vec<HardwareWriteCmd>>>) -> Self {
      let (event_sender, _) = broadcast::channel(256);
      Self {
        writes,
        event_sender,
      }
    }
  }

  impl HardwareInternal for RecordingHardwareInternal {
    fn disconnect(
      &self,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      self.event_sender.subscribe()
    }

    fn read_value(
      &self,
      msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, buttplug_core::errors::ButtplugDeviceError>>
    {
      future::ready(Ok(HardwareReading::new(msg.endpoint(), &[]))).boxed()
    }

    fn write_value(
      &self,
      msg: &HardwareWriteCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      self
        .writes
        .lock()
        .expect("Test mutex poisoned")
        .push(msg.clone());
      future::ready(Ok(())).boxed()
    }

    fn subscribe(
      &self,
      _msg: &HardwareSubscribeCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn unsubscribe(
      &self,
      _msg: &HardwareUnsubscribeCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }
  }

  #[tokio::test]
  async fn lagged_notifications_do_not_signal_disconnect() {
    let (events, receiver) = broadcast::channel(1);
    for _ in 0..3 {
      events
        .send(HardwareEvent::Notification(
          "test".into(),
          Endpoint::Rx,
          vec![],
        ))
        .unwrap();
    }
    let disconnected = wait_for_disconnect(receiver);
    tokio::pin!(disconnected);
    assert!(futures::poll!(&mut disconnected).is_pending());
    events
      .send(HardwareEvent::Disconnected("test".into()))
      .unwrap();
    disconnected.await;
  }

  #[tokio::test]
  async fn replacement_during_queued_replay_keeps_switch_prerequisite() {
    struct Switch;
    impl ProtocolHandler for Switch {
      fn write_before_change(
        &self,
        previous: &HardwareWriteCmd,
        next: &HardwareWriteCmd,
      ) -> Option<HardwareWriteCmd> {
        if previous.data() == &[1] && next.data() == &[2] {
          Some(HardwareWriteCmd::new(
            &[Uuid::nil()],
            Endpoint::Tx,
            vec![0],
            false,
          ))
        } else {
          None
        }
      }
    }
    let writes = Arc::new(StdMutex::new(Vec::new()));
    let hardware = Arc::new(Hardware::new(
      "switch",
      "test",
      &[Endpoint::Tx],
      &None,
      true,
      Box::new(RecordingHardwareInternal::new(writes.clone())),
    ));
    hardware.enable_write_pacing(Duration::ZERO);
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let device = hardware.clone();
    let task = tokio::spawn(async move {
      let config = DeviceTaskConfig {
        message_gap: None,
        requires_keepalive: true,
        keepalive_strategy: ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(
          Duration::from_millis(10),
        ),
        disconnect_notifier: None,
      };
      run_paced_frames(&device, &Switch, &mut rx, &config).await
    });
    let frame = |value| {
      DeviceTaskMessage::acknowledged(vec![
        HardwareWriteCmd::new(&[Uuid::nil()], Endpoint::Tx, vec![value], false).into(),
      ])
    };
    let (first, ack) = frame(1);
    tx.send(first).await.unwrap();
    ack.await.unwrap();
    let poll = hardware.reserve_write().await;
    // Hold the gate until the replay timer has fired, then replace the pending replay.
    async_manager::sleep(Duration::from_millis(30)).await;
    let (change, ack) = frame(2);
    tx.send(change).await.unwrap();
    drop(poll);
    tokio::time::timeout(Duration::from_secs(2), ack)
      .await
      .unwrap()
      .unwrap();
    drop(tx);
    task.await.unwrap().unwrap();
    let actual: Vec<_> = writes.lock().unwrap().iter().map(|w| w.data()[0]).collect();
    assert_eq!(actual, [1, 0, 2]);
  }

  fn rotate_direction_toggle_write() -> HardwareCommand {
    HardwareWriteCmd::new(
      &[Uuid::new_v4()],
      Endpoint::Tx,
      b"RotateChange;".to_vec(),
      false,
    )
    .into()
  }

  fn rotate_speed_write(speed: u32) -> HardwareCommand {
    const SPEED_COMMAND_UUID: Uuid = uuid::uuid!("11111111-1111-1111-1111-111111111111");
    HardwareWriteCmd::new(
      &[SPEED_COMMAND_UUID],
      Endpoint::Tx,
      format!("Rotate:{speed};").into_bytes(),
      false,
    )
    .into()
  }

  #[tokio::test]
  async fn batched_direction_toggles_all_survive() {
    let writes = Arc::new(StdMutex::new(Vec::new()));
    let hardware = Arc::new(Hardware::new(
      "test",
      "test-address",
      &[Endpoint::Tx],
      &None,
      false,
      Box::new(RecordingHardwareInternal::new(writes.clone())),
    ));

    let (sender, mut receiver) = tokio::sync::mpsc::channel(16);
    let config = DeviceTaskConfig {
      message_gap: Some(Duration::from_millis(75)),
      requires_keepalive: false,
      keepalive_strategy: ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy,
      disconnect_notifier: None,
    };
    let task = tokio::spawn(async move {
      run_device_task(hardware, config, &mut receiver).await;
    });

    // Both messages land inside the 75ms batching window.
    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        rotate_direction_toggle_write(),
        rotate_speed_write(10),
      ]))
      .await
      .unwrap();
    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        rotate_direction_toggle_write(),
        rotate_speed_write(10),
      ]))
      .await
      .unwrap();

    async_manager::sleep(Duration::from_millis(150)).await;
    drop(sender);
    let _ = task.await;

    let recorded = writes.lock().expect("Test mutex poisoned");
    let toggle_count = recorded
      .iter()
      .filter(|cmd| cmd.data() == b"RotateChange;")
      .count();
    assert_eq!(
      toggle_count, 2,
      "Both direction toggles must reach hardware"
    );
    assert_eq!(recorded.len(), 3, "distinct writes share one flush");
    assert_eq!(recorded[0].data(), b"RotateChange;");
    assert_eq!(recorded[1].data(), b"RotateChange;");
    assert_eq!(recorded[2].data(), b"Rotate:10;");
  }

  struct FailingWriteHardwareInternal {
    disconnect_called: Arc<AtomicBool>,
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl FailingWriteHardwareInternal {
    fn new(disconnect_called: Arc<AtomicBool>) -> Self {
      let (event_sender, _) = broadcast::channel(16);
      Self {
        disconnect_called,
        event_sender,
      }
    }
  }

  impl HardwareInternal for FailingWriteHardwareInternal {
    fn disconnect(
      &self,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      self.disconnect_called.store(true, Ordering::SeqCst);
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      self.event_sender.subscribe()
    }

    fn read_value(
      &self,
      msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, buttplug_core::errors::ButtplugDeviceError>>
    {
      future::ready(Ok(HardwareReading::new(msg.endpoint(), &[]))).boxed()
    }

    fn write_value(
      &self,
      _msg: &HardwareWriteCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Err(
        buttplug_core::errors::ButtplugDeviceError::DeviceSpecificError(
          "Device disconnected".to_owned(),
        ),
      ))
      .boxed()
    }

    fn subscribe(
      &self,
      _msg: &HardwareSubscribeCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn unsubscribe(
      &self,
      _msg: &HardwareUnsubscribeCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }
  }

  #[tokio::test]
  async fn keepalive_write_error_disconnects_and_notifies_device_manager() {
    let disconnect_called = Arc::new(AtomicBool::new(false));
    let hardware = Arc::new(Hardware::new(
      "test-keepalive",
      "test-keepalive-addr",
      &[Endpoint::Tx],
      &None,
      true,
      Box::new(FailingWriteHardwareInternal::new(disconnect_called.clone())),
    ));

    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::channel(16);
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(16);
    let disconnect_notified = Arc::new(AtomicBool::new(false));
    let identifier = UserDeviceIdentifier::new(
      "test-keepalive-addr",
      "satisfyer",
      &Some("10064".to_owned()),
    );

    let config = DeviceTaskConfig {
      message_gap: None,
      requires_keepalive: true,
      keepalive_strategy: ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(
        Duration::from_millis(20),
      ),
      disconnect_notifier: Some(DeviceTaskDisconnectNotifier {
        device_event_sender: event_tx,
        identifier: identifier.clone(),
        disconnect_notified: disconnect_notified.clone(),
      }),
    };

    let task = tokio::spawn(async move {
      run_device_task(hardware, config, &mut cmd_rx).await;
    });

    // Seed a keepalive packet.
    cmd_tx
      .send(DeviceTaskMessage::fire_and_forget(vec![
        HardwareWriteCmd::new(&[Uuid::new_v4()], Endpoint::Tx, vec![0; 8], false).into(),
      ]))
      .await
      .unwrap();

    // Wait for the keepalive write to fail and emit Disconnected.
    let event = tokio::time::timeout(Duration::from_secs(2), event_rx.recv())
      .await
      .expect("timed out waiting for disconnect event")
      .expect("event channel closed unexpectedly");

    assert!(
      matches!(event, InternalDeviceEvent::Disconnected(ref id) if id == &identifier),
      "expected Disconnected event for identifier"
    );
    assert!(disconnect_called.load(Ordering::SeqCst));
    assert!(disconnect_notified.load(Ordering::SeqCst));

    let _ = task.await;
  }

  struct GatedWriteHardwareInternal {
    writes: Arc<StdMutex<Vec<HardwareWriteCmd>>>,
    event_sender: broadcast::Sender<HardwareEvent>,
    write_entered: StdMutex<Option<oneshot::Sender<()>>>,
    write_release: StdMutex<Option<oneshot::Receiver<()>>>,
  }

  impl GatedWriteHardwareInternal {
    fn new(
      writes: Arc<StdMutex<Vec<HardwareWriteCmd>>>,
      event_sender: broadcast::Sender<HardwareEvent>,
      write_entered: oneshot::Sender<()>,
      write_release: oneshot::Receiver<()>,
    ) -> Self {
      Self {
        writes,
        event_sender,
        write_entered: StdMutex::new(Some(write_entered)),
        write_release: StdMutex::new(Some(write_release)),
      }
    }
  }

  impl HardwareInternal for GatedWriteHardwareInternal {
    fn disconnect(
      &self,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      self.event_sender.subscribe()
    }

    fn read_value(
      &self,
      msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, buttplug_core::errors::ButtplugDeviceError>>
    {
      future::ready(Ok(HardwareReading::new(msg.endpoint(), &[]))).boxed()
    }

    fn write_value(
      &self,
      msg: &HardwareWriteCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      let writes = self.writes.clone();
      let cmd = msg.clone();
      let entered = self
        .write_entered
        .lock()
        .expect("Test mutex poisoned")
        .take();
      let release = self
        .write_release
        .lock()
        .expect("Test mutex poisoned")
        .take();
      async move {
        if let Some(entered) = entered {
          let _ = entered.send(());
        }
        if let Some(release) = release {
          let _ = release.await;
        }
        writes.lock().expect("Test mutex poisoned").push(cmd);
        Ok(())
      }
      .boxed()
    }

    fn subscribe(
      &self,
      _msg: &HardwareSubscribeCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn unsubscribe(
      &self,
      _msg: &HardwareUnsubscribeCmd,
    ) -> BoxFuture<'static, Result<(), buttplug_core::errors::ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }
  }

  #[tokio::test]
  async fn device_task_survives_lagged_notifications() {
    let writes = Arc::new(StdMutex::new(Vec::new()));
    let (event_sender, _) = broadcast::channel(256);
    let (entered_tx, entered_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();

    let hardware = Arc::new(Hardware::new(
      "test-lag",
      "test-lag-addr",
      &[Endpoint::Tx, Endpoint::Rx],
      &None,
      false,
      Box::new(GatedWriteHardwareInternal::new(
        writes.clone(),
        event_sender.clone(),
        entered_tx,
        release_rx,
      )),
    ));

    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::channel(16);
    let config = DeviceTaskConfig {
      message_gap: None,
      requires_keepalive: false,
      keepalive_strategy: ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy,
      disconnect_notifier: None,
    };

    let task = tokio::spawn(async move {
      run_device_task(hardware, config, &mut cmd_rx).await;
    });

    // Trigger a write that blocks inside HardwareInternal::write_value.
    let (initial_msg, initial_ack) = DeviceTaskMessage::acknowledged(vec![
      HardwareWriteCmd::new(&[Uuid::new_v4()], Endpoint::Tx, vec![1], false).into(),
    ]);
    cmd_tx.send(initial_msg).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), entered_rx)
      .await
      .expect("timed out waiting for write to enter")
      .expect("entered channel closed unexpectedly");

    // Overflow the 256-slot hardware event broadcast buffer while the task is blocked.
    for i in 0u32..300 {
      event_sender
        .send(HardwareEvent::Notification(
          "test-lag-addr".into(),
          Endpoint::Rx,
          i.to_le_bytes().to_vec(),
        ))
        .unwrap();
    }

    // Release the blocked write and wait for it to finish; the task polls the
    // hardware event stream on the next loop iteration and encounters RecvError::Lagged.
    release_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), initial_ack)
      .await
      .expect("timed out waiting for initial write ack")
      .expect("initial write ack dropped");

    // Send an acknowledged stop command and verify the task is still alive and delivers it.
    let (stop_msg, stop_ack) = DeviceTaskMessage::acknowledged(vec![
      HardwareWriteCmd::new(&[Uuid::new_v4()], Endpoint::Tx, vec![0], false).into(),
    ]);
    cmd_tx
      .send(stop_msg)
      .await
      .expect("device task exited unexpectedly on lagged notifications");
    tokio::time::timeout(Duration::from_secs(2), stop_ack)
      .await
      .expect("timed out waiting for stop write ack")
      .expect("stop write ack dropped");

    let recorded: Vec<Vec<u8>> = writes
      .lock()
      .expect("Test mutex poisoned")
      .iter()
      .map(|w| w.data().clone())
      .collect();
    assert_eq!(recorded, vec![vec![1], vec![0]]);

    // A subsequent Disconnected event must still shut the task down cleanly.
    event_sender
      .send(HardwareEvent::Disconnected("test-lag-addr".into()))
      .unwrap();
    tokio::time::timeout(Duration::from_secs(2), task)
      .await
      .expect("timed out waiting for device task shutdown on disconnect")
      .expect("device task panicked");
  }
}
