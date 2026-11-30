//! Provider OAuth configuration compiled in from environment variables (research R6).

use astro_core::model::Provider as ProviderKind;

use crate::oauth::ProviderAuth;

fn non_empty(value: Option<&'static str>) -> Option<&'static str> {
    value.filter(|v| !v.trim().is_empty())
}

/// Microsoft client ID from `ASTRO_MS_CLIENT_ID` at build time.
pub fn microsoft_client_id() -> Option<&'static str> {
    non_empty(option_env!("ASTRO_MS_CLIENT_ID"))
}

/// Google client ID from `ASTRO_GOOGLE_CLIENT_ID` at build time.
pub fn google_client_id() -> Option<&'static str> {
    non_empty(option_env!("ASTRO_GOOGLE_CLIENT_ID"))
}

/// The OAuth configuration of a provider, or `None` when the build has no client ID.
pub fn auth_for(kind: ProviderKind) -> Option<ProviderAuth> {
    match kind {
        ProviderKind::Microsoft => microsoft_client_id().map(|id| ProviderAuth {
            authorize_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize"
                .to_owned(),
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token".to_owned(),
            client_id: id.to_owned(),
            client_secret: None,
            scopes: [
                "openid",
                "profile",
                "offline_access",
                "User.Read",
                "Calendars.ReadWrite",
            ]
            .map(str::to_owned)
            .to_vec(),
            extra_authorize_params: vec![("prompt".to_owned(), "select_account".to_owned())],
        }),
        ProviderKind::Google => google_client_id()
            .map(|id| google_auth(id, non_empty(option_env!("ASTRO_GOOGLE_CLIENT_SECRET")))),
    }
}

/// The Google OAuth configuration for a desktop client (research R6).
pub fn google_auth(client_id: &str, client_secret: Option<&str>) -> ProviderAuth {
    ProviderAuth {
        authorize_url: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
        token_url: "https://oauth2.googleapis.com/token".to_owned(),
        client_id: client_id.to_owned(),
        client_secret: client_secret.map(str::to_owned),
        scopes: GOOGLE_SCOPES.map(str::to_owned).to_vec(),
        extra_authorize_params: vec![
            ("access_type".to_owned(), "offline".to_owned()),
            ("prompt".to_owned(), "consent select_account".to_owned()),
        ],
    }
}

/// The granted scopes Google must return for the calendar to work.
pub const GOOGLE_CALENDAR_SCOPES: [&str; 2] = [
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
    "https://www.googleapis.com/auth/calendar.events",
];

/// Google scopes (research R6). All are requested at once.
pub const GOOGLE_SCOPES: [&str; 4] = [
    "openid",
    "email",
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
    "https://www.googleapis.com/auth/calendar.events",
];
