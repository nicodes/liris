use std::collections::HashSet;

use roxmltree::{Node, ParsingOptions};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Flag, Label, PhotoImportWork, SetPhoto, bounded_list, check_id, development::Development,
};
use crate::{Document, PhotoDevelopmentEdit, present};

pub const PHOTO_XMP_MAX_BYTES: usize = 256 * 1024;
pub const PHOTO_XMP_MAX_TARGETS: usize = 128;
const MAX_BATCH_PACKETS: usize = 16;
const MAX_BATCH_BYTES: usize = 4 * PHOTO_XMP_MAX_BYTES;
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
const LC: &str = "http://ns.lightcraft.app/lc/1.0/";

/// Which fields from an XMP packet to apply.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoXmpScope {
    #[default]
    All,
    Metadata,
    Development,
}

/// One XMP packet and the library photos it should update.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoXmpEdit {
    #[serde(deserialize_with = "targets")]
    ids: Vec<String>,
    xmp: String,
    #[serde(default)]
    scope: PhotoXmpScope,
}

fn targets<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, PHOTO_XMP_MAX_TARGETS>(d)
}

#[derive(Default, Serialize)]
struct Metadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<Label>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flag: Option<Flag>,
}

impl Metadata {
    fn is_empty(&self) -> bool {
        self.rating.is_none() && self.label.is_none() && self.flag.is_none()
    }
}

#[derive(Default, Serialize)]
struct Controls {
    #[serde(skip_serializing_if = "Option::is_none")]
    exposure: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tint: Option<f64>,
}

impl Controls {
    fn is_empty(&self) -> bool {
        self.exposure.is_none() && self.temperature.is_none() && self.tint.is_none()
    }
}

struct Packet {
    metadata: Metadata,
    development: Controls,
}

#[derive(Default)]
struct Fields {
    rating: Option<String>,
    label: Option<String>,
    flag: Option<String>,
    exposure: Option<String>,
    legacy_exposure: Option<String>,
    white_balance: Option<String>,
    temperature: Option<String>,
    tint: Option<String>,
    native: Option<String>,
}

impl Fields {
    fn get(&mut self, namespace: Option<&str>, name: &str) -> Option<&mut Option<String>> {
        Some(match (namespace?, name) {
            (XMP, "Rating") => &mut self.rating,
            (XMP, "Label") => &mut self.label,
            (LC, "flag") => &mut self.flag,
            (CRS, "Exposure2012") => &mut self.exposure,
            (CRS, "Exposure") => &mut self.legacy_exposure,
            (CRS, "WhiteBalance") => &mut self.white_balance,
            (CRS, "Temperature") => &mut self.temperature,
            (CRS, "Tint") => &mut self.tint,
            (LC, "settings") => &mut self.native,
            _ => return None,
        })
    }

