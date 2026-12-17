use std::fmt::Write as _;

use super::{
    super::{OFFICE_MEDIA_EXT, OFFICE_MEDIA_NS, OFFICE_MEDIA_REL, art, part_type, relation},
    Parts,
};
use crate::docs::slides::Slide;

impl Parts {
    pub(in crate::docs::slides::pptx) fn add_clips(
        &mut self,
        slide: &Slide,
        xml: &mut String,
        relations: &mut String,
        types: &mut String,
    ) -> Result<(), String> {
        let mut markup = String::new();
        for (index, clip) in slide.clips.iter().enumerate() {
            self.clips += 1;
            let number = self.clips;
            let (relationship, extension) = if clip.mime() == "audio/wav" {
                ("audio", "wav")
            } else {
                ("video", "webm")
            };
            let frame = clip.powerpoint_frame();
            let [x, y, w, h] = frame.map(|value| (f64::from(value) * 12_700.0).round() as i64);
            let shape = 100 + slide.objects.len() + index;
            let link = 3 + slide.objects.len() + index * 3;
            let embed = link + 1;
            let image = link + 2;
            let media_file = format!("clip-{number}.{extension}");
            let media_path = format!("ppt/media/{media_file}");
            part_type(types, &media_path, clip.mime());
            relation(
                relations,
                link,
                relationship,
                &format!("../media/{media_file}"),
            );
            let _ = write!(
                relations,
                r#"<Relationship Id="rId{embed}" Type="{OFFICE_MEDIA_REL}" Target="../media/{media_file}"/>"#
            );
            self.binary.push((media_path, clip.encoded()?));

            let (poster, extension, mime) = if let Some(poster) = &clip.poster {
                (
                    poster.encoded()?,
                    poster.kind().extension(),
                    poster.kind().mime(),
                )
            } else {
                (play_symbol()?, "png", "image/png")
            };
            let poster_file = format!("clip-poster-{number}.{extension}");
            let poster_path = format!("ppt/media/{poster_file}");
            part_type(types, &poster_path, mime);
            relation(
                relations,
                image,
                "image",
                &format!("../media/{poster_file}"),
            );
            self.binary.push((poster_path, poster));
            let id = &clip.id;
            let mut name = String::new();
            art::escape(&mut name, &clip.name)?;
            let _ = write!(
                markup,
                r#"<p:pic><p:nvPicPr><p:cNvPr id="{shape}" name="LirisClip:{id}" descr="{name}"><a:hlinkClick r:id="" action="ppaction://media"/></p:cNvPr><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr><a:{relationship}File r:link="rId{link}"/><p:extLst><p:ext uri="{OFFICE_MEDIA_EXT}"><p14:media xmlns:p14="{OFFICE_MEDIA_NS}" r:embed="rId{embed}"/></p:ext></p:extLst></p:nvPr></p:nvPicPr><p:blipFill><a:blip r:embed="rId{image}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
            );
        }
        let end = xml
            .find("</p:spTree>")
            .ok_or("PowerPoint slide lacks a shape tree")?;
        xml.insert_str(end, &markup);
        Ok(())
    }
}

fn play_symbol() -> Result<Vec<u8>, String> {
    let mut pixels = Vec::with_capacity(64 * 64 * 4);
    for y in -32_i32..32 {
        for x in -32_i32..32 {
            let color = if (-8..=13).contains(&x) && y.abs() * 2 <= 13 - x {
                [255, 255, 255, 255]
            } else if x * x + y * y <= 29 * 29 {
                [28, 37, 48, 224]
            } else {
                [0; 4]
            };
            pixels.extend(color);
        }
    }
    crate::png_render::encode_png(64, 64, pixels)
}
