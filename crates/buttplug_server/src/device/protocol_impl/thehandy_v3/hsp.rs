// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

//! Position commands as an HSP (Handy Streaming Protocol) point stream.
//!
//! HdspXpTSet moves to one target per command. With `stop_on_target` the slider brakes at every target
//! (rough at 10 commands/s, measured 1.4 % residual jitter on a 1 Hz sine), without it the slider keeps
//! going at the last velocity and runs into the end stops on holds (#893). HSP instead plays a timeline
//! of points and interpolates between them in firmware, so a stream of short moves comes out as one
//! smooth motion (measured 0.36-0.40 % residual jitter, same sine, camera on hw0).
//!
//! Every LinearCmd(position, duration) becomes the point `(now + buffer + duration, position)` on the
//! stream clock and is appended to the device buffer. Appending alone does not stop cleanly: with
//! `pause_on_starving = false` the device extrapolates past the last point, with `true` it freezes
//! wherever it is when the buffer runs dry (before reaching the target). So a watchdog re-sends the
//! recent points plus a hold point at the last target and restarts playback at the current stream time
//! as soon as no follow-up command arrived in time. The same re-setup ("restart") is used when a command
//! arrives after a hold, when a command interrupts a running move and when the device buffer fills up.
//! Restarts are kept rare, each one costs a little smoothness.
//!
//! `BUTTPLUG_HANDY_HSP=0` switches back to one HdspXpTSet per command,
//! `BUTTPLUG_HANDY_HSP_BUFFER_MS` sets the lead buffer (default 100 ms, adds that much latency).

use super::{THEHANDY_V3_PROTOCOL_UUID, flag_from, handy_rpc, position_write_with_response};
use crate::device::hardware::{Hardware, HardwareWriteCmd};
use buttplug_core::{errors::ButtplugDeviceError, util::async_manager};
use buttplug_server_device_config::Endpoint;
use futures::{
  StreamExt,
  channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
  future::{Either, select},
};
use handy_rpc::request::Params;
use prost::Message;
use std::{
  future::Future,
  sync::{
    Arc,
    Mutex,
    MutexGuard,
    atomic::{AtomicU32, Ordering},
  },
  time::{Duration, Instant},
};

pub const HSP_ENV: &str = "BUTTPLUG_HANDY_HSP";
pub const BUFFER_ENV: &str = "BUTTPLUG_HANDY_HSP_BUFFER_MS";
/// Lead time between a command and the start of its HSP points. 60 ms covers the BLE write (measured on the
/// device 07.12.2026: same residual jitter as 100 ms, ~60 ms less delay).
pub const DEFAULT_BUFFER_MS: u32 = 60;
pub const MIN_BUFFER_MS: u32 = 20;
pub const MAX_BUFFER_MS: u32 = 2000;
/// A new move that starts within this window of the last point is a continuation (append only).
const TOLERANCE_MS: u32 = 40;
/// Hold point after the last target, written by the watchdog.
const HOLD_MS: u32 = 1000;
/// The watchdog fires this long after the device passed `last point - buffer` without a follow-up.
const MARGIN_MS: u32 = 40;
/// Device buffer holds 5944 points (max_points on hw0), restart well before.
const REFILL_LIMIT: u32 = 4000;
/// Points older than this are dropped from the local copy (one point before the window stays).
const HISTORY_MS: u32 = 300;
const STREAM_ID: u32 = 1;
/// Keeps one HspAdd far below the ATT MTU (lost writes started at ~80 points per packet).
pub const MAX_POINTS_PER_PACKET: usize = 14;

pub fn enabled_from(value: Option<&str>) -> bool {
  flag_from(value, true)
}

pub fn buffer_ms_from(value: Option<&str>) -> u32 {
  match value.map(str::trim) {
    None | Some("") => DEFAULT_BUFFER_MS,
    Some(v) => match v.parse::<u32>() {
      Ok(ms) => ms.clamp(MIN_BUFFER_MS, MAX_BUFFER_MS),
      Err(_) => {
        warn!(
          "TheHandy v3: unknown buffer value {:?}, using default {}",
          v, DEFAULT_BUFFER_MS
        );
        DEFAULT_BUFFER_MS
      }
    },
  }
}

