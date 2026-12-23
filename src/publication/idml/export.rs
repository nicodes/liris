use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

use serde_json::Value;

use crate::publication::story::{DEFAULT_COLUMN_GUTTER_MM, runs};
use crate::publication::{Side, scene::PublicationScene};
use crate::{Blend, Document, Shape};

use super::{
    Artwork, BaselineMode, Frame, HEADER, LIRIS_BODY, Layout, NONE, NS, PT_PER_MM, PX_PER_PT, Page,
    Rect, Story, Style, Template, esc, import::spread_counts, mm_edges, package,
};

pub(super) fn model(document: &Document) -> Result<Layout, String> {
    if document.has_ink() {
        return model(&document.project_ink()?);
    }
    let layout = document
        .publication
        .as_ref()
        .ok_or("start a publication before exporting IDML")?;
    if document.has_draw_appearance() {
        return Err("IDML cannot preserve Draw vector patterns or live filters".into());
    }
    if document.has_smart_objects() {
        return Err("IDML cannot preserve embedded Smart Object editability".into());
    }
    for table in layout.stories.exchange_tables() {
        super::table::validate_export(table)?;
    }
    let scene = PublicationScene::new(document, layout)?;
    let mut warnings = BTreeSet::new();
    if !layout.imported_artwork.is_empty() {
        warnings.insert("Imported graphic frame identities and unresolved artwork references are omitted from IDML exchange.".into());
    }
    if layout.stories.has_index() {
        warnings.insert("Publication index references and regeneration settings are omitted. The generated index remains an editable story.".into());
    }
    if !layout.text_wrap.is_empty() {
        warnings.insert("Publication text wrap rules are omitted. Text will reflow around the unchanged frame rectangles without artwork exclusions.".into());
    }
    if document.has_canvas_components() {
        warnings.insert(
            "Canvas component definitions, variant links, and linked group artwork are omitted."
                .into(),
        );
    }
    if layout
        .pages
        .iter()
        .enumerate()
        .any(|(index, _)| layout.folio(index).is_some())
    {
        warnings
            .insert("Automatic folio artwork is omitted; section numbering is retained.".into());
    }
    let pages = layout.pages.iter().map(|page| {
        if page.detached || !page.overrides.is_empty() {
            warnings.insert("Local parent overrides become ordinary page artwork; individual inheritance links are omitted.".into());
        }
        Page {
            id: page.id.clone(),
            name: page.name.clone(),
            parent: if page.detached { None } else { page.parent.clone() },
            margins: page.margins,
        }
    }).collect();
    let parents = layout
        .parents
        .iter()
        .map(|parent| Template {
            id: parent.id.clone(),
            name: parent.name.clone(),
        })
        .collect();
    let state = serde_json::to_value(&layout.stories).expect("native story data is serializable");
    let rows = |key| {
        state[key]
            .as_array()
            .expect("native publication story array")
    };
    let styles = rows("styles")
        .iter()
        .map(|style| {
            if !style["font"].is_null() {
                warnings.insert(
                    "Embedded Liris fonts are replaced with a standard DejaVu Sans font reference."
                        .into(),
                );
            }
            Style {
                id: string(style, "id"),
                name: string(style, "name"),
                size: decimal(style, "size") / PX_PER_PT,
                leading: decimal(style, "leading"),
                fixed_leading: style["fixed_leading"]
                    .as_f64()
                    .map(|value| value / PX_PER_PT),
                automatic_leading: decimal(style, "leading"),
                align: string(style, "align"),
                fill: string(style, "fill"),
            }
        })
        .collect();
    let stories: Vec<_> = rows("stories")
        .iter()
        .map(|story| Story {
            id: string(story, "id"),
            name: string(story, "name"),
            text: string(story, "text"),
            style: string(story, "style"),
            paragraph_styles: story
                .get("paragraph_styles")
                .map(|styles| {
                    serde_json::from_value(styles.clone()).expect("native paragraph styles")
                })
                .unwrap_or_default(),
            runs: story
                .get("runs")
                .map(|runs| {
                    serde_json::from_value(runs.clone()).expect("native character formatting")
                })
                .unwrap_or_default(),
            order: story["frames"]
                .as_array()
                .expect("native story thread")
                .iter()
                .map(|id| id.as_str().expect("frame ID").to_owned())
                .collect(),
            tables: layout
                .stories
                .exchange_tables()
                .iter()
                .filter(|table| table.story == string(story, "id"))
                .cloned()
                .collect(),
        })
        .collect();
    let frames = rows("frames")
        .iter()
        .map(|frame| {
            let r = &frame["rect"];
            Frame {
                id: string(frame, "id"),
                name: string(frame, "name"),
                page: string(frame, "page"),
                rect: Rect {
                    x: decimal(r, "x_mm") * PT_PER_MM,
                    y: decimal(r, "y_mm") * PT_PER_MM,
                    w: decimal(r, "width_mm") * PT_PER_MM,
                    h: decimal(r, "height_mm") * PT_PER_MM,
                },
                padding: decimal(r, "padding_mm") * PT_PER_MM,
                first_baseline: frame.get("first_baseline").map(|value| {
                    serde_json::from_value(value.clone()).expect("native first baseline")
                }),
                column_count: frame["column_count"].as_u64().unwrap_or(1) as usize,
                column_gutter: frame["column_gutter_mm"]
                    .as_f64()
                    .unwrap_or(DEFAULT_COLUMN_GUTTER_MM)
                    * PT_PER_MM,
            }
        })
        .collect();
    if stories.iter().any(|story: &Story| {
        story
            .text
            .chars()
            .any(|ch| matches!(ch, '\u{fffe}' | '\u{ffff}'))
    }) {
        return Err("A story contains characters that cannot be represented in IDML XML".into());
    }
    let mut art = Vec::new();
    let layers: BTreeMap<_, _> = document
        .layers
        .iter()
        .map(|layer| (layer.id.as_str(), layer))
        .collect();
    for board in layout
        .parents
        .iter()
        .map(|parent| &parent.id)
        .chain(layout.pages.iter().map(|page| &page.id))
    {
        let origin = scene.board(board)?;
        for id in scene.roots(board) {
            let Some(layer) = layers.get(id) else {
                warnings.insert("Grouped artwork is omitted; only top-level rectangles and ellipses are exchanged.".into());
                continue;
            };
            if layer.instance.is_some() {
                warnings.insert("Symbol and composition instances are omitted.".into());
                continue;
            }
            if layer.span.is_some() || !layer.keyframes.is_empty() {
                warnings
                    .insert("Timed artwork uses the saved base geometry without animation.".into());
            }
            let kind = match layer.kind {
                Shape::Rectangle => "rectangle",
                Shape::Ellipse => "ellipse",
                _ => {
                    warnings.insert(
                        "Paths, standalone text layers, and raster artwork are omitted.".into(),
                    );
                    continue;
                }
            };
            let transform = layer
                .transform
                .map(|matrix| matrix.0)
                .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            let [a, b, c, d, tx, ty] = transform;
            if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
                warnings.insert("Rotated, skewed, reflected, or scaled artwork is omitted.".into());
                continue;
            }
            if layer.gradient.is_some()
                || layer.blend != Blend::Normal
                || layer.opacity != 1.0
                || !layer.stroke_style.is_default()
                || layer.fill_token.is_some()
                || layer.stroke_token.is_some()
            {
                warnings.insert("Artwork gradients, color token bindings, transparency, blends, and advanced strokes are simplified.".into());
            }
            let rect = Rect {
                x: (layer.x + tx - origin.x) / PX_PER_PT,
                y: (layer.y + ty - origin.y) / PX_PER_PT,
                w: layer.width / PX_PER_PT,
                h: layer.height / PX_PER_PT,
            };
            if rect.x + rect.w / 2.0 < 0.0
                || rect.x + rect.w / 2.0 >= origin.width / PX_PER_PT
                || rect.y + rect.h / 2.0 < 0.0
                || rect.y + rect.h / 2.0 >= origin.height / PX_PER_PT
            {
                warnings.insert("Artwork centered outside the page trim is omitted.".into());
                continue;
            }
            art.push(Artwork {
                id: layer.id.clone(),
                name: layer.name.clone().unwrap_or_else(|| layer.id.clone()),
                board: board.clone(),
                kind,
                rect,
                fill: layer.fill.clone(),
                stroke: layer.stroke.clone(),
                stroke_width: layer.stroke_width / PX_PER_PT,
                visible: layer.visible,
                locked: layer.locked,
            });
        }
    }
    let mut pages: Vec<Page> = pages;
    let mut inherited = Vec::new();
    for (source, target) in layout.pages.iter().zip(&mut pages) {
        if let Some(parent) = &source.parent
            && !source.detached
            && !source.overrides.is_empty()
        {
            inherited.extend(
                art.iter()
                    .filter(|item| {
                        &item.board == parent
                            && !source.overrides.iter().any(|entry| entry.source == item.id)
                    })
                    .map(|item| Artwork {
                        board: target.id.clone(),
                        ..item.clone()
                    }),
            );
            target.parent = None;
        }
    }
    inherited.append(&mut art);
    let art = inherited;
    if art.len() > 256 {
        return Err("IDML export supports up to 256 editable artwork items".into());
    }
    Ok(Layout {
        width: layout.width_mm * PT_PER_MM,
        height: layout.height_mm * PT_PER_MM,
        facing: layout.facing,
        side: layout.start_side,
        start: layout.start_number,
        sections: layout.sections.clone(),
        margins: layout.margins,
        parents,
        pages,
        styles,
        stories,
        frames,
        art,
        warnings,
        recovered: false,
        native_digest: None,
        linked_assets: Vec::new(),
        linked_source_groups: Default::default(),
    })
}

