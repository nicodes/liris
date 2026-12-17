use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Code, Error};
use crate::{
    SharedSnapshotInfo,
    raster::{digest, valid_digest},
};

const MAX_ORGS: usize = 32;
const MAX_PROJECTS: usize = 256;
const MAX_MEMBERS: usize = 128;
const MAX_SCOPES: usize = 512;
const MAX_AUDIT: usize = 1024;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    Owner,
    Editor,
    Viewer,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    Read,
    Publish,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "verb", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Command {
    List,
    CreateOrg {
        name: String,
        owner_uid: u32,
        if_access: u64,
    },
    SetMember {
        org: String,
        uid: u32,
        role: Option<Role>,
        if_access: u64,
    },
    CreateProject {
        org: String,
        name: String,
        if_access: u64,
    },
    Compare {
        project: String,
    },
    Publish {
        project: String,
        if_access: u64,
        if_head: String,
        allow_history: bool,
    },
    Checkout {
        project: String,
        if_access: u64,
        if_head: String,
    },
    IssueAgent {
        project: String,
        uid: u32,
        permission: Permission,
        if_access: u64,
    },
    RevokeAgent {
        project: String,
        agent: String,
        if_access: u64,
    },
    GrantRead {
        project: String,
        org: String,
        uid: u32,
        if_access: u64,
    },
    RevokeRead {
        project: String,
        org: String,
        uid: u32,
        if_access: u64,
    },
    Audit {
        org: String,
        after: u64,
    },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    version: u32,
    admin_uid: u32,
    pub(super) service_uid: u32,
    pub(super) demo_same_uid: bool,
    access_revision: u64,
    organizations: BTreeMap<String, Organization>,
    projects: BTreeMap<String, Project>,
    agents: BTreeMap<String, Agent>,
    audit: VecDeque<Event>,
    sequence: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Organization {
    name: String,
    owner: u32,
    members: BTreeMap<u32, Role>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Project {
    org: String,
    name: String,
    head: Option<Head>,
    grants: Vec<Grant>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Head {
    token: String,
    generation: u64,
    snapshot: SharedSnapshotInfo,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    org: String,
    uid: u32,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Agent {
    id: String,
    uid: u32,
    project: String,
    permission: Permission,
    credential_digest: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Event {
    sequence: u64,
    operation: String,
    actor_uid: u32,
    agent: Option<String>,
    project: Option<String>,
    audience: Vec<String>,
    outcome: String,
    access_revision: u64,
}

#[derive(Clone)]
pub(super) struct Actor {
    uid: u32,
    agent: Option<Agent>,
}

pub(super) struct Outcome {
    pub(super) value: Value,
    pub(super) fetch: Option<String>,
    pub(super) secret: Option<String>,
}

pub(super) struct LoadedState {
    pub(super) state: State,
    pub(super) organization: String,
}

impl State {
    pub(super) fn bootstrap(
        name: String,
        admin_uid: u32,
        service_uid: u32,
        demo_same_uid: bool,
    ) -> Result<LoadedState, Error> {
        if (admin_uid == service_uid) != demo_same_uid {
            return Err(Error::invalid(
                "Choose a distinct owner UID or explicitly enable the same-UID demo",
            ));
        }
        let mut state = Self {
            version: 1,
            admin_uid,
            service_uid,
            demo_same_uid,
            access_revision: 0,
            organizations: BTreeMap::new(),
            projects: BTreeMap::new(),
            agents: BTreeMap::new(),
            audit: VecDeque::new(),
            sequence: 0,
        };
        let organization = state.add_org(name, admin_uid)?;
        Ok(LoadedState {
            state,
            organization,
        })
    }

    pub(super) fn validate(&self, service_uid: u32) -> Result<(), Error> {
        if self.version != 1
            || self.service_uid != service_uid
            || (self.admin_uid == service_uid) != self.demo_same_uid
            || self.organizations.is_empty()
            || self.organizations.len() > MAX_ORGS
            || self.projects.len() > MAX_PROJECTS
            || self.agents.len() > MAX_SCOPES
            || self.audit.len() > MAX_AUDIT
            || self.organizations.iter().any(|(id, org)| {
                !valid_id(id)
                    || !valid_name(&org.name)
                    || org.members.len() > MAX_MEMBERS
                    || org.members.get(&org.owner) != Some(&Role::Owner)
                    || org.members.iter().any(|(uid, role)| {
                        (!self.demo_same_uid && *uid == service_uid)
                            || (*role == Role::Owner && *uid != org.owner)
                    })
            })
            || self.projects.iter().any(|(id, project)| {
                !valid_id(id)
                    || !self.organizations.contains_key(&project.org)
                    || !valid_name(&project.name)
                    || project.grants.len() > MAX_SCOPES
                    || project.grants.iter().any(|grant| {
                        grant.org == project.org || !self.organizations.contains_key(&grant.org)
                    })
                    || project.head.as_ref().is_some_and(|head| {
                        head.generation == 0
                            || !valid_digest(&head.token)
                            || !valid_digest(&head.snapshot.digest)
                            || !valid_digest(&head.snapshot.artwork)
                            || head.snapshot.undo_entries > 50
                            || head.snapshot.redo_entries > 50
                    })
            })
            || self.agents.iter().any(|(id, agent)| {
                !valid_id(id)
                    || id != &agent.id
                    || !self.projects.contains_key(&agent.project)
                    || !valid_digest(&agent.credential_digest)
                    || (!self.demo_same_uid && self.is_human(agent.uid))
            })
            || self
                .audit
                .back()
                .is_some_and(|last| last.sequence != self.sequence)
            || self
                .audit
                .iter()
                .zip(self.audit.iter().skip(1))
                .any(|(a, b)| a.sequence.checked_add(1) != Some(b.sequence))
        {
            return Err(Error::new(Code::Corrupt, "Invalid organization state"));
        }
        Ok(())
    }

    pub(super) fn authenticate(&self, uid: u32, secret: Option<&str>) -> Result<Actor, Error> {
        if uid == self.service_uid && !self.demo_same_uid {
            return Err(Error::denied());
        }
        if let Some(secret) = secret {
            if !valid_digest(secret) {
                return Err(Error::denied());
            }
            let fingerprint = digest(secret.as_bytes());
            let agent = self
                .agents
                .values()
                .find(|agent| {
                    agent.uid == uid && constant_eq(&fingerprint, &agent.credential_digest)
                })
                .ok_or_else(Error::denied)?;
            return Ok(Actor {
                uid,
                agent: Some(agent.clone()),
            });
        }
        if self.is_human(uid) {
            Ok(Actor { uid, agent: None })
        } else {
            Err(Error::denied())
        }
    }

    pub(super) fn revision(&self) -> u64 {
        self.sequence
    }

    pub(super) fn authorize_publish(&self, actor: &Actor, command: &Command) -> Result<(), Error> {
        let Command::Publish {
            project,
            if_access,
            if_head,
            allow_history,
        } = command
        else {
            return Err(Error::invalid("Expected a publication request"));
        };
        self.require_project(actor, project, Permission::Publish)?;
        self.guard(*if_access)?;
        self.guard_head(project, if_head)?;
        if !allow_history {
            return Err(Error::invalid(
                "Publication requires approval to share embedded assets and Undo/Redo history",
            ));
        }
        Ok(())
    }

    pub(super) fn execute(
        &mut self,
        actor: &Actor,
        command: Command,
        snapshot: Option<SharedSnapshotInfo>,
    ) -> Result<Outcome, Error> {
        let operation = command.operation();
        let mut project = command.project().map(str::to_owned);
        let mut audience = self.audience(actor, &command);
        let mut revised = self.clone();
        let result = revised.run(actor, command, snapshot);
        if let Ok(outcome) = &result {
            if operation == "create-organization" {
                audience.extend(outcome.value["id"].as_str().map(str::to_owned));
            }
            if operation == "create-project" {
                project = outcome.value["id"].as_str().map(str::to_owned);
            }
            *self = revised;
        }
        if operation != "audit" && operation != "list" && !audience.is_empty() {
            let outcome = match &result {
                Ok(_) => "allowed",
                Err(error) if error.code == Code::Denied => "denied",
                Err(error) if error.code == Code::Conflict => "stale",
                Err(_) => "refused",
            };
            self.record(actor, operation, project, audience, outcome)?;
        }
        result
    }

    fn run(
        &mut self,
        actor: &Actor,
        command: Command,
        snapshot: Option<SharedSnapshotInfo>,
    ) -> Result<Outcome, Error> {
        let mut fetch = None;
        let mut secret = None;
        let value = match command {
            Command::List => self.list(actor),
            Command::CreateOrg {
                name,
                owner_uid,
                if_access,
            } => {
                if actor.agent.is_some() || actor.uid != self.admin_uid {
                    return Err(Error::denied());
                }
                self.guard(if_access)?;
                let id = self.add_org(name, owner_uid)?;
                self.advance()?;
                self.org_view(&id)
            }
            Command::SetMember {
                org,
                uid,
                role,
                if_access,
            } => {
                self.require_owner(actor, &org)?;
                self.guard(if_access)?;
                if self.reserved_uid(uid)
                    || role == Some(Role::Owner)
                    || self.organizations[&org].owner == uid
                {
                    return Err(Error::invalid("Choose a separate editor or viewer UID"));
                }
                let entry = self
                    .organizations
                    .get_mut(&org)
                    .expect("checked organization");
                if let Some(role) = role {
                    if entry.members.len() >= MAX_MEMBERS && !entry.members.contains_key(&uid) {
                        return Err(Error::invalid("Organization membership limit reached"));
                    }
                    entry.members.insert(uid, role);
                } else {
                    entry.members.remove(&uid);
                    self.agents.retain(|_, agent| {
                        agent.uid != uid || self.projects[&agent.project].org != org
                    });
                    for project in self.projects.values_mut() {
                        project
                            .grants
                            .retain(|grant| grant.org != org || grant.uid != uid);
                    }
                }
                self.advance()?;
                self.org_view(&org)
            }
            Command::CreateProject {
                org,
                name,
                if_access,
            } => {
                if actor.agent.is_some()
                    || !matches!(self.role(&org, actor.uid), Some(Role::Owner | Role::Editor))
                {
                    return Err(Error::denied());
                }
                self.guard(if_access)?;
                if self.projects.len() >= MAX_PROJECTS || !valid_name(&name) {
                    return Err(Error::invalid(
                        "Invalid project name or project limit reached",
                    ));
                }
                let id = id();
                self.projects.insert(
                    id.clone(),
                    Project {
                        org,
                        name,
                        head: None,
                        grants: Vec::new(),
                    },
                );
                self.advance()?;
                self.project_view(actor, &id)
            }
            Command::Compare { project } => {
                self.require_project(actor, &project, Permission::Read)?;
                self.project_view(actor, &project)
            }
            Command::Publish { ref project, .. } => {
                self.authorize_publish(actor, &command)?;
                let snapshot =
                    snapshot.ok_or_else(|| Error::invalid("A native snapshot is required"))?;
                let entry = self.projects.get_mut(project).expect("checked project");
                let generation = entry
                    .head
                    .as_ref()
                    .map_or(Some(1), |head| head.generation.checked_add(1))
                    .ok_or_else(|| Error::new(Code::Conflict, "Head generation exhausted"))?;
                let token =
                    digest(format!("{project}:{generation}:{}", snapshot.digest).as_bytes());
                entry.head = Some(Head {
                    token,
                    generation,
                    snapshot,
                });
                self.project_view(actor, project)
            }
            Command::Checkout {
                project,
                if_access,
                if_head,
            } => {
                self.require_project(actor, &project, Permission::Read)?;
                self.guard(if_access)?;
                self.guard_head(&project, &if_head)?;
                let head = self.projects[&project]
                    .head
                    .as_ref()
                    .ok_or_else(|| Error::invalid("Publish a snapshot before checkout"))?;
                fetch = Some(head.snapshot.digest.clone());
                self.project_view(actor, &project)
            }
            Command::IssueAgent {
                project,
                uid,
                permission,
                if_access,
            } => {
                self.require_project_owner(actor, &project)?;
                self.guard(if_access)?;
                if self.agents.len() >= MAX_SCOPES
                    || (!self.demo_same_uid && (uid == self.service_uid || self.is_human(uid)))
                {
                    return Err(Error::invalid(
                        "Choose a dedicated agent UID within the service limits",
                    ));
                }
                let agent = id();
                let token = format!("{}{}", id(), id());
                self.agents.insert(
                    agent.clone(),
                    Agent {
                        id: agent.clone(),
                        uid,
                        project: project.clone(),
                        permission,
                        credential_digest: digest(token.as_bytes()),
                    },
                );
                self.advance()?;
                secret = Some(token);
                json!({"agent":agent,"project":project,"uid":uid,"permission":permission})
            }
            Command::RevokeAgent {
                project,
                agent,
                if_access,
            } => {
                self.require_project_owner(actor, &project)?;
                self.guard(if_access)?;
                if self
                    .agents
                    .get(&agent)
                    .is_none_or(|entry| entry.project != project)
                {
                    return Err(Error::denied());
                }
                self.agents.remove(&agent);
                self.advance()?;
                json!({"agent":agent,"project":project,"revoked":true})
            }
            Command::GrantRead {
                ref project,
                ref org,
                uid,
                if_access,
            }
            | Command::RevokeRead {
                ref project,
                ref org,
                uid,
                if_access,
            } => {
                self.require_project_owner(actor, project)?;
                self.guard(if_access)?;
                let grant = matches!(command, Command::GrantRead { .. });
                if self.projects[project].org == *org
                    || !self.organizations.contains_key(org)
                    || grant && self.role(org, uid).is_none()
                {
                    return Err(Error::denied());
                }
                let entry = self.projects.get_mut(project).expect("checked project");
                let position = entry
                    .grants
                    .iter()
                    .position(|item| item.org == *org && item.uid == uid);
                if grant {
                    if position.is_some() || entry.grants.len() >= MAX_SCOPES {
                        return Err(Error::invalid(
                            "This grant already exists or the grant limit was reached",
                        ));
                    }
                    entry.grants.push(Grant {
                        org: org.to_owned(),
                        uid,
                    });
                } else {
                    entry.grants.remove(position.ok_or_else(Error::denied)?);
                }
                self.advance()?;
                json!({"project":project,"organization":org,"uid":uid,"read_granted":grant})
            }
            Command::Audit { org, after } => {
                self.require_owner(actor, &org)?;
                let mut events = self
                    .audit
                    .iter()
                    .filter(|event| event.sequence > after && event.audience.contains(&org));
                let page = events.by_ref().take(100).collect::<Vec<_>>();
                let next = page.last().map_or(after, |event| event.sequence);
                json!({"events":page,"after":next,"more":events.next().is_some()})
            }
        };
        let mut value = value;
        value["access_revision"] = json!(self.access_revision);
        value["demo_same_uid"] = json!(self.demo_same_uid);
        Ok(Outcome {
            value,
            fetch,
            secret,
        })
    }

    fn add_org(&mut self, name: String, owner: u32) -> Result<String, Error> {
        if self.organizations.len() >= MAX_ORGS || !valid_name(&name) || self.reserved_uid(owner) {
            return Err(Error::invalid(
                "Invalid organization name or owner, or organization limit reached",
            ));
        }
        let id = id();
        self.organizations.insert(
            id.clone(),
            Organization {
                name,
                owner,
                members: BTreeMap::from([(owner, Role::Owner)]),
            },
        );
        Ok(id)
    }

    fn list(&self, actor: &Actor) -> Value {
        let orgs = self
            .organizations
            .keys()
            .filter(|org| actor.agent.is_none() && self.role(org, actor.uid).is_some())
            .map(|org| {
                let mut view = self.org_view(org);
                view["role"] = json!(self.role(org, actor.uid));
                view
            })
            .collect::<Vec<_>>();
        let projects = self
            .projects
            .keys()
            .filter(|project| {
                self.require_project(actor, project, Permission::Read)
                    .is_ok()
            })
            .map(|project| self.project_view(actor, project))
            .collect::<Vec<_>>();
        json!({"organizations":orgs,"projects":projects,"demo_same_uid":self.demo_same_uid})
    }

    fn org_view(&self, org: &str) -> Value {
        let entry = &self.organizations[org];
        json!({"id":org,"name":entry.name,"owner_uid":entry.owner})
    }

    fn project_view(&self, actor: &Actor, id: &str) -> Value {
        let project = &self.projects[id];
        let can_manage_access = self.require_project_owner(actor, id).is_ok();
        let mut view = json!({"id":id,"organization":project.org,"name":project.name,"head":project.head,
            "can_publish":self.require_project(actor,id,Permission::Publish).is_ok(),
            "can_manage_access":can_manage_access});
        if can_manage_access {
            view["read_grants"] = json!(project.grants);
        }
        view
    }

    fn is_human(&self, uid: u32) -> bool {
        self.organizations
            .values()
            .any(|org| org.members.contains_key(&uid))
    }

    fn reserved_uid(&self, uid: u32) -> bool {
        !self.demo_same_uid
            && (uid == self.service_uid || self.agents.values().any(|agent| agent.uid == uid))
    }

    fn role(&self, org: &str, uid: u32) -> Option<Role> {
        self.organizations.get(org)?.members.get(&uid).copied()
    }

    fn require_owner(&self, actor: &Actor, org: &str) -> Result<(), Error> {
        if actor.agent.is_none() && self.role(org, actor.uid) == Some(Role::Owner) {
            Ok(())
        } else {
            Err(Error::denied())
        }
    }

    fn require_project_owner(&self, actor: &Actor, project: &str) -> Result<(), Error> {
        self.require_owner(
            actor,
            &self.projects.get(project).ok_or_else(Error::denied)?.org,
        )
    }

    fn require_project(
        &self,
        actor: &Actor,
        project: &str,
        permission: Permission,
    ) -> Result<(), Error> {
        let entry = self.projects.get(project).ok_or_else(Error::denied)?;
        if let Some(agent) = &actor.agent {
            return if self.agents.contains_key(&agent.id)
                && agent.project == project
                && (permission == Permission::Read || agent.permission == Permission::Publish)
            {
                Ok(())
            } else {
                Err(Error::denied())
            };
        }
        if matches!(
            self.role(&entry.org, actor.uid),
            Some(Role::Owner | Role::Editor)
        ) || permission == Permission::Read
            && (self.role(&entry.org, actor.uid) == Some(Role::Viewer)
                || entry.grants.iter().any(|grant| {
                    grant.uid == actor.uid && self.role(&grant.org, actor.uid).is_some()
                }))
        {
            Ok(())
        } else {
            Err(Error::denied())
        }
    }

    fn guard(&self, if_access: u64) -> Result<(), Error> {
        if if_access == self.access_revision {
            Ok(())
        } else {
            Err(Error::new(Code::Conflict, "Access changed. Review again."))
        }
    }

    fn guard_head(&self, project: &str, token: &str) -> Result<(), Error> {
        if self.projects[project]
            .head
            .as_ref()
            .map_or("empty", |head| &head.token)
            == token
        {
            Ok(())
        } else {
            Err(Error::new(
                Code::Conflict,
                "Shared head changed. Compare again.",
            ))
        }
    }

    fn advance(&mut self) -> Result<(), Error> {
        self.access_revision = self
            .access_revision
            .checked_add(1)
            .ok_or_else(|| Error::new(Code::Conflict, "Access revision exhausted"))?;
        Ok(())
    }

    fn audience(&self, actor: &Actor, command: &Command) -> Vec<String> {
        if let Some(id) = command.project()
            && let Some(project) = self.projects.get(id)
        {
            let mut orgs = vec![project.org.clone()];
            if actor.agent.is_none() {
                if let Command::GrantRead { org, .. } | Command::RevokeRead { org, .. } = command
                    && self.role(&project.org, actor.uid) == Some(Role::Owner)
                    && self.organizations.contains_key(org)
                    && org != &project.org
                {
                    orgs.push(org.clone());
                }
                if matches!(command, Command::Checkout { .. } | Command::Compare { .. }) {
                    for grant in &project.grants {
                        if grant.uid == actor.uid
                            && self.role(&grant.org, actor.uid).is_some()
                            && !orgs.contains(&grant.org)
                        {
                            orgs.push(grant.org.clone());
                        }
                    }
                }
            }
            return orgs;
        }
        match command {
            Command::SetMember { org, .. } | Command::CreateProject { org, .. }
                if self.organizations.contains_key(org) =>
            {
                vec![org.clone()]
            }
            Command::CreateOrg { .. } => self
                .organizations
                .iter()
                .filter(|(_, org)| org.owner == actor.uid && actor.agent.is_none())
                .map(|(id, _)| id.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn record(
        &mut self,
        actor: &Actor,
        operation: &str,
        project: Option<String>,
        audience: Vec<String>,
        outcome: &str,
    ) -> Result<(), Error> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| Error::new(Code::Conflict, "Audit sequence exhausted"))?;
        if self.audit.len() == MAX_AUDIT {
            self.audit.pop_front();
        }
        self.audit.push_back(Event {
            sequence: self.sequence,
            operation: operation.to_owned(),
            actor_uid: actor.uid,
            agent: actor.agent.as_ref().map(|agent| agent.id.clone()),
            project,
            audience,
            outcome: outcome.to_owned(),
            access_revision: self.access_revision,
        });
        Ok(())
    }
}

impl Command {
    fn operation(&self) -> &'static str {
        match self {
            Self::List => "list",
            Self::CreateOrg { .. } => "create-organization",
            Self::SetMember { .. } => "set-member",
            Self::CreateProject { .. } => "create-project",
            Self::Compare { .. } => "compare",
            Self::Publish { .. } => "publish",
            Self::Checkout { .. } => "checkout",
            Self::IssueAgent { .. } => "issue-agent",
            Self::RevokeAgent { .. } => "revoke-agent",
            Self::GrantRead { .. } => "grant-read",
            Self::RevokeRead { .. } => "revoke-read",
            Self::Audit { .. } => "audit",
        }
    }

    fn project(&self) -> Option<&str> {
        match self {
            Self::Compare { project }
            | Self::Publish { project, .. }
            | Self::Checkout { project, .. }
            | Self::IssueAgent { project, .. }
            | Self::RevokeAgent { project, .. }
            | Self::GrantRead { project, .. }
            | Self::RevokeRead { project, .. } => Some(project),
            _ => None,
        }
    }
}

fn id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name.trim() == name
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_'))
}

fn constant_eq(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> SharedSnapshotInfo {
        SharedSnapshotInfo {
            digest: "a".repeat(64),
            artwork: "b".repeat(64),
            source_revision: 9,
            undo_entries: 2,
            redo_entries: 1,
        }
    }

    fn checked(state: &mut State, uid: u32, command: Command) -> Outcome {
        let actor = state.authenticate(uid, None).unwrap();
        state.execute(&actor, command, None).unwrap()
    }

    fn id_of(outcome: &Outcome) -> String {
        outcome.value["id"].as_str().unwrap().to_owned()
    }
    fn expect_error(outcome: Result<Outcome, Error>, code: Code) {
        let Err(error) = outcome else {
            panic!("request unexpectedly succeeded")
        };
        assert_eq!(error.code, code);
    }

    #[test]
    fn organization_roles_agent_scope_cross_org_access_revocation_and_audit() {
        let root = State::bootstrap("Print studio".into(), 101, 100, false).unwrap();
        let first = root.organization;
        let mut state = root.state;
        assert!(state.authenticate(100, None).is_err());
        let second = id_of(&checked(
            &mut state,
            101,
            Command::CreateOrg {
                name: "Publication review".into(),
                owner_uid: 201,
                if_access: 0,
            },
        ));
        for (uid, role, rev) in [(102, Role::Editor, 1), (103, Role::Viewer, 2)] {
            checked(
                &mut state,
                101,
                Command::SetMember {
                    org: first.clone(),
                    uid,
                    role: Some(role),
                    if_access: rev,
                },
            );
        }
        let project = id_of(&checked(
            &mut state,
            102,
            Command::CreateProject {
                org: first.clone(),
                name: "Field report".into(),
                if_access: 3,
            },
        ));
        let hidden = id_of(&checked(
            &mut state,
            101,
            Command::CreateProject {
                org: first.clone(),
                name: "Unshared draft".into(),
                if_access: 4,
            },
        ));
        let editor = state.authenticate(102, None).unwrap();
        let viewer = state.authenticate(103, None).unwrap();
        let recipient = state.authenticate(201, None).unwrap();
        let publish = || Command::Publish {
            project: project.clone(),
            if_access: 5,
            if_head: "empty".into(),
            allow_history: true,
        };
        expect_error(
            state.execute(&viewer, publish(), Some(snapshot())),
            Code::Denied,
        );
        let delivered = state.execute(&editor, publish(), Some(snapshot())).unwrap();
        let head = delivered.value["head"]["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let checkout = |if_access| Command::Checkout {
            project: project.clone(),
            if_access,
            if_head: head.clone(),
        };
        assert!(
            state
                .execute(&viewer, checkout(5), None)
                .unwrap()
                .fetch
                .is_some()
        );
        expect_error(state.execute(&recipient, checkout(5), None), Code::Denied);
        let before = state.execute(&recipient, Command::List, None).unwrap();
        assert_eq!(before.value["projects"], json!([]));

        let grant = checked(
            &mut state,
            101,
            Command::GrantRead {
                project: project.clone(),
                org: second.clone(),
                uid: 201,
                if_access: 5,
            },
        );
        assert_eq!(grant.value["access_revision"], 6);
        let granted = state.execute(&recipient, checkout(6), None).unwrap();
        assert_eq!(granted.fetch.as_deref(), Some(snapshot().digest.as_str()));
        expect_error(
            state.execute(
                &recipient,
                Command::Compare {
                    project: hidden.clone(),
                },
                None,
            ),
            Code::Denied,
        );
        expect_error(
            state.execute(
                &recipient,
                Command::Publish {
                    project: project.clone(),
                    if_access: 6,
                    if_head: head.clone(),
                    allow_history: true,
                },
                Some(snapshot()),
            ),
            Code::Denied,
        );

        let issued = checked(
            &mut state,
            101,
            Command::IssueAgent {
                project: project.clone(),
                uid: 104,
                permission: Permission::Read,
                if_access: 6,
            },
        );
        let agent = issued.value["agent"].as_str().unwrap().to_owned();
        let secret = issued.secret.unwrap();
        assert!(state.authenticate(104, None).is_err());
        assert!(state.authenticate(102, Some(&secret)).is_err());
        let scoped = state.authenticate(104, Some(&secret)).unwrap();
        assert!(
            state
                .execute(&scoped, checkout(7), None)
                .unwrap()
                .fetch
                .is_some()
        );
        let listing = state.execute(&scoped, Command::List, None).unwrap();
        assert_eq!(listing.value["projects"].as_array().unwrap().len(), 1);
        expect_error(
            state.execute(&scoped, Command::Compare { project: hidden }, None),
            Code::Denied,
        );
        expect_error(
            state.execute(
                &scoped,
                Command::Publish {
                    project: project.clone(),
                    if_access: 7,
                    if_head: head.clone(),
                    allow_history: true,
                },
                Some(snapshot()),
            ),
            Code::Denied,
        );

        checked(
            &mut state,
            101,
            Command::RevokeRead {
                project: project.clone(),
                org: second.clone(),
                uid: 201,
                if_access: 7,
            },
        );
        expect_error(state.execute(&recipient, checkout(7), None), Code::Denied);
        expect_error(state.execute(&viewer, checkout(7), None), Code::Conflict);
        checked(
            &mut state,
            101,
            Command::RevokeAgent {
                project: project.clone(),
                agent,
                if_access: 8,
            },
        );
        assert!(state.authenticate(104, Some(&secret)).is_err());
        let audit = checked(
            &mut state,
            201,
            Command::Audit {
                org: second,
                after: 0,
            },
        );
        let events = audit.value["events"].as_array().unwrap();
        for operation in ["grant-read", "checkout", "revoke-read"] {
            assert!(
                events
                    .iter()
                    .any(|event| event["operation"] == operation && event["outcome"] == "allowed")
            );
        }
        let persisted = serde_json::to_string(&state).unwrap();
        assert!(!persisted.contains(&secret));
        let reopened: State = serde_json::from_str(&persisted).unwrap();
        reopened.validate(100).unwrap();
    }

    #[test]
    fn organization_capability_replaces_an_ambient_demo_role() {
        let root = State::bootstrap("Demo only".into(), 100, 100, true).unwrap();
        let org = root.organization;
        let mut state = root.state;
        let a = id_of(&checked(
            &mut state,
            100,
            Command::CreateProject {
                org: org.clone(),
                name: "Visible sheet".into(),
                if_access: 0,
            },
        ));
        let b = id_of(&checked(
            &mut state,
            100,
            Command::CreateProject {
                org,
                name: "Private sheet".into(),
                if_access: 1,
            },
        ));
        let issued = checked(
            &mut state,
            100,
            Command::IssueAgent {
                project: a,
                uid: 100,
                permission: Permission::Read,
                if_access: 2,
            },
        );
        let agent = state.authenticate(100, issued.secret.as_deref()).unwrap();
        let human = state.authenticate(100, None).unwrap();
        expect_error(
            state.execute(&agent, Command::Compare { project: b.clone() }, None),
            Code::Denied,
        );
        assert!(
            state
                .execute(&human, Command::Compare { project: b }, None)
                .is_ok()
        );
    }
}

#[cfg(test)]
mod revocation_tests {
    use super::*;

    #[test]
    fn removed_organization_members_cannot_reuse_old_agent_credentials_after_rejoining() {
        let initial = State::bootstrap("Demo studio".into(), 100, 100, true).unwrap();
        let mut state = initial.state;
        let admin = state.authenticate(100, None).unwrap();
        let org = initial.organization;
        let project = state
            .execute(
                &admin,
                Command::CreateProject {
                    org: org.clone(),
                    name: "Working copy".into(),
                    if_access: 0,
                },
                None,
            )
            .unwrap()
            .value["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let member = |role, if_access| Command::SetMember {
            org: org.clone(),
            uid: 101,
            role,
            if_access,
        };
        state
            .execute(&admin, member(Some(Role::Viewer), 1), None)
            .unwrap();
        let token = state
            .execute(
                &admin,
                Command::IssueAgent {
                    project: project.clone(),
                    uid: 101,
                    permission: Permission::Read,
                    if_access: 2,
                },
                None,
            )
            .unwrap()
            .secret
            .unwrap();
        let cached = state.authenticate(101, Some(&token)).unwrap();
        state.execute(&admin, member(None, 3), None).unwrap();
        assert!(state.authenticate(101, Some(&token)).is_err());
        assert!(
            state
                .execute(
                    &cached,
                    Command::Compare {
                        project: project.clone()
                    },
                    None
                )
                .is_err()
        );
        state
            .execute(&admin, member(Some(Role::Viewer), 4), None)
            .unwrap();
        assert!(state.authenticate(101, Some(&token)).is_err());
        assert!(state.authenticate(101, None).is_ok());
    }
}
