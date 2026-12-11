//! Where the caller is, for rate limits and log lines.
//!
//! `X-Forwarded-For` is a list that every proxy appends to, and the entries on the left are whatever
//! the caller typed: reading the first one lets anyone choose their own address, so a new value per
//! request resets a per-IP counter. This module reads the list **from the right**, and only as far
//! as `TRUSTED_PROXY_HOPS` says there are proxies of ours; everything further left is ignored.
//!
//! | `TRUSTED_PROXY_HOPS` | the address is |
//! |----------------------|----------------|
//! | `0` (default)        | the socket peer; the header is not read at all |
//! | `1` (Traefik only)   | the last entry: what Traefik saw as its peer |
//! | `2` (CDN + Traefik)  | the second from the right |
//!
//! A header with fewer entries than hops, or an entry that is not an IP address, means the request
//! did not come through the proxies we expect: the socket peer is used instead.

use std::net::{IpAddr, SocketAddr};

use aide::generate::GenContext;
use aide::openapi::Operation;
use aide::operation::OperationInput;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::HeaderMap;

use crate::core::error::ApiError;
use crate::core::state::AppState;

const FORWARDED_FOR: &str = "x-forwarded-for";

/// The address the limits and logs should use, or `None` when nothing is known (a test without a
/// socket and without a trusted header).
pub fn resolve(headers: &HeaderMap, peer: Option<IpAddr>, trusted_hops: u32) -> Option<IpAddr> {
    if trusted_hops == 0 {
        return peer;
    }
    let entries: Vec<&str> = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|line| line.split(','))
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .collect();
    let hops = trusted_hops as usize;
    if entries.len() < hops {
        return peer;
    }
    entries[entries.len() - hops]
        .parse::<IpAddr>()
        .ok()
        .or(peer)
}

/// The caller's address as text, `"unknown"` when there is none. One value for every limit and log,
/// so they all agree on who the caller is.
pub fn client_ip(headers: &HeaderMap, peer: Option<IpAddr>, trusted_hops: u32) -> String {
    resolve(headers, peer, trusted_hops)
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Extractor: the caller's address, by the rules above.
pub struct ClientIp(pub String);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip());
        Ok(ClientIp(client_ip(
            &parts.headers,
            peer,
            state.config.trusted_proxy_hops,
        )))
    }
}

impl OperationInput for ClientIp {
    fn operation_input(_ctx: &mut GenContext, _operation: &mut Operation) {}
}
