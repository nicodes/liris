use std::io::{Cursor, Read, Write};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

pub const MEDIA: &str = "application/vnd.adobe.indesign-idml-package";
pub const TEXT: &str = "Harbor & hill — café 水\n\n\tTide < three.\n";

const NS: &str = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging";

pub fn package(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, value) in std::iter::once(("mimetype", MEDIA)).chain(parts.iter().copied()) {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(value.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn wrapped(kind: &str, xml: &str) -> String {
    format!(r#"<idPkg:{kind} xmlns:idPkg="{NS}" DOMVersion="16.0">{xml}</idPkg:{kind}>"#)
}

const RECT: &str = r#"<Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
<PathPointType Anchor="20 30"/><PathPointType Anchor="65 30"/><PathPointType Anchor="65 55"/><PathPointType Anchor="20 55"/>
</PathPointArray></GeometryPathType></PathGeometry></Properties>"#;

pub fn fixture(broken_thread: bool, outside: bool) -> Vec<u8> {
    let relationship = if broken_thread { "n" } else { "frame-a" };
    let second_x = if outside { -220 } else { -200 };
    let second_rect = if outside {
        RECT.replace("20 ", "-2 ").replace("65 ", "40 ")
    } else {
        RECT.to_owned()
    };
    let map = format!(
        r#"<Document xmlns:idPkg="{NS}" DOMVersion="16.0">
<Layer Self="drawing" Name="Artwork"/><idPkg:Preferences src="Resources/Preferences.xml"/>
<idPkg:Styles src="Resources/Styles.xml"/><idPkg:MasterSpread src="MasterSpreads/Leaf.xml"/>
<idPkg:Spread src="Spreads/First.xml"/><idPkg:Spread src="Spreads/Second.xml"/>
<idPkg:Story src="Stories/Tide.xml"/><Section PageNumberStart="9" PageStart="first"/>
</Document>"#
    );
    let pref = wrapped(
        "Preferences",
        r#"<DocumentPreference PageWidth="200" PageHeight="250" FacingPages="true"/><MarginPreference Top="10" Bottom="12" Left="15" Right="22"/>"#,
    );
    let styles = wrapped(
        "Styles",
        r#"<RootParagraphStyleGroup><ParagraphStyle Self="ParagraphStyle/tide" Name="Tide Body" PointSize="12" Justification="CenterAlign"><Properties><AppliedFont type="string">DejaVu Sans</AppliedFont></Properties></ParagraphStyle></RootParagraphStyleGroup>"#,
    );
    let master = wrapped(
        "MasterSpread",
        r#"<MasterSpread Self="leaf" Name="Leaf"><Page Self="leaf-left" GeometricBounds="0 0 250 200" ItemTransform="1 0 0 1 -200 0"/><Page Self="leaf-right" GeometricBounds="0 0 250 200"/></MasterSpread>"#,
    );
    let first = wrapped(
        "Spread",
        &format!(
            r#"<Spread Self="spread-1" BindingLocation="0">
<Page Self="first" Name="Front" GeometricBounds="0 0 250 200" AppliedMaster="leaf"/>
<TextFrame Self="frame-a" ParentStory="tide" PreviousTextFrame="n" NextTextFrame="frame-b">{RECT}</TextFrame>
</Spread>"#
        ),
    );
    let second = wrapped(
        "Spread",
        &format!(
            r#"<Spread Self="spread-2" BindingLocation="1">
<Page Self="second" Name="Left" GeometricBounds="0 0 250 200" ItemTransform="1 0 0 1 -200 0" AppliedMaster="leaf"/>
<Page Self="third" Name="Right" GeometricBounds="0 0 250 200" AppliedMaster="leaf"/>
<TextFrame Self="frame-b" ParentStory="tide" PreviousTextFrame="{relationship}" NextTextFrame="n" ItemTransform="1 0 0 1 {second_x} 0">{second_rect}</TextFrame>
<Rectangle Self="mark" Name="Black marker" FillColor="Color/Black" StrokeColor="Color/Black" StrokeWeight="0">{RECT}</Rectangle>
</Spread>"#
        ),
    );
    let story = wrapped(
        "Story",
        r#"<Story Self="tide" StoryTitle="Tide notes">
<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide"><CharacterStyleRange><Content>Harbor &amp; hill — café 水</Content><Br/><Br/><Content>&#9;Tide &lt; three.</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
</Story>"#,
    );
    package(&[
        ("designmap.xml", &map),
        ("Resources/Preferences.xml", &pref),
        ("Resources/Styles.xml", &styles),
        ("MasterSpreads/Leaf.xml", &master),
        ("Spreads/First.xml", &first),
        ("Spreads/Second.xml", &second),
        ("Stories/Tide.xml", &story),
    ])
}

pub fn paragraph_fixture(inline_change: bool) -> Vec<u8> {
    let mut input = ZipArchive::new(Cursor::new(fixture(false, false))).unwrap();
    let mut parts = Vec::new();
    for index in 1..input.len() {
        let mut entry = input.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        match name.as_str() {
            "Resources/Styles.xml" => {
                xml = xml.replace("</RootParagraphStyleGroup>", concat!(
                    r#"<ParagraphStyle Self="ParagraphStyle/heading" Name="Harbor Heading" PointSize="19" Justification="RightAlign"><Properties><AppliedFont type="string">DejaVu Sans</AppliedFont><Leading type="unit">22</Leading></Properties></ParagraphStyle>"#,
                    "</RootParagraphStyleGroup>"
                ));
            }
            "Stories/Tide.xml" => {
                let continuation = if inline_change { "" } else { "<Br/>" };
                xml = wrapped(
                    "Story",
                    &format!(
                        r#"<Story Self="tide" StoryTitle="Tide notes">
<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide"><CharacterStyleRange><Content>Harbor &amp; hill — café 水</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/heading"><CharacterStyleRange><Br/><Content>&#9;Tide &lt; three.</Content>{continuation}</CharacterStyleRange></ParagraphStyleRange>
<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide"><CharacterStyleRange><Content>{}</Content></CharacterStyleRange></ParagraphStyleRange>
</Story>"#,
                        if inline_change { " Continued." } else { "" }
                    ),
                );
            }
            _ => {}
        }
        parts.push((name, xml));
    }
    package(
        &parts
            .iter()
            .map(|(name, xml)| (name.as_str(), xml.as_str()))
            .collect::<Vec<_>>(),
    )
}

pub fn native_envelope(format: &str, image: &[u8]) -> Vec<u8> {
    let mut source = [0; 37].to_vec();
    source[..16]
        .copy_from_slice(b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1d");
    source[24] = 1;
    let data = STANDARD.encode(image);
    write!(source, r##"<?xpacket begin=""?><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:image="http://ns.adobe.com/xap/1.0/g/img/">
<rdf:Description xmp:CreatorTool="Fixture author">
<dc:title><rdf:Alt><rdf:li xml:lang="fr">Côte</rdf:li><rdf:li xml:lang="x-default">Tide &amp; harbor</rdf:li></rdf:Alt></dc:title>
<xmp:Thumbnails><rdf:Alt><rdf:li rdf:parseType="Resource"><image:format>{format}</image:format><image:image>{data}</image:image></rdf:li></rdf:Alt></xmp:Thumbnails>
</rdf:Description></rdf:RDF><?xpacket end="w"?>"##).unwrap();
    source
}

pub fn table_fixture(replace: Option<(&str, &str)>) -> Vec<u8> {
    let mut input = ZipArchive::new(Cursor::new(fixture(false, false))).unwrap();
    let mut parts = Vec::new();
    for index in 1..input.len() {
        let mut entry = input.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        if name == "Stories/Tide.xml" {
            let mut table = r##"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide"><CharacterStyleRange>
<Table Self="tidalTable" Name="Tide log" HeaderRowCount="1" BodyRowCount="2" ColumnCount="2">
<Row Name="0" SingleRowHeight="18" AutoGrow="false"/>
<Row Name="1" SingleRowHeight="21" AutoGrow="true"/>
<Row Name="2" SingleRowHeight="19" AutoGrow="false"/>
<Column Name="0" SingleColumnWidth="19"/>
<Column Name="1" SingleColumnWidth="24"/>
<Cell Name="0:0" ColumnSpan="2" FillColor="Color/Black"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide"><CharacterStyleRange FillColor="Color/Paper"><Content>Café tide</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="0:1" RowSpan="2"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide" Justification="LeftAlign"><CharacterStyleRange><Content>Upper</Content><Br/><Content>Reach</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="1:1"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide"><CharacterStyleRange><Content>1.2 m</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="1:2"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide" Justification="RightAlign"><CharacterStyleRange><Content>0.9 m</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
</Table><Br/></CharacterStyleRange></ParagraphStyleRange>"##.to_owned();
            if let Some((old, new)) = replace {
                assert!(table.contains(old));
                table = table.replacen(old, new, 1);
            }
            let at = xml.rfind("</Story>").unwrap();
            xml.insert_str(at, &table);
        }
        parts.push((name, xml));
    }
    package(
        &parts
            .iter()
            .map(|(name, xml)| (name.as_str(), xml.as_str()))
            .collect::<Vec<_>>(),
    )
}
