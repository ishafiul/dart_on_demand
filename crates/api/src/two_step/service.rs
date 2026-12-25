use chrono::Utc;
use data_encoding::BASE32_NOPAD;
use sea_orm::{DatabaseConnection, TransactionTrait};

use super::model::{RecoveryCodes, Required, TwoStepSecret};
use super::{repo, totp};
use crate::audit::{self, Event};
use crate::auth::token::hash;
use crate::entity::{two_step, user};
use crate::error::{ApiError, ApiResult};
use crate::secrets::crypto::{random, MasterKey};
use crate::settings;

const REQUIRED: &str = "two_step_required";
const RECOVERY_CODES: usize = 10;

#[derive(Clone)]
pub struct TwoStep {
    db: DatabaseConnection,
    master: MasterKey,
}

/// A recovery code as it's compared: `7K2QF-M9XWP` and `7k2qf m9xwp` are one.
fn plain(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase()
}

fn new_recovery_codes() -> Vec<String> {
    let one = |_| {
        let c = BASE32_NOPAD.encode(&random::<7>());
        format!("{}-{}", &c[..5], &c[5..10])
    };
    (0..RECOVERY_CODES).map(one).collect()
}

fn event<'a>(user_id: Option<i64>, what: &str) -> Event<'a> {
    Event { user_id, team_id: None, app: None, action: "user.two_step", detail: what.into() }
}

impl TwoStep {
    pub fn new(db: DatabaseConnection, master: MasterKey) -> TwoStep {
        TwoStep { db, master }
    }

    /// The account's, once it's on.
    pub async fn on(&self, user_id: i64) -> ApiResult<Option<two_step::Model>> {
        Ok(repo::get(&self.db, user_id).await?.filter(|t| t.on_at.is_some()))
    }

    pub async fn recovery_left(&self, user_id: i64) -> ApiResult<u64> {
        Ok(repo::recovery_left(&self.db, user_id).await?)
    }

    pub async fn rule(&self) -> ApiResult<Required> {
        let set = settings::get(&self.db, REQUIRED).await?;
        // A value nobody knows asks for the most.
        Ok(set.map_or(Required::Nobody, |v| serde_json::from_str(&v).unwrap_or(Required::Everyone)))
    }

    pub async fn set_rule(&self, by: i64, r: Required) -> ApiResult<()> {
        let value = serde_json::to_string(&r).map_err(|e| ApiError::Internal(e.to_string()))?;
        settings::set(&self.db, REQUIRED, Some(&value)).await?;
        Ok(audit::record(&self.db, event(Some(by), &format!("required for {}", value.trim_matches('"')))).await?)
    }

    pub async fn required(&self, u: &user::Model) -> ApiResult<bool> {
        Ok(match self.rule().await? {
            Required::Nobody => false,
            Required::Admins => u.admin,
            Required::Everyone => true,
        })
    }

    /// It's required and not on: the account can't do anything else first.
    pub async fn must_set_up(&self, u: &user::Model) -> ApiResult<bool> {
        Ok(self.required(u).await? && self.on(u.id).await?.is_none())
    }

    /// Uses `given`, from the app or a recovery code; false if it's wrong or
    /// was used before.
    pub async fn check(&self, t: &two_step::Model, given: &str) -> ApiResult<bool> {
        let given = plain(given);
        if given.len() == 6 && given.bytes().all(|b| b.is_ascii_digit()) {
            let secret = self.master.open_two_step(t.user_id, &t.secret).map_err(ApiError::Internal)?;
            return Ok(match totp::step_of(&secret, &given, Utc::now().timestamp()) {
                Some(step) => repo::use_step(&self.db, t.user_id, step).await?,
                None => false,
            });
        }
        let ok = repo::use_recovery(&self.db, t.user_id, &hash(&given)).await?;
        if ok {
            audit::record(&self.db, event(Some(t.user_id), "used a recovery code")).await?;
        }
        Ok(ok)
    }

    /// A new secret for an app. It isn't on until [`TwoStep::confirm`].
    pub async fn start(&self, u: &user::Model, host: &str) -> ApiResult<TwoStepSecret> {
        if self.on(u.id).await?.is_some() {
            return Err(ApiError::Conflict("two-step sign-in is on already: turn it off first to use another app".into()));
        }
        let secret = random::<20>();
        repo::start(&self.db, u.id, self.master.seal_two_step(u.id, &secret)).await?;
        let uri = totp::uri(&secret, &u.email, host);
        let (qr_size, qr_path) = totp::qr(&uri).map_err(ApiError::Internal)?;
        Ok(TwoStepSecret { secret: totp::text(&secret), uri, qr_size, qr_path })
    }

    /// Turns it on, once a code shows the app has the secret.
    pub async fn confirm(&self, u: &user::Model, code: &str) -> ApiResult<RecoveryCodes> {
        let t = repo::get(&self.db, u.id).await?;
        let Some(t) = t.filter(|t| t.on_at.is_none()) else {
            return Err(ApiError::Conflict("there's nothing to confirm: start again".into()));
        };
        let secret = self.master.open_two_step(u.id, &t.secret).map_err(ApiError::Internal)?;
        let Some(step) = totp::step_of(&secret, &plain(code), Utc::now().timestamp()) else {
            return Err(ApiError::BadRequest("that code isn't right: enter the one the app shows now, and check that its clock is right".into()));
        };
        let codes = new_recovery_codes();
        let tx = self.db.begin().await?;
        if !repo::turn_on(&tx, u.id).await? {
            return Err(ApiError::Conflict("two-step sign-in is on already".into()));
        }
        repo::use_step(&tx, u.id, step).await?;
        repo::set_recovery(&tx, u.id, codes.iter().map(|c| hash(&plain(c))).collect()).await?;
        audit::record(&tx, event(Some(u.id), "turned on")).await?;
        tx.commit().await?;
        Ok(RecoveryCodes { codes })
    }

    /// New recovery codes; the old ones stop working.
    pub async fn new_recovery(&self, user_id: i64) -> ApiResult<RecoveryCodes> {
        let codes = new_recovery_codes();
        let tx = self.db.begin().await?;
        repo::set_recovery(&tx, user_id, codes.iter().map(|c| hash(&plain(c))).collect()).await?;
        audit::record(&tx, event(Some(user_id), "new recovery codes")).await?;
        tx.commit().await?;
        Ok(RecoveryCodes { codes })
    }

    /// Turns it off for `u`. `by`: who does, themselves or an admin; None on
    /// the server itself.
    pub async fn turn_off(&self, u: &user::Model, by: Option<i64>) -> ApiResult<()> {
        let tx = self.db.begin().await?;
        repo::delete(&tx, u.id).await?;
        audit::record(&tx, event(by, &format!("turned off for {}", u.email))).await?;
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_codes_differ_and_read_any_way() {
        let codes = new_recovery_codes();
        assert_eq!(codes.iter().collect::<std::collections::HashSet<_>>().len(), RECOVERY_CODES);
        assert!(codes.iter().all(|c| c.len() == 11 && plain(c).len() == 10), "{codes:?}");
        assert_eq!(plain("7k2qf m9xwp"), plain("7K2QF-M9XWP"));
    }
}
