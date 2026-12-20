use std::{fmt::Write as _, io::Write as _};

use serde_json::{Value, json};

use super::{DRAWING, RELATIONS, art, part_type, relation, relationships};
use crate::{
    Document,
    docs::slides::{
        Slide,
        media::{Chart, ChartKind, Content, Legend},
    },
};

mod av;
mod chart;
pub(super) const CHART_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";

#[derive(Default)]
pub(super) struct Parts {
    binary: Vec<(String, Vec<u8>)>,
    images: usize,
    charts: usize,
    clips: usize,
    pub(super) tables: bool,
}

impl Parts {
    pub(super) fn add(
        &mut self,
        source: &Slide,
        slide: &mut String,
        rels: &mut String,
        types: &mut String,
        write: &mut impl FnMut(&str, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut markup = String::new();
        for (index, object) in source.objects.iter().enumerate() {
            let rel = index + 3;
            let shape = index + 100;
            let id = &object.id;
            let mut name = String::new();
            art::escape(&mut name, &object.name)?;
            let [x, y, w, h] = object
                .bounds
                .map(|v| (f64::from(v) * 12700.0).round() as u32);
            let click = super::links::shape(&source.links, id)?;
            match &object.content {
                Content::Table { table } => {
                    self.tables = true;
                    super::table::write_table(
                        &mut markup,
                        table,
                        id,
                        shape,
                        &name,
                        &click,
                        [x, y, w, h],
                    )?;
                }
                Content::Rectangle { fill } => {
                    let rgb = &fill[1..];
                    let _ = write!(
                        markup,
                        r#"<p:sp><p:nvSpPr><p:cNvPr id="{shape}" name="LirisMedia:{id}" descr="{name}"{click}<p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="{rgb}"/></a:solidFill><a:ln><a:noFill/></a:ln></p:spPr></p:sp>"#
                    );
                }
                Content::Image { image, crop } => {
                    self.images += 1;
                    let file = format!("slide-image{}.{}", self.images, image.kind().extension());
                    let path = format!("ppt/media/{file}");
                    part_type(types, &path, image.kind().mime());
                    relation(rels, rel, "image", &format!("../media/{file}"));
                    self.binary.push((path, image.encoded()?));
                    let [l, t, r, b] = crop.map(|v| (v * 100_000.0).round() as u32);
                    let _ = write!(
                        markup,
                        r#"<p:pic><p:nvPicPr><p:cNvPr id="{shape}" name="LirisMedia:{id}" descr="{name}"{click}<p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId{rel}"/><a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
                    );
                }
                Content::Chart { chart } => {
                    self.charts += 1;
                    let number = self.charts;
                    let path = format!("ppt/charts/chart{number}.xml");
                    let sheet = format!("chart-data{number}.xlsx");
                    let sheet_path = format!("ppt/embeddings/{sheet}");
                    part_type(
                        types,
                        &path,
                        "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
                    );
                    part_type(
                        types,
                        &sheet_path,
                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    );
                    relation(rels, rel, "chart", &format!("../charts/chart{number}.xml"));
                    write(&path, &chart::encode(chart)?)?;
                    let mut chart_rels = relationships();
                    relation(
                        &mut chart_rels,
                        1,
                        "package",
                        &format!("../embeddings/{sheet}"),
                    );
                    chart_rels.push_str("</Relationships>");
                    write(
                        &format!("ppt/charts/_rels/chart{number}.xml.rels"),
                        &chart_rels,
                    )?;
                    self.binary.push((sheet_path, workbook(chart)?));
                    let _ = write!(
                        markup,
                        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{shape}" name="LirisMedia:{id}" descr="{name}"{click}<p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></p:xfrm><a:graphic><a:graphicData uri="{CHART_NS}"><c:chart xmlns:c="{CHART_NS}" r:id="rId{rel}"/></a:graphicData></a:graphic></p:graphicFrame>"#
                    );
                }
            }
        }
        let end = slide
            .find("</p:spTree>")
            .ok_or("PPTX slide lacks a shape tree")?;
        slide.insert_str(end, &markup);
        Ok(())
    }

    pub(super) fn finish<W: std::io::Write + std::io::Seek>(
        &self,
        archive: &mut zip::ZipWriter<W>,
        options: zip::write::SimpleFileOptions,
    ) -> Result<(), String> {
        for (path, data) in &self.binary {
            archive
                .start_file(path, options)
                .map_err(super::zip_error)?;
            archive
                .write_all(data)
                .map_err(|error| format!("cannot write slide media: {error}"))?;
        }
        Ok(())
    }
}

fn workbook(chart: &Chart) -> Result<Vec<u8>, String> {
    let mut book = Document::new_docs()?;
    let mut headers = vec![Value::Null];
    headers.extend(
        chart
            .series
            .iter()
            .map(|series| json!(format!("'{}", series.name))),
    );
    let mut rows = vec![headers];
    for (index, label) in chart.categories.iter().enumerate() {
        let mut row = vec![json!(format!("'{label}"))];
        row.extend(
            chart
                .series
                .iter()
                .map(|series| json!(series.values[index])),
        );
        rows.push(row);
    }
    book.edit(&[
        json!({"op":"add_sheet","id":"data","name":"Sheet1"}),
        json!({"op":"set_range","sheet":"data","start":"A1","values":rows}),
    ])?;
    book.export_xlsx()
}