fn string(value: &Value, key: &str) -> String {
    value[key].as_str().expect("native story string").to_owned()
}
fn decimal(value: &Value, key: &str) -> f64 {
    value[key].as_f64().expect("native story number")
}

struct Writer<'a> {
    model: &'a Layout,
    counter: u32,
    ids: BTreeMap<(&'static str, &'a str), String>,
    colors: BTreeMap<String, String>,
    parts: Vec<(String, String)>,
    map: String,
}

impl<'a> Writer<'a> {
    fn allocate(&mut self) -> String {
        self.counter += 1;
        format!("u{:x}", self.counter)
    }

    fn ids(&mut self, kind: &'static str, ids: impl IntoIterator<Item = &'a str>) {
        for key in ids {
            let id = self.allocate();
            self.ids.insert((kind, key), id);
        }
    }

    fn add(&mut self, kind: &str, path: String, xml: String) {
        writeln!(self.map, "<idPkg:{kind} src=\"{path}\"/>").unwrap();
        self.parts.push((path, xml));
    }

    fn paint(&self, color: &str) -> &str {
        if color == "none" {
            "Swatch/None"
        } else {
            self.colors
                .get(&canonical(color))
                .map(String::as_str)
                .unwrap_or("Color/Black")
        }
    }

    fn style_id(&self, native: &str) -> String {
        if native == "body" {
            LIRIS_BODY.into()
        } else {
            format!("ParagraphStyle/{}", self.ids[&("style", native)])
        }
    }

