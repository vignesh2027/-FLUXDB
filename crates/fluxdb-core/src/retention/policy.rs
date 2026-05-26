//! Retention policy definitions.

use std::collections::HashMap;

/// Duration in nanoseconds.
pub type DurationNs = i64;

/// A single retention tier: keep raw data for `raw_duration`, then downsample
/// to `resolution` buckets and keep the downsampled data for `total_duration`.
#[derive(Debug, Clone)]
pub struct RetentionTier {
    /// How long to keep raw data (nanoseconds). 0 = keep forever.
    pub raw_duration: DurationNs,
    /// Downsample bucket width (nanoseconds). 0 = no downsampling.
    pub resolution: DurationNs,
    /// Total retention window (nanoseconds). 0 = keep forever.
    pub total_duration: DurationNs,
}

/// Retention policy for a measurement (series name pattern).
#[derive(Debug, Clone)]
pub struct RetentionPolicy {
    pub name: String,
    /// Measurements this policy applies to (exact match or "*" wildcard).
    pub measurements: Vec<String>,
    /// Ordered tiers: raw → downsampled. Applied from shortest to longest.
    pub tiers: Vec<RetentionTier>,
}

impl RetentionPolicy {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), measurements: Vec::new(), tiers: Vec::new() }
    }

    pub fn for_measurement(mut self, m: impl Into<String>) -> Self {
        self.measurements.push(m.into()); self
    }

    pub fn with_tier(mut self, tier: RetentionTier) -> Self {
        self.tiers.push(tier); self
    }

    pub fn matches(&self, measurement: &str) -> bool {
        self.measurements.iter().any(|m| m == "*" || m == measurement)
    }
}

/// Registry of all retention policies, keyed by policy name.
#[derive(Debug, Default, Clone)]
pub struct PolicyRegistry {
    policies: HashMap<String, RetentionPolicy>,
}

impl PolicyRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(&mut self, policy: RetentionPolicy) {
        self.policies.insert(policy.name.clone(), policy);
    }

    pub fn policies_for(&self, measurement: &str) -> Vec<&RetentionPolicy> {
        self.policies.values().filter(|p| p.matches(measurement)).collect()
    }

    pub fn all(&self) -> impl Iterator<Item = &RetentionPolicy> {
        self.policies.values()
    }
}
