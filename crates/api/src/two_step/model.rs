use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Your two-step sign-in.
#[derive(Serialize, ToSchema)]
pub struct TwoStepDto {
    /// Signing in takes a code from your authenticator app.
    pub on: bool,
    pub on_since: Option<DateTime<Utc>>,
    /// Recovery codes you haven't used yet.
    pub recovery_codes: u64,
    /// Your account has a password, which changing this takes.
    pub password: bool,
    /// An admin requires it for your account, so you can't turn it off.
    pub required: bool,
}

/// `POST /v1/me/two-step`: your password, to start setting it up.
#[derive(Deserialize, ToSchema)]
pub struct StartTwoStep {
    /// Ignored for an account without one.
    #[serde(default)]
    pub password: String,
}

/// What to add to an authenticator app. Shown only now.
#[derive(Serialize, ToSchema)]
pub struct TwoStepSecret {
    /// To type into an app that can't scan the QR code.
    pub secret: String,
    /// The same as an `otpauth://` link.
    pub uri: String,
    /// The link as a QR code: its width and height in modules...
    pub qr_size: i32,
    /// ...and an SVG path over its dark modules.
    pub qr_path: String,
}

/// A code from the authenticator app.
#[derive(Deserialize, ToSchema)]
pub struct ConfirmTwoStep {
    pub code: String,
}

/// Each works once instead of a code from the app. Shown only now.
#[derive(Serialize, ToSchema)]
pub struct RecoveryCodes {
    pub codes: Vec<String>,
}

/// That it's you: your password, and a code from the app or a recovery code.
#[derive(Deserialize, ToSchema)]
pub struct TwoStepProof {
    /// Ignored for an account without one.
    #[serde(default)]
    pub password: String,
    pub code: String,
}

/// Who has to use two-step sign-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Required {
    #[default]
    Nobody,
    Admins,
    Everyone,
}

/// `/v1/two-step`: the server's rule.
#[derive(Serialize, Deserialize, ToSchema)]
pub struct TwoStepRule {
    pub required: Required,
}