pub fn enabled() -> bool {
  static VALUE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
  *VALUE.get_or_init(|| {
    let v = enabled_from(std::env::var(HSP_ENV).ok().as_deref());
    info!(
      "TheHandy v3: position commands as HSP stream = {} ({})",
      v, HSP_ENV
    );
    v
  })
}

pub fn buffer_ms() -> u32 {
  static VALUE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
  *VALUE.get_or_init(|| {
    let v = buffer_ms_from(std::env::var(BUFFER_ENV).ok().as_deref());
    info!("TheHandy v3: HSP buffer = {} ms ({})", v, BUFFER_ENV);
    v
  })
}

/// Why the stream was (re)set up. Only for logging and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
  Start,
  Resume,
  Interrupt,
  Refill,
  Hold,
}

/// Stream state without any I/O: every method returns the requests to write, in order.
pub struct HspStream {
  buffer_ms: u32,
  start: Option<Instant>,
  /// Local copy of the recent points `(t stream ms, x 0-100)`, ascending t.
  points: Vec<(u32, u32)>,
  /// Points in the device buffer since the last flush (played points stay in there).
  in_device: u32,
  halted: bool,
  generation: u64,
  last_reason: Option<Reason>,
}

impl HspStream {
  pub fn new(buffer_ms: u32) -> Self {
    Self {
      buffer_ms,
      start: None,
      points: vec![],
      in_device: 0,
      halted: false,
      generation: 0,
      last_reason: None,
    }
  }

  pub fn last_reason(&self) -> Option<Reason> {
    self.last_reason
  }

  #[cfg(test)]
  pub fn is_running(&self) -> bool {
    self.start.is_some()
  }

  #[cfg(test)]
  pub fn is_halted(&self) -> bool {
    self.halted
  }

  #[cfg(test)]
  pub fn points(&self) -> &[(u32, u32)] {
    &self.points
  }

  fn now_ms(&self, now: Instant) -> u32 {
    let start = self.start.expect("only called while running");
    u32::try_from(now.saturating_duration_since(start).as_millis()).unwrap_or(u32::MAX)
  }

  fn last_t(&self) -> u32 {
    self.points.last().map_or(0, |p| p.0)
  }

  fn last_x(&self) -> u32 {
    self.points.last().map_or(50, |p| p.1)
  }

  /// Position on the local timeline at stream time `t` (linear between points).
  fn position_at(&self, t: u32) -> u32 {
    let p = &self.points;
    match p.first() {
      None => 50,
      Some(&(t0, x0)) if t <= t0 => x0,
      _ => {
        for w in p.windows(2) {
          let ((t1, x1), (t2, x2)) = (w[0], w[1]);
          if t <= t2 {
            let span = (t2 - t1).max(1) as f64;
            let x = x1 as f64 + (x2 as f64 - x1 as f64) * (t - t1) as f64 / span;
            return x.round().clamp(0.0, 100.0) as u32;
          }
        }
        self.last_x()
      }
    }
  }

  fn trim(&mut self, now_ms: u32) {
    let limit = now_ms.saturating_sub(HISTORY_MS);
    let keep_from = self
      .points
      .iter()
      .skip(1)
      .position(|p| p.0 >= limit)
      .unwrap_or(self.points.len().saturating_sub(2))
      .min(self.points.len().saturating_sub(2));
    self.points.drain(..keep_from);
  }

  fn add(&mut self, points: &[(u32, u32)], flush: bool) -> Vec<Params> {
    if flush {
      self.in_device = 0;
    }
    let mut out = vec![];
    for (i, chunk) in points.chunks(MAX_POINTS_PER_PACKET).enumerate() {
      self.in_device += chunk.len() as u32;
      out.push(Params::RequestHspAdd(handy_rpc::RequestHspAdd {
        points: chunk
          .iter()
          .map(|&(t, x)| handy_rpc::Point { t, x })
          .collect(),
        flush: flush && i == 0,
        tail_point_stream_index: self.in_device - 1,
        tail_point_threshold: 0,
      }));
    }
    out
  }

