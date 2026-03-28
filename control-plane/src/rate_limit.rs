use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

/// Sliding-window rate limiter keyed by client IP address.
///
/// Tracks request timestamps per IP and rejects requests that would exceed
/// `max_requests` within the configured `window`.
#[derive(Clone)]
pub struct RateLimiter {
    inner: Arc<Mutex<RateLimiterInner>>,
    pub max_requests: u32,
    pub window: Duration,
}

struct RateLimiterInner {
    requests: HashMap<IpAddr, Vec<Instant>>,
}

impl RateLimiter {
    /// Create a new rate limiter.
    ///
    /// - `max_requests`: maximum number of requests allowed per window
    /// - `window`: sliding time window
    pub fn new(max_requests: u32, window: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RateLimiterInner {
                requests: HashMap::new(),
            })),
            max_requests,
            window,
        }
    }

    /// Create a rate limiter from environment variables, with sensible defaults.
    ///
    /// - `TASK_RATE_LIMIT`: max requests per window (default: 20)
    /// - `TASK_RATE_WINDOW_SECS`: window duration in seconds (default: 60)
    pub fn from_env() -> Self {
        let max_requests = std::env::var("TASK_RATE_LIMIT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20);
        let window_secs = std::env::var("TASK_RATE_WINDOW_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(60);
        Self::new(max_requests, Duration::from_secs(window_secs))
    }

    /// Check whether a request from `ip` is allowed.
    ///
    /// Returns `Ok(())` if the request is within limits, or `Err(remaining_secs)`
    /// with the number of seconds until the oldest request in the window expires.
    pub async fn check(&self, ip: IpAddr) -> Result<(), u64> {
        let mut inner = self.inner.lock().await;
        let now = Instant::now();
        let window = self.window;

        let timestamps = inner.requests.entry(ip).or_default();

        // Evict expired entries
        timestamps.retain(|t| now.duration_since(*t) < window);

        if timestamps.len() >= self.max_requests as usize {
            // Calculate retry-after from the oldest request in the window
            let oldest = timestamps[0];
            let retry_after = window
                .checked_sub(now.duration_since(oldest))
                .unwrap_or(Duration::from_secs(1));
            Err(retry_after.as_secs().max(1))
        } else {
            timestamps.push(now);
            Ok(())
        }
    }

    /// Remove all tracked state (useful for testing).
    #[cfg(test)]
    pub async fn reset(&self) {
        self.inner.lock().await.requests.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn allows_requests_within_limit() {
        let limiter = RateLimiter::new(3, Duration::from_secs(60));
        let ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1));

        assert!(limiter.check(ip).await.is_ok());
        assert!(limiter.check(ip).await.is_ok());
        assert!(limiter.check(ip).await.is_ok());
    }

    #[tokio::test]
    async fn rejects_requests_over_limit() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1));

        assert!(limiter.check(ip).await.is_ok());
        assert!(limiter.check(ip).await.is_ok());
        assert!(limiter.check(ip).await.is_err());
    }

    #[tokio::test]
    async fn separate_ips_have_separate_limits() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let ip1 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
        let ip2 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

        assert!(limiter.check(ip1).await.is_ok());
        assert!(limiter.check(ip1).await.is_err());
        // Different IP should still be allowed
        assert!(limiter.check(ip2).await.is_ok());
    }

    #[tokio::test]
    async fn window_expiry_allows_new_requests() {
        let limiter = RateLimiter::new(1, Duration::from_millis(50));
        let ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1));

        assert!(limiter.check(ip).await.is_ok());
        assert!(limiter.check(ip).await.is_err());

        // Wait for window to expire
        tokio::time::sleep(Duration::from_millis(60)).await;

        assert!(limiter.check(ip).await.is_ok());
    }
}
