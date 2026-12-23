//! M0 demo state. No capture, UI dependencies or file access.
pub mod demo;
use std::time::Duration;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub seconds: u16,
    pub video_kbps: u32,
    pub audio_kbps: [u32; 3],
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            seconds: 60,
            video_kbps: 40_000,
            audio_kbps: [192, 128, 192],
        }
    }
}

impl Profile {
    /// Decimal bytes of compressed payload. Excludes GOP headroom and allocator overhead.
    pub fn payload_bytes(self) -> u64 {
        let audio: u64 = self.audio_kbps.into_iter().map(u64::from).sum();
        (u64::from(self.video_kbps) + audio) * 125 * u64::from(self.seconds)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct SaveRequest {
    pub id: u64,
    pub start: Duration,
    pub end: Duration,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Replay {
    armed_at: Option<Duration>,
    next_id: u64,
}

impl Replay {
    pub fn arm(&mut self, now: Duration) {
        self.armed_at.get_or_insert(now);
    }

    pub fn disarm(&mut self) {
        self.armed_at = None;
    }

    pub fn available(&self, now: Duration, profile: Profile) -> Duration {
        let limit = Duration::from_secs(profile.seconds.into());
        self.armed_at
            .map_or(Duration::ZERO, |start| now.saturating_sub(start).min(limit))
    }

    /// Snapshot a request without emptying history or claiming a file was written.
    pub fn save(&mut self, now: Duration, profile: Profile) -> Option<SaveRequest> {
        let length = self.available(now, profile);
        if length.is_zero() {
            return None;
        }
        self.next_id = self.next_id.checked_add(1)?;
        Some(SaveRequest {
            id: self.next_id,
            start: now - length,
            end: now,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn reference_payload() {
        assert_eq!(Profile::default().payload_bytes(), 303_840_000);
    }

    #[test]
    fn early_double_save_preserves_history() {
        let mut replay = Replay::default();
        let p = Profile::default();
        replay.arm(s(10));
        let a = replay.save(s(11), p).unwrap();
        let b = replay.save(s(12), p).unwrap();
        assert_eq!((a.start, b.start, b.end), (s(10), s(10), s(12)));
        assert_ne!(a.id, b.id);
        assert_eq!(replay.save(s(100), p).unwrap().start, s(40));
    }

    #[test]
    fn disarm_and_clock_regression() {
        let mut replay = Replay::default();
        let p = Profile::default();
        replay.arm(s(10));
        assert_eq!(replay.save(s(9), p), None);
        replay.disarm();
        assert_eq!(replay.save(s(15), p), None);
    }
}