    fn metadata(&self) -> Result<Metadata, String> {
        let mut flag = match self.flag.as_deref().map(str::to_ascii_lowercase).as_deref() {
            None => None,
            Some("none") => Some(Flag::None),
            Some("pick") => Some(Flag::Pick),
            Some("reject") => Some(Flag::Reject),
            _ => return Err("XMP flag must be pick, reject or none".into()),
        };
        let rating = match parse::<i8>(self.rating.as_deref(), "rating")? {
            Some(-1) => {
                if flag.is_some_and(|flag| flag != Flag::Reject) {
                    return Err("XMP reject rating contradicts the explicit flag".into());
                }
                flag = Some(Flag::Reject);
                Some(0)
            }
            Some(n @ 0..=5) => Some(n as u8),
            None => None,
            _ => return Err("XMP rating must be an integer from -1 to 5".into()),
        };
        let label = match self
            .label
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None | Some("") => None,
            Some("none") => Some(Label::None),
            Some("red") => Some(Label::Red),
            Some("yellow") => Some(Label::Yellow),
            Some("green") => Some(Label::Green),
            Some("blue") => Some(Label::Blue),
            Some("purple") => Some(Label::Purple),
            _ => return Err("XMP label must be Red, Yellow, Green, Blue, Purple or None".into()),
        };
        Ok(Metadata {
            rating,
            label,
            flag,
        })
    }

    fn development(&self) -> Result<Controls, String> {
        let native: Native = self
            .native
            .as_deref()
            .map(|text| {
                let mut decoder = serde_json::Deserializer::from_str(text);
                let native = required_object(&mut decoder)?;
                decoder.end()?;
                Ok::<_, serde_json::Error>(native)
            })
            .transpose()
            .map_err(|_| "invalid XMP native settings JSON")?
            .unwrap_or_default();
        let light = native.light.unwrap_or_default();
        let wb = native.wb.unwrap_or_default();
        let mode = wb.mode.as_deref().or(self.white_balance.as_deref());
        let as_shot = match mode {
            None => false,
            Some(mode) if mode.eq_ignore_ascii_case("custom") => false,
            Some(mode)
                if mode.eq_ignore_ascii_case("as shot") || mode.eq_ignore_ascii_case("asShot") =>
            {
                true
            }
            _ => {
                return Err(
                    "unsupported XMP white balance mode; use metadata scope to apply only metadata"
                        .into(),
                );
            }
        };
        if wb
            .scale
            .as_deref()
            .is_some_and(|value| !value.eq_ignore_ascii_case("kelvin"))
        {
            return Err(
                "unsupported XMP white balance scale; use metadata scope to apply only metadata"
                    .into(),
            );
        }
        let standard_exposure = parse(self.exposure.as_deref(), "exposure")?;
        let legacy_exposure = parse(self.legacy_exposure.as_deref(), "legacy exposure")?;
        let standard_temp = temperature(parse(self.temperature.as_deref(), "temperature")?)?;
        let native_temp = temperature(wb.temp)?;
        let standard_tint = parse(self.tint.as_deref(), "tint")?;
        for exposure in [standard_exposure, legacy_exposure, light.exposure]
            .into_iter()
            .flatten()
        {
            Development {
                exposure,
                ..Development::NEUTRAL
            }
            .validate()?;
        }
        for tint in [standard_tint, wb.tint].into_iter().flatten() {
            Development {
                tint,
                ..Development::NEUTRAL
            }
            .validate()?;
        }
        let exposure = light.exposure.or(standard_exposure).or(legacy_exposure);
        let temperature = if as_shot {
            Some(Development::NEUTRAL.temperature)
        } else {
            native_temp.or(standard_temp)
        };
        let tint = if as_shot {
            Some(Development::NEUTRAL.tint)
        } else {
            wb.tint.or(standard_tint)
        };
        Ok(Controls {
            exposure,
            temperature,
            tint,
        })
    }
}

#[derive(Default, Deserialize)]
struct Native {
    #[serde(default, deserialize_with = "optional_object")]
    light: Option<Light>,
    #[serde(default, deserialize_with = "optional_object")]
    wb: Option<WhiteBalance>,
}

#[derive(Default, Deserialize)]
struct Light {
    #[serde(default, deserialize_with = "present")]
    exposure: Option<f64>,
}

#[derive(Default, Deserialize)]
struct WhiteBalance {
    #[serde(default, deserialize_with = "present")]
    mode: Option<String>,
    #[serde(default, deserialize_with = "present")]
    scale: Option<String>,
    #[serde(default, deserialize_with = "present")]
    temp: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    tint: Option<f64>,
}

fn required_object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<T, D::Error> {
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("an XMP settings object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Object(std::marker::PhantomData))
}

fn optional_object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    required_object(d).map(Some)
}

fn temperature(value: Option<f64>) -> Result<Option<u32>, String> {
    value
        .map(|value| {
            if !(2000.0..=50_000.0).contains(&value) || value.fract() != 0.0 {
                return Err("XMP temperature must be an integer from 2000 to 50000 K".into());
            }
            Ok(value as u32)
        })
        .transpose()
}

fn parse<T: std::str::FromStr>(value: Option<&str>, name: &str) -> Result<Option<T>, String> {
    value
        .map(str::parse)
        .transpose()
        .map_err(|_| format!("invalid XMP {name} number"))
}

fn assign(field: &mut Option<String>, name: &str, value: &str) -> Result<(), String> {
    if field.is_some() {
        return Err(format!("duplicate XMP {name}"));
    }
    *field = Some(value.trim().to_owned());
    Ok(())
}