    fn resources(&mut self) {
        let mut colors = BTreeSet::new();
        for item in &self.model.art {
            for color in [&item.fill, &item.stroke] {
                if color != "none" {
                    colors.insert(canonical(color));
                }
            }
        }
        colors.extend(self.model.styles.iter().map(|style| canonical(&style.fill)));
        colors.extend(self.model.stories.iter().flat_map(|story| {
            story
                .runs
                .iter()
                .filter_map(|run| run.appearance.fill.as_deref())
                .map(canonical)
        }));
        for table in self.model.stories.iter().flat_map(|story| &story.tables) {
            for color in [
                &table.style.header_fill,
                &table.style.header_text,
                &table.style.body_fill,
                &table.style.alternate_fill,
                &table.style.border,
            ] {
                if color != "none" {
                    colors.insert(canonical(color));
                }
            }
            for cell in table.rows.iter().flat_map(|row| &row.cells) {
                for color in [cell.fill.as_deref(), cell.text_color.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if color != "none" {
                        colors.insert(canonical(color));
                    }
                }
            }
        }
        let mut graphic = root("Graphic");
        graphic.push_str("<Color Self=\"Color/Black\" Name=\"Black\" Model=\"Process\" Space=\"RGB\" ColorValue=\"0 0 0\"/><Color Self=\"Color/Paper\" Name=\"Paper\" Model=\"Process\" Space=\"RGB\" ColorValue=\"255 255 255\"/><Swatch Self=\"Swatch/None\" Name=\"None\"/>");
        for (index, color) in colors.into_iter().enumerate() {
            let id = format!("Color/Liris{}", index + 1);
            let rgb = u32::from_str_radix(&color[1..], 16).unwrap_or(0);
            writeln!(graphic,"<Color Self=\"{id}\" Name=\"{}\" Model=\"Process\" Space=\"RGB\" ColorValue=\"{} {} {}\"/>",esc(&color),(rgb>>16)&255,(rgb>>8)&255,rgb&255).unwrap();
            self.colors.insert(color, id);
        }
        graphic.push_str("</idPkg:Graphic>");
        self.add("Graphic", "Resources/Graphic.xml".into(), graphic);
        let mut fonts = root("Fonts");
        fonts.push_str("<FontFamily Self=\"u2\" Name=\"DejaVu Sans\"><Font Self=\"u3\" Name=\"DejaVu Sans Regular\" FontFamily=\"DejaVu Sans\" FontStyleName=\"Regular\" PostScriptName=\"DejaVuSans\" FontType=\"TrueType\" Status=\"Installed\"/></FontFamily></idPkg:Fonts>");
        self.add("Fonts", "Resources/Fonts.xml".into(), fonts);
        let mut styles = root("Styles");
        styles.push_str("<RootCharacterStyleGroup Self=\"u4\"><CharacterStyle Self=\"CharacterStyle/$ID/[No character style]\" Name=\"$ID/[No character style]\"/></RootCharacterStyleGroup><RootParagraphStyleGroup Self=\"u5\"><ParagraphStyle Self=\"ParagraphStyle/$ID/[No paragraph style]\" Name=\"$ID/[No paragraph style]\" PointSize=\"12\" Justification=\"LeftAlign\" FontStyle=\"Regular\" FillColor=\"Color/Black\" Hyphenation=\"false\"><Properties><AppliedFont type=\"string\">DejaVu Sans</AppliedFont></Properties></ParagraphStyle>");
        for style in &self.model.styles {
            let id = self.style_id(&style.id);
            let align = match style.align.as_str() {
                "center" => "CenterAlign",
                "right" => "RightAlign",
                _ => "LeftAlign",
            };
            write!(
                styles,
                "<ParagraphStyle Self=\"{id}\" Name=\"{}\" PointSize=\"{}\" AutoLeading=\"{}\"",
                esc(&style.name),
                style.size,
                style.automatic_leading * 100.0
            )
            .unwrap();
            if let Some(leading) = style.fixed_leading {
                write!(styles, " Leading=\"{leading}\"").unwrap();
            }
            writeln!(styles," Justification=\"{align}\" FontStyle=\"Regular\" FillColor=\"{}\" Hyphenation=\"false\"><Properties><AppliedFont type=\"string\">DejaVu Sans</AppliedFont></Properties></ParagraphStyle>",self.paint(&style.fill)).unwrap();
        }
        styles.push_str("</RootParagraphStyleGroup><RootObjectStyleGroup Self=\"u6\"><ObjectStyle Self=\"ObjectStyle/$ID/[None]\" Name=\"$ID/[None]\" EnableFill=\"false\" EnableStroke=\"false\"/><ObjectStyle Self=\"ObjectStyle/$ID/[Normal Text Frame]\" Name=\"$ID/[Normal Text Frame]\" EnableFill=\"false\" EnableStroke=\"false\" EnableParagraphStyle=\"false\"/></RootObjectStyleGroup></idPkg:Styles>");
        self.add("Styles", "Resources/Styles.xml".into(), styles);
        let mut prefs = root("Preferences");
        write!(prefs,"<DocumentPreference PageWidth=\"{:.8}\" PageHeight=\"{:.8}\" PagesPerDocument=\"{}\" FacingPages=\"{}\" PageBinding=\"LeftToRight\" AllowPageShuffle=\"true\"/>",self.model.width,self.model.height,self.model.pages.len(),self.model.facing).unwrap();
        margin(&mut prefs, self.model.margins);
        prefs.push_str("<ViewPreference HorizontalMeasurementUnits=\"Points\" VerticalMeasurementUnits=\"Points\" RulerOrigin=\"SpreadOrigin\" PointsPerInch=\"72\"/></idPkg:Preferences>");
        self.add("Preferences", "Resources/Preferences.xml".into(), prefs);
    }