  fn play(start_time: u32) -> Params {
    Params::RequestHspPlay(handy_rpc::RequestHspPlay {
      start_time: i32::try_from(start_time).unwrap_or(i32::MAX),
      server_time: 0,
      playback_rate: 1.0,
      r#loop: false,
      pause_on_starving: false,
    })
  }

  /// flush + recent points (+ hold point) + play from the current stream time.
  fn restart(&mut self, now_ms: u32, hold: bool) -> Vec<Params> {
    self.trim(now_ms);
    let mut pts = self.points.clone();
    if hold {
      pts.push((self.last_t().saturating_add(HOLD_MS), self.last_x()));
    }
    let mut out = self.add(&pts, true);
    out.push(Self::play(now_ms));
    out
  }

  pub fn linear(&mut self, now: Instant, position: u32, duration: u32) -> Vec<Params> {
    let x = position.min(100);
    let duration = duration.max(1);
    self.generation = self.generation.wrapping_add(1);
    let Some(_) = self.start else {
      self.start = Some(now);
      self.halted = false;
      self.last_reason = Some(Reason::Start);
      self.points = vec![(self.buffer_ms.saturating_add(duration), x)];
      let mut out = vec![
        Params::RequestModeSet(handy_rpc::RequestModeSet {
          mode: handy_rpc::Mode::Hsp as i32,
        }),
        Params::RequestHspSetup(handy_rpc::RequestHspSetup {
          stream_id: STREAM_ID,
        }),
      ];
      let pts = self.points.clone();
      out.extend(self.add(&pts, true));
      out.push(Self::play(0));
      return out;
    };
    let now_ms = self.now_ms(now);
    let begin = now_ms.saturating_add(self.buffer_ms);
    let last_t = self.last_t();
    let reason = if self.halted || begin > last_t.saturating_add(TOLERANCE_MS) {
      // Device holds (or will hold) at the last target: stay there until the new move begins.
      let rest = (begin.max(last_t.saturating_add(1)), self.last_x());
      self.points.push(rest);
      Some(Reason::Resume)
    } else if begin.saturating_add(TOLERANCE_MS) < last_t {
      // New move before the running one finished: continue from where the line is at `begin`.
      let x_begin = self.position_at(begin);
      self.points.retain(|p| p.0 < begin);
      self.points.push((begin, x_begin));
      Some(Reason::Interrupt)
    } else if self.in_device >= REFILL_LIMIT {
      Some(Reason::Refill)
    } else {
      None
    };
    let target = (
      begin
        .saturating_add(duration)
        .max(self.last_t().saturating_add(1)),
      x,
    );
    self.points.push(target);
    self.halted = false;
    match reason {
      None => {
        let out = self.add(&[target], false);
        self.trim(now_ms);
        out
      }
      Some(r) => {
        self.last_reason = Some(r);
        self.restart(now_ms, false)
      }
    }
  }

  /// When the watchdog has to step in if no command arrives before, with the generation to pass back.
  pub fn deadline(&self) -> Option<(Instant, u64)> {
    let start = self.start?;
    if self.halted || self.points.is_empty() {
      return None;
    }
    let due = self
      .last_t()
      .saturating_sub(self.buffer_ms)
      .saturating_add(MARGIN_MS);
    Some((start + Duration::from_millis(due as u64), self.generation))
  }

  /// Watchdog: hold at the last target. Empty if a command came in since `generation` was read.
  pub fn hold(&mut self, now: Instant, generation: u64) -> Vec<Params> {
    if generation != self.generation
      || self.start.is_none()
      || self.halted
      || self.points.is_empty()
    {
      return vec![];
    }
    let now_ms = self.now_ms(now);
    self.halted = true;
    self.last_reason = Some(Reason::Hold);
    self.restart(now_ms, true)
  }

  /// StopCmd: halt the slider where it is; the next move sets the stream up again.
  pub fn stop(&mut self) -> Vec<Params> {
    self.forget();
    vec![Params::RequestHspStop(handy_rpc::RequestHspStop {})]
  }

