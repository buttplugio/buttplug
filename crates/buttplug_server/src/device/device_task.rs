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

use std::{collections::VecDeque, sync::Arc, time::Duration};

use buttplug_core::util::async_manager;
use futures::future;
use tokio::{
  select,
  sync::{mpsc::Receiver, oneshot},
  time::Instant,
};

use super::{
  hardware::{Hardware, HardwareCommand, HardwareEvent, HardwareWriteCmd},
  protocol::{ProtocolHandler, ProtocolKeepaliveStrategy},
};

/// Bounded wait for a write-acknowledged command to reach hardware.
///
/// Stop commands (and therefore shutdown) resolve Ok after this elapses even if
/// the device io task never reports the write, so a wedged or dead device cannot
/// hang shutdown. On rate limited devices the wait is extended by
/// [`write_ack_timeout`], since the stop's writes are paced.
pub(crate) const WRITE_ACK_TIMEOUT: Duration = Duration::from_secs(3);

/// How long to wait for a stop of `write_count` commands to be acknowledged.
///
/// A rate limited device releases one write per interval, and the first slot can be a full
/// interval away, so the stop needs up to `(write_count + 1)` intervals on top of the base
/// timeout.
pub(crate) fn write_ack_timeout(
  min_command_interval: Option<Duration>,
  write_count: usize,
) -> Duration {
  match min_command_interval {
    Some(interval) => WRITE_ACK_TIMEOUT + interval.saturating_mul(write_count as u32 + 1),
    None => WRITE_ACK_TIMEOUT,
  }
}

/// A unit of work handed to the device io task.
///
/// A message carrying an [`oneshot::Sender`] ack is *urgent*: the io task merges
/// it into any pending batch, skips the batching window, and fires the ack once
/// everything pending has reached hardware. Urgent messages never bypass the
/// device's minimum command interval, since devices that need write pacing may
/// drop a stop that arrives too soon after another write. Messages without an
/// ack keep the exact prior batching behaviour, so normal output is unchanged.
pub struct DeviceTaskMessage {
  /// Hardware commands to write.
  pub commands: Vec<HardwareCommand>,
  /// When set, the io task flushes as soon as the device's rate limit allows and
  /// signals once the write has reached hardware.
  pub write_ack: Option<oneshot::Sender<()>>,
  /// Only meaningful with `write_ack`, and only on rate limited devices. When set, every
  /// still-buffered write is discarded before this message is queued, so nothing buffered
  /// before a device-wide stop can reach the hardware after it.
  pub supersede_pending: bool,
}

impl DeviceTaskMessage {
  /// Build a fire-and-forget message (normal output path).
  pub fn fire_and_forget(commands: Vec<HardwareCommand>) -> Self {
    Self {
      commands,
      write_ack: None,
      supersede_pending: false,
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
        supersede_pending: false,
      },
      rx,
    )
  }

  /// Like [`Self::acknowledged`], but for a device-wide stop: on a rate limited device,
  /// writes still buffered ahead of it are dropped rather than sent after the stop.
  pub fn acknowledged_superseding(commands: Vec<HardwareCommand>) -> (Self, oneshot::Receiver<()>) {
    let (mut message, rx) = Self::acknowledged(commands);
    message.supersede_pending = true;
    (message, rx)
  }
}

/// Configuration for the device task
pub struct DeviceTaskConfig {
  /// Duration to wait before flushing batched commands (None = no batching)
  pub message_gap: Option<Duration>,
  /// Minimum time between two writes to hardware (None = no rate limiting).
  pub min_command_interval: Option<Duration>,
  /// Whether the hardware requires keepalive packets
  pub requires_keepalive: bool,
  /// The keepalive strategy from the protocol handler
  pub keepalive_strategy: ProtocolKeepaliveStrategy,
}

