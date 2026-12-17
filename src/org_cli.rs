use serde_json::{Value, json};

use crate::Result;

const CLIENT_OPTIONS: &str = " --socket PATH --service-uid UID [--credential-file FILE|-]";
const CLIENT_EXAMPLE: &str = " --socket local/organization.sock --service-uid 12000";

// Each entry has the positional syntax and an example before common connection options.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("status", "", ""),
    (
        "init",
        " ROOT NAME OWNER_UID [--demo-same-uid true]",
        " private 'Field Studio' 12001",
    ),
    ("serve", " ROOT SOCKET", " private local/organization.sock"),
    ("list", "", ""),
    (
        "create-org",
        " NAME OWNER_UID --if-access N",
        " 'Review team' 12002 --if-access 0",
    ),
    (
        "set-member",
        " ORG UID editor|viewer|remove --if-access N",
        " ORG 12003 editor --if-access 1",
    ),
    (
        "create-project",
        " ORG NAME --if-access N",
        " ORG 'Field report' --if-access 2",
    ),
    ("compare", " PROJECT", " PROJECT"),
    (
        "publish",
        " PROJECT FILE --if-access N --if-head TOKEN|empty --if-revision N --allow-history true",
        " PROJECT report.json --if-access 3 --if-head empty --if-revision 1 --allow-history true",
    ),
    (
        "checkout",
        " PROJECT NEW_FILE --if-access N --if-head TOKEN",
        " PROJECT report-copy.json --if-access 3 --if-head TOKEN",
    ),
    (
        "issue-agent",
        " PROJECT UID read|publish --if-access N --credential-output NEW_FILE",
        " PROJECT 12004 read --if-access 3 --credential-output read.key",
    ),
    (
        "revoke-agent",
        " PROJECT AGENT --if-access N",
        " PROJECT AGENT --if-access 4",
    ),
    (
        "grant-read",
        " PROJECT RECIPIENT_ORG UID --if-access N",
        " PROJECT RECIPIENT_ORG 12002 --if-access 5",
    ),
    (
        "revoke-read",
        " PROJECT RECIPIENT_ORG UID --if-access N",
        " PROJECT RECIPIENT_ORG 12002 --if-access 6",
    ),
    ("audit", " ORG [--after N]", " ORG --after 0"),
];

const PUBLICATION: &str = "The service retains immutable native snapshots of current artwork, Undo/Redo history and their embedded assets. Named versions, revision comments and sync checkpoints stay local.";

fn describe(verb: &str) -> Result<Value> {
    let (_, arguments, example) = COMMANDS
        .iter()
        .find(|entry| entry.0 == verb)
        .ok_or("Unknown organization verb. Run liris org help.")?;
    let local = matches!(verb, "init" | "serve" | "status");
    let client = if local { "" } else { CLIENT_OPTIONS };
    let example_client = if local { "" } else { CLIENT_EXAMPLE };
    let options = if local {
        vec![]
    } else {
        vec![
            json!({"name":"--socket","type":"local-unix-socket","required":true}),
            json!({"name":"--service-uid","type":"numeric-os-uid","required":true}),
        ]
    };
    let mut description = json!({
        "verb":verb,
        "available":liris::org::AVAILABLE,
        "usage":format!("liris org {verb}{arguments}{client}"),
        "required_client_options":options,
        "examples":[format!("liris org {verb}{example}{example_client}")],
        "trust":"Use a private service-owned root and distinct client UIDs. Same-UID demo mode provides policy verification only."
    });
    if verb == "publish" {
        description["publication"] = json!(PUBLICATION);
    }
    Ok(description)
}

