// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

#[allow(dead_code)]
pub fn calculate_distance(duration: u32, mut speed: f64) -> f64 {
  if speed <= 0f64 {
    return 0f64;
  }

  if speed > 1f64 {
    speed = 1f64;
  }

  let mil = (speed / 250f64).powf(-0.95);
  let diff = mil - (duration as f64);
  if diff.abs() < 0.001 {
    0f64
  } else {
    ((90f64 - (diff / mil * 90f64)) / 100f64).clamp(0f64, 1f64)
  }
}

pub fn calculate_speed(mut distance: f64, duration: u32) -> f64 {
  if distance <= 0f64 {
    return 0f64;
  }

  if duration == 0 {
    return 1f64;
  }

  if distance > 1f64 {
    distance = 1f64;
  }

  let scalar = ((duration as f64 * 90f64) / (distance * 100f64)).powf(-1.05);

  (250f64 * scalar).clamp(0f64, 1f64)
}

pub fn calculate_duration(mut distance: f64, mut speed: f64) -> u32 {
  if distance <= 0f64 || speed <= 0f64 {
    return 0;
  }

  if distance > 1f64 {
    distance = 1f64;
  }

  if speed > 1f64 {
    speed = 1f64;
  }

  let mil = (speed / 250f64).powf(-0.95);
  (mil / (90f64 / (distance * 100f64))) as u32
}

#[cfg(test)]
mod tests {
  use super::calculate_speed;

  #[test]
  fn zero_and_negative_distance_return_zero_speed() {
    assert_eq!(calculate_speed(0.0, 500), 0.0);
    assert_eq!(calculate_speed(0.0, 0), 0.0);
    assert_eq!(calculate_speed(-0.5, 500), 0.0);
  }

  #[test]
  fn zero_duration_with_positive_distance_returns_max_speed() {
    assert_eq!(calculate_speed(1.0, 0), 1.0);
    assert_eq!(calculate_speed(0.5, 0), 1.0);
    assert_eq!(calculate_speed(0.01, 0), 1.0);
  }

  #[test]
  fn normal_speed_strokes_stay_within_unit_range() {
    let slow = calculate_speed(1.0, 500);
    let fast = calculate_speed(1.0, 250);
    assert!(slow > 0.0 && slow < 1.0, "500ms speed was {slow}");
    assert!(fast > slow && fast < 1.0, "250ms speed was {fast}");
  }

  #[test]
  fn overspeed_strokes_are_clamped_to_one() {
    for duration in [210, 209, 200, 195, 150, 110] {
      let speed = calculate_speed(1.0, duration);
      assert!(
        (0.0..=1.0).contains(&speed),
        "duration {duration}ms produced out-of-range speed {speed}"
      );
      assert_eq!(speed, 1.0);
    }
  }
}
