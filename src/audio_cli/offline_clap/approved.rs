//! Pinned local effect selection for isolated offline jobs.
use std::{collections::BTreeMap, path::PathBuf};

use liris::{
    ProjectFile,
    plugin_bounce::{PluginBounceAudition, ReviewedPluginBounce},
};
use serde::Deserialize;

use super::{Format, Job, parameter_catalog, process_cancellable, selection};
use crate::Result;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    label: String,
    format: Format,
    path: PathBuf,
    effect: String,
    sha256: String,
}

pub(crate) struct ApprovedEffect {
    label: String,
    format: Format,
    path: PathBuf,
    effect: String,
    digest: String,
}

impl ApprovedEffect {
    pub(crate) fn read(path: &str) -> Result<Self> {
        let bytes = super::read(path, 8192)?;
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let manifest: Manifest = serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid approved effect manifest: {error}"))?;
        if manifest.version != 1
            || manifest.label.trim().is_empty()
            || manifest.label.len() > 100
            || manifest.label.chars().any(char::is_control)
            || !manifest.path.is_absolute()
        {
            return Err(
                "Use a version 1 approval with a short label and an absolute module or bundle path"
                    .into(),
            );
        }
        let (path_flag, id_flag) = match manifest.format {
            Format::Clap => ("--clap", "--effect"),
            Format::Vst3 => ("--vst3", "--class-id"),
        };
        let path_text = manifest
            .path
            .to_str()
            .ok_or("Expected a UTF-8 plug-in path")?;
        let (_, _, effect, _) = selection(BTreeMap::from([
            (path_flag, path_text),
            (id_flag, manifest.effect.as_str()),
            ("--sha256", manifest.sha256.as_str()),
            ("--execute", "true"),
        ]))?;
        Ok(Self {
            label: manifest.label,
            format: manifest.format,
            path: manifest.path,
            effect,
            digest: manifest.sha256,
        })
    }

    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn format(&self) -> &'static str {
        self.format.name()
    }

    pub(crate) fn parameters(&self, cancelled: &dyn Fn() -> bool) -> Result<serde_json::Value> {
        parameter_catalog(
            self.format,
            &self.path,
            &self.digest,
            &self.effect,
            cancelled,
        )
    }

    pub(crate) fn verify_automation(&self, request: &ReviewedPluginBounce) -> Result<()> {
        if request.automation().is_some_and(|doc| {
            doc.format != self.format
                || doc.effect != self.effect
                || doc.plugin_sha256 != self.digest
        }) {
            return Err("Request automation does not match the approved effect".into());
        }
        Ok(())
    }

    pub(crate) fn audition(
        &self,
        project: &ProjectFile,
        packet: &[u8],
        revision: u64,
        from: u32,
        to: Option<u32>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PluginBounceAudition> {
        let initial = project.read().map_err(|error| error.to_string())?;
        if initial.revision != revision {
            return Err("The saved project revision changed".into());
        }
        let reviewed = ReviewedPluginBounce::read(packet, &initial.document, revision)?;
        let (dry, rate, frames) = reviewed.audio();
        reviewed.check_audition_window(from, to)?;
        self.verify_automation(&reviewed)?;
        let automation = reviewed.automation();
        let wet = process_cancellable(
            self.format,
            &self.path,
            &self.digest,
            &self.effect,
            Job::Bounce {
                audio: (dry, rate, frames),
                bypass: false,
                automation,
            },
            cancelled,
        )?;
        if cancelled() {
            return Err("Offline plug-in render cancelled".into());
        }
        let current = project.read().map_err(|error| error.to_string())?;
        reviewed.check_source(&current.document, current.revision)?;
        reviewed.audition(&wet, from, to)
    }
}

pub(crate) fn supported() -> bool {
    cfg!(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_env = "gnu"
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plugin_render_approval_is_local_pinned_and_strict() {
        let mut json = json!({
            "version":1,"label":"Fixture gain","format":"clap","path":"/trusted/effect.clap",
            "effect":"org.liris.fixture.gain","sha256":"a".repeat(64),
        });
        let approved = ApprovedEffect::parse(&serde_json::to_vec(&json).unwrap()).unwrap();
        assert_eq!(approved.label(), "Fixture gain");
        assert_eq!(approved.format(), "CLAP");
        for (key, invalid) in [
            ("version", json!(2)),
            ("path", json!("effect.clap")),
            ("path", json!("/trusted/effect.so")),
            ("sha256", json!("A".repeat(64))),
            ("effect", json!("")),
            (
                "label",
                json!(
                    "line
feed"
                ),
            ),
            ("unrecognized", json!(true)),
        ] {
            let previous = json
                .as_object_mut()
                .unwrap()
                .insert(key.to_owned(), invalid);
            assert!(
                ApprovedEffect::parse(&serde_json::to_vec(&json).unwrap()).is_err(),
                "{key}"
            );
            if let Some(previous) = previous {
                json[key] = previous;
            } else {
                json.as_object_mut().unwrap().remove(key);
            }
        }
    }
}