fn packet(xml: &str, scope: PhotoXmpScope) -> Result<Packet, String> {
    if xml.len() > PHOTO_XMP_MAX_BYTES {
        return Err("XMP exceeds the 256 KiB input limit".into());
    }
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let options = ParsingOptions {
        nodes_limit: 4096,
        ..ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, options)
        .map_err(|err| format!("invalid XMP XML: {err}"))?;
    if doc
        .descendants()
        .any(|node| node.ancestors().nth(64).is_some())
    {
        return Err("XMP XML exceeds the nesting limit".into());
    }
    let root = doc.root_element();
    let rdf = if root.has_tag_name((RDF, "RDF")) {
        root
    } else if root.has_tag_name(("adobe:ns:meta/", "xmpmeta")) {
        let mut roots = root
            .children()
            .filter(|node| node.has_tag_name((RDF, "RDF")));
        let rdf = roots.next().ok_or("XMP packet has no RDF root")?;
        if roots.next().is_some() {
            return Err("XMP packet contains multiple RDF roots".into());
        }
        rdf
    } else {
        return Err("expected an XMP wrapper or rdf:RDF root".into());
    };
    let mut fields = Fields::default();
    for description in rdf
        .children()
        .filter(|node| node.has_tag_name((RDF, "Description")))
    {
        for attr in description.attributes() {
            if let Some(field) = fields.get(attr.namespace(), attr.name()) {
                assign(field, attr.name(), attr.value())?;
            }
        }
        for child in description.children().filter(Node::is_element) {
            let tag = child.tag_name();
            if let Some(field) = fields.get(tag.namespace(), tag.name()) {
                if child.children().any(|node| node.is_element())
                    || child.attributes().any(|attr| attr.namespace() == Some(RDF))
                {
                    return Err(format!("XMP {} must contain direct text", tag.name()));
                }
                let value: String = child
                    .children()
                    .filter(Node::is_text)
                    .filter_map(|node| node.text())
                    .collect();
                assign(field, tag.name(), &value)?;
            }
        }
    }
    let metadata = if matches!(scope, PhotoXmpScope::Development) {
        Metadata::default()
    } else {
        fields.metadata()?
    };
    let development = if matches!(scope, PhotoXmpScope::Metadata) {
        Controls::default()
    } else {
        fields.development()?
    };
    if metadata.is_empty() && development.is_empty() {
        return Err("XMP contains no supported fields for the requested scope".into());
    }
    Ok(Packet {
        metadata,
        development,
    })
}

impl Document {
    fn xmp_packet(&self, edit: &PhotoXmpEdit) -> Result<Packet, String> {
        if edit.ids.is_empty() || edit.ids.len() > PHOTO_XMP_MAX_TARGETS {
            return Err("XMP requires 1 to 128 photo IDs".into());
        }
        let mut ids = HashSet::new();
        for id in &edit.ids {
            check_id(id)?;
            if !ids.insert(id) {
                return Err("duplicate XMP target photo ID".into());
            }
            self.photo_library.photo_index(id)?;
        }
        packet(&edit.xmp, edit.scope)
    }

    /// Reads supported XMP fields and checks target photos without changing the project.
    pub fn preview_xmp(&self, edit: PhotoXmpEdit) -> Result<Value, String> {
        let packet = self.xmp_packet(&edit)?;
        Ok(json!({"ids":edit.ids,"scope":edit.scope,
            "metadata":packet.metadata,"development":packet.development}))
    }

