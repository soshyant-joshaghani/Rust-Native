use std::net::SocketAddr;
use std::sync::Arc;

use rust_native::build_router;
use rust_native::core::cache::{Cache, RedisCache, RedisPool};
use rust_native::core::config::Settings;
use rust_native::core::db;
use rust_native::core::health::LiveHealth;
use rust_native::core::jobs::{JobQueue, RedisJobQueue};
use rust_native::core::ratelimit::RedisRateLimiter;
use rust_native::core::state::AppState;
use rust_native::core::{init_tracing, shutdown_signal};
use rust_native::modules::apps::sample::repository::{NoteRepository, PgNoteRepository};
use rust_native::modules::base::users::repository::{PgUserRepository, UserRepository};
use rust_native::modules::base::users::service::UserService;
use rust_native::openapi_document;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    // `api --openapi <file>`: write the specification and stop. No database, Redis or port is
    // touched, and the routes are the production ones (no `/private`).
    let args: Vec<String> = std::env::args().collect();
    if let Some(at) = args.iter().position(|arg| arg == "--openapi") {
        let Some(path) = args.get(at + 1) else {
            anyhow::bail!("usage: api --openapi <file>");
        };
        let mut settings = Settings::from_env()?;
        settings.environment = "production".to_string();
        let text = serde_json::to_string_pretty(&openapi_document(&settings))?;
        std::fs::write(path, text)?;
        println!("wrote {path}");
        return Ok(());
    }

    let settings = Settings::from_env()?;
    settings.validate()?;

    let pool = db::connect_pool(&settings).await?;
    match db::find_migrations_dir(settings.migrations_dir.as_deref()) {
        Some(dir) => db::run_migrations(&pool, &dir, &settings).await?,
        None => anyhow::bail!("migrations directory not found (set MIGRATIONS_DIR)"),
    }

    let redis = Arc::new(RedisPool::new(&settings.redis_url())?);
    let cache: Arc<dyn Cache> = Arc::new(RedisCache::new(redis.clone()));
    let jobs: Arc<dyn JobQueue> = Arc::new(RedisJobQueue::new(redis.clone()));
    let users: Arc<dyn UserRepository> = Arc::new(PgUserRepository::new(pool.clone()));
    let notes: Arc<dyn NoteRepository> = Arc::new(PgNoteRepository::new(pool.clone()));

    let state = AppState::new(Arc::new(settings.clone()), users, notes, cache, jobs)
        .with_limiter(Arc::new(RedisRateLimiter::new(redis.clone())))
        .with_health(Arc::new(LiveHealth::new(pool, redis)));

    UserService::new(&state)
        .ensure_first_superuser(
            &settings.first_superuser,
            &settings.first_superuser_password,
        )
        .await?;

    let app = build_router(state);

    let addr = format!("{}:{}", settings.app_host, settings.app_port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(
        "{} listening on {} (environment: {})",
        settings.project_name,
        addr,
        settings.environment
    );
    // The peer address is what `TRUSTED_PROXY_HOPS=0` (and a header with too few entries) falls back to.
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    tracing::info!("server stopped");
    Ok(())
}
