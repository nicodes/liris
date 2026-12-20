use std::fmt::Write;

use roxmltree::Node;

use super::super::{
    Address,
    freeze::{FreezeImportWarning, FreezePanes},
};

pub(super) fn read(root: Node<'_, '_>, ns: &str) -> (FreezePanes, Option<FreezeImportWarning>) {
    let mut panes = root
        .children()
        .filter(|node| node.has_tag_name((ns, "sheetViews")))
        .flat_map(|views| {
            views
                .children()
                .filter(|node| node.has_tag_name((ns, "sheetView")))
        })
        .flat_map(|view| {
            view.children()
                .filter(|node| node.has_tag_name((ns, "pane")))
                .map(move |pane| (view, pane))
        });
    let Some((view, pane)) = panes.next() else {
        return (FreezePanes::default(), None);
    };
    let omitted = |warning| (FreezePanes::default(), Some(warning));
    if panes.next().is_some() || !matches!(view.attribute("workbookViewId"), None | Some("0")) {
        return omitted(FreezeImportWarning::AmbiguousViews);
    }
    if pane.attribute("state") != Some("frozen") {
        return omitted(FreezeImportWarning::UnsupportedPane);
    }
    let count = |key| {
        pane.attribute(key)
            .unwrap_or("0")
            .parse::<f64>()
            .ok()
            .filter(|value| (0.0..=f64::from(u32::MAX)).contains(value) && value.fract() == 0.0)
            .map(|value| value as u32)
    };
    let (Some(rows), Some(columns)) = (count("ySplit"), count("xSplit")) else {
        return omitted(FreezeImportWarning::InvalidPane);
    };
    let freeze = FreezePanes { rows, columns };
    if freeze.validate().is_err()
        || freeze.is_clear()
        || pane.attribute("topLeftCell").is_some_and(|cell| {
            Address::parse(cell).map_or(true, |address| {
                address.row() < rows || address.col() < columns
            })
        })
    {
        return omitted(FreezeImportWarning::InvalidPane);
    }
    (freeze, None)
}

pub(super) fn write(xml: &mut String, freeze: FreezePanes) {
    if freeze.is_clear() {
        return;
    }
    let anchor = freeze.anchor();
    let selected = match (freeze.rows > 0, freeze.columns > 0) {
        (true, true) => "bottomRight",
        (true, false) => "bottomLeft",
        _ => "topRight",
    };
    xml.push_str(r#"<sheetViews><sheetView workbookViewId="0"><pane"#);
    if freeze.columns > 0 {
        write!(xml, r#" xSplit="{}""#, freeze.columns).unwrap();
    }
    if freeze.rows > 0 {
        write!(xml, r#" ySplit="{}""#, freeze.rows).unwrap();
    }
    write!(xml,r#" topLeftCell="{anchor}" activePane="{selected}" state="frozen"/><selection pane="{selected}" activeCell="{anchor}" sqref="{anchor}"/></sheetView></sheetViews>"#).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

    fn import(views: &str) -> (FreezePanes, Option<FreezeImportWarning>) {
        let xml = format!(
            r#"<worksheet xmlns="{NS}"><sheetPr via="test"/><sheetViews>{views}</sheetViews><sheetData/></worksheet>"#
        );
        let sheet = roxmltree::Document::parse(&xml).unwrap();
        read(sheet.root_element(), NS)
    }

    #[test]
    fn frozen_pane_import_uses_counts_not_the_scrolled_corner() {
        let (pane, warning) = import(
            r#"<sheetView workbookViewId="0" showGridLines="0" zoomScale="115"><pane xSplit="2.0" ySplit="3" topLeftCell="H40" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="H40" sqref="H40"/></sheetView>"#,
        );
        assert_eq!(
            pane,
            FreezePanes {
                rows: 3,
                columns: 2
            }
        );
        assert!(warning.is_none());
        let mut exported = String::new();
        write(&mut exported, pane);
        assert!(exported.contains(r#"topLeftCell="C4" activePane="bottomRight" state="frozen""#));
        let (row, warning) = import(
            r#"<sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="C3" state="frozen"/></sheetView><sheetView workbookViewId="1" zoomScale="80"/>"#,
        );
        assert_eq!(
            row,
            FreezePanes {
                rows: 1,
                columns: 0
            }
        );
        assert!(warning.is_none());
    }

    #[test]
    fn unsupported_or_ambiguous_pane_views_are_omitted_with_specific_diagnostics() {
        for state in ["split", "frozenSplit"] {
            let (pane, warning) = import(&format!(
                r#"<sheetView workbookViewId="0"><pane xSplit="120" state="{state}"/></sheetView>"#
            ));
            assert!(pane.is_clear());
            assert!(matches!(
                warning,
                Some(FreezeImportWarning::UnsupportedPane)
            ));
        }
        let (pane, warning) = import(
            r#"<sheetView workbookViewId="0"><pane xSplit="1.5" state="frozen"/></sheetView>"#,
        );
        assert!(pane.is_clear());
        assert!(matches!(warning, Some(FreezeImportWarning::InvalidPane)));
        let (pane, warning) = import(
            r#"<sheetView workbookViewId="1"><pane xSplit="1" state="frozen"/></sheetView>"#,
        );
        assert!(pane.is_clear());
        assert!(matches!(warning, Some(FreezeImportWarning::AmbiguousViews)));
        let (pane, warning) = import(
            r#"<sheetView workbookViewId="0"><pane xSplit="1" state="frozen"/></sheetView><sheetView workbookViewId="1"><pane ySplit="1" state="frozen"/></sheetView>"#,
        );
        assert!(pane.is_clear());
        assert!(matches!(warning, Some(FreezeImportWarning::AmbiguousViews)));
    }
}