    fn artwork(&mut self, output: &mut String, board: &str, x: f64, y: f64) {
        for item in self.model.art.iter().filter(|item| item.board == board) {
            let id = self.allocate();
            let tag = if item.kind == "ellipse" {
                "Oval"
            } else {
                "Rectangle"
            };
            writeln!(output,"<{tag} Self=\"{id}\" ContentType=\"Unassigned\" Name=\"{}\" ItemLayer=\"u1\" Visible=\"{}\" Locked=\"{}\" Nonprinting=\"false\" AppliedObjectStyle=\"ObjectStyle/$ID/[None]\" ItemTransform=\"1 0 0 1 {x:.8} {y:.8}\" FillColor=\"{}\" FillTint=\"100\" StrokeColor=\"{}\" StrokeWeight=\"{:.8}\" StrokeTint=\"100\" StrokeType=\"StrokeStyle/$ID/Solid\">",esc(&item.name),item.visible,item.locked,self.paint(&item.fill),self.paint(&item.stroke),item.stroke_width).unwrap();
            geometry(output, item.rect, item.kind == "ellipse");
            writeln!(output, "</{tag}>").unwrap();
        }
    }

    fn masters(&mut self) {
        for (index, master) in self.model.parents.iter().enumerate() {
            let id = self.ids[&("parent", master.id.as_str())].clone();
            let name = esc(&master.name);
            let mut xml = root("MasterSpread");
            let count = if self.model.facing { 2 } else { 1 };
            let prefix = ((b'A' + index as u8) as char).to_string();
            let base = esc(master
                .name
                .strip_prefix(&format!("{prefix}-"))
                .unwrap_or(&master.name));
            writeln!(xml,"<MasterSpread Self=\"{id}\" Name=\"{name}\" NamePrefix=\"{prefix}\" BaseName=\"{base}\" ShowMasterItems=\"true\" PageCount=\"{count}\" ItemTransform=\"1 0 0 1 0 0\">").unwrap();
            let y = -self.model.height / 2.0;
            for index in 0..count {
                let page = self.allocate();
                let x = if count == 2 && index == 0 {
                    -self.model.width
                } else {
                    0.0
                };
                self.page(&mut xml, &page, &prefix, NONE, self.model.margins, (x, y));
            }
            if count == 2 {
                self.artwork(&mut xml, &master.id, -self.model.width, y);
            }
            self.artwork(&mut xml, &master.id, 0.0, y);
            xml.push_str("</MasterSpread></idPkg:MasterSpread>");
            self.add(
                "MasterSpread",
                format!("MasterSpreads/MasterSpread_{id}.xml"),
                xml,
            );
        }
    }