  /// Another command switched the device mode: the next move sets the stream up again.
  pub fn forget(&mut self) {
    self.start = None;
    self.points.clear();
    self.in_device = 0;
    self.halted = false;
    self.generation = self.generation.wrapping_add(1);
  }
}

/// One BLE write.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
  pub data: Vec<u8>,
  pub with_response: bool,
}

pub fn encode(seq: &AtomicU32, params: Params) -> Job {
  // A stop must not get lost; stream packets are written like the HDSP position commands.
  let with_response = matches!(params, Params::RequestHspStop(_)) || position_write_with_response();
  let payload = handy_rpc::RpcMessage {
    r#type: handy_rpc::MessageType::Request as i32,
    message: Some(handy_rpc::rpc_message::Message::Request(
      handy_rpc::Request {
        id: seq.fetch_add(1, Ordering::Relaxed),
        params: Some(params),
      },
    )),
  };
  let mut data = vec![];
  payload.encode(&mut data).expect("Infallible encode.");
  Job {
    data,
    with_response,
  }
}

fn lock(state: &Mutex<HspStream>) -> MutexGuard<'_, HspStream> {
  state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Handler side. All writes go through one task, so the order of the stream packets is the order in
/// which the stream state produced them (also for the watchdog).
pub struct HspLink {
  state: Arc<Mutex<HspStream>>,
  seq: Arc<AtomicU32>,
  tx: UnboundedSender<Job>,
}

impl HspLink {
  pub fn spawn(hardware: Arc<Hardware>, seq: Arc<AtomicU32>, buffer_ms: u32) -> Self {
    Self::with_writer(seq, buffer_ms, move |job: Job| {
      hardware.write_value(&HardwareWriteCmd::new(
        &[THEHANDY_V3_PROTOCOL_UUID],
        Endpoint::Tx,
        job.data,
        job.with_response,
      ))
    })
  }

  pub fn with_writer<W, F>(seq: Arc<AtomicU32>, buffer_ms: u32, write: W) -> Self
  where
    W: Fn(Job) -> F + Send + Sync + 'static,
    F: Future<Output = Result<(), ButtplugDeviceError>> + Send + 'static,
  {
    let state = Arc::new(Mutex::new(HspStream::new(buffer_ms)));
    let (tx, rx) = unbounded();
    let task_state = state.clone();
    let task_seq = seq.clone();
    buttplug_core::spawn!("TheHandy v3 HSP stream", async move {
      run(task_state, task_seq, rx, write).await;
    });
    Self { state, seq, tx }
  }

  fn send(&self, params: Vec<Params>) {
    for p in params {
      // Fails only after the task ended (device gone); nothing left to write to then.
      let _ = self.tx.unbounded_send(encode(&self.seq, p));
    }
  }

  pub fn linear(&self, position: u32, duration: u32) {
    let mut s = lock(&self.state);
    let out = s.linear(Instant::now(), position, duration);
    if s.last_reason() != Some(Reason::Hold) && out.len() > 1 {
      debug!("TheHandy v3: HSP {:?}", s.last_reason());
    }
    // Still under the lock: channel order = state order.
    self.send(out);
  }

  pub fn stop(&self) {
    let mut s = lock(&self.state);
    let out = s.stop();
    self.send(out);
  }

  pub fn forget(&self) {
    // A pending watchdog deadline finds the stream stopped and writes nothing.
    lock(&self.state).forget();
  }
}

async fn write_logged<W, F>(write: &W, job: Job)
where
  W: Fn(Job) -> F,
  F: Future<Output = Result<(), ButtplugDeviceError>>,
{
  if let Err(e) = write(job).await {
    warn!("TheHandy v3: HSP write failed: {:?}", e);
  }
}

