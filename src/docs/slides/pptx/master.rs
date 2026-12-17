use std::fmt::Write as _;

use super::{
    DRAWING, LAYOUTS, Palette, XML,
    art::{self, BoxGeometry, BoxStyle, COLOR_MAP, Placeholder},
    open_xml,
};

pub(super) fn slide_master(palette: &Palette) -> String {
    let mut xml = open_xml("sldMaster", "");
    let _ = write!(xml, "<p:cSld name=\"{}\">", palette.name);
    art::background(&mut xml, palette.background);
    art::start_tree(&mut xml);
    xml.push_str("</p:spTree></p:cSld>");
    xml.push_str(COLOR_MAP);
    xml.push_str("<p:sldLayoutIdLst>");
    for layout in LAYOUTS {
        let number = layout.pptx_index();
        let _ = write!(
            xml,
            "<p:sldLayoutId id=\"{}\" r:id=\"rId{}\"/>",
            2_147_483_648_usize + number,
            number + 1
        );
    }
    xml.push_str("</p:sldLayoutIdLst><p:txStyles><p:titleStyle/><p:bodyStyle/><p:otherStyle/></p:txStyles></p:sldMaster>");
    xml
}

pub(super) fn notes_master() -> Result<String, String> {
    let mut xml = open_xml("notesMaster", "");
    notes_content(&mut xml, "")?;
    xml.push_str(COLOR_MAP);
    xml.push_str("<p:notesStyle/></p:notesMaster>");
    Ok(xml)
}

pub(super) fn notes_slide(text: &str) -> Result<String, String> {
    let mut xml = open_xml("notes", "");
    notes_content(&mut xml, text)?;
    xml.push_str("<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>");
    Ok(xml)
}

fn notes_content(xml: &mut String, text: &str) -> Result<(), String> {
    xml.push_str("<p:cSld>");
    art::start_tree(xml);
    let style = BoxStyle {
        color: "26263F",
        font: "Arial",
        size: 12.0,
        leading: 115_000,
        bold: false,
    };
    art::placeholder(
        xml,
        &Placeholder {
            kind: "sldImg",
            index: 0,
            name: "Slide Image",
            value: "",
            geometry: BoxGeometry {
                x: 54.0,
                y: 56.0,
                width: 432.0,
                height: 243.0,
            },
            style,
        },
    )?;
    art::placeholder(
        xml,
        &Placeholder {
            kind: "body",
            index: 1,
            name: "Speaker Notes",
            value: text,
            geometry: BoxGeometry {
                x: 54.0,
                y: 326.0,
                width: 432.0,
                height: 335.0,
            },
            style,
        },
    )?;
    xml.push_str("</p:spTree></p:cSld>");
    Ok(())
}

pub(super) fn theme(palette: &Palette) -> String {
    theme_values(
        palette.name,
        palette.ink,
        palette.background,
        palette.accent,
    )
}

pub(super) fn theme_values(name: &str, ink: &str, background: &str, accent: &str) -> String {
    let mut xml = format!(
        "{XML}<a:theme xmlns:a=\"{DRAWING}\" name=\"{}\"><a:themeElements><a:clrScheme name=\"{}\">",
        name, name
    );
    for (name, value) in [
        ("dk1", ink),
        ("lt1", background),
        ("dk2", "232B3D"),
        ("lt2", "EBEDF3"),
        ("accent1", accent),
        ("accent2", "597792"),
        ("accent3", "438068"),
        ("accent4", "8F5C83"),
        ("accent5", "93623B"),
        ("accent6", "5B65A0"),
        ("hlink", "305EAE"),
        ("folHlink", "705179"),
    ] {
        let _ = write!(xml, "<a:{name}><a:srgbClr val=\"{value}\"/></a:{name}>");
    }
    xml.push_str("</a:clrScheme><a:fontScheme name=\"Liris\">");
    for (kind, font) in [("majorFont", "Georgia"), ("minorFont", "Arial")] {
        let _ = write!(
            xml,
            "<a:{kind}><a:latin typeface=\"{font}\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:{kind}>"
        );
    }
    xml.push_str("</a:fontScheme><a:fmtScheme name=\"Liris\"><a:fillStyleLst>");
    for tint in [100_000, 75_000, 50_000] {
        scheme_fill(&mut xml, tint);
    }
    xml.push_str("</a:fillStyleLst><a:lnStyleLst>");
    for width in [12_700, 25_400, 38_100] {
        let _ = write!(xml, "<a:ln w=\"{width}\">");
        scheme_fill(&mut xml, 100_000);
        xml.push_str("<a:prstDash val=\"solid\"/></a:ln>");
    }
    xml.push_str("</a:lnStyleLst><a:effectStyleLst>");
    for _ in 0..3 {
        xml.push_str("<a:effectStyle><a:effectLst/></a:effectStyle>");
    }
    xml.push_str("</a:effectStyleLst><a:bgFillStyleLst>");
    for tint in [100_000, 85_000, 65_000] {
        scheme_fill(&mut xml, tint);
    }
    xml.push_str("</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>");
    xml
}

fn scheme_fill(xml: &mut String, tint: u32) {
    let _ = write!(
        xml,
        "<a:solidFill><a:schemeClr val=\"phClr\"><a:tint val=\"{tint}\"/></a:schemeClr></a:solidFill>"
    );
}
