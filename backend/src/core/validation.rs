//! Input checks every module shares, so a name or an e-mail is judged the same way wherever it
//! arrives (the admin API, the private routes, a future sign-up). A failed check is a `422` that
//! names the field.

use crate::core::error::{ApiError, ApiResult};

pub const EMAIL_MAX: usize = 255;
pub const PERSON_NAME_MAX: usize = 255;

/// Length check in characters, like pydantic `min_length` / `max_length`.
pub fn check_len(field: &str, value: &str, min: usize, max: usize) -> ApiResult<()> {
    let len = value.chars().count();
    if len < min {
        return Err(ApiError::validation(format!(
            "{}: must have at least {} character(s)",
            field, min
        ))
        .with_field(field));
    }
    if len > max {
        return Err(ApiError::validation(format!(
            "{}: must have at most {} characters",
            field, max
        ))
        .with_field(field));
    }
    Ok(())
}

/// True for something shaped like `name@host.tld`: no whitespace, one `@`, a dot inside the domain.
/// A bare word, or `a@b` with no dot, is not an address.
pub fn is_email(value: &str) -> bool {
    if value.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.contains('@')
        && domain.split_once('.').is_some_and(|(host, tld)| {
            !host.is_empty() && !tld.is_empty() && !domain.ends_with('.')
        })
}

/// An e-mail address: 3 to 255 characters and [`is_email`].
pub fn check_email(field: &str, value: &str) -> ApiResult<()> {
    check_len(field, value, 3, EMAIL_MAX)?;
    if !is_email(value) {
        return Err(
            ApiError::validation(format!("{}: value is not a valid email address", field))
                .with_field(field),
        );
    }
    Ok(())
}

/// A person's name: trimmed, at most 255 characters, no control characters. Blank counts as "not
/// given" and comes back as `None`.
pub fn person_name(field: &str, value: &str) -> ApiResult<Option<String>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    check_len(field, trimmed, 1, PERSON_NAME_MAX)?;
    if trimmed.chars().any(char::is_control) {
        return Err(ApiError::validation(format!(
            "{}: must not contain control characters",
            field
        ))
        .with_field(field));
    }
    Ok(Some(trimmed.to_string()))
}

/// Same rules without keeping the result, for request records that only validate.
pub fn check_person_name(field: &str, value: &str) -> ApiResult<()> {
    person_name(field, value).map(|_| ())
}
