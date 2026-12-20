use std::{collections::BTreeSet, io::Write};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{Document, LayerCompReport, check_locks};
use crate::{
    JPEG_DEFAULT_QUALITY, bounded_output::LimitedOutput, png_render::PngPlan, valid_layer_id,
};

/// Maximum aggregate image data or ZIP size for a Layer Comp export.
pub const LAYER_COMP_EXPORT_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum sum of output pixels over a selected composition set.
pub const LAYER_COMP_EXPORT_MAX_PIXELS: u64 = 72_000_000;
const MAX_FILENAME_BYTES: usize = 216;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
/// Raster formats for flattened Layer Comp exports.
pub enum LayerCompImageFormat {
    /// PNG with transparency.
    #[default]
    Png,
    /// JPEG with the normal Photo JPEG background.
    Jpeg,
}

impl LayerCompImageFormat {
    /// Portable filename extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// Selects and names a set of flattened Layer Comp images.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayerCompExportOptions {
    /// Explicit composition IDs in any order. Images use original panel order.
    pub ids: Option<Vec<String>>,
    /// Select the last applied composition.
    pub active_only: bool,
    /// Raster format for every image.
    pub format: LayerCompImageFormat,
    /// Optional filename prefix, defaulting to the project's filename stem.
    pub prefix: Option<String>,
    /// Include the original zero-based panel index in each filename.
    pub index: bool,
    /// Append a nonblank composition comment to the filename.
    pub comments: bool,
    /// JPEG quality from 1 through 100.
    pub quality: Option<u8>,
}

impl Default for LayerCompExportOptions {
    fn default() -> Self {
        Self {
            ids: None,
            active_only: false,
            format: LayerCompImageFormat::Png,
            prefix: None,
            index: true,
            comments: true,
            quality: None,
        }
    }
}

/// A planned image with its safe filename and composition diagnostics.
#[derive(Debug, Serialize)]
pub struct LayerCompExportEntry {
    /// Stable composition ID.
    pub id: String,
    /// Composition's zero-based panel index.
    pub index: usize,
    /// Flat portable filename used for this image in all destinations.
    pub filename: String,
    /// Missing, skipped and locked objects in the proposed composition.
    pub report: LayerCompReport,
}

impl Document {
    /// Plans export names and diagnostics without rendering or changing the project.
    pub fn plan_layer_comp_export(
        &self,
        options: &LayerCompExportOptions,
        project_stem: &str,
    ) -> Result<Vec<LayerCompExportEntry>, String> {
        let set = &self.layer_comps;
        if options.active_only && options.ids.is_some() {
            return Err("choose explicit Layer Comp IDs or the last applied comp".into());
        }
        if options.quality.is_some_and(|quality| {
            matches!(options.format, LayerCompImageFormat::Png) || !(1..=100).contains(&quality)
        }) {
            return Err("quality requires JPEG and an integer from 1 to 100".into());
        }
        let selection = if let Some(ids) = &options.ids {
            let unique: BTreeSet<_> = ids.iter().collect();
            if ids.is_empty() || unique.len() != ids.len() || ids.len() > super::MAX_COMPS {
                return Err("select a nonempty set of unique Layer Comp IDs".into());
            }
            for id in ids {
                if !valid_layer_id(id) {
                    return Err(format!("invalid Layer Comp ID {id:?}"));
                }
                set.index(id)?;
            }
            Some(unique)
        } else if options.active_only {
            Some(BTreeSet::from([set
                .active
                .as_ref()
                .ok_or("there is no last applied Layer Comp")?]))
        } else {
            None
        };

        let prefix = component(options.prefix.as_deref().unwrap_or(project_stem), false);
        let mut names = BTreeSet::new();
        let mut plan = Vec::new();
        for (index, comp) in set
            .comps
            .iter()
            .enumerate()
            .filter(|(_, comp)| selection.as_ref().is_none_or(|ids| ids.contains(&comp.id)))
        {
            let filename = export_name(&prefix, index, &comp.name, &comp.comment, options);
            // Normalization and case folding are checked even on a case-sensitive host.
            let key = filename
                .nfkc()
                .flat_map(char::to_uppercase)
                .nfc()
                .collect::<String>();
            if !names.insert(key) {
                return Err(format!(
                    "Layer Comp export filename collision: {filename:?}; enable indexes or rename a composition"
                ));
            }
            plan.push(LayerCompExportEntry {
                id: comp.id.clone(),
                index,
                filename,
                report: self.preview_layer_comp(Some(&comp.id))?,
            });
        }
        if plan.is_empty() {
            return Err("there are no saved Layer Comps to export".into());
        }
        let pixels = PngPlan::new(self, None, 1, None)?.pixels;
        if pixels * plan.len() as u64 > LAYER_COMP_EXPORT_MAX_PIXELS {
            return Err(format!(
                "Layer Comp export exceeds {LAYER_COMP_EXPORT_MAX_PIXELS} rendered pixels"
            ));
        }
        Ok(plan)
    }