    fn page(
        &self,
        xml: &mut String,
        id: &str,
        name: &str,
        parent: &str,
        m: super::Margins,
        (x, y): (f64, f64),
    ) {
        writeln!(xml,"<Page Self=\"{id}\" Name=\"{}\" AppliedMaster=\"{parent}\" LayoutRule=\"Off\" OverrideList=\"\" GeometricBounds=\"0 0 {:.8} {:.8}\" ItemTransform=\"1 0 0 1 {x:.8} {y:.8}\">",esc(name),self.model.height,self.model.width).unwrap();
        margin(xml, m);
        xml.push_str("</Page>\n");
    }

    fn spreads(&mut self) {
        let groups = spread_counts(self.model.pages.len(), self.model.facing, self.model.side);
        let mut offset = 0;
        let y = -self.model.height / 2.0;
        for count in groups {
            let ids = &self.model.pages[offset..offset + count];
            let id = self.allocate();
            let binding = usize::from(
                self.model.facing
                    && (count == 2 || (self.model.side == Side::Left) == offset.is_multiple_of(2)),
            );
            let x = |index: usize| (index as f64 - binding as f64) * self.model.width;
            let mut xml = root("Spread");
            writeln!(xml,"<Spread Self=\"{id}\" ShowMasterItems=\"true\" PageCount=\"{count}\" BindingLocation=\"{binding}\" AllowPageShuffle=\"true\" ItemTransform=\"1 0 0 1 0 0\">").unwrap();
            for (index, page) in ids.iter().enumerate() {
                let parent = page
                    .parent
                    .as_deref()
                    .map(|id| self.ids[&("parent", id)].as_str())
                    .unwrap_or(NONE);
                self.page(
                    &mut xml,
                    &self.ids[&("page", page.id.as_str())],
                    &page.name,
                    parent,
                    page.margins.unwrap_or(self.model.margins),
                    (x(index), y),
                );
            }
            for (index, page) in ids.iter().enumerate() {
                self.artwork(&mut xml, &page.id, x(index), y);
                for frame in self
                    .model
                    .frames
                    .iter()
                    .filter(|frame| frame.page == page.id)
                {
                    self.frame(&mut xml, frame, x(index), y);
                }
            }
            xml.push_str("</Spread></idPkg:Spread>");
            self.add("Spread", format!("Spreads/Spread_{id}.xml"), xml);
            offset += count;
        }
    }

