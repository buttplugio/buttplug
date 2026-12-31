use super::{ButtplugDeviceError, Hardware, HardwareWriteCmd};
use buttplug_core::util::async_manager;
use futures::{FutureExt, future::BoxFuture};
use instant::Instant;
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, OwnedMutexGuard};

#[derive(Clone)]
pub(super) struct WritePacer {
  gap: Duration,
  next: Arc<Mutex<Instant>>,
}

pub(crate) struct WritePermit {
  next: OwnedMutexGuard<Instant>,
  attempt: Option<(Instant, Duration)>,
}

impl WritePacer {
  async fn reserve(&self) -> WritePermit {
    let next = self.next.clone().lock_owned().await;
    while let Some(wait) = next.checked_duration_since(Instant::now()) {
      if wait.is_zero() {
        break;
      }
      async_manager::sleep(wait).await;
    }
    WritePermit {
      next,
      attempt: None,
    }
  }
}

impl WritePermit {
  fn finish_at(&mut self, completion: Instant) {
    if let Some((earliest, delay)) = self.attempt.take() {
      *self.next = earliest.max(completion + delay);
    }
  }
}

impl Drop for WritePermit {
  fn drop(&mut self) {
    // Cancellation after invocation counts as an attempt, unlike an unused reservation.
    self.finish_at(Instant::now());
  }
}

impl Hardware {
  /// Enable once after definition resolution, before starting concurrent writers.
  pub(crate) fn enable_write_pacing(&self, gap: Duration) {
    self.write_pacer.get_or_init(|| WritePacer {
      gap,
      next: Arc::new(Mutex::new(Instant::now())),
    });
  }

  pub(crate) async fn reserve_write(&self) -> super::WritePermit {
    self
      .write_pacer
      .get()
      .expect("write pacing not enabled")
      .reserve()
      .await
  }

  pub(crate) fn write_reserved(
    &self,
    permit: WritePermit,
    cmd: &HardwareWriteCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    self.paced_write(Some(permit), cmd)
  }

  pub(super) fn paced_write(
    &self,
    permit: Option<WritePermit>,
    cmd: &HardwareWriteCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    let pacer = self
      .write_pacer
      .get()
      .expect("write pacing not enabled")
      .clone();
    let backend = self.internal_impl.clone();
    let last_write = self
      .requires_keepalive
      .then(|| self.last_write_time.clone());
    let cmd = cmd.clone();
    async move {
      let mut permit = match permit {
        Some(permit) => {
          assert!(Arc::ptr_eq(
            OwnedMutexGuard::mutex(&permit.next),
            &pacer.next
          ));
          permit
        }
        None => pacer.reserve().await,
      };
      if let Some(last_write) = last_write {
        *last_write.write().await = Instant::now();
      }
      permit.attempt = Some((Instant::now() + pacer.gap, cmd.post_delay));
      backend.write_value(&cmd).await
    }
    .boxed()
  }
}

#[cfg(test)]
mod tests {
  use super::super::*;
  use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

  struct Backend(Arc<AtomicUsize>);
  type Write = BoxFuture<'static, Result<(), ButtplugDeviceError>>;

  impl HardwareInternal for Backend {
    fn write_value(&self, cmd: &HardwareWriteCmd) -> Write {
      self.0.fetch_add(1, Relaxed);
      match cmd.data()[0] {
        0 => futures::future::pending().boxed(),
        1 => futures::future::ready(Err(ButtplugDeviceError::DeviceNotConnected(String::new())))
          .boxed(),
        _ => futures::future::ready(Ok(())).boxed(),
      }
    }
    fn disconnect(&self) -> Write {
      unreachable!()
    }
    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      unreachable!()
    }
    fn read_value(
      &self,
      _: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
      unreachable!()
    }
    fn subscribe(&self, _: &HardwareSubscribeCmd) -> Write {
      unreachable!()
    }
    fn unsubscribe(&self, _: &HardwareUnsubscribeCmd) -> Write {
      unreachable!()
    }
  }

  fn hardware() -> (Hardware, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let hw = Hardware::new(
      "test",
      "test",
      &[],
      &None,
      false,
      Box::new(Backend(calls.clone())),
    );
    (hw, calls)
  }

  #[tokio::test]
  async fn direct_and_reserved_writes_share_one_lazy_slot() {
    let (hw, calls) = hardware();
    let cmd = HardwareWriteCmd::new(&[], Endpoint::Tx, vec![2], false);
    drop(hw.write_value(&cmd));
    assert_eq!(calls.load(Relaxed), 1);
    hw.enable_write_pacing(Duration::ZERO);
    let mut direct = hw.write_value(&cmd);
    let mut reserved = hw.write_reserved(
      hw.reserve_write().await,
      &HardwareWriteCmd::new(&[], Endpoint::Tx, vec![0], false),
    );
    assert!(futures::poll!(&mut direct).is_pending());
    assert_eq!(calls.load(Relaxed), 1);
    assert!(futures::poll!(&mut reserved).is_pending());
    assert!(futures::poll!(&mut direct).is_pending());
    assert_eq!(calls.load(Relaxed), 2);
    drop(reserved);
    direct.await.unwrap();
    assert_eq!(calls.load(Relaxed), 3);
  }

  #[tokio::test]
  async fn errors_and_cancellation_leave_deadlines_but_unused_permits_do_not() {
    for mode in [0, 1, 2] {
      let (hw, _) = hardware();
      let gap = Duration::from_secs(60);
      hw.enable_write_pacing(gap);
      let cmd = HardwareWriteCmd::new(&[], Endpoint::Tx, vec![mode], false);
      drop(hw.write_reserved(hw.reserve_write().await, &cmd));
      let permit = hw.reserve_write().now_or_never().unwrap();
      let before = Instant::now();
      let result = hw.write_reserved(permit, &cmd).now_or_never();
      match mode {
        0 => assert!(result.is_none()),
        1 => assert!(result.unwrap().is_err()),
        _ => result.unwrap().unwrap(),
      }
      assert!(*hw.write_pacer.get().unwrap().next.try_lock().unwrap() >= before + gap);
      assert!(hw.reserve_write().now_or_never().is_none());
    }
  }

  #[tokio::test]
  async fn deadlines_use_actual_start_and_completion_after_idle() {
    let (hw, _) = hardware();
    let ms = Duration::from_millis;
    hw.enable_write_pacing(ms(20));
    let mut permit = hw.reserve_write().await;
    for (rtt, delay, expected) in [(2, 5, 20), (35, 0, 35), (35, 10, 45)] {
      let start = *permit.next + ms(500);
      permit.attempt = Some((start + ms(20), ms(delay)));
      permit.finish_at(start + ms(rtt));
      assert_eq!(*permit.next, start + ms(expected));
    }
  }
}
