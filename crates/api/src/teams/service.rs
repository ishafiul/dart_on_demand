use sea_orm::{DatabaseConnection, TransactionTrait};
use store::valid_name;

use super::model::{AddMember, CreateTeam, InvitationDto, MemberDto, TeamDto};
use super::{repo, Role};
use crate::audit::{self, Event};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::entity::team;
use crate::error::{ApiError, ApiResult};
use crate::users;

fn check_name(name: &str) -> ApiResult<&str> {
    let name = name.trim();
    match valid_name(name) {
        true => Ok(name),
        false => Err(ApiError::BadRequest(format!("bad team name {name:?}: use letters, digits, - and _ (at most 64)"))),
    }
}

#[derive(Clone)]
pub struct TeamService {
    db: DatabaseConnection,
}

impl TeamService {
    pub fn new(db: DatabaseConnection) -> TeamService {
        TeamService { db }
    }

    /// The team, if `me` is in it. Admins reach every team, with a token
    /// that has the `admin` scope: without it, a token of theirs reaches
    /// only the teams they're in. `need` is the least role required.
    pub async fn access(&self, me: &AuthUser, team: &str, need: Role) -> ApiResult<team::Model> {
        let t = repo::by_name(&self.db, team).await?;
        if me.only.as_ref().is_some_and(|o| t.as_ref().is_none_or(|t| t.id != o.team_id)) {
            return Err(ApiError::NotFound(format!("this token doesn't reach a team named {team}")));
        }
        let role = match &t {
            Some(t) => repo::role(&self.db, t.id, me.id()).await?,
            None => None,
        };
        match (t, role) {
            (Some(t), _) if me.is_admin() => Ok(t),
            (Some(t), Some(r)) if r >= need => Ok(t),
            (Some(_), Some(_)) => Err(ApiError::Forbidden(format!("only an owner of {team} can do this"))),
            (Some(_), None) if me.user.admin => {
                Err(ApiError::Forbidden(format!("you're not in {team}: reaching other teams needs a token with the admin scope")))
            }
            _ => Err(ApiError::NotFound(format!("you're not in a team named {team}"))),
        }
    }

    /// Whose settings `me` may change: a team's own, as its owner, or
    /// without one the server's (None), as an admin.
    pub async fn place(&self, me: &AuthUser, team: Option<&str>) -> ApiResult<Option<i64>> {
        match team {
            Some(t) => {
                me.require(Scope::TeamsWrite)?;
                Ok(Some(self.access(me, t, Role::Owner).await?.id))
            }
            None => me.require_admin().map(|()| None),
        }
    }

    /// Like [`TeamService::access`], by id.
    pub async fn access_id(&self, me: &AuthUser, team_id: i64, need: Role) -> ApiResult<team::Model> {
        let t = repo::by_id(&self.db, team_id).await?.ok_or_else(|| ApiError::Internal(format!("team {team_id} is gone")))?;
        self.access(me, &t.name, need).await
    }

    /// The teams `me` is in, with their role: with a token for one team,
    /// that one.
    pub async fn mine(&self, me: &AuthUser) -> ApiResult<Vec<(team::Model, Role)>> {
        let mut all = repo::for_user(&self.db, me.id()).await?;
        all.retain(|(t, _)| me.only.as_ref().is_none_or(|o| o.team_id == t.id));
        Ok(all)
    }

    /// The user's only team; an error asking to pick one if they have several.
    pub async fn default_for(&self, me: &AuthUser) -> ApiResult<team::Model> {
        let mut all = self.mine(me).await?;
        match all.len() {
            1 => Ok(all.remove(0).0),
            0 => Err(ApiError::BadRequest("you're not in any team".into())),
            _ => {
                let names: Vec<_> = all.iter().map(|(t, _)| t.name.as_str()).collect();
                Err(ApiError::BadRequest(format!("you're in several teams ({}): pick one with --team", names.join(", "))))
            }
        }
    }

    pub async fn list(&self, me: &AuthUser) -> ApiResult<Vec<TeamDto>> {
        Ok(self.mine(me).await?.into_iter().map(Into::into).collect())
    }

