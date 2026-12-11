//! Business codes of the system routes (`docs/frontend/api-contract.md`).

/// `503` from `/utils/ready`: Postgres, Redis or the worker is not answering; `meta.details.checks` says which.
pub const NOT_READY: &str = "SYSTEM_NOT_READY";