    fn frame(&self, xml: &mut String, frame: &Frame, x: f64, y: f64) {
        let (story, prev, next) = self
            .model
            .stories
            .iter()
            .find_map(|story| {
                let index = story.order.iter().position(|id| id == &frame.id)?;
                Some((
                    self.ids[&("story", story.id.as_str())].as_str(),
                    index
                        .checked_sub(1)
                        .map(|i| self.ids[&("frame", story.order[i].as_str())].as_str())
                        .unwrap_or(NONE),
                    story
                        .order
                        .get(index + 1)
                        .map(|id| self.ids[&("frame", id.as_str())].as_str())
                        .unwrap_or(NONE),
                ))
            })
            .unwrap_or((NONE, NONE, NONE));
        writeln!(xml,"<TextFrame Self=\"{}\" ParentStory=\"{story}\" PreviousTextFrame=\"{prev}\" NextTextFrame=\"{next}\" ContentType=\"TextType\" Name=\"{}\" ItemLayer=\"u1\" Visible=\"true\" Locked=\"false\" Nonprinting=\"false\" AppliedObjectStyle=\"ObjectStyle/$ID/[Normal Text Frame]\" ItemTransform=\"1 0 0 1 {x:.8} {y:.8}\" FillColor=\"Swatch/None\" StrokeColor=\"Swatch/None\" StrokeWeight=\"0\">",self.ids[&("frame",frame.id.as_str())],esc(&frame.name)).unwrap();
        geometry(xml, frame.rect, false);
        let baseline = match frame.first_baseline.map(|baseline| baseline.mode) {
            None | Some(BaselineMode::Ascent) => "AscentOffset",
            Some(BaselineMode::CapHeight) => "CapHeight",
            Some(BaselineMode::XHeight) => "XHeight",
            Some(BaselineMode::EmBox) => "EmboxHeight",
            Some(BaselineMode::Fixed) => "FixedHeight",
            Some(BaselineMode::Leading) => "LeadingOffset",
        };
        write!(xml, "<TextFramePreference TextColumnCount=\"{}\" VerticalJustification=\"TopAlign\" FirstBaselineOffset=\"{baseline}\"",frame.column_count).unwrap();
        if frame.column_count > 1 {
            xml.push_str(" UseFixedColumnWidth=\"false\" UseFlexibleColumnWidth=\"false\" VerticalBalanceColumns=\"false\"");
        }
        if frame.column_count > 1
            || (frame.column_gutter - DEFAULT_COLUMN_GUTTER_MM * PT_PER_MM).abs() > 1e-9
        {
            write!(xml, " TextColumnGutter=\"{:.8}\"", frame.column_gutter).unwrap();
        }
        if let Some(baseline) = frame.first_baseline {
            write!(
                xml,
                " MinimumFirstBaselineOffset=\"{:.8}\"",
                baseline.minimum_mm * PT_PER_MM
            )
            .unwrap();
        }
        xml.push_str(" AutoSizingType=\"Off\"><Properties><InsetSpacing type=\"list\">");
        for _ in 0..4 {
            write!(
                xml,
                "<ListItem type=\"unit\">{:.8}</ListItem>",
                frame.padding
            )
            .unwrap();
        }
        xml.push_str("</InsetSpacing></Properties></TextFramePreference></TextFrame>\n");
    }

