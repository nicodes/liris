use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::{File, Metadata, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Result, argument};

pub(crate) const VERB: &str = "inspect-vst3";
const MAX_METADATA: usize = 256 * 1024;
const MAX_MODULE: u64 = 128 * 1024 * 1024;
const MAX_CLASSES: usize = 256;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    (verb == VERB).then(|| {
        json!({
            "verb": VERB,
            "syntax": "liris audio inspect-vst3 BUNDLE.vst3",
            "arguments": [argument("bundle", "local-vst3-bundle-directory", true)],
            "options": [],
            "examples": ["liris audio inspect-vst3 ./Filter.vst3"],
            "scope": "Inspect a selected bundle's declared audio classes and module files. No system scan, factory validation or plug-in loading.",
            "limits": {"manifest_bytes": MAX_METADATA, "module_bytes": MAX_MODULE, "execution_module_bytes": 32 * 1024 * 1024, "classes": MAX_CLASSES},
            "processing": "On supported x86-64 GNU/Linux hosts, use process-plugin-bounce with the trusted module's explicit SHA-256 and class ID. On any platform, process the exported WAV in a trusted external host, then review and import the muted take."
        })
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ModuleInfo {
    name: Option<String>,
    version: Option<String>,
    classes: Vec<Class>,
}

#[derive(Deserialize, Serialize)]
struct Class {
    #[serde(rename(deserialize = "CID"))]
    class_id: String,
    #[serde(rename(deserialize = "Category"))]
    category: String,
    #[serde(rename(deserialize = "Name"))]
    name: String,
    #[serde(default, rename(deserialize = "Vendor"))]
    vendor: String,
    #[serde(default, rename(deserialize = "Version"))]
    version: String,
    #[serde(default, rename(deserialize = "SDKVersion"))]
    sdk_version: String,
    #[serde(default, rename(deserialize = "Sub Categories"))]
    sub_categories: Vec<String>,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) fn offline_module(path: &Path, class_id: &str) -> Result<PathBuf> {
    if path
        .extension()
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("vst3"))
    {
        return Err("Choose a local .vst3 bundle directory".into());
    }
    let contents = path.join("Contents");
    let resources = contents.join("Resources");
    let architecture = contents.join(TARGETS[0].directory);
    for directory in [path, &contents, &resources, &architecture] {
        if !check_directory(directory)? {
            return Err(
                "VST3 processing requires a standard Linux x86-64 bundle and moduleinfo.json"
                    .into(),
            );
        }
    }
    let manifest = inspect_manifest(&resources.join("moduleinfo.json"))?;
    if !manifest["classes"].as_array().is_some_and(|classes| {
        classes.iter().any(|class| {
            class["class_id"] == class_id
                && class["is_instrument"] == false
                && class["sub_categories"]
                    .as_array()
                    .is_some_and(|categories| categories.iter().any(|category| category == "Fx"))
        })
    }) {
        return Err(
            "The selected VST3 class ID must declare an audio effect in moduleinfo.json".into(),
        );
    }
    let mut executable = path
        .file_stem()
        .ok_or("VST3 bundle needs a filename")?
        .to_os_string();
    executable.push(TARGETS[0].suffix);
    Ok(architecture.join(executable))
}

impl Class {
    fn recognized(&self) -> bool {
        self.category == "Audio Module Class"
    }
}

pub(crate) fn inspect(args: &[String]) -> Result<Value> {
    let [path] = args else {
        return Err("Expected liris audio inspect-vst3 BUNDLE.vst3".into());
    };
    let path = Path::new(path);
    if path
        .extension()
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("vst3"))
    {
        return Err("Choose an explicit local .vst3 bundle directory".into());
    }
    let bundle_name = path.file_stem().ok_or("VST3 bundle needs a filename")?;
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("VST3 bundle needs a valid UTF-8 filename")?;
    check_directory(path)?
        .then_some(())
        .ok_or("VST3 bundle does not exist")?;
    let contents_path = path.join("Contents");
    let contents = check_directory(&contents_path)?;
    let manifest = if contents && check_directory(&contents_path.join("Resources"))? {
        inspect_manifest(&contents_path.join("Resources/moduleinfo.json"))?
    } else {
        json!({"status":"missing","classes":[]})
    };
    let mut modules = Vec::new();
    for target in TARGETS {
        let mut name = OsString::from(bundle_name);
        name.push(target.suffix);
        let relative = PathBuf::from("Contents").join(target.directory).join(name);
        let directory = contents_path.join(target.directory);
        let module = if contents && check_directory(&directory)? {
            inspect_module(&path.join(&relative), target)?
        } else {
            json!({"status":"missing"})
        };
        modules.push(json!({
            "platform": target.platform,
            "architecture": target.arch,
            "path": relative,
            "host": target.platform == std::env::consts::OS
                && (target.arch == std::env::consts::ARCH || target.arch == "universal"),
            "identity": module
        }));
    }
    Ok(json!({
        "bundle": filename,
        "manifest": manifest,
        "modules": modules,
        "loaded": false,
        "limitations": [
            "Class IDs and names come only from moduleinfo.json. Plug-in factories are never queried.",
            "Module reports check standard bundle paths and native file headers. Dependencies and loadability are not verified.",
            "Inspection reads modules up to 128 MiB. The isolated GNU/Linux process-plugin-bounce path executes modules up to 32 MiB and requires an explicitly trusted SHA-256 and class ID.",
            "On any platform, use a trusted external host with export-plugin-bounce, inspect-plugin-bounce and import-plugin-bounce to process and review a take."
        ]
    }))
}

