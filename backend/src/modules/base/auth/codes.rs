//! Business codes of sign-in: a client branches on these (`docs/api-contract.md`).
//! A code is part of the contract: add a new one rather than renaming one.

pub const BAD_CREDENTIALS: &str = "AUTH_BAD_CREDENTIALS";
pub const INACTIVE_USER: &str = "AUTH_INACTIVE_USER";