    pub(crate) fn render_planned_layer_comp(
        &self,
        entry: &LayerCompExportEntry,
        options: &LayerCompExportOptions,
    ) -> Result<Vec<u8>, String> {
        let view = self.layer_comp_projection(Some(&entry.id))?;
        match options.format {
            LayerCompImageFormat::Png => view.render_png(None, 1, None),
            LayerCompImageFormat::Jpeg => view.render_jpeg(
                None,
                1,
                None,
                options.quality.unwrap_or(JPEG_DEFAULT_QUALITY),
            ),
        }
    }

    /// Returns one export image and its planned name from a single project state.
    pub fn export_layer_comp_image(
        &self,
        options: &LayerCompExportOptions,
        project_stem: &str,
    ) -> Result<(LayerCompExportEntry, Vec<u8>), String> {
        let mut plan = self.plan_layer_comp_export(options, project_stem)?;
        if plan.len() != 1 {
            return Err("select exactly one Layer Comp for an individual download".into());
        }
        let entry = plan.pop().expect("one planned image");
        let bytes = self.render_planned_layer_comp(&entry, options)?;
        Ok((entry, bytes))
    }

    /// Exports a bounded ZIP of Layer Comp images, leaving the working project untouched.
    pub fn export_layer_comp_zip(
        &self,
        options: &LayerCompExportOptions,
        project_stem: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let plan = self.plan_layer_comp_export(options, project_stem)?;
        for entry in &plan {
            check_locks(&entry.report)?;
        }
        let mut zip = ZipWriter::new_stream(LimitedOutput::new(
            LAYER_COMP_EXPORT_MAX_BYTES,
            "Layer Comp ZIP",
        ));
        let entry_options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        for entry in plan {
            if cancelled() {
                return Err("Layer Comp export cancelled".into());
            }
            let bytes = self.render_planned_layer_comp(&entry, options)?;
            if cancelled() {
                return Err("Layer Comp export cancelled".into());
            }
            zip.start_file(&entry.filename, entry_options)
                .and_then(|()| zip.write_all(&bytes).map_err(Into::into))
                .map_err(|error| format!("cannot write Layer Comp ZIP: {error}"))?;
        }
        zip.finish()
            .map(|output| output.into_inner().bytes)
            .map_err(|error| format!("cannot finish Layer Comp ZIP: {error}"))
    }
}

fn component(text: &str, hyphens: bool) -> String {
    let cleaned: String = text.trim().nfc().map(|ch| {
        if hyphens && ch.is_whitespace() {
            '-'
        } else if ch.is_control()
            || matches!(ch, '/' | '\\' | ':' | '"' | '?' | '*' | '<' | '>' | '|' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            '_'
        } else {
            ch
        }
    }).collect();
    cleaned.trim_matches(['.', ' ']).to_owned()
}

fn trim_to(text: &mut String, bytes: usize) {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

fn export_name(
    prefix: &str,
    index: usize,
    name: &str,
    comment: &str,
    options: &LayerCompExportOptions,
) -> String {
    let hyphens = matches!(options.format, LayerCompImageFormat::Png);
    let extension = options.format.extension();
    let mut front = if prefix.is_empty() {
        "Compositions".into()
    } else {
        prefix.to_owned()
    };
    let index = if options.index {
        format!("_{index:04}")
    } else {
        String::new()
    };
    let mut name = component(name, hyphens);
    if name.is_empty() {
        name = "Composition".into();
    }
    let mut comment = if options.comments {
        component(comment, hyphens)
    } else {
        String::new()
    };
    let remaining = MAX_FILENAME_BYTES - index.len() - extension.len() - 4;
    // Keep the panel index and extension. Sacrifice comment bytes first.
    trim_to(
        &mut comment,
        remaining.saturating_sub(front.len() + name.len()),
    );
    trim_to(
        &mut name,
        remaining.saturating_sub(front.len() + comment.len()).max(1),
    );
    if name.is_empty() {
        name = "_".into();
    }
    trim_to(
        &mut front,
        remaining.saturating_sub(name.len() + comment.len()),
    );
    let suffix = if comment.is_empty() {
        String::new()
    } else {
        format!("_{comment}")
    };
    let candidate = format!("{front}{index}_{name}{suffix}.{extension}");
    let stem = candidate
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|port| {
            matches!(
                port,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    {
        format!("_{candidate}")
    } else {
        candidate
    }
}