fn inspect_manifest(path: &Path) -> Result<Value> {
    let Some(file) = open_regular(path)? else {
        return Ok(json!({"status":"missing","classes":[]}));
    };
    let mut bytes = Vec::new();
    file.take(MAX_METADATA as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(file_error)?;
    if bytes.len() > MAX_METADATA {
        return Err("VST3 moduleinfo.json exceeds its size limit".into());
    }
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let Some(info): Option<ModuleInfo> = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|source| serde_json::from_str(source).ok())
    else {
        return Ok(json!({"status":"invalid","sha256":digest,"classes":[]}));
    };
    let mut classes = Vec::new();
    let mut seen = BTreeSet::new();
    if info.classes.len() > MAX_CLASSES {
        return Err("VST3 moduleinfo.json exceeds its class limit".into());
    }
    for mut class in info.classes.into_iter().filter(Class::recognized) {
        if class.class_id.len() != 32
            || !class.class_id.bytes().all(|byte| byte.is_ascii_hexdigit())
            || class.name.trim().is_empty()
        {
            return Ok(json!({"status":"invalid","sha256":digest,"classes":[]}));
        }
        class.class_id.make_ascii_uppercase();
        if !seen.insert(class.class_id.clone()) {
            return Ok(json!({"status":"invalid","sha256":digest,"classes":[]}));
        }
        let is_instrument = class.sub_categories.iter().any(|item| item == "Instrument");
        let id = format!("vst3:{}", class.class_id);
        let mut declared = serde_json::to_value(class).map_err(|error| error.to_string())?;
        declared["id"] = json!(id);
        declared["is_instrument"] = json!(is_instrument);
        classes.push(declared);
    }
    Ok(json!({
        "status":"declared",
        "sha256":digest,
        "name":info.name,
        "version":info.version,
        "classes":classes
    }))
}

#[derive(Clone, Copy)]
struct Target {
    directory: &'static str,
    suffix: &'static str,
    platform: &'static str,
    arch: &'static str,
    machine: u16,
}

const TARGETS: [Target; 5] = [
    Target {
        directory: "x86_64-linux",
        suffix: ".so",
        platform: "linux",
        arch: "x86_64",
        machine: 62,
    },
    Target {
        directory: "aarch64-linux",
        suffix: ".so",
        platform: "linux",
        arch: "aarch64",
        machine: 183,
    },
    Target {
        directory: "x86_64-win",
        suffix: ".vst3",
        platform: "windows",
        arch: "x86_64",
        machine: 0x8664,
    },
    Target {
        directory: "arm64-win",
        suffix: ".vst3",
        platform: "windows",
        arch: "aarch64",
        machine: 0xaa64,
    },
    Target {
        directory: "MacOS",
        suffix: "",
        platform: "macos",
        arch: "universal",
        machine: 0,
    },
];