/// Run the device communication task under its device owner's task group.
pub async fn run_owned_device_task(
  hardware: Arc<Hardware>,
  _handler: Arc<dyn ProtocolHandler>,
  config: DeviceTaskConfig,
  mut command_receiver: Receiver<DeviceTaskMessage>,
) {
  run_device_task(hardware, config, &mut command_receiver).await;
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
  let mut hardware_events = hardware.event_stream();
  let device_wait_duration = config.message_gap;
  let min_command_interval = config.min_command_interval;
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
  // When the last command (or keepalive) was written, for rate limiting
  let mut last_send: Option<Instant> = None;
  // Acks waiting for the pending queue to drain through the rate limiter
  let mut pending_acks: Vec<oneshot::Sender<()>> = Vec::new();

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
          // A rate limited device still gets its leftovers paced, since dropping
          // a stop it could not accept back to back is worse than a slow teardown.
          if let Some(interval) = min_command_interval {
            while let Some(cmd) = pending_commands.pop_front() {
              if let Some(last) = last_send {
                async_manager::sleep(
                  (last + interval).saturating_duration_since(Instant::now()),
                )
                .await;
              }
              let _ = hardware.parse_message(&cmd).await;
              last_send = Some(Instant::now());
            }
          } else {
            let _ = flush_pending(&hardware, &mut pending_commands, false).await;
          }
          for ack in pending_acks.drain(..) {
            let _ = ack.send(());
          }
          break;
        };
        let commands = message.commands;
        let write_ack = message.write_ack;
        let supersede_pending = message.supersede_pending;

        if let Some(ack) = write_ack {
          // An acknowledged message is urgent (stop path): merge it into any
          // pending batch with the standard dedupe and skip the batching window.
          // The dedupe must apply even with an empty pending queue: a multi-feature
          // stop accumulates one full-state write per feature in a single
          // message, and only the final state may reach hardware.
          if supersede_pending && min_command_interval.is_some() {
            // A device-wide stop makes every buffered write obsolete. Sending one after
            // the stop would start the device again, so drop them. Non-write commands
            // (subscribe/unsubscribe) are not output state and stay queued.
            pending_commands.retain(|existing| !matches!(existing, HardwareCommand::Write(_)));
          }
          for command in commands {
            pending_commands.retain(|existing| !command.overlaps(existing));
            pending_commands.push_back(command);
          }
          if let Some(interval) = min_command_interval {
            // The rate limit still applies: a device that cannot take writes back
            // to back may drop a stop, which is dangerous. Schedule the earliest
            // slot the limiter allows and ack once the queue has fully drained.
            if pending_commands.is_empty() {
              let _ = ack.send(());
            } else {
              pending_acks.push(ack);
              let now = Instant::now();
              batch_deadline = Some(match last_send {
                Some(last) => (last + interval).max(now),
                None => now,
              });
            }
          } else {
            if let Some(write) =
              flush_pending(&hardware, &mut pending_commands, track_keepalive).await
            {
              keepalive_packet = Some(write);
            }
            batch_deadline = None;
            // Acknowledgement is best-effort: a dropped receiver means the caller
            // no longer cares (e.g. they raced ahead to disconnect).
            let _ = ack.send(());
          }
        } else if device_wait_duration.is_some() || min_command_interval.is_some() {
          // Batching and/or rate limiting enabled
          if pending_commands.is_empty() && min_command_interval.is_none() {
            // First batch - add directly without deduplication (matches old behavior)
            pending_commands.extend(commands);
          } else {
            // Subsequent batches, and every batch on a rate limited device (where each
            // redundant write wastes a whole interval) - deduplicate against existing
            for command in commands {
              pending_commands.retain(|existing| !command.overlaps(existing));
              pending_commands.push_back(command);
            }
          }
          if batch_deadline.is_none() && !pending_commands.is_empty() {
            let mut deadline = Instant::now() + device_wait_duration.unwrap_or_default();
            if let (Some(interval), Some(last)) = (min_command_interval, last_send) {
              deadline = deadline.max(last + interval);
            }
            batch_deadline = Some(deadline);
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
        if let (Some(interval), Some(last)) = (min_command_interval, last_send)
          && Instant::now() < last + interval
        {
          // Something else (a keepalive) was written since this deadline was set.
          batch_deadline = Some(last + interval);
          continue;
        }
        if let Some(interval) = min_command_interval {
          // Rate limited: release a single command, then schedule the rest one interval out.
          if let Some(cmd) = pending_commands.pop_front() {
            let _ = hardware.parse_message(&cmd).await;
            if track_keepalive
              && let HardwareCommand::Write(ref write_cmd) = cmd
            {
              keepalive_packet = Some(write_cmd.clone());
            }
            // Only a real write restarts the interval; an empty queue must not delay the
            // next command.
            last_send = Some(Instant::now());
          }
          let now = Instant::now();
          batch_deadline = if pending_commands.is_empty() {
            for ack in pending_acks.drain(..) {
              let _ = ack.send(());
            }
            None
          } else {
            Some(now + interval)
          };
        } else {
          if let Some(write) =
            flush_pending(&hardware, &mut pending_commands, track_keepalive).await
          {
            keepalive_packet = Some(write);
          }
          batch_deadline = None;
        }
      }

      // Priority 3: Keepalive timer
      _ = keepalive_fut => {
        // A rate limited device must not get a keepalive right after a write, and a
        // queued command is about to refresh the connection anyway, so skip it.
        if let Some(interval) = min_command_interval
          && (!pending_commands.is_empty()
            || last_send.is_some_and(|last| Instant::now() < last + interval))
        {
          continue;
        }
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
          break;
        }
        if min_command_interval.is_some() {
          last_send = Some(Instant::now());
        }
      }

      // Priority 4: Hardware events (disconnection)
      hw_event = hardware_events.recv() => {
        if matches!(hw_event, Ok(HardwareEvent::Disconnected(_))) || hw_event.is_err() {
          info!("Hardware disconnected, shutting down task");
          return;
        }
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
    protocol::ProtocolKeepaliveStrategy,
  };
  use buttplug_server_device_config::Endpoint;
  use futures::future::{self, BoxFuture, FutureExt};
  use std::sync::Mutex as StdMutex;
  use tokio::sync::broadcast;
  use uuid::Uuid;

  struct RecordingHardwareInternal {
    writes: Arc<StdMutex<Vec<HardwareWriteCmd>>>,
    write_times: Arc<StdMutex<Vec<std::time::Instant>>>,
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl RecordingHardwareInternal {
    fn new(writes: Arc<StdMutex<Vec<HardwareWriteCmd>>>) -> Self {
      let (event_sender, _) = broadcast::channel(256);
      Self {
        writes,
        write_times: Arc::new(StdMutex::new(Vec::new())),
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
      self
        .write_times
        .lock()
        .expect("Test mutex poisoned")
        .push(std::time::Instant::now());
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
      min_command_interval: None,
      requires_keepalive: false,
      keepalive_strategy: ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy,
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
  }

  type RecordedWrites = (
    Arc<StdMutex<Vec<HardwareWriteCmd>>>,
    Arc<StdMutex<Vec<std::time::Instant>>>,
  );

  fn spawn_rate_limited_task(
    interval: Duration,
  ) -> (
    RecordedWrites,
    tokio::sync::mpsc::Sender<DeviceTaskMessage>,
    tokio::task::JoinHandle<()>,
  ) {
    spawn_rate_limited_task_with_keepalive(
      interval,
      false,
      ProtocolKeepaliveStrategy::HardwareRequiredRepeatLastPacketStrategy,
    )
  }

  fn spawn_rate_limited_task_with_keepalive(
    interval: Duration,
    requires_keepalive: bool,
    keepalive_strategy: ProtocolKeepaliveStrategy,
  ) -> (
    RecordedWrites,
    tokio::sync::mpsc::Sender<DeviceTaskMessage>,
    tokio::task::JoinHandle<()>,
  ) {
    let writes = Arc::new(StdMutex::new(Vec::new()));
    let internal = RecordingHardwareInternal::new(writes.clone());
    let times = internal.write_times.clone();
    let hardware = Arc::new(Hardware::new(
      "test",
      "test-address",
      &[Endpoint::Tx],
      &None,
      false,
      Box::new(internal),
    ));
    let (sender, mut receiver) = tokio::sync::mpsc::channel(16);
    let config = DeviceTaskConfig {
      message_gap: None,
      min_command_interval: Some(interval),
      requires_keepalive,
      keepalive_strategy,
    };
    let task = tokio::spawn(async move {
      run_device_task(hardware, config, &mut receiver).await;
    });
    ((writes, times), sender, task)
  }

  #[tokio::test]
  async fn rate_limit_sends_first_command_immediately_then_spaces_latest() {
    let ((writes, times), sender, task) = spawn_rate_limited_task(Duration::from_millis(200));

    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        rotate_speed_write(1),
      ]))
      .await
      .unwrap();
    async_manager::sleep(Duration::from_millis(40)).await;
    assert_eq!(
      writes.lock().expect("Test mutex poisoned").len(),
      1,
      "First command after idle must not be delayed"
    );

    // These arrive inside the interval; only the newest should survive.
    for speed in [2, 3, 4] {
      sender
        .send(DeviceTaskMessage::fire_and_forget(vec![
          rotate_speed_write(speed),
        ]))
        .await
        .unwrap();
    }
    async_manager::sleep(Duration::from_millis(40)).await;
    assert_eq!(
      writes.lock().expect("Test mutex poisoned").len(),
      1,
      "Commands inside the interval must be held"
    );

    async_manager::sleep(Duration::from_millis(300)).await;
    drop(sender);
    let _ = task.await;

    let recorded = writes.lock().expect("Test mutex poisoned");
    let datas: Vec<&[u8]> = recorded.iter().map(|w| w.data().as_slice()).collect();
    assert_eq!(datas, vec![&b"Rotate:1;"[..], &b"Rotate:4;"[..]]);
    let times = times.lock().expect("Test mutex poisoned");
    assert!(
      times[1].duration_since(times[0]) >= Duration::from_millis(190),
      "Writes must be at least the interval apart"
    );
  }

  #[tokio::test]
  async fn rate_limit_releases_distinct_channels_one_per_interval() {
    let ((writes, times), sender, task) = spawn_rate_limited_task(Duration::from_millis(100));

    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        rotate_direction_toggle_write(),
        rotate_direction_toggle_write(),
        rotate_speed_write(5),
      ]))
      .await
      .unwrap();
    async_manager::sleep(Duration::from_millis(450)).await;
    drop(sender);
    let _ = task.await;

    assert_eq!(writes.lock().expect("Test mutex poisoned").len(), 3);
    let times = times.lock().expect("Test mutex poisoned");
    for pair in times.windows(2) {
      assert!(pair[1].duration_since(pair[0]) >= Duration::from_millis(90));
    }
  }

  #[tokio::test]
  async fn rate_limit_applies_to_acknowledged_stop() {
    let ((writes, times), sender, task) = spawn_rate_limited_task(Duration::from_millis(300));

    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        rotate_speed_write(1),
      ]))
      .await
      .unwrap();
    async_manager::sleep(Duration::from_millis(40)).await;
    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        rotate_speed_write(2),
      ]))
      .await
      .unwrap();

    let (stop, ack) = DeviceTaskMessage::acknowledged(vec![rotate_speed_write(0)]);
    sender.send(stop).await.unwrap();

    // The stop replaces the pending write for the same channel but must still
    // wait for the interval to elapse; it must not be acked early.
    assert!(
      tokio::time::timeout(Duration::from_millis(100), ack)
        .await
        .is_err(),
      "Stop must not be acknowledged before the rate limit allows the write"
    );

    async_manager::sleep(Duration::from_millis(400)).await;
    drop(sender);
    let _ = task.await;

    let recorded = writes.lock().expect("Test mutex poisoned");
    let datas: Vec<&[u8]> = recorded.iter().map(|w| w.data().as_slice()).collect();
    assert_eq!(datas, vec![&b"Rotate:1;"[..], &b"Rotate:0;"[..]]);
    let times = times.lock().expect("Test mutex poisoned");
    assert!(
      times[1].duration_since(times[0]) >= Duration::from_millis(290),
      "Stop must respect the minimum interval"
    );
  }

  #[tokio::test]
  async fn rate_limit_acks_stop_only_after_all_writes_sent() {
    let ((writes, times), sender, task) = spawn_rate_limited_task(Duration::from_millis(100));

    // Two distinct channels in one stop: each must land, spaced apart, and the
    // ack must only fire once both are written.
    let (stop, ack) =
      DeviceTaskMessage::acknowledged(vec![rotate_direction_toggle_write(), rotate_speed_write(0)]);
    sender.send(stop).await.unwrap();
    tokio::time::timeout(Duration::from_millis(500), ack)
      .await
      .expect("Stop must be acknowledged once the limiter drains")
      .expect("Ack must be sent");

    assert_eq!(
      writes.lock().expect("Test mutex poisoned").len(),
      2,
      "Ack must not fire before every stop write reached hardware"
    );
    drop(sender);
    let _ = task.await;

    let times = times.lock().expect("Test mutex poisoned");
    assert!(times[1].duration_since(times[0]) >= Duration::from_millis(90));
  }

  fn channel_write(id: u128, value: u8) -> HardwareCommand {
    HardwareWriteCmd::new(
      &[Uuid::from_u128(id)],
      Endpoint::Tx,
      format!("Ch{id}:{value};").into_bytes(),
      false,
    )
    .into()
  }

  #[tokio::test]
  async fn rate_limit_stop_queues_behind_unrelated_pending_writes() {
    let ((writes, _times), sender, task) = spawn_rate_limited_task(Duration::from_millis(100));

    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![channel_write(
        1, 1,
      )]))
      .await
      .unwrap();
    async_manager::sleep(Duration::from_millis(20)).await;
    // Two unrelated writes queue up behind the interval.
    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        channel_write(2, 1),
        channel_write(3, 1),
      ]))
      .await
      .unwrap();
    let (stop, ack) = DeviceTaskMessage::acknowledged(vec![channel_write(4, 0)]);
    sender.send(stop).await.unwrap();

    async_manager::sleep(Duration::from_millis(500)).await;
    drop(sender);
    let _ = task.await;
    let _ = ack.await;

    let recorded = writes.lock().expect("Test mutex poisoned");
    let datas: Vec<&[u8]> = recorded.iter().map(|w| w.data().as_slice()).collect();
    assert_eq!(
      datas,
      vec![
        &b"Ch1:1;"[..],
        &b"Ch2:1;"[..],
        &b"Ch3:1;"[..],
        &b"Ch4:0;"[..]
      ],
      "A non-superseding stop must stay FIFO so nothing buffered earlier can follow it"
    );
  }

  #[tokio::test]
  async fn rate_limit_device_wide_stop_drops_buffered_writes() {
    let ((writes, _times), sender, task) = spawn_rate_limited_task(Duration::from_millis(100));

    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![channel_write(
        1, 1,
      )]))
      .await
      .unwrap();
    async_manager::sleep(Duration::from_millis(20)).await;
    // Buffered "start" writes on channels the stop does not itself cover.
    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        channel_write(2, 1),
        channel_write(3, 1),
      ]))
      .await
      .unwrap();
    let (stop, ack) = DeviceTaskMessage::acknowledged_superseding(vec![channel_write(4, 0)]);
    sender.send(stop).await.unwrap();

    async_manager::sleep(Duration::from_millis(500)).await;
    drop(sender);
    let _ = task.await;
    let _ = ack.await;

    let recorded = writes.lock().expect("Test mutex poisoned");
    let datas: Vec<&[u8]> = recorded.iter().map(|w| w.data().as_slice()).collect();
    assert_eq!(
      datas,
      vec![&b"Ch1:1;"[..], &b"Ch4:0;"[..]],
      "No buffered write may be sent after a device-wide stop"
    );
  }

  #[tokio::test]
  async fn rate_limit_dedupes_within_first_batch() {
    let ((writes, _times), sender, task) = spawn_rate_limited_task(Duration::from_millis(100));

    // Same channel twice in one message: only the latest state may reach hardware.
    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        channel_write(1, 1),
        channel_write(1, 2),
      ]))
      .await
      .unwrap();
    async_manager::sleep(Duration::from_millis(250)).await;
    drop(sender);
    let _ = task.await;

    let recorded = writes.lock().expect("Test mutex poisoned");
    let datas: Vec<&[u8]> = recorded.iter().map(|w| w.data().as_slice()).collect();
    assert_eq!(datas, vec![&b"Ch1:2;"[..]]);
  }

  #[tokio::test]
  async fn rate_limit_holds_keepalive_inside_interval() {
    let ((writes, _times), sender, task) = spawn_rate_limited_task_with_keepalive(
      Duration::from_millis(400),
      true,
      ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(Duration::from_millis(50)),
    );

    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![channel_write(
        1, 1,
      )]))
      .await
      .unwrap();
    // The keepalive timer is due well before the interval ends; it must not write.
    async_manager::sleep(Duration::from_millis(300)).await;
    assert_eq!(
      writes.lock().expect("Test mutex poisoned").len(),
      1,
      "Keepalive must not be written inside the minimum command interval"
    );

    // Once the interval has elapsed the keepalive resumes.
    async_manager::sleep(Duration::from_millis(400)).await;
    drop(sender);
    let _ = task.await;
    assert!(
      writes.lock().expect("Test mutex poisoned").len() >= 2,
      "Keepalive must resume after the interval"
    );
  }

  #[tokio::test]
  async fn rate_limit_paces_pending_writes_when_channel_closes() {
    let ((writes, times), sender, task) = spawn_rate_limited_task(Duration::from_millis(100));

    sender
      .send(DeviceTaskMessage::fire_and_forget(vec![
        rotate_direction_toggle_write(),
        rotate_speed_write(0),
      ]))
      .await
      .unwrap();
    async_manager::sleep(Duration::from_millis(20)).await;
    drop(sender);
    let _ = task.await;

    assert_eq!(writes.lock().expect("Test mutex poisoned").len(), 2);
    let times = times.lock().expect("Test mutex poisoned");
    assert!(
      times[1].duration_since(times[0]) >= Duration::from_millis(90),
      "Teardown flush must stay paced"
    );
  }
}
