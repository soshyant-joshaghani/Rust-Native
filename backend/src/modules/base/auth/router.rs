use aide::axum::ApiRouter;
use axum::extract::State;
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::core::api::{get, post_with_errors, CurrentUser, ErrorDoc, Form};
use crate::core::client_ip::ClientIp;
use crate::core::error::ApiResult;
use crate::core::response::Raw;
use crate::core::security;
use crate::core::state::AppState;
use crate::modules::base::auth::{codes, Token};
use crate::modules::base::users::schemas::UserPublic;
use crate::modules::base::users::service::UserService;

/// OAuth2 password login (form fields).
#[derive(Debug, Deserialize, JsonSchema)]
struct LoginForm {
    username: String,
    password: String,
}

pub fn router() -> ApiRouter<AppState> {
    ApiRouter::new()
        .api_route(
            "/login/access-token",
            post_with_errors(login_access_token, LOGIN_ERRORS),
        )
        .api_route("/login/me", get(read_users_me))
}

const LOGIN_ERRORS: &[ErrorDoc] = &[
    ErrorDoc::new(400, codes::BAD_CREDENTIALS, "wrong e-mail or password"),
    ErrorDoc::new(400, codes::INACTIVE_USER, "the account is deactivated"),
    ErrorDoc::new(
        429,
        codes::TOO_MANY_ATTEMPTS,
        "too many wrong passwords for this e-mail or from this address; wait `Retry-After` seconds",
    ),
];

/// Answers outside the envelope: OAuth2 fixes this body, and Swagger's login button reads it.
/// A failure here is still the envelope.
async fn login_access_token(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Form(form): Form<LoginForm>,
) -> ApiResult<Raw<Json<Token>>> {
    let user = UserService::new(&state)
        .sign_in(&form.username, &form.password, &ip)
        .await?;
    let token = security::create_access_token(
        &user.id.to_string(),
        &user.security_stamp,
        &state.config.secret_key,
        state.config.access_token_expire_minutes,
    )
    .map_err(crate::core::error::ApiError::internal)?;
    Ok(Raw(Json(Token {
        access_token: token,
        token_type: "bearer".to_string(),
    })))
}

async fn read_users_me(CurrentUser(user): CurrentUser) -> ApiResult<Json<UserPublic>> {
    Ok(Json(UserPublic::from(&user)))
}
