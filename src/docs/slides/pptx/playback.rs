use std::fmt::Write;

use crate::docs::slides::{
    Slide,
    playback::{Effect, EffectKind, Playback, Start, Transition, TransitionKind},
};

const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";

pub(super) fn write_slide(out: &mut String, slide: &Slide) -> Result<(), String> {
    if slide.playback.is_default() {
        return Ok(());
    }
    let end = out
        .rfind("</p:sld>")
        .ok_or("PowerPoint slide lacks its closing tag")?;
    let mut xml = String::new();
    let transition = &slide.playback.transition;
    if transition.kind != TransitionKind::None {
        let _ = write!(
            xml,
            r#"<mc:AlternateContent xmlns:mc="{MC}" xmlns:p14="{P14}"><mc:Choice Requires="p14">"#
        );
        write_transition(&mut xml, transition, true);
        xml.push_str("</mc:Choice><mc:Fallback>");
        write_transition(&mut xml, transition, false);
        xml.push_str("</mc:Fallback></mc:AlternateContent>");
    } else if !transition.on_click || transition.advance_after_ms.is_some() {
        write_transition(&mut xml, transition, false);
    }
    if !slide.playback.effects.is_empty() {
        write_effects(&mut xml, slide);
    }
    out.insert_str(end, &xml);
    Ok(())
}