    pub(crate) fn import_xmp(
        &mut self,
        edit: PhotoXmpEdit,
        work: &mut PhotoImportWork,
        pixels: &mut u64,
    ) -> Result<(), String> {
        work.xmp_packets += 1;
        work.xmp_bytes = work.xmp_bytes.saturating_add(edit.xmp.len());
        if work.xmp_packets > MAX_BATCH_PACKETS || work.xmp_bytes > MAX_BATCH_BYTES {
            return Err("XMP batch exceeds 16 packets or 1 MiB combined input".into());
        }
        let Packet {
            metadata,
            development,
        } = self.xmp_packet(&edit)?;
        for id in edit.ids {
            if !metadata.is_empty() {
                self.set_photo(SetPhoto {
                    id: id.clone(),
                    name: None,
                    rating: metadata.rating,
                    flag: metadata.flag,
                    label: metadata.label,
                })?;
            }
            if !development.is_empty() {
                self.develop_photo(
                    PhotoDevelopmentEdit {
                        id,
                        exposure: development.exposure,
                        temperature: development.temperature,
                        tint: development.tint,
                        light_enabled: None,
                        white_balance_enabled: None,
                        reset: None,
                        masks: None,
                        master_curve: None,
                        optics: None,
                        crop: None,
                    },
                    pixels,
                    &mut work.mask_work,
                )?;
            }
        }
        Ok(())
    }

    /// Writes portable XMP containing only supported metadata and global development settings.
    pub fn export_xmp(&self, id: &str) -> Result<Vec<u8>, String> {
        let photo = &self.photo_library.photos[self.photo_library.photo_index(id)?];
        let settings = photo.development.unwrap_or(Development::NEUTRAL).active();
        let label = match photo.label {
            Label::None => "None",
            Label::Red => "Red",
            Label::Yellow => "Yellow",
            Label::Green => "Green",
            Label::Blue => "Blue",
            Label::Purple => "Purple",
        };
        let flag = match photo.flag {
            Flag::None => "none",
            Flag::Pick => "pick",
            Flag::Reject => "reject",
        };
        Ok(format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="{RDF}">
    <rdf:Description rdf:about="" xmlns:xmp="{XMP}" xmlns:crs="{CRS}" xmlns:lc="{LC}"
      xmp:Rating="{rating}" xmp:Label="{label}" lc:flag="{flag}" crs:Exposure2012="{exposure}"
      crs:WhiteBalance="Custom" crs:Temperature="{temperature}" crs:Tint="{tint}"/>
  </rdf:RDF>
</x:xmpmeta>
"#,
            rating = photo.rating,
            exposure = settings.exposure,
            temperature = settings.temperature,
            tint = settings.tint
        )
        .into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};

    use super::*;
    use crate::raster::encode_png;

    fn rdf(attributes: &str, children: &str) -> String {
        format!(
            r#"<a:RDF xmlns:a="{RDF}" xmlns:b="{XMP}" xmlns:c="{CRS}" xmlns:l="{LC}">
<a:Description {attributes}>{children}</a:Description></a:RDF>"#
        )
    }

