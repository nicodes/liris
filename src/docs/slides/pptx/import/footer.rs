use roxmltree::Node;

use super::{is_a, is_p, one_child, read_text};
use crate::docs::slides::{
    Deck,
    footer::SlideFooter,
    pptx::footer::{NAMESPACE, URI},
};

#[derive(Default)]
pub(super) struct Fields {
    text: Option<String>,
    number: bool,
}

impl Fields {
    /// Returns true when a recognized footer placeholder was consumed.
    pub(super) fn read(&mut self, shape: Node<'_, '_>, ph: Node<'_, '_>) -> Result<bool, String> {
        let kind = ph.attribute("type").unwrap_or_default();
        match kind {
            "dt" | "hdr" => {
                return Err("Editable PowerPoint import excludes slide dates and headers".into());
            }
            "ftr" | "sldNum" => (),
            _ => return Ok(false),
        }
        super::media::reject_links(shape)?;
        if ph.attribute("orient").is_some_and(|value| value != "horz") {
            return Err("Vertical PowerPoint footer fields are unsupported".into());
        }
        if kind == "ftr" {
            if self.text.is_some() {
                return Err("Duplicate PowerPoint slide footer".into());
            }
            let text = read_text(shape, 256)?;
            if text.is_empty() {
                return Err("Empty PowerPoint footer placeholders are unsupported".into());
            }
            self.text = Some(text);
        } else {
            if self.number {
                return Err("Duplicate PowerPoint slide number".into());
            }
            let body =
                one_child(shape, "txBody")?.ok_or("Missing PowerPoint slide number field")?;
            let mut children = body.children().filter(|node| {
                node.is_element() && !is_a(*node, "bodyPr") && !is_a(*node, "lstStyle")
            });
            let paragraph = children
                .next()
                .filter(|node| is_a(*node, "p"))
                .ok_or("Missing PowerPoint slide number paragraph")?;
            if children.next().is_some() {
                return Err("PowerPoint slide number must occupy one paragraph".into());
            }
            let mut children = paragraph.children().filter(|node| {
                node.is_element() && !is_a(*node, "pPr") && !is_a(*node, "endParaRPr")
            });
            let field = children
                .next()
                .ok_or("Missing PowerPoint slide number field")?;
            if children.next().is_some()
                || !is_a(field, "fld")
                || field.attribute("type") != Some("slidenum")
                || field
                    .children()
                    .filter(Node::is_element)
                    .any(|node| !is_a(node, "t") && !is_a(node, "rPr") && !is_a(node, "pPr"))
            {
                return Err("PowerPoint slide numbers require one native slidenum field".into());
            }
            self.number = true;
        }
        Ok(true)
    }
}

pub(super) fn check_template(root: Node<'_, '_>) -> Result<(), String> {
    if let Some(fields) = one_child(root, "hf")?
        && ["dt", "hdr", "ftr", "sldNum"]
            .into_iter()
            .any(|name| matches!(fields.attribute(name), Some("true" | "1")))
    {
        return Err(
            "Inherited PowerPoint footer, number, header and date settings are unsupported".into(),
        );
    }
    Ok(())
}

pub(super) fn apply(root: Node<'_, '_>, deck: &mut Deck, fields: &[Fields]) -> Result<(), String> {
    let saved = read_metadata(root)?;
    if root
        .attribute("firstSlideNum")
        .is_some_and(|number| number != "1")
        && fields.iter().any(|field| field.number)
    {
        return Err("PowerPoint slide numbering must start at one".into());
    }
    let matches = |policy: &SlideFooter| {
        deck.slides.iter().zip(fields).all(|(slide, fields)| {
            let visible = policy.visible_on(deck.is_title_slide(slide));
            let text = (visible && !policy.text.is_empty()).then_some(policy.text.as_str());
            fields.text.as_deref() == text && fields.number == (visible && policy.numbers)
        })
    };
    if let Some(saved) = saved
        && matches(&saved)
    {
        deck.footer = saved;
        return Ok(());
    }
    let mut policy = SlideFooter {
        text: fields
            .iter()
            .find_map(|field| field.text.clone())
            .unwrap_or_default(),
        numbers: fields.iter().any(|field| field.number),
        skip_title: false,
    };
    policy.validate()?;
    if !matches(&policy) {
        policy.skip_title = true;
        if !matches(&policy) {
            return Err("PowerPoint footer text and slide numbers must be uniform across all slides or all non-title slides".into());
        }
    }
    deck.footer = policy;
    Ok(())
}

fn read_metadata(root: Node<'_, '_>) -> Result<Option<SlideFooter>, String> {
    let Some(list) = one_child(root, "extLst")? else {
        return Ok(None);
    };
    let mut extensions = list
        .children()
        .filter(|node| is_p(*node, "ext") && node.attribute("uri") == Some(URI));
    let Some(extension) = extensions.next() else {
        return Ok(None);
    };
    let mut children = extension.children().filter(Node::is_element);
    let footer = children
        .next()
        .ok_or("Missing Liris PowerPoint footer policy")?;
    if extensions.next().is_some()
        || children.next().is_some()
        || !footer.has_tag_name((NAMESPACE, "footer"))
        || footer.children().any(|node| node.is_element())
    {
        return Err("Invalid Liris PowerPoint footer policy".into());
    }
    let boolean = |name| {
        footer
            .attribute(name)
            .and_then(|value| value.parse::<bool>().ok())
            .ok_or("Invalid Liris PowerPoint footer policy")
    };
    let policy = SlideFooter {
        text: footer
            .children()
            .filter(Node::is_text)
            .filter_map(|node| node.text())
            .collect(),
        numbers: boolean("numbers")?,
        skip_title: boolean("skipTitle")?,
    };
    policy.validate()?;
    Ok(Some(policy))
}
