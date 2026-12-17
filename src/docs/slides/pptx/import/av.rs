use roxmltree::Node;

use super::{
    Package, RELATIONS, STRICT_REL, allow_children, attribute, is_a, is_p,
    media::{ReadBudget, read_frame, read_picture, relation_attribute},
    one_child, required_child,
};
use crate::docs::slides::{
    playback::av::Clip,
    pptx::{OFFICE_MEDIA_EXT, OFFICE_MEDIA_NS},
};

// PowerPoint uses hlinkClick for its built-in playback action. It must not
// resolve a navigation target or create an editable link in the slide.
fn playback_action<'a, 'input>(
    picture: Node<'a, 'input>,
    properties: Node<'a, 'input>,
) -> Result<Option<Node<'a, 'input>>, String> {
    let click = properties.children().find(|node| is_a(*node, "hlinkClick"));
    if properties
        .children()
        .filter(Node::is_element)
        .any(|item| Some(item) != click)
        || picture.descendants().any(|node| {
            is_a(node, "hlinkMouseOver") || (is_a(node, "hlinkClick") && Some(node) != click)
        })
        || click.is_some_and(|node| {
            node.attribute("action") != Some("ppaction://media")
                || node.attributes().any(|attr| {
                    matches!(attr.namespace(), Some(RELATIONS | STRICT_REL))
                        && (attr.name() != "id" || !attr.value().is_empty())
                })
                || node.children().any(|child| child.is_element())
        })
    {
        return Err("unsupported PowerPoint media shape action".into());
    }
    Ok(click)
}

pub(super) fn read_clip(
    package: &mut Package<'_>,
    slide: &str,
    picture: Node<'_, '_>,
    scale: [f64; 2],
    budget: &mut ReadBudget,
) -> Result<Option<Clip>, String> {
    if !is_p(picture, "pic") {
        return Ok(None);
    }
    let nv = required_child(picture, "nvPicPr")?;
    let Some(props) = one_child(nv, "nvPr")? else {
        return Ok(None);
    };
    let mut sources = props.children().filter(|node| {
        is_a(*node, "audioFile") || is_a(*node, "videoFile") || is_a(*node, "wavAudioFile")
    });
    let Some(source) = sources.next() else {
        return Ok(None);
    };
    if sources.next().is_some() {
        return Err("PowerPoint media picture has multiple clip sources".into());
    }
    allow_children(picture, &["nvPicPr", "blipFill", "spPr"])?;
    allow_children(nv, &["cNvPr", "cNvPicPr", "nvPr"])?;
    let video = is_a(source, "videoFile");
    let link_key = if is_a(source, "wavAudioFile") {
        "embed"
    } else {
        "link"
    };
    let (kind, mime) = if video {
        ("video", "video/webm")
    } else {
        ("audio", "audio/wav")
    };
    let properties = required_child(nv, "cNvPr")?;
    if matches!(properties.attribute("hidden"), Some("1" | "true")) {
        return Err("PowerPoint hidden media shapes are unsupported".into());
    }
    let shape: u32 = attribute(properties, "id")?
        .parse()
        .map_err(|_| "invalid PowerPoint clip shape ID")?;
    let title = properties.attribute("name").unwrap_or_default();
    let id = title
        .strip_prefix("LirisClip:")
        .filter(|candidate| crate::valid_layer_id(candidate) && candidate.len() <= 64)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("clip-{shape}"));
    let name = properties.attribute("descr").unwrap_or(title).to_owned();
    let click = playback_action(picture, properties)?;

    let ext = one_child(props, "extLst")?;
    if props
        .children()
        .filter(Node::is_element)
        .any(|node| node != source && Some(node) != ext)
        || source.children().any(|node| node.is_element())
    {
        return Err("unsupported PowerPoint clip properties".into());
    }
    let embedded = ext.map(read_extension).transpose()?;

    let fill = required_child(picture, "blipFill")?;
    let blip = drawing(fill, "blip")?;
    if fill.children().filter(Node::is_element).any(|node| {
        node != blip
            && !(is_a(node, "stretch")
                && node
                    .children()
                    .filter(Node::is_element)
                    .all(|item| is_a(item, "fillRect") && item.attributes().len() == 0))
    }) || blip.children().any(|node| node.is_element())
    {
        return Err("PowerPoint clip poster cropping, tiling and effects are unsupported".into());
    }
    let shape_props = required_child(picture, "spPr")?;
    let transform = drawing(shape_props, "xfrm")?;
    if shape_props.children().filter(Node::is_element).any(|node| {
        node != transform && !(is_a(node, "prstGeom") && node.attribute("prst") == Some("rect"))
    }) {
        return Err("PowerPoint clips require a plain rectangular frame".into());
    }
    let bounds = read_frame(transform, scale)?;
    if picture.descendants().any(|node| {
        node.attributes().any(|attr| {
            matches!(attr.namespace(), Some(RELATIONS | STRICT_REL))
                && !((node == source && attr.name() == link_key)
                    || (node == blip && attr.name() == "embed")
                    || (Some(node) == click && attr.name() == "id")
                    || (Some(node) == embedded && attr.name() == "embed"))
        })
    }) {
        return Err("unexpected relationship on PowerPoint clip".into());
    }
    let relationships = package.relations(slide)?;
    let media_path = relationships
        .get(relation_attribute(source, link_key)?, kind)?
        .to_owned();
    if let Some(node) = embedded
        && relationships.get(relation_attribute(node, "embed")?, "media")? != media_path
    {
        return Err("PowerPoint clip relationships point to different media".into());
    }
    let poster_path = relationships
        .get(relation_attribute(blip, "embed")?, "image")?
        .to_owned();
    let bytes = package.clip(&media_path, mime)?;
    let poster = read_picture(package, &poster_path, budget)?;
    budget.clip(bytes.len() + poster.encoded_len() * 3 / 4)?;
    let mut clip = Clip::from_bytes(id, name, video.then_some(bounds), bytes)?;
    if clip.mime() != mime {
        return Err("PowerPoint clip content does not match its declared type".into());
    }
    if !video {
        clip.audio_frame = Some(bounds);
    }
    clip.poster = Some(poster);
    Ok(Some(clip))
}

