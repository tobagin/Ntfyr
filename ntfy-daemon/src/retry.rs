use std::time::Duration;

use tokio::time::sleep;

pub struct WaitExponentialRandom {
    min: Duration,
    max: Duration,
    i: u64,
    multiplier: u64,
}
pub struct WaitExponentialRandomBuilder {
    inner: WaitExponentialRandom,
}

impl WaitExponentialRandomBuilder {
    pub fn build(self) -> WaitExponentialRandom {
        self.inner
    }
    pub fn min(mut self, duration: Duration) -> Self {
        self.inner.min = duration;
        self
    }
    pub fn max(mut self, duration: Duration) -> Self {
        self.inner.max = duration;
        self
    }
    pub fn multiplier(mut self, mul: u64) -> Self {
        self.inner.multiplier = mul;
        self
    }
}

impl WaitExponentialRandom {
    pub fn builder() -> WaitExponentialRandomBuilder {
        WaitExponentialRandomBuilder {
            inner: WaitExponentialRandom {
                min: Duration::ZERO,
                max: Duration::MAX,
                i: 0,
                multiplier: 1,
            },
        }
    }
    pub fn next_delay(&self) -> Duration {
        let min_secs = self.min.as_secs();
        let max_secs = self.max.as_secs().max(min_secs);
        let shift = u32::try_from(self.i).unwrap_or(63).min(63);
        let upper = 1u64
            .checked_shl(shift)
            .unwrap_or(u64::MAX)
            .saturating_mul(self.multiplier)
            .clamp(min_secs, max_secs);
        let secs = rand::random_range(min_secs..=upper);
        Duration::from_secs(secs)
    }
    pub async fn wait(&mut self) {
        sleep(self.next_delay()).await;
        self.i += 1;
    }

    pub fn count(&self) -> u64 {
        self.i
    }
}