fn inspect_module(path: &Path, target: Target) -> Result<Value> {
    let Some(file) = open_regular(path)? else {
        return Ok(json!({"status":"missing"}));
    };
    let mut input = file.take(MAX_MODULE + 1);
    let mut digest = Sha256::new();
    let mut header = Vec::new();
    (&mut input)
        .take(4096)
        .read_to_end(&mut header)
        .map_err(file_error)?;
    digest.update(&header);
    let mut buffer = [0; 16 * 1024];
    let mut size = header.len() as u64;
    loop {
        let count = input.read(&mut buffer).map_err(file_error)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        digest.update(&buffer[..count]);
    }
    if size > MAX_MODULE {
        return Err("VST3 module exceeds its size limit".into());
    }
    let architectures = module_architectures(&header, target);
    let status = if !architectures.is_empty() {
        "recognized_header"
    } else {
        "incompatible_header"
    };
    Ok(json!({
        "status":status,
        "bytes":size,
        "sha256":format!("{:x}", digest.finalize()),
        "architectures":architectures,
        "host_architecture": target.platform == std::env::consts::OS
            && architectures.contains(&std::env::consts::ARCH),
    }))
}

fn module_architectures(bytes: &[u8], target: Target) -> Vec<&'static str> {
    let recognized = match target.platform {
        "linux" => {
            bytes.starts_with(b"\x7fELF\x02\x01\x01")
                && bytes.get(16..18) == Some(&[3, 0])
                && bytes.get(18..20) == Some(&target.machine.to_le_bytes())
        }
        "windows" if bytes.starts_with(b"MZ") => {
            let Some(offset) = bytes
                .get(60..64)
                .and_then(|value| value.try_into().ok())
                .map(u32::from_le_bytes)
            else {
                return Vec::new();
            };
            let start = offset as usize;
            let mut signature = *b"PE\0\0\0\0";
            signature[4..].copy_from_slice(&target.machine.to_le_bytes());
            bytes
                .get(start..)
                .is_some_and(|tail| tail.starts_with(&signature))
        }
        "macos" => return macho_architectures(bytes),
        _ => false,
    };
    if recognized {
        vec![target.arch]
    } else {
        Vec::new()
    }
}

fn macho_architectures(bytes: &[u8]) -> Vec<&'static str> {
    fn architecture(cpu: u32) -> Option<&'static str> {
        match cpu {
            0x0100_0007 => Some("x86_64"),
            0x0100_000c => Some("aarch64"),
            _ => None,
        }
    }
    let read = |offset: usize, endian: fn([u8; 4]) -> u32| {
        bytes
            .get(offset..offset + 4)
            .and_then(|bytes| bytes.try_into().ok())
            .map(endian)
    };
    match bytes.get(..4) {
        Some(b"\xcf\xfa\xed\xfe") => read(4, u32::from_le_bytes)
            .and_then(architecture)
            .into_iter()
            .collect(),
        Some(magic @ (b"\xca\xfe\xba\xbe" | b"\xca\xfe\xba\xbf")) => {
            let width = if magic[3] == 0xbf { 32 } else { 20 };
            let count = read(4, u32::from_be_bytes).unwrap_or(0).min(32) as usize;
            (0..count)
                .filter_map(|index| {
                    read(8 + width * index, u32::from_be_bytes).and_then(architecture)
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

fn ordinary(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    !metadata.file_type().is_symlink()
}

fn entry(path: &Path) -> Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(metadata) if ordinary(&metadata) => Ok(Some(metadata)),
        Ok(_) => Err("VST3 bundle entries must not be symbolic links or reparse points".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(file_error(error)),
    }
}

fn check_directory(path: &Path) -> Result<bool> {
    match entry(path)? {
        Some(metadata) if metadata.is_dir() => Ok(true),
        Some(_) => Err("VST3 bundle paths must be ordinary directories".into()),
        None => Ok(false),
    }
}

fn open_regular(path: &Path) -> Result<Option<File>> {
    let Some(metadata) = entry(path)? else {
        return Ok(None);
    };
    if !metadata.is_file() {
        return Err("VST3 module and metadata must be ordinary files".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).map_err(file_error)?;
    let metadata = file.metadata().map_err(file_error)?;
    if !metadata.is_file() || !ordinary(&metadata) {
        return Err("VST3 module and metadata must be ordinary files".into());
    }
    Ok(Some(file))
}

fn file_error(error: io::Error) -> String {
    format!("Cannot read the selected VST3 bundle: {error}")
}