    /// Its apps and builds go by the team's id, so nothing else changes.
    pub async fn rename(&self, me: &AuthUser, team: &str, name: &str) -> ApiResult<TeamDto> {
        let t = self.access(me, team, Role::Owner).await?;
        let name = check_name(name)?;
        let tx = self.db.begin().await?;
        if repo::by_name(&tx, name).await?.is_some_and(|other| other.id != t.id) {
            return Err(ApiError::Conflict(format!("the team name {name} is taken")));
        }
        repo::rename(&tx, t.id, name).await?;
        if t.name != name {
            let detail = format!("{} to {name}", t.name);
            audit::record(&tx, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "team.rename", detail }).await?;
        }
        let role = repo::role(&tx, t.id, me.id()).await?.unwrap_or(Role::Owner);
        tx.commit().await?;
        Ok(TeamDto { name: name.into(), role })
    }

    /// Refused while it has apps: those are deleted or moved first, one by
    /// one, each on purpose.
    pub async fn delete(&self, me: &AuthUser, team: &str) -> ApiResult<()> {
        let t = self.access(me, team, Role::Owner).await?;
        let tx = self.db.begin().await?;
        let apps = repo::app_names(&tx, t.id).await?;
        if !apps.is_empty() {
            let msg = format!("{} still has apps ({}): move them to another team or delete them first", t.name, apps.join(", "));
            return Err(ApiError::Conflict(msg));
        }
        repo::delete(&tx, t.id).await?;
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "team.delete", detail: t.name })
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn create(&self, me: &AuthUser, req: CreateTeam) -> ApiResult<TeamDto> {
        let name = check_name(&req.name)?;
        let tx = self.db.begin().await?;
        if repo::by_name(&tx, name).await?.is_some() {
            return Err(ApiError::Conflict(format!("the team name {name} is taken")));
        }
        let t = repo::insert(&tx, name).await?;
        repo::add_member(&tx, t.id, me.id(), Role::Owner, false).await?;
        let e = Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "team.create", detail: name.into() };
        audit::record(&tx, e).await?;
        tx.commit().await?;
        Ok((t, Role::Owner).into())
    }

    pub async fn members(&self, me: &AuthUser, team: &str) -> ApiResult<Vec<MemberDto>> {
        let t = self.access(me, team, Role::Member).await?;
        let all = repo::members(&self.db, t.id).await?;
        Ok(all
            .into_iter()
            .map(|(m, u)| MemberDto { email: u.email, role: Role::parse(&m.role), added_at: m.created_at, pending: m.pending })
            .collect())
    }

    /// The teams that added `me`, until they accept or decline.
    pub async fn invitations(&self, me: &AuthUser) -> ApiResult<Vec<InvitationDto>> {
        let mut out = Vec::new();
        if me.only.is_some() {
            return Ok(out);
        }
        for (t, m) in repo::invitations(&self.db, me.id()).await? {
            let owners = repo::members(&self.db, t.id).await?;
            let owners = owners.into_iter().filter(|(m, _)| !m.pending && Role::parse(&m.role) == Role::Owner);
            out.push(InvitationDto {
                team: t.name,
                role: Role::parse(&m.role),
                invited_at: m.created_at,
                owners: owners.map(|(_, u)| u.email).collect(),
            });
        }
        Ok(out)
    }

    pub async fn accept(&self, me: &AuthUser, team: &str) -> ApiResult<TeamDto> {
        let none = || ApiError::NotFound(format!("no team named {team} has asked you to join"));
        let tx = self.db.begin().await?;
        let t = repo::by_name(&tx, team).await?.ok_or_else(none)?;
        if !repo::accept(&tx, t.id, me.id()).await? {
            return Err(none());
        }
        let role = repo::role(&tx, t.id, me.id()).await?.ok_or_else(none)?;
        let detail = format!("{} as {}", me.user.email, role.as_str());
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "team.accept", detail }).await?;
        tx.commit().await?;
        Ok((t, role).into())
    }

    pub async fn decline(&self, me: &AuthUser, team: &str) -> ApiResult<()> {
        let none = || ApiError::NotFound(format!("no team named {team} has asked you to join"));
        let tx = self.db.begin().await?;
        let t = repo::by_name(&tx, team).await?.ok_or_else(none)?;
        if !repo::is_pending(&tx, t.id, me.id()).await? {
            return Err(none());
        }
        repo::remove_member(&tx, t.id, me.id()).await?;
        let detail = me.user.email.clone();
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "team.decline", detail }).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Adds someone, or changes their role if they're already in. They are
    /// in once they accept: until then their deploys and secrets can't end
    /// up in a team they never heard of. An admin's word is enough.
    pub async fn add_member(&self, me: &AuthUser, team: &str, req: AddMember) -> ApiResult<MemberDto> {
        let t = self.access(me, team, Role::Owner).await?;
        let email = req.email.trim().to_lowercase();
        let user = users::repo::by_email(&self.db, &email)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("no account for {email}: an admin adds it first, under Users in the console")))?;
        let tx = self.db.begin().await?;
        match repo::role(&tx, t.id, user.id).await? {
            None if repo::is_pending(&tx, t.id, user.id).await? => {
                repo::set_role(&tx, t.id, user.id, req.role).await?;
                if me.is_admin() {
                    repo::accept(&tx, t.id, user.id).await?;
                }
            }
            None => repo::add_member(&tx, t.id, user.id, req.role, !me.is_admin()).await?,
            Some(Role::Owner) if req.role != Role::Owner && repo::owners(&tx, t.id).await? <= 1 => {
                return Err(ApiError::Conflict(format!("{email} is the last owner of {team}")));
            }
            Some(_) => repo::set_role(&tx, t.id, user.id, req.role).await?,
        }
        let detail = format!("{email} as {}", req.role.as_str());
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "team.member", detail })
            .await?;
        let pending = repo::is_pending(&tx, t.id, user.id).await?;
        tx.commit().await?;
        Ok(MemberDto { email, role: req.role, added_at: chrono::Utc::now(), pending })
    }

    pub async fn remove_member(&self, me: &AuthUser, team: &str, email: &str) -> ApiResult<()> {
        let email = email.trim().to_lowercase();
        let t = self.access(me, team, Role::Member).await?;
        let user = users::repo::by_email(&self.db, &email).await?;
        let leaving = user.as_ref().is_some_and(|u| u.id == me.id());
        if !leaving {
            self.access(me, team, Role::Owner).await?; // others are removed by owners
        }
        let user = user.ok_or_else(|| ApiError::NotFound(format!("{email} is not in {team}")))?;
        let tx = self.db.begin().await?;
        if repo::role(&tx, t.id, user.id).await? == Some(Role::Owner) && repo::owners(&tx, t.id).await? <= 1 {
            return Err(ApiError::Conflict(format!("{email} is the last owner of {team}; add another owner first")));
        }
        if !repo::remove_member(&tx, t.id, user.id).await? {
            return Err(ApiError::NotFound(format!("{email} is not in {team}")));
        }
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "team.remove", detail: email })
            .await?;
        tx.commit().await?;
        Ok(())
    }
}
