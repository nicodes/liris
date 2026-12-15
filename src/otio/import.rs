mod timeline;

use crate::{
    Document,
    interchange::{
        decode::{Edit, Sources},
        package::{Format, Package},
    },
};

impl Document {
    /// Opens an OTIO package as a new editable document with embedded media.
    pub fn from_otio(bytes: &[u8]) -> Result<Self, String> {
        Self::otio_zip(Package::open(bytes)?)
    }

    pub(crate) fn otio_zip(mut package: Package<'_>) -> Result<Self, String> {
        if package.format != Format::Otio {
            return Err("ZIP does not contain a root timeline.otio".into());
        }
        let json = package.read("timeline.otio", 8 * 1024 * 1024)?;
        let timeline =
            serde_json::from_slice(&json).map_err(|error| format!("invalid OTIO JSON: {error}"))?;
        let refs = timeline::media_references(&timeline)?;
        let sources = Sources::load(&mut package, refs)?;
        let edit = Edit::read_otio(
            &timeline,
            sources.dimensions,
            sources.fps,
            sources.audio_rate,
        )?;
        sources.assemble(&edit)
    }
}
