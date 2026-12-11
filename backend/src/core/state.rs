use std::sync::Arc;

use crate::core::cache::Cache;
use crate::core::config::Settings;
use crate::core::health::{HealthProbe, StaticHealth};
use crate::core::jobs::JobQueue;
use crate::core::ratelimit::{NoopRateLimiter, RateLimiter};
use crate::modules::apps::sample::repository::NoteRepository;
use crate::modules::base::users::repository::UserRepository;

/// Shared application state. Every dependency is a trait object so tests can
/// inject in-memory fakes.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Settings>,
    pub users: Arc<dyn UserRepository>,
    pub notes: Arc<dyn NoteRepository>,
    pub cache: Arc<dyn Cache>,
    pub jobs: Arc<dyn JobQueue>,
    /// Counters for limits (login). Without Redis they count nothing, so nothing is limited.
    pub limiter: Arc<dyn RateLimiter>,
    /// What `/utils/ready` asks.
    pub health: Arc<dyn HealthProbe>,
}

impl AppState {
    pub fn new(
        config: Arc<Settings>,
        users: Arc<dyn UserRepository>,
        notes: Arc<dyn NoteRepository>,
        cache: Arc<dyn Cache>,
        jobs: Arc<dyn JobQueue>,
    ) -> Self {
        AppState {
            config,
            users,
            notes,
            cache,
            jobs,
            limiter: Arc::new(NoopRateLimiter),
            health: Arc::new(StaticHealth::all_up()),
        }
    }

    pub fn with_limiter(mut self, limiter: Arc<dyn RateLimiter>) -> Self {
        self.limiter = limiter;
        self
    }

    pub fn with_health(mut self, health: Arc<dyn HealthProbe>) -> Self {
        self.health = health;
        self
    }
}