pub(crate) fn help() -> Value {
    let commands = COMMANDS
        .iter()
        .map(|(verb, arguments, _)| {
            let client = if matches!(*verb, "init" | "serve" | "status") {
                ""
            } else {
                CLIENT_OPTIONS
            };
            (
                verb.to_string(),
                json!(format!("liris org {verb}{arguments}{client}")),
            )
        })
        .collect::<serde_json::Map<String, Value>>();
    json!({
        "namespace":"org",
        "availability":liris::org::AVAILABLE,
        "transport":"Linux Unix-domain socket with verified kernel peer UID",
        "client_options":CLIENT_OPTIONS.trim(),
        "commands":commands,
        "describe":"liris org describe VERB",
        "publication":PUBLICATION,
        "checkout":"Creates a fresh native project with the published history. Existing files are refused.",
        "discovery":"Run liris org list with the selected socket and service UID to discover allowed organizations and projects.",
        "trust":"Production requires service-owned private storage and distinct client UIDs. Same-UID demo mode is policy validation only."
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    match args {
        [] => Ok(Some(help())),
        [verb] if matches!(verb.as_str(), "help" | "--help" | "-h") => Ok(Some(help())),
        [command, verb] if command == "describe" => describe(verb).map(Some),
        [verb, flag] if matches!(flag.as_str(), "--help" | "-h") => describe(verb).map(Some),
        [command, ..] if command == "describe" => Err("Expected liris org describe VERB".into()),
        [verb] if verb == "status" => Ok(Some(
            json!({"available":liris::org::AVAILABLE,"transport":"local-unix-socket"}),
        )),
        #[cfg(target_os = "linux")]
        _ => linux::run(args),
        #[cfg(not(target_os = "linux"))]
        _ => Err("Local organization access is available on Linux".into()),
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        collections::BTreeMap,
        fs::{self, File},
        io::{self, Read, Write},
        os::unix::fs::{MetadataExt, OpenOptionsExt},
        path::Path,
    };

    use liris::{
        ProjectFile,
        org::{self, Client, Command, Permission, Role},
    };
    use serde_json::{Value, json};
    use zeroize::Zeroizing;

    use crate::Result;

    pub(super) fn run(args: &[String]) -> Result<Option<Value>> {
        let (verb, args) = args
            .split_first()
            .ok_or("Expected an organization command")?;
        let start = args
            .iter()
            .position(|arg| arg.starts_with("--"))
            .unwrap_or(args.len());
        let (positions, options) = args.split_at(start);
        let mut flags = Flags::read(options)?;
        if verb == "init" {
            let [root, name, uid] = positions else {
                return Err("Expected init ROOT NAME OWNER_UID".into());
            };
            let demo = flags.boolean("--demo-same-uid")?;
            flags.finish()?;
            return org::init(
                Path::new(root),
                name.clone(),
                parse(uid, "owner UID")?,
                demo,
            )
            .map(Some)
            .map_err(|error| error.to_string());
        }
        if verb == "serve" {
            let [root, socket] = positions else {
                return Err("Expected serve ROOT SOCKET".into());
            };
            flags.finish()?;
            return org::serve(Path::new(root), Path::new(socket), |ready| {
                let mut stdout = io::stdout().lock();
                serde_json::to_writer(&mut stdout, &ready)
                    .map_err(|_| transport_error("Cannot write service readiness"))?;
                writeln!(stdout)
                    .and_then(|_| stdout.flush())
                    .map_err(|_| transport_error("Cannot write service readiness"))
            })
            .map(|()| None)
            .map_err(|error| error.to_string());
        }
        let socket = flags.require("--socket")?;
        let service_uid = flags.number("--service-uid")?;
        let credential = flags
            .take("--credential-file")
            .map(read_credential)
            .transpose()?;
        let mut file = None;
        let mut output = None;
        let mut credential_output = None;
        let mut input = Vec::new();
        let command = match (verb.as_str(), positions) {
            ("list", []) => Command::List,
            ("create-org", [name, uid]) => Command::CreateOrg {
                name: name.to_owned(),
                owner_uid: parse(uid, "owner UID")?,
                if_access: flags.access()?,
            },
            ("set-member", [org, uid, role]) => Command::SetMember {
                org: org.to_owned(),
                uid: parse(uid, "member UID")?,
                if_access: flags.access()?,
                role: match role.as_str() {
                    "editor" => Some(Role::Editor),
                    "viewer" => Some(Role::Viewer),
                    "remove" => None,
                    _ => return Err("Choose editor, viewer or remove".into()),
                },
            },
            ("create-project", [org, name]) => Command::CreateProject {
                org: org.to_owned(),
                name: name.to_owned(),
                if_access: flags.access()?,
            },
            ("compare", [project]) => Command::Compare {
                project: project.to_owned(),
            },
            ("publish", [project, source]) => {
                let approve = flags.boolean("--allow-history")?;
                if !approve {
                    return Err("Use --allow-history true to approve sharing current artwork, Undo/Redo history and their embedded assets. Named versions, revision comments and sync checkpoints stay local.".into());
                }
                file = Some((source, flags.number("--if-revision")?));
                Command::Publish {
                    project: project.to_owned(),
                    if_access: flags.access()?,
                    if_head: flags.require("--if-head")?.to_owned(),
                    allow_history: approve,
                }
            }
            ("checkout", [project, target]) => {
                output = Some(ProjectFile::new(target));
                Command::Checkout {
                    project: project.to_owned(),
                    if_access: flags.access()?,
                    if_head: flags.require("--if-head")?.to_owned(),
                }
            }
            ("issue-agent", [project, uid, permission]) => {
                let path = Path::new(flags.require("--credential-output")?);
                if path.as_os_str() == "-" {
                    return Err("Choose a new private credential file".into());
                }
                require_absent(path)?;
                credential_output = Some(path);
                Command::IssueAgent {
                    project: project.to_owned(),
                    uid: parse(uid, "agent UID")?,
                    if_access: flags.access()?,
                    permission: match permission.as_str() {
                        "read" => Permission::Read,
                        "publish" => Permission::Publish,
                        _ => return Err("Choose read or publish".into()),
                    },
                }
            }
            ("revoke-agent", [project, agent]) => Command::RevokeAgent {
                project: project.to_owned(),
                agent: agent.to_owned(),
                if_access: flags.access()?,
            },
            ("grant-read" | "revoke-read", [project, org, uid]) => {
                let project = project.to_owned();
                let org = org.to_owned();
                let uid = parse(uid, "recipient UID")?;
                let if_access = flags.access()?;
                if verb == "grant-read" {
                    Command::GrantRead {
                        project,
                        org,
                        uid,
                        if_access,
                    }
                } else {
                    Command::RevokeRead {
                        project,
                        org,
                        uid,
                        if_access,
                    }
                }
            }
            ("audit", [org]) => Command::Audit {
                org: org.to_owned(),
                after: flags
                    .take("--after")
                    .map_or(Ok(0), |n| parse(n, "audit cursor"))?,
            },
            _ => return Err("Invalid organization command arguments. Run liris org help.".into()),
        };
        flags.finish()?;
        if let Some((path, revision)) = file {
            input = ProjectFile::new(path)
                .export_shared_snapshot(revision)
                .map_err(|error| error.to_string())?;
        }
        if let Some(file) = &output {
            file.check_new_destination()
                .map_err(|error| error.to_string())?;
        }
        let client = Client::new(socket, service_uid).map_err(|error| error.to_string())?;
        let reply = client
            .request(command, credential.as_deref().map(String::as_str), &input)
            .map_err(|error| error.to_string())?;
        let mut value = reply.value;
        if let Some(file) = output {
            let checkout = file
                .checkout_shared_snapshot(&reply.bytes)
                .map_err(|error| error.to_string())?;
            value["local_revision"] = json!(checkout.revision);
        }
        if let Some(path) = credential_output {
            let bytes = Zeroizing::new(reply.bytes);
            match write_credential(path, &bytes) {
                Ok(()) => value["credential_saved"] = json!(true),
                Err(_) => {
                    value["credential_saved"] = json!(false);
                    value["warning"] = json!(
                        "The agent was issued, but its credential file could not be saved. Revoke this agent before issuing another."
                    );
                }
            }
        }
        Ok(Some(value))
    }

    struct Flags<'a>(BTreeMap<&'a str, &'a str>);

    impl<'a> Flags<'a> {
        fn read(values: &'a [String]) -> Result<Self> {
            if !values.len().is_multiple_of(2) {
                return Err("Options require values".into());
            }
            let mut flags = BTreeMap::new();
            for pair in values.chunks_exact(2) {
                if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
                    return Err(format!("Repeated option {}", pair[0]));
                }
            }
            Ok(Self(flags))
        }

        fn take(&mut self, name: &str) -> Option<&'a str> {
            self.0.remove(name)
        }
        fn require(&mut self, name: &str) -> Result<&'a str> {
            self.take(name).ok_or_else(|| format!("Specify {name}"))
        }
        fn number<T: std::str::FromStr>(&mut self, name: &str) -> Result<T> {
            parse(self.require(name)?, name)
        }
        fn access(&mut self) -> Result<u64> {
            self.number("--if-access")
        }
        fn boolean(&mut self, name: &str) -> Result<bool> {
            match self.take(name) {
                None => Ok(false),
                Some("true") => Ok(true),
                Some(_) => Err(format!("Expected {name} true")),
            }
        }
        fn finish(self) -> Result<()> {
            if let Some(name) = self.0.keys().next() {
                return Err(format!("Unexpected option {name}"));
            }
            Ok(())
        }
    }

    fn parse<T: std::str::FromStr>(value: &str, label: &str) -> Result<T> {
        value.parse().map_err(|_| format!("Invalid {label}"))
    }

    fn read_credential(path: &str) -> Result<Zeroizing<String>> {
        let mut credential = Zeroizing::new(String::new());
        if path == "-" {
            io::stdin()
                .lock()
                .take(129)
                .read_to_string(&mut credential)
                .map_err(|_| "Cannot read agent credential from stdin")?;
        } else {
            let metadata =
                fs::symlink_metadata(path).map_err(|_| "Cannot inspect agent credential")?;
            // SAFETY: geteuid takes no arguments or pointers.
            let uid = unsafe { libc::geteuid() };
            if !metadata.is_file() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
                return Err("Use an owned regular credential file with private permissions".into());
            }
            let file = File::open(path).map_err(|_| "Cannot open agent credential")?;
            let opened = file
                .metadata()
                .map_err(|_| "Cannot inspect agent credential")?;
            if (metadata.dev(), metadata.ino()) != (opened.dev(), opened.ino()) {
                return Err("The credential file changed during opening".into());
            }
            file.take(129)
                .read_to_string(&mut credential)
                .map_err(|_| "Cannot read agent credential")?;
        }
        if credential.ends_with('\n') {
            credential.pop();
        }
        if !valid_credential(credential.as_bytes()) {
            return Err("Invalid agent credential".into());
        }
        Ok(credential)
    }

    fn valid_credential(bytes: &[u8]) -> bool {
        bytes.len() == 64
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
    }

    fn require_absent(path: &Path) -> Result<()> {
        match path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            _ => Err("Choose an unused credential filename".into()),
        }
    }

    fn write_credential(path: &Path, bytes: &[u8]) -> io::Result<()> {
        if !valid_credential(bytes) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid credential response",
            ));
        }
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn transport_error(error: &str) -> org::Error {
        org::Error {
            code: org::Code::Unavailable,
            error: error.to_owned(),
        }
    }
}