/// Writes the queued jobs in order and runs the hold watchdog. Ends when the handler is dropped.
pub async fn run<W, F>(
  state: Arc<Mutex<HspStream>>,
  seq: Arc<AtomicU32>,
  mut rx: UnboundedReceiver<Job>,
  write: W,
) where
  W: Fn(Job) -> F,
  F: Future<Output = Result<(), ButtplugDeviceError>>,
{
  loop {
    let deadline = lock(&state).deadline();
    let job = match deadline {
      None => rx.next().await,
      Some((at, generation)) => {
        let wait = at.saturating_duration_since(Instant::now());
        match select(rx.next(), Box::pin(async_manager::sleep(wait))).await {
          Either::Left((job, _)) => job,
          Either::Right(_) => {
            // Everything queued before the deadline goes out first.
            loop {
              match rx.try_recv() {
                Ok(job) => write_logged(&write, job).await,
                Err(e) if e.is_closed() => return,
                Err(_) => break,
              }
            }
            let jobs: Vec<Job> = {
              let mut s = lock(&state);
              s.hold(Instant::now(), generation)
                .into_iter()
                .map(|p| encode(&seq, p))
                .collect()
            };
            for job in jobs {
              write_logged(&write, job).await;
            }
            continue;
          }
        }
      }
    };
    match job {
      Some(job) => write_logged(&write, job).await,
      None => return,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const B: u32 = 100;

  fn ms(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
  }

  fn adds(out: &[Params]) -> Vec<&handy_rpc::RequestHspAdd> {
    out
      .iter()
      .filter_map(|p| match p {
        Params::RequestHspAdd(a) => Some(a),
        _ => None,
      })
      .collect()
  }

  fn add_points(out: &[Params]) -> Vec<(u32, u32)> {
    adds(out)
      .iter()
      .flat_map(|a| a.points.iter().map(|p| (p.t, p.x)))
      .collect()
  }

  fn play_start(out: &[Params]) -> Option<(i32, bool)> {
    out.iter().find_map(|p| match p {
      Params::RequestHspPlay(p) => Some((p.start_time, p.pause_on_starving)),
      _ => None,
    })
  }

  #[test]
  fn env_parsing() {
    assert!(enabled_from(None));
    assert!(enabled_from(Some("1")));
    assert!(enabled_from(Some("garbage")));
    for off in ["0", "false", " OFF ", "no"] {
      assert!(!enabled_from(Some(off)), "{off}");
    }
    assert_eq!(buffer_ms_from(None), DEFAULT_BUFFER_MS);
    assert_eq!(buffer_ms_from(Some("")), DEFAULT_BUFFER_MS);
    assert_eq!(buffer_ms_from(Some(" 60 ")), 60);
    assert_eq!(buffer_ms_from(Some("5")), MIN_BUFFER_MS);
    assert_eq!(buffer_ms_from(Some("99999")), MAX_BUFFER_MS);
    assert_eq!(buffer_ms_from(Some("-3")), DEFAULT_BUFFER_MS);
    assert_eq!(buffer_ms_from(Some("abc")), DEFAULT_BUFFER_MS);
  }

  #[test]
  fn first_command_sets_the_stream_up() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    let out = s.linear(t0, 70, 300);
    assert!(matches!(&out[0], Params::RequestModeSet(m) if m.mode == handy_rpc::Mode::Hsp as i32));
    assert!(matches!(&out[1], Params::RequestHspSetup(m) if m.stream_id == STREAM_ID));
    let a = adds(&out);
    assert_eq!(a.len(), 1);
    assert!(a[0].flush);
    assert_eq!(a[0].tail_point_stream_index, 0);
    assert_eq!(add_points(&out), vec![(B + 300, 70)]);
    assert_eq!(play_start(&out), Some((0, false)));
    assert_eq!(out.len(), 4);
    assert_eq!(s.last_reason(), Some(Reason::Start));
  }

  #[test]
  fn continuous_commands_are_only_appended() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 50, 100);
    for i in 1..50u32 {
      let out = s.linear(ms(t0, 100 * i as u64), 50 + i % 7, 100);
      assert_eq!(out.len(), 1, "command {i}");
      let a = adds(&out);
      assert!(!a[0].flush);
      assert_eq!(a[0].tail_point_stream_index, i);
      assert_eq!(add_points(&out), vec![(B + 100 * i + 100, 50 + i % 7)]);
    }
    // Local copy stays small.
    // 300 ms history plus one point before it, buffer + duration ahead.
    assert!(s.points().len() <= 8, "{:?}", s.points());
  }

  #[test]
  fn small_jitter_in_arrival_still_appends() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 50, 100);
    // 30 ms late and 30 ms early: inside the tolerance.
    assert_eq!(s.linear(ms(t0, 130), 60, 100).len(), 1);
    assert_eq!(s.linear(ms(t0, 200), 40, 100).len(), 1);
    // Target never earlier than the last point.
    let t = s.points().windows(2).all(|w| w[0].0 < w[1].0);
    assert!(t, "{:?}", s.points());
  }

  #[test]
  fn gap_after_last_target_rests_then_restarts() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 20, 100); // point (200, 20)
    let out = s.linear(ms(t0, 1000), 80, 300);
    assert_eq!(s.last_reason(), Some(Reason::Resume));
    let pts = add_points(&out);
    assert!(adds(&out)[0].flush);
    // Rest at 20 until the new move begins, then 80 after the duration.
    assert_eq!(
      &pts[pts.len() - 2..],
      &[(1000 + B, 20), (1000 + B + 300, 80)]
    );
    assert_eq!(play_start(&out), Some((1000, false)));
  }

  #[test]
  fn interrupting_command_continues_from_the_line() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 20, 100); // (200, 20)
    s.linear(ms(t0, 100), 80, 2000); // (2200, 80)
    let out = s.linear(ms(t0, 900), 30, 500); // begin 1000: line at 20 + 60 * 800/2000 = 44
    assert_eq!(s.last_reason(), Some(Reason::Interrupt));
    let pts = add_points(&out);
    assert_eq!(&pts[pts.len() - 2..], &[(1000, 44), (1500, 30)]);
    assert!(
      pts.iter().all(|p| p.0 != 2200),
      "old target must be gone: {pts:?}"
    );
    assert_eq!(play_start(&out), Some((900, false)));
  }

  #[test]
  fn full_device_buffer_restarts_with_a_short_window() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 50, 100);
    let mut restarted_at = None;
    for i in 1..=(REFILL_LIMIT + 5) {
      let out = s.linear(ms(t0, 100 * i as u64), 50, 100);
      if out.len() > 1 {
        restarted_at = Some(i);
        assert_eq!(s.last_reason(), Some(Reason::Refill));
        assert!(add_points(&out).len() <= 8, "{:?}", add_points(&out));
        break;
      }
    }
    assert_eq!(restarted_at, Some(REFILL_LIMIT));
    // Counting starts over.
    assert_eq!(
      s.linear(ms(t0, 100 * (REFILL_LIMIT as u64 + 1)), 50, 100)
        .len(),
      1
    );
  }

  #[test]
  fn watchdog_holds_at_the_last_target() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 50, 100);
    s.linear(ms(t0, 100), 90, 300); // (500, 90)
    let (at, generation) = s.deadline().expect("deadline while running");
    assert_eq!(at, ms(t0, (500 - B + MARGIN_MS) as u64));
    let out = s.hold(at, generation);
    assert!(s.is_halted());
    assert_eq!(s.last_reason(), Some(Reason::Hold));
    let pts = add_points(&out);
    assert_eq!(pts.last(), Some(&(500 + HOLD_MS, 90)));
    assert!(adds(&out)[0].flush);
    assert_eq!(
      play_start(&out),
      Some(((500 - B + MARGIN_MS) as i32, false))
    );
    // Only once.
    assert!(s.deadline().is_none());
    assert!(s.hold(ms(t0, 2000), generation).is_empty());
    // The next command rests at 90 first and restarts.
    let out = s.linear(ms(t0, 700), 10, 200);
    assert_eq!(s.last_reason(), Some(Reason::Resume));
    let pts = add_points(&out);
    assert_eq!(&pts[pts.len() - 2..], &[(800, 90), (1000, 10)]);
    assert!(s.deadline().is_some());
  }

  #[test]
  fn watchdog_skips_when_a_command_came_in() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 50, 100);
    let (at, generation) = s.deadline().unwrap();
    s.linear(ms(t0, 100), 60, 100);
    assert!(s.hold(at, generation).is_empty());
    assert!(!s.is_halted());
  }

  #[test]
  fn stop_and_forget_set_the_stream_up_again() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    s.linear(t0, 50, 100);
    let (at, generation) = s.deadline().unwrap();
    let out = s.stop();
    assert!(matches!(out.as_slice(), [Params::RequestHspStop(_)]));
    assert!(!s.is_running());
    assert!(s.deadline().is_none());
    assert!(s.hold(at, generation).is_empty());
    let out = s.linear(ms(t0, 5000), 30, 100);
    assert_eq!(s.last_reason(), Some(Reason::Start));
    assert!(matches!(&out[0], Params::RequestModeSet(_)));
    assert_eq!(add_points(&out), vec![(B + 100, 30)]);
    s.forget();
    let out = s.linear(ms(t0, 6000), 30, 100);
    assert!(matches!(&out[0], Params::RequestModeSet(_)));
    // Stop without a running stream is still a stop.
    let mut fresh = HspStream::new(B);
    assert!(matches!(
      fresh.stop().as_slice(),
      [Params::RequestHspStop(_)]
    ));
  }

  #[test]
  fn values_are_clamped() {
    let t0 = Instant::now();
    let mut s = HspStream::new(B);
    let out = s.linear(t0, 150, 0);
    assert_eq!(add_points(&out), vec![(B + 1, 100)]);
    // Clock far ahead (hours) and a huge duration do not overflow.
    let out = s.linear(ms(t0, 10 * 3600 * 1000), 0, u32::MAX);
    assert!(add_points(&out).iter().all(|p| p.1 <= 100));
    assert_eq!(s.points().last().unwrap().0, u32::MAX);
    let out = s.linear(ms(t0, 10 * 3600 * 1000 + 100), 50, 100);
    assert!(!out.is_empty());
    assert!(s.points().windows(2).all(|w| w[0].0 <= w[1].0));
  }

  #[test]
  fn packets_stay_small() {
    let seq = AtomicU32::new(u32::MAX);
    let pts: Vec<(u32, u32)> = (0..40).map(|i| (u32::MAX - 40 + i, 100)).collect();
    let mut s = HspStream::new(B);
    let out = s.add(&pts, true);
    assert_eq!(out.len(), 3);
    let flags: Vec<bool> = adds(&out).iter().map(|a| a.flush).collect();
    assert_eq!(flags, vec![true, false, false]);
    let tails: Vec<u32> = adds(&out)
      .iter()
      .map(|a| a.tail_point_stream_index)
      .collect();
    assert_eq!(tails, vec![13, 27, 39]);
    for p in out {
      let job = encode(&seq, p);
      assert!(job.data.len() <= 200, "{} bytes", job.data.len());
    }
  }

  #[test]
  fn stop_is_written_with_response() {
    let seq = AtomicU32::new(0);
    assert!(encode(&seq, Params::RequestHspStop(handy_rpc::RequestHspStop {})).with_response);
    let job = encode(&seq, HspStream::play(5));
    assert_eq!(job.with_response, position_write_with_response());
    let message = handy_rpc::RpcMessage::decode(job.data.as_slice()).unwrap();
    let Some(handy_rpc::rpc_message::Message::Request(r)) = message.message else {
      panic!("request expected");
    };
    assert_eq!(r.id, 1);
  }

  #[test]
  fn trim_keeps_one_point_before_the_window() {
    let mut s = HspStream::new(B);
    s.points = vec![(0, 1), (100, 2), (200, 3), (600, 4), (700, 5)];
    s.trim(800); // window starts at 500
    assert_eq!(s.points(), &[(200, 3), (600, 4), (700, 5)]);
    s.trim(100_000);
    assert_eq!(s.points().len(), 2);
    let mut one = HspStream::new(B);
    one.points = vec![(5, 5)];
    one.trim(100_000);
    assert_eq!(one.points(), &[(5, 5)]);
  }

  fn decode(job: &Job) -> Params {
    let m = handy_rpc::RpcMessage::decode(job.data.as_slice()).unwrap();
    let Some(handy_rpc::rpc_message::Message::Request(r)) = m.message else {
      panic!("request expected");
    };
    r.params.unwrap()
  }

  #[tokio::test]
  async fn task_writes_in_order_and_holds_after_the_last_command() {
    let written = Arc::new(Mutex::new(Vec::<Job>::new()));
    let w = written.clone();
    let link = HspLink::with_writer(Arc::new(AtomicU32::new(0)), 30, move |job| {
      w.lock().unwrap().push(job);
      async { Ok(()) }
    });
    link.linear(50, 40);
    link.linear(60, 40);
    async_manager::sleep(Duration::from_millis(250)).await;
    let jobs = written.lock().unwrap().clone();
    let kinds: Vec<&'static str> = jobs
      .iter()
      .map(|j| match decode(j) {
        Params::RequestModeSet(_) => "mode",
        Params::RequestHspSetup(_) => "setup",
        Params::RequestHspAdd(a) if a.flush => "flush",
        Params::RequestHspAdd(_) => "add",
        Params::RequestHspPlay(_) => "play",
        Params::RequestHspStop(_) => "stop",
        _ => "other",
      })
      .collect();
    assert_eq!(
      kinds,
      vec!["mode", "setup", "flush", "play", "add", "flush", "play"],
      "watchdog hold after the appended point"
    );
    // Ids increase in write order.
    let ids: Vec<u32> = jobs
      .iter()
      .map(|j| {
        let m = handy_rpc::RpcMessage::decode(j.data.as_slice()).unwrap();
        let Some(handy_rpc::rpc_message::Message::Request(r)) = m.message else {
          unreachable!()
        };
        r.id
      })
      .collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
    // Stop after the hold, written last and with response.
    link.stop();
    async_manager::sleep(Duration::from_millis(20)).await;
    let last = written.lock().unwrap().last().cloned().unwrap();
    assert!(matches!(decode(&last), Params::RequestHspStop(_)));
    assert!(last.with_response);
    let count = written.lock().unwrap().len();
    async_manager::sleep(Duration::from_millis(100)).await;
    assert_eq!(written.lock().unwrap().len(), count, "nothing after stop");
  }

  #[tokio::test]
  async fn no_hold_while_commands_keep_coming() {
    let written = Arc::new(Mutex::new(Vec::<Job>::new()));
    let w = written.clone();
    // Buffer 60, a command every 30 ms for 30 ms: the watchdog would fire 40 ms after the next one is due.
    let link = HspLink::with_writer(Arc::new(AtomicU32::new(0)), 60, move |job| {
      w.lock().unwrap().push(job);
      async { Ok(()) }
    });
    for i in 0..10 {
      link.linear(40 + i, 30);
      async_manager::sleep(Duration::from_millis(30)).await;
    }
    let flushes_while_running = written
      .lock()
      .unwrap()
      .iter()
      .filter(|j| matches!(decode(j), Params::RequestHspAdd(a) if a.flush))
      .count();
    // The start flush, at most one restart from scheduler jitter.
    assert!(flushes_while_running <= 2, "{flushes_while_running}");
  }

  #[tokio::test]
  async fn task_ends_when_the_handler_is_dropped() {
    let alive = Arc::new(());
    let marker = alive.clone();
    let link = HspLink::with_writer(Arc::new(AtomicU32::new(0)), 30, move |_job| {
      let _keep = &marker;
      async { Ok(()) }
    });
    link.linear(50, 40);
    async_manager::sleep(Duration::from_millis(20)).await;
    drop(link);
    async_manager::sleep(Duration::from_millis(200)).await;
    assert_eq!(Arc::strong_count(&alive), 1, "writer closure still alive");
  }

  #[tokio::test]
  async fn failed_writes_do_not_stop_the_stream() {
    let written = Arc::new(Mutex::new(0u32));
    let w = written.clone();
    let link = HspLink::with_writer(Arc::new(AtomicU32::new(0)), 30, move |_job| {
      *w.lock().unwrap() += 1;
      async { Err(ButtplugDeviceError::DeviceNotAvailable(0)) }
    });
    link.linear(50, 40);
    link.linear(60, 40);
    async_manager::sleep(Duration::from_millis(200)).await;
    assert!(*written.lock().unwrap() >= 7);
  }
}