fn write_transition(out: &mut String, value: &Transition, exact: bool) {
    let speed = match value.duration_ms {
        0..=550 => "fast",
        551..=1050 => "med",
        _ => "slow",
    };
    let _ = write!(out, r#"<p:transition spd="{speed}""#);
    if exact {
        let _ = write!(out, r#" p14:dur="{}""#, value.duration_ms);
    }
    if !value.on_click {
        out.push_str(r#" advClick="0""#);
    }
    if let Some(ms) = value.advance_after_ms {
        let _ = write!(out, r#" advTm="{ms}""#);
    }
    out.push('>');
    match value.kind {
        TransitionKind::None => (),
        TransitionKind::Fade => out.push_str("<p:fade/>"),
        TransitionKind::WipeLeft => out.push_str(r#"<p:wipe dir="l"/>"#),
        TransitionKind::WipeRight => out.push_str(r#"<p:wipe dir="r"/>"#),
    }
    out.push_str("</p:transition>");
}

fn write_effects(out: &mut String, slide: &Slide) {
    out.push_str(r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>"#);
    let mut next = 2;
    let mut opened = false;
    let mut previous_offset = 0;
    let mut previous_end = 0;
    for (index, effect) in slide.playback.effects.iter().enumerate() {
        if !opened || effect.start == Start::OnClick {
            if opened {
                out.push_str("</p:childTnLst></p:cTn></p:par>");
            }
            next += 1;
            let delay = if effect.start == Start::OnClick {
                "indefinite"
            } else {
                "0"
            };
            let _ = write!(
                out,
                r#"<p:par><p:cTn id="{next}" fill="hold"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst>"#
            );
            opened = true;
            previous_offset = 0;
            previous_end = 0;
        }
        let (preset, class, node, offset) = (
            match effect.kind {
                EffectKind::Appear => 1,
                EffectKind::FadeIn | EffectKind::FadeOut => 10,
                EffectKind::Pulse => 26,
            },
            match effect.kind {
                EffectKind::Appear | EffectKind::FadeIn => "entr",
                EffectKind::FadeOut => "exit",
                EffectKind::Pulse => "emph",
            },
            match effect.start {
                Start::OnClick => "clickEffect",
                Start::WithPrevious => "withEffect",
                Start::AfterPrevious => "afterEffect",
            },
            match effect.start {
                Start::OnClick => 0,
                Start::WithPrevious => previous_offset,
                Start::AfterPrevious => previous_end,
            },
        );
        let id = slide
            .objects
            .iter()
            .position(|object| object.id == effect.object)
            .expect("validated effect target")
            + 100;
        next += 1;
        let _ = write!(
            out,
            r#"<p:par><p:cTn id="{next}" fill="hold"><p:stCondLst><p:cond delay="{offset}"/></p:stCondLst><p:childTnLst>"#
        );
        next += 1;
        let delay = effect.delay_ms;
        let _ = write!(
            out,
            r#"<p:par><p:cTn id="{next}" presetID="{preset}" presetClass="{class}" presetSubtype="0" fill="hold" grpId="{index}" nodeType="{node}"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst>"#
        );
        if matches!(effect.kind, EffectKind::Appear | EffectKind::FadeIn) {
            next += 1;
            let _ = write!(
                out,
                r#"<p:set><p:cBhvr><p:cTn id="{next}" dur="1" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set>"#
            );
        }
        if effect.kind != EffectKind::Appear {
            next += 1;
            let duration = effect.duration_ms;
            let (open, close) = match effect.kind {
                EffectKind::FadeIn => (
                    r#"<p:animEffect transition="in" filter="fade">"#,
                    "</p:animEffect>",
                ),
                EffectKind::FadeOut => (
                    r#"<p:animEffect transition="out" filter="fade">"#,
                    "</p:animEffect>",
                ),
                EffectKind::Pulse => (
                    "<p:animScale>",
                    r#"<p:by x="110000" y="110000"/></p:animScale>"#,
                ),
                EffectKind::Appear => unreachable!(),
            };
            let _ = write!(
                out,
                r#"{open}<p:cBhvr><p:cTn id="{next}" dur="{duration}" fill="hold"/><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cBhvr>{close}"#
            );
        }
        out.push_str("</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>");
        previous_offset = offset + delay;
        previous_end = previous_offset + effect.duration_ms;
    }
    out.push_str(r#"</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#);
}

pub(super) fn read(
    root: roxmltree::Node<'_, '_>,
    ids: &std::collections::BTreeMap<String, String>,
) -> Result<Playback, String> {
    use super::import::is_p;
    let mut playback = Playback::default();
    let mut seen_transition = false;
    let mut seen_timing = false;
    for child in root.children().filter(roxmltree::Node::is_element) {
        if is_p(child, "transition") || child.has_tag_name((MC, "AlternateContent")) {
            if seen_transition {
                return Err("duplicate PowerPoint slide transition".into());
            }
            seen_transition = true;
            let transition = if is_p(child, "transition") {
                child
            } else {
                child
                    .children()
                    .filter(roxmltree::Node::is_element)
                    .filter(|variant| {
                        variant.has_tag_name((MC, "Choice"))
                            || variant.has_tag_name((MC, "Fallback"))
                    })
                    .find_map(|variant| variant.children().find(|item| is_p(*item, "transition")))
                    .ok_or("unsupported PowerPoint slide alternate content")?
            };
            playback.transition = read_transition(transition)?;
        } else if is_p(child, "timing") {
            if seen_timing {
                return Err("duplicate PowerPoint slide animation timing".into());
            }
            seen_timing = true;
            if child.descendants().any(|node| is_p(node, "cMediaNode")) {
                return Err(
                    "PowerPoint automatic or customized media playback is unsupported".into(),
                );
            }
            for node in child
                .descendants()
                .filter(|node| is_p(*node, "cTn") && node.attribute("presetID").is_some())
            {
                if playback.effects.len() >= 32 {
                    return Err("PowerPoint slide exceeds 32 effects".into());
                }
                playback.effects.push(read_effect(node, ids)?);
            }
            if playback.effects.is_empty() {
                return Err("unsupported PowerPoint animation timing".into());
            }
        }
    }
    Ok(playback)
}

fn read_transition(node: roxmltree::Node<'_, '_>) -> Result<Transition, String> {
    use super::import::is_p;
    let items = node
        .children()
        .filter(roxmltree::Node::is_element)
        .collect::<Vec<_>>();
    let kind = match items.as_slice() {
        [] => TransitionKind::None,
        [effect] if is_p(*effect, "fade") => TransitionKind::Fade,
        [effect] if is_p(*effect, "wipe") => match effect.attribute("dir") {
            Some("l") => TransitionKind::WipeLeft,
            Some("r") | None => TransitionKind::WipeRight,
            _ => return Err("only horizontal PowerPoint wipes are supported".into()),
        },
        _ => return Err("unsupported PowerPoint transition or transition sound".into()),
    };
    let duration_ms = if kind == TransitionKind::None {
        0
    } else {
        node.attribute((P14, "dur"))
            .map(parse_ms)
            .transpose()?
            .unwrap_or_else(|| match node.attribute("spd") {
                Some("slow") => 1500,
                Some("med") => 750,
                _ => 500,
            })
    };
    let advance_after_ms = node.attribute("advTm").map(parse_ms).transpose()?;
    let on_click = !matches!(node.attribute("advClick"), Some("0" | "false"));
    Ok(Transition {
        kind,
        duration_ms,
        on_click,
        advance_after_ms,
    })
}

fn read_effect(
    node: roxmltree::Node<'_, '_>,
    ids: &std::collections::BTreeMap<String, String>,
) -> Result<Effect, String> {
    use super::import::is_p;
    if node.attribute("repeatCount").is_some() || node.attribute("autoRev").is_some() {
        return Err("PowerPoint repeating effects are unsupported".into());
    }
    let kind = match (node.attribute("presetID"), node.attribute("presetClass")) {
        (Some("1"), Some("entr")) => EffectKind::Appear,
        (Some("10"), Some("entr")) => EffectKind::FadeIn,
        (Some("10"), Some("exit")) => EffectKind::FadeOut,
        (Some("26"), Some("emph")) => EffectKind::Pulse,
        _ => return Err("unsupported PowerPoint object effect".into()),
    };
    let start = match node.attribute("nodeType") {
        Some("clickEffect") => Start::OnClick,
        Some("withEffect") => Start::WithPrevious,
        Some("afterEffect") => Start::AfterPrevious,
        _ => return Err("unsupported PowerPoint effect trigger".into()),
    };
    let mut targets = node.descendants().filter(|item| is_p(*item, "spTgt"));
    let target = targets
        .next()
        .and_then(|item| item.attribute("spid"))
        .ok_or("missing PowerPoint animation target")?;
    if targets.any(|item| item.attribute("spid") != Some(target)) {
        return Err("mixed PowerPoint effect targets are unsupported".into());
    }
    let object = ids
        .get(target)
        .cloned()
        .ok_or("PowerPoint object effects require pictures or charts")?;
    let duration_ms = if kind == EffectKind::Appear {
        0
    } else {
        let behavior = node
            .descendants()
            .find(|item| {
                is_p(
                    *item,
                    if kind == EffectKind::Pulse {
                        "animScale"
                    } else {
                        "animEffect"
                    },
                )
            })
            .ok_or("missing PowerPoint effect behavior")?;
        parse_ms(
            behavior
                .descendants()
                .find(|item| is_p(*item, "cTn"))
                .and_then(|item| item.attribute("dur"))
                .ok_or("missing PowerPoint effect duration")?,
        )?
    };
    let condition = node
        .children()
        .find(|item| is_p(*item, "stCondLst"))
        .and_then(|list| list.children().find(|item| is_p(*item, "cond")));
    if condition.is_some_and(|item| {
        item.attribute("evt").is_some() || item.children().any(|node| node.is_element())
    }) {
        return Err("PowerPoint animation shape triggers are unsupported".into());
    }
    let delay_ms = condition
        .and_then(|item| item.attribute("delay"))
        .map(parse_ms)
        .transpose()?
        .unwrap_or(0);
    Ok(Effect {
        object,
        kind,
        start,
        delay_ms,
        duration_ms,
    })
}

fn parse_ms(value: &str) -> Result<u32, String> {
    value
        .parse()
        .map_err(|_| "invalid PowerPoint playback milliseconds".into())
}
