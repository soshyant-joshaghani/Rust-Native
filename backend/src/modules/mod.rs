pub mod apps;
pub mod base;
pub mod system;

/// Every business code any module can answer with. Add a module's `codes` constants here: the
/// list is published as `x-response-codes` in the specification, and a test fails when a route
/// declares a code that is not in it.
pub fn business_codes() -> Vec<&'static str> {
    use base::auth::codes as auth;
    use base::users::codes as users;

    vec![
        auth::BAD_CREDENTIALS,
        auth::INACTIVE_USER,
        auth::TOO_MANY_ATTEMPTS,
        users::EMAIL_TAKEN,
        system::codes::NOT_READY,
    ]
}