    fn stories(&mut self) {
        for story in &self.model.stories {
            let id = self.ids[&("story", story.id.as_str())].clone();
            let mut xml = root("Story");
            writeln!(xml,"<Story Self=\"{id}\" AppliedTOCStyle=\"n\" TrackChanges=\"false\" StoryTitle=\"{}\"><StoryPreference StoryOrientation=\"Horizontal\" StoryDirection=\"LeftToRightDirection\"/>",esc(&story.name)).unwrap();
            let mut tables: Vec<_> = story.tables.iter().collect();
            tables.sort_by_key(|table| table.anchor);
            let mut tables = tables.into_iter().peekable();
            let base = self
                .model
                .styles
                .iter()
                .find(|style| style.id == story.style)
                .expect("validated story style");
            let style_id = self.style_id(&story.style);
            let mut characters = 0;
            let lines = story.text.split('\n');
            let count = lines.clone().count();
            let spans = runs::byte_spans(&story.text, &story.runs);
            let mut offset = 0;
            for (index, line) in lines.enumerate() {
                while tables
                    .peek()
                    .is_some_and(|table| table.anchor == characters)
                {
                    let table = tables.next().unwrap();
                    super::table::write(
                        &mut xml,
                        table,
                        &self.ids[&("table", table.id.as_str())],
                        &style_id,
                        base,
                        |color| self.paint(color),
                    );
                }
                let style = self.style_id(
                    story
                        .paragraph_styles
                        .get(&(index + 1))
                        .unwrap_or(&story.style),
                );
                write!(
                    xml,
                    "<ParagraphStyleRange AppliedParagraphStyle=\"{style}\">"
                )
                .unwrap();
                let end = offset + line.len() + usize::from(index + 1 < count);
                if end == offset {
                    xml.push_str("<CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\"><Content></Content></CharacterStyleRange>");
                }
                for (text, appearance) in runs::pieces(&story.text, offset, end, &spans) {
                    xml.push_str("<CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\"");
                    if let Some(appearance) = appearance {
                        if let Some(size) = appearance.size {
                            write!(xml, " PointSize=\"{}\"", size / PX_PER_PT).unwrap();
                        }
                        if let Some(fill) = &appearance.fill {
                            write!(xml, " FillColor=\"{}\"", self.paint(fill)).unwrap();
                        }
                        match appearance.leading {
                            Some(runs::Leading::Auto) => xml.push_str(" Leading=\"Auto\""),
                            Some(runs::Leading::Fixed(leading)) => {
                                write!(xml, " Leading=\"{}\"", leading / PX_PER_PT).unwrap();
                            }
                            None => {}
                        }
                    }
                    let visible = text.strip_suffix('\n').unwrap_or(text);
                    write!(xml, "><Content>{}</Content>", esc(visible)).unwrap();
                    if text.ends_with('\n') {
                        xml.push_str("<Br/>");
                    }
                    xml.push_str("</CharacterStyleRange>");
                }
                characters += story.text[offset..end].chars().count();
                offset = end;
                xml.push_str("</ParagraphStyleRange>\n");
            }
            for table in tables {
                super::table::write(
                    &mut xml,
                    table,
                    &self.ids[&("table", table.id.as_str())],
                    &style_id,
                    base,
                    |color| self.paint(color),
                );
            }
            xml.push_str("</Story></idPkg:Story>");
            self.add("Story", format!("Stories/Story_{id}.xml"), xml);
        }
    }
}

fn canonical(color: &str) -> String {
    let color = color.to_ascii_lowercase();
    if color.len() == 4 {
        let expanded = color[1..]
            .chars()
            .flat_map(|ch| [ch, ch])
            .collect::<String>();
        format!("#{expanded}")
    } else if color.len() == 7 && color.starts_with('#') {
        color
    } else {
        "#000000".into()
    }
}

fn root(tag: &str) -> String {
    format!("{HEADER}<idPkg:{tag} xmlns:idPkg=\"{NS}\" DOMVersion=\"16.0\">\n")
}

fn margin(xml: &mut String, m: super::Margins) {
    let [top, bottom, left, right] = mm_edges(m);
    writeln!(xml,"<MarginPreference Top=\"{top:.8}\" Bottom=\"{bottom:.8}\" Left=\"{left:.8}\" Right=\"{right:.8}\" ColumnCount=\"1\" ColumnGutter=\"12\" ColumnDirection=\"Horizontal\"/>").unwrap();
}

fn geometry(xml: &mut String, r: Rect, ellipse: bool) {
    xml.push_str(
        "<Properties><PathGeometry><GeometryPathType PathOpen=\"false\"><PathPointArray>\n",
    );
    let x = r.x;
    let y = r.y;
    let right = x + r.w;
    let bottom = y + r.h;
    if ellipse {
        let cx = x + r.w / 2.0;
        let cy = y + r.h / 2.0;
        let hx = r.w * 0.2761423749153967;
        let hy = r.h * 0.2761423749153967;
        for (ax, ay, lx, ly, rx, ry) in [
            (cx, y, cx - hx, y, cx + hx, y),
            (right, cy, right, cy - hy, right, cy + hy),
            (cx, bottom, cx + hx, bottom, cx - hx, bottom),
            (x, cy, x, cy + hy, x, cy - hy),
        ] {
            point(xml, ax, ay, lx, ly, rx, ry);
        }
    } else {
        for (x, y) in [(x, y), (right, y), (right, bottom), (x, bottom)] {
            point(xml, x, y, x, y, x, y);
        }
    }
    xml.push_str("</PathPointArray></GeometryPathType></PathGeometry></Properties>\n");
}