    #[test]
    fn namespace_and_scope_resolve_sparse_values_and_native_precedence() {
        let xml = rdf(
            r#"b:Rating="-1" c:Exposure="+1.25" c:WhiteBalance="Custom" c:Temperature="4100""#,
            r#"<b:Label>pUrp<!--break-->Le</b:Label><l:flag>REJECT</l:flag>
<l:settings>{"wb":{"mode":"asShot","scale":"kelvin"},"light":{"exposure":0.75},"ignored":{"yes":1}}</l:settings>"#,
        );
        let result = packet(&xml, PhotoXmpScope::All).unwrap();
        assert_eq!(
            serde_json::to_value(result.metadata).unwrap(),
            json!({
                "rating":0,"label":"purple","flag":"reject"
            })
        );
        assert_eq!(
            serde_json::to_value(result.development).unwrap(),
            json!({
                "exposure":0.75,"temperature":6500,"tint":0.0
            })
        );
        let temperatures = rdf(
            r#"c:Temperature="4300.0""#,
            r#"<l:settings>{"wb":{"temp":4200.0,"scale":"kelvin"}}</l:settings>"#,
        );
        assert_eq!(
            packet(&temperatures, PhotoXmpScope::All)
                .unwrap()
                .development
                .temperature,
            Some(4200)
        );
        let unsupported = rdf(r#"b:Rating="4" c:WhiteBalance="Daylight""#, "");
        assert!(
            packet(&unsupported, PhotoXmpScope::All)
                .err()
                .unwrap()
                .contains("metadata scope")
        );
        assert_eq!(
            packet(&unsupported, PhotoXmpScope::Metadata)
                .unwrap()
                .metadata
                .rating,
            Some(4)
        );
    }

    #[test]
    fn refuses_unsafe_xml_and_malformed_supported_fields() {
        for xml in [
            format!(
                "<!DOCTYPE a:RDF SYSTEM \"file:///original\">{}",
                rdf(r#"b:Rating="4""#, "")
            ),
            format!("<!DOCTYPE a:RDF>{}", rdf(r#"b:Rating="4""#, "")),
            format!("<!DOCTYPE a:RDF []>{}", rdf(r#"b:Rating="4""#, "")),
            rdf(r#"c:Temperature="4300.5""#, ""),
            rdf(r#"b:Rating="4""#, "<b:Rating>3</b:Rating>"),
            rdf("", "<b:Rating><v>4</v></b:Rating>"),
            rdf(r#"l:flag="pick" b:Rating="-1""#, ""),
            rdf(r#"c:Exposure="NaN" c:Exposure2012="1""#, ""),
            rdf("", r#"<l:settings>{"light":[1],"wb":{}}</l:settings>"#),
            rdf(
                "",
                r#"<l:settings>{"light":{"exposure":1,"exposure":2}}</l:settings>"#,
            ),
            rdf("", r#"<l:settings>{"light":{"exposure":1}}{}</l:settings>"#),
            rdf(
                r#"b:Label="""#,
                "<fake:Rating xmlns:fake=\"urn:fake\">4</fake:Rating>",
            ),
            rdf(
                r#"b:Rating="4""#,
                &format!("{}{}", "<nested>".repeat(65), "</nested>".repeat(65)),
            ),
        ] {
            assert!(packet(&xml, PhotoXmpScope::All).is_err(), "{xml}");
        }
    }

    #[test]
    fn preview_and_multi_photo_apply_preserve_masks_and_export_only_public_fields() {
        let pixels = [72, 50, 30, 127].repeat(8);
        let image_data = STANDARD.encode(encode_png(4, 2, pixels).unwrap());
        let mut doc = Document::new(20, 20).unwrap();
        doc.edit(&[
            json!({"op":"add_photo","id":"secret-id","name":"Private.jpg","image_data":image_data}),
            json!({"op":"add_photo","id":"other","name":"Other","image_data":image_data}),
            json!({"op":"develop_photo","id":"secret-id","masks":[{"id":"mask","name":"Private mask",
                "exposure":1,"components":[{"kind":"linear","start":[0,0],"end":[1,0]}]}]})
        ]).unwrap();
        let xml = rdf(r#"b:Rating="4" b:Label="Green" c:Exposure2012="0.5""#, "");
        let initial = doc.inspect();
        let request = json!({"ids":["secret-id","other"],"xmp":xml});
        let preview = doc
            .preview_xmp(serde_json::from_value(request.clone()).unwrap())
            .unwrap();
        assert_eq!(preview["metadata"], json!({"rating":4,"label":"green"}));
        assert_eq!(preview["development"], json!({"exposure":0.5}));
        assert_eq!(initial, doc.inspect());
        let mut operation = request;
        operation["op"] = json!("import_xmp");
        doc.edit(&[operation.clone()]).unwrap();
        let photos = doc.photos(&crate::PhotoQuery::default(), None).unwrap();
        assert_eq!(
            photos["photos"][0]["local_masks"][0]["name"],
            "Private mask"
        );
        assert_eq!(photos["photos"][1]["development"]["exposure"], 0.5);
        assert_eq!(photos["photos"][1]["rating"], 4);
        let sidecar = String::from_utf8(doc.export_xmp("secret-id").unwrap()).unwrap();
        for private in ["secret-id", "Private", "source_asset", "local_masks"] {
            assert!(!sidecar.contains(private));
        }
        let parsed = packet(&sidecar, PhotoXmpScope::All).unwrap();
        assert_eq!(parsed.metadata.label, Some(Label::Green));
        assert_eq!(parsed.development.exposure, Some(0.5));
        let committed = doc.inspect();
        operation["ids"] = json!(["secret-id", "missing"]);
        assert!(doc.edit(&[operation]).is_err());
        assert_eq!(doc.inspect(), committed);
    }
}