fn read_extension<'a, 'b>(list: Node<'a, 'b>) -> Result<Node<'a, 'b>, String> {
    allow_children(list, &["ext"])?;
    let extension = required_child(list, "ext")?;
    let mut items = extension.children().filter(Node::is_element);
    let media = items
        .next()
        .filter(|node| node.has_tag_name((OFFICE_MEDIA_NS, "media")))
        .ok_or("unsupported PowerPoint media extension")?;
    if extension.attribute("uri") != Some(OFFICE_MEDIA_EXT)
        || items.next().is_some()
        || media.children().any(|node| node.is_element())
        || media.attributes().any(|attr| {
            !matches!(attr.namespace(), Some(RELATIONS | STRICT_REL)) || attr.name() != "embed"
        })
    {
        return Err("PowerPoint trim, fades and other media settings are unsupported".into());
    }
    Ok(media)
}

fn drawing<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Result<Node<'a, 'b>, String> {
    let mut items = node.children().filter(|child| is_a(*child, name));
    let item = items
        .next()
        .filter(|_| items.next().is_none())
        .ok_or_else(|| format!("PowerPoint media requires exactly one {name}"))?;
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::super::{DRAWING, PRESENTATION};
    use super::*;

    #[test]
    fn playback_actions_do_not_resolve_web_or_slide_relationships() {
        let accepted = |content: &str| {
            let xml = format!(
                r#"<p:pic xmlns:p="{PRESENTATION}" xmlns:a="{DRAWING}" xmlns:r="{RELATIONS}" xmlns:s="{STRICT_REL}"><p:cNvPr>{content}</p:cNvPr></p:pic>"#
            );
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let picture = doc.root_element();
            playback_action(picture, picture.first_element_child().unwrap()).is_ok()
        };
        assert!(accepted(""));
        assert!(accepted(
            r#"<a:hlinkClick r:id="" action="ppaction://media"/>"#
        ));
        assert!(accepted(r#"<a:hlinkClick action="ppaction://media"/>"#));
        for action in [
            r#"<a:hlinkClick r:id="rId2"/>"#,
            r#"<a:hlinkClick action="ppaction://hlinksldjump"/>"#,
            r#"<a:hlinkClick r:id="rId2" action="ppaction://media"/>"#,
            r#"<a:hlinkClick r:id="" s:id="rId2" action="ppaction://media"/>"#,
            r#"<a:hlinkClick action="ppaction://media"/><a:hlinkClick r:id="rId2"/>"#,
            r#"<a:hlinkMouseOver r:id="rId2"/>"#,
        ] {
            assert!(!accepted(action), "{action}");
        }
    }
}
