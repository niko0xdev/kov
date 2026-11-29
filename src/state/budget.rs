use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BudgetState {
    pub execution_started_at: Option<DateTime<Utc>>,
    pub last_observed_at: Option<DateTime<Utc>>,
    pub clock_anomaly_detected: bool,
    pub iterations_used: u64,
    pub max_iterations: u64,
    pub max_wall_time_minutes: u64,
    pub infra_retries_used: u64,
    pub max_infrastructure_retries: u64,
    pub stagnation_count: u64,
    pub stagnation_threshold: u64,
    pub last_failed_obligations: Vec<String>,
    pub last_failure_signature: Option<String>,
    pub history_failure_sets: Vec<Vec<String>>,
}

impl Default for BudgetState {
    fn default() -> Self {
        Self {
            execution_started_at: None,
            last_observed_at: None,
            clock_anomaly_detected: false,
            iterations_used: 0,
            max_iterations: 8,
            max_wall_time_minutes: 90,
            infra_retries_used: 0,
            max_infrastructure_retries: 2,
            stagnation_count: 0,
            stagnation_threshold: 3,
            last_failed_obligations: Vec::new(),
            last_failure_signature: None,
            history_failure_sets: Vec::new(),
        }
    }
}

impl BudgetState {
    pub fn observe_time(&mut self, now: DateTime<Utc>) {
        if let Some(prev) = self.last_observed_at
            && now < prev
        {
            self.clock_anomaly_detected = true;
        }
        self.last_observed_at = Some(now);
    }

    pub fn wall_time_exceeded(&self, now: DateTime<Utc>) -> bool {
        if self.clock_anomaly_detected {
            return true;
        }
        let Some(started) = self.execution_started_at else {
            return false;
        };
        if now < started {
            return true;
        }
        let elapsed_secs = (now - started).num_seconds();
        elapsed_secs >= (self.max_wall_time_minutes as i64) * 60
    }

    pub fn iterations_exhausted(&self) -> bool {
        self.iterations_used >= self.max_iterations
    }

    pub fn stagnation_reached(&self) -> bool {
        self.stagnation_count >= self.stagnation_threshold
    }

    pub fn can_reserve_iteration(&self, now: DateTime<Utc>) -> bool {
        !self.clock_anomaly_detected
            && !self.wall_time_exceeded(now)
            && !self.iterations_exhausted()
            && !self.stagnation_reached()
    }
}