fn point(xml: &mut String, x: f64, y: f64, lx: f64, ly: f64, rx: f64, ry: f64) {
    writeln!(xml,"<PathPointType Anchor=\"{x:.8} {y:.8}\" LeftDirection=\"{lx:.8} {ly:.8}\" RightDirection=\"{rx:.8} {ry:.8}\"/>").unwrap();
}

pub(super) fn write(model: &Layout) -> Result<Vec<u8>, String> {
    let mut writer = Writer {
        model,
        counter: 0x100,
        ids: BTreeMap::new(),
        parts: Vec::new(),
        colors: BTreeMap::new(),
        map: String::new(),
    };
    writer.ids("parent", model.parents.iter().map(|a| a.id.as_str()));
    writer.ids("page", model.pages.iter().map(|a| a.id.as_str()));
    writer.ids("style", model.styles.iter().map(|a| a.id.as_str()));
    writer.ids("story", model.stories.iter().map(|a| a.id.as_str()));
    writer.ids("frame", model.frames.iter().map(|a| a.id.as_str()));
    writer.ids(
        "table",
        model
            .stories
            .iter()
            .flat_map(|story| story.tables.iter().map(|table| table.id.as_str())),
    );
    let story_list = model
        .stories
        .iter()
        .map(|story| writer.ids[&("story", story.id.as_str())].as_str())
        .collect::<Vec<_>>()
        .join(" ");
    writer.map = format!(
        "{HEADER}<?aid style=\"50\" type=\"document\" readerVersion=\"6.0\" featureSet=\"257\" product=\"16.0(1)\"?>\n<Document xmlns:idPkg=\"{NS}\" DOMVersion=\"16.0\" Self=\"d\" Name=\"Publication.indd\" ZeroPoint=\"0 0\" ActiveLayer=\"u1\" StoryList=\"{story_list}\">\n<Layer Self=\"u1\" Name=\"Artwork\" Visible=\"true\" Locked=\"false\"/>\n"
    );

    writer.resources();
    writer.masters();
    writer.spreads();
    writer.stories();
    if model.sections.is_empty() {
        writeln!(writer.map,"<Section Self=\"u7\" Name=\"\" ContinueNumbering=\"false\" PageNumberStart=\"{}\" PageStart=\"{}\" SectionPrefix=\"\" IncludeSectionPrefix=\"false\"/>",model.start,writer.ids[&("page",model.pages[0].id.as_str())]).unwrap();
    } else {
        for (index, page) in model.pages.iter().enumerate() {
            let default = crate::publication::PublicationSection {
                start: Some(model.start),
                ..Default::default()
            };
            let Some(section) = model
                .sections
                .get(&page.id)
                .or_else(|| (index == 0).then_some(&default))
            else {
                continue;
            };
            let id = writer.allocate();
            let target = &writer.ids[&("page", page.id.as_str())];
            let start = section
                .start
                .map(|number| format!(" PageNumberStart=\"{number}\""))
                .unwrap_or_default();
            let prefix = esc(&section.prefix);
            let marker = esc(&section.marker);
            let style = section.style.idml();
            let continued = section.start.is_none();
            let include = section.include_prefix;
            let length = model.pages[index + 1..]
                .iter()
                .position(|page| model.sections.contains_key(&page.id))
                .map_or(model.pages.len() - index, |offset| offset + 1);
            writeln!(writer.map,"<Section Self=\"{id}\" Name=\"{prefix}\" PageStart=\"{target}\" Length=\"{length}\" ContinueNumbering=\"{continued}\"{start} SectionPrefix=\"{prefix}\" IncludeSectionPrefix=\"{include}\" Marker=\"{marker}\"><Properties><PageNumberStyle type=\"enumeration\">{style}</PageNumberStyle></Properties></Section>").unwrap();
        }
    }
    writer.map.push_str("</Document>");
    writer.parts.insert(0, ("designmap.xml".into(), writer.map));
    writer.parts.insert(0,("META-INF/container.xml".into(),format!("{HEADER}<container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\" version=\"1.0\"><rootfiles><rootfile full-path=\"designmap.xml\" media-type=\"application/vnd.adobe.indesign-idml-package\"/></rootfiles></container>")));
    package::write(writer.parts)
}
