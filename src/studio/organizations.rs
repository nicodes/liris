use std::path::Path;

#[cfg(target_os = "linux")]
use liris::org::{Code, Error};
use liris::{ProjectFile, org::Command};
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, ApiResult, Reply, StatusCode, Studio, checked_title, decode, json_reply};

pub(super) struct Connection {
    #[cfg(target_os = "linux")]
    client: liris::org::Client,
}

impl Connection {
    pub(super) fn open(socket: &Path, service_uid: u32) -> ApiResult<Self> {
        #[cfg(target_os = "linux")]
        {
            Ok(Self {
                client: liris::org::Client::new(socket, service_uid).map_err(org_error)?,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (socket, service_uid);
            Err(ApiError::unavailable(
                "Organization access requires the Linux desktop editor",
            ))
        }
    }

    fn request(&self, command: Command, input: &[u8]) -> ApiResult<liris::org::Reply> {
        #[cfg(target_os = "linux")]
        {
            self.client.request(command, None, input).map_err(org_error)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (command, input);
            Err(ApiError::unavailable(
                "Organization access requires the Linux desktop editor",
            ))
        }
    }
}

pub(super) fn matches(endpoint: &str) -> bool {
    endpoint == "organizations" || endpoint.starts_with("organizations/")
}

pub(super) fn list(studio: &Studio, query: Option<&str>) -> ApiResult<Reply> {
    if query.is_some() {
        return Err(ApiError::invalid(
            "Organization listing takes no query options",
        ));
    }
    let result = configured(studio)?.request(Command::List, &[])?;
    Ok(json_reply(StatusCode::OK, result.value))
}

pub(super) struct Request {
    project: Option<String>,
    operation: Operation,
}

enum Operation {
    Compare,
    Checkout,
    Publish,
    GrantRead,
    RevokeRead,
    Audit,
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> Option<ApiResult<Self>> {
        let operation = match endpoint {
            "organizations/compare" => Operation::Compare,
            "organizations/checkout" => Operation::Checkout,
            "organizations/publish" => Operation::Publish,
            "organizations/grant-read" => Operation::GrantRead,
            "organizations/revoke-read" => Operation::RevokeRead,
            "organizations/audit" => Operation::Audit,
            _ => return None,
        };
        Some(if query.is_some() {
            Err(ApiError::invalid(
                "Organization requests take JSON and no query options",
            ))
        } else {
            Ok(Self {
                project: project.map(str::to_owned),
                operation,
            })
        })
    }

    pub(super) fn run(self, studio: &Studio, body: &[u8]) -> ApiResult<Reply> {
        let client = configured(studio)?;
        let result = match self.operation {
            Operation::Compare => {
                let request: Compare = decode(body, "Invalid organization comparison")?;
                let (_, path) = studio.map_project(self.project.as_deref())?;
                let local = ProjectFile::new(path).read().map_err(ApiError::edit)?;
                let reply = client.request(
                    Command::Compare {
                        project: request.project,
                    },
                    &[],
                )?;
                let artwork = local.shared_artwork_digest().map_err(ApiError::edit)?;
                let artwork_matches = reply.value["head"]["snapshot"]["artwork"]
                    .as_str()
                    .map(|shared| shared == artwork);
                json!({"remote":reply.value,"local_revision":local.revision,"local_artwork":artwork,"artwork_matches":artwork_matches})
            }
            Operation::Publish => {
                let request: Publish = decode(body, "Invalid organization publication")?;
                if !request.allow_history {
                    return Err(ApiError::new(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "Approve sharing current artwork, Undo/Redo history and their embedded assets. Named versions, revision comments and sync checkpoints stay local.",
                    ));
                }
                let (_, path) = studio.map_project(self.project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .export_shared_snapshot(request.if_revision)
                    .map_err(super::project_sync::error)?;
                client
                    .request(
                        Command::Publish {
                            project: request.project,
                            if_access: request.if_access,
                            if_head: request.if_head,
                            allow_history: request.allow_history,
                        },
                        &snapshot,
                    )?
                    .value
            }
            Operation::Checkout => {
                let request: Checkout = decode(body, "Invalid organization checkout")?;
                let reply = client.request(
                    Command::Checkout {
                        project: request.project,
                        if_access: request.if_access,
                        if_head: request.if_head,
                    },
                    &[],
                )?;
                let name = reply.value["name"].as_str().ok_or_else(|| {
                    ApiError::unavailable("The organization service did not provide a project name")
                })?;
                let project = studio
                    .library
                    .create_shared(checked_title(name)?, &reply.bytes)?;
                return Ok(json_reply(StatusCode::CREATED, json!(project)));
            }
            Operation::GrantRead | Operation::RevokeRead => {
                let request: Sharing = decode(body, "Invalid read sharing request")?;
                let command = if matches!(self.operation, Operation::GrantRead) {
                    Command::GrantRead {
                        project: request.project,
                        org: request.recipient_org,
                        uid: request.recipient_uid,
                        if_access: request.if_access,
                    }
                } else {
                    Command::RevokeRead {
                        project: request.project,
                        org: request.recipient_org,
                        uid: request.recipient_uid,
                        if_access: request.if_access,
                    }
                };
                client.request(command, &[])?.value
            }
            Operation::Audit => {
                let request: Audit = decode(body, "Invalid organization audit request")?;
                client
                    .request(
                        Command::Audit {
                            org: request.organization,
                            after: request.after,
                        },
                        &[],
                    )?
                    .value
            }
        };
        Ok(json_reply(StatusCode::OK, result))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compare {
    project: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    project: String,
    if_revision: u64,
    if_access: u64,
    if_head: String,
    allow_history: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkout {
    project: String,
    if_access: u64,
    if_head: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sharing {
    project: String,
    recipient_org: String,
    recipient_uid: u32,
    if_access: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Audit {
    organization: String,
    #[serde(default)]
    after: u64,
}

fn configured(studio: &Studio) -> ApiResult<&Connection> {
    studio.organizations.as_ref().ok_or_else(|| {
        ApiError::not_found("Organization access is disabled. Choose a trusted service when launching the desktop editor.")
    })
}

#[cfg(target_os = "linux")]
fn org_error(error: Error) -> ApiError {
    let status = match error.code {
        Code::Denied => StatusCode::FORBIDDEN,
        Code::Conflict => StatusCode::CONFLICT,
        Code::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        Code::Unavailable | Code::Corrupt => StatusCode::SERVICE_UNAVAILABLE,
    };
    ApiError::new(status, error)
}
