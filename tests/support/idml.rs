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

/// A new two-master envelope with a stale global document packet, a non-XMP
/// object, and two authored page previews in the active big-endian stream.
pub fn native_page_envelope() -> Vec<u8> {
    const PAGE: usize = 4096;
    let mut source = vec![0; 3 * PAGE];
    for (index, endian) in [(0_usize, 1_u8), (1, 2)] {
        let page = &mut source[index * PAGE..(index + 1) * PAGE];
        page[..16]
            .copy_from_slice(b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1d");
        page[16..24].copy_from_slice(b"DOCUMENT");
        page[24] = endian;
        page[264..272].copy_from_slice(&(index as u64 + 41).to_le_bytes());
        page[280..284].copy_from_slice(&(index as u32 + 2).to_le_bytes());
    }
    let stale = native_envelope("PNG", &super::photo_png([0, 0, 0, 255]));
    source[2 * PAGE..2 * PAGE + stale.len()].copy_from_slice(&stale);
    contiguous_object(&mut source, 11, b"Non-XMP object");
    let first = STANDARD.encode(super::photo_png([23, 58, 123, 255]));
    let second = STANDARD.encode(super::photo_png([94, 132, 36, 255]));
    let packet = format!(
        r##"<?xpacket begin=""?><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:page="http://ns.adobe.com/xap/1.0/t/pg/" xmlns:image="http://ns.adobe.com/xap/1.0/g/img/">
<rdf:Description xmp:CreatorTool="Active master fixture">
<xmp:PageInfo><rdf:Seq>
<rdf:li><page:PageNumber>5</page:PageNumber><image:format>PNG</image:format><image:image>{second}</image:image></rdf:li>
<rdf:li><page:PageNumber>2</page:PageNumber><image:format>PNG</image:format><image:image>{first}</image:image></rdf:li>
<rdf:li><page:PageNumber>9</page:PageNumber><image:format>PNG</image:format><image:image>not a PNG</image:image></rdf:li>
</rdf:Seq></xmp:PageInfo></rdf:Description></rdf:RDF><?xpacket end="w"?>"##
    );
    let mut body = (packet.len() as u32).to_be_bytes().to_vec();
    body.extend_from_slice(packet.as_bytes());
    contiguous_object(&mut source, 15, &body);
    source.resize(source.len().next_multiple_of(PAGE), 0);
    source
}

fn contiguous_object(source: &mut Vec<u8>, id: u32, payload: &[u8]) {
    let mut descriptor = id.to_le_bytes().to_vec();
    descriptor.extend_from_slice(&0xc0000000_u32.to_le_bytes());
    descriptor.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    descriptor.extend_from_slice(&0_u32.to_le_bytes());
    source.extend_from_slice(b"\xde\x39\x39\x79\x51\x88\x4b\x6c\x8e\x63\xee\xf8\xae\xe0\xdd\x38");
    source.extend_from_slice(&descriptor);
    source.extend_from_slice(payload);
    source.extend_from_slice(b"\xfd\xce\xdb\x70\xf7\x86\x4b\x4f\xa4\xd3\xc7\x28\xb3\x41\x71\x06");
    source.extend_from_slice(&descriptor);
}

pub fn recovery_fixture() -> Vec<u8> {
    let mut input = ZipArchive::new(Cursor::new(fixture(false, false))).unwrap();
    let mut parts = Vec::new();
    for index in 1..input.len() {
        let mut entry = input.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        match name.as_str() {
            "designmap.xml" => {
                xml = xml.replace(
                    "</Document>",
                    r#"<idPkg:Story src="Stories/Parent.xml"/></Document>"#,
                )
            }
            "MasterSpreads/Leaf.xml" => {
                xml = xml.replace("</MasterSpread>", &format!(
                    r#"<TextFrame Self="master-note" ParentStory="parent-note">{RECT}</TextFrame></MasterSpread>"#
                ));
            }
            "Spreads/First.xml" => {
                xml = xml.replace(r#"<TextFrame Self="frame-a""#, r#"<Group ItemTransform="1 0 0 1 12 8"><TextFrame Self="frame-a""#)
                    .replace("</TextFrame>", "</TextFrame></Group>")
                    .replace("</Spread>", r#"<Rectangle Self="photo"><Image><Link Self="photo-link" LinkResourceURI="https://example.invalid/private/drawing%20sheet.png?token=unpublished#secret" LinkResourceFormat="$ID/PNG" StoredState="Normal"/></Image></Rectangle></Spread>"#);
            }
            _ => {}
        }
        parts.push((name, xml));
    }
    parts.push(("Stories/Parent.xml".into(), wrapped("Story", &format!(
        r#"<Story Self="parent-note" StoryTitle="Parent note"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/tide"><CharacterStyleRange><Content>Parent café</Content><Footnote><ParagraphStyleRange><CharacterStyleRange><Content>Footnote text</Content></CharacterStyleRange></ParagraphStyleRange></Footnote><Content>{}</Content><TextVariableInstance ResultText="9"/></CharacterStyleRange></ParagraphStyleRange></Story>"#,
        "卵".repeat(8192)
    ))));
    package(
        &parts
            .iter()
            .map(|(path, xml)| (path.as_str(), xml.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// An original single-map document with an exact rectangle and an unreferenced
/// story object that must not appear in the recovered publication.
pub fn native_story_fixture() -> Vec<u8> {
    let mut bytes = native_dual_map_story_fixture(8);
    bytes[9 * 4096..10 * 4096].fill(0);
    bytes
}

fn native_story_storage_fixture(
    legacy: bool,
    linked_asset: bool,
    cached: Option<(&[u8], [u32; 2])>,
    cs6_group: Option<([f64; 6], u32)>,
) -> Vec<u8> {
    const PAGE: usize = 4096;
    let mut source = vec![0; 13 * PAGE];
    for index in 0..=1 {
        let page = &mut source[index * PAGE..(index + 1) * PAGE];
        page[..24].copy_from_slice(
            b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1dDOCUMENT",
        );
        page[24..33].copy_from_slice(if legacy {
            b"\x02\x00\x00\x0f\x70\x00\x00\x00\x03"
        } else {
            b"\x01\x70\x0f\x00\x00\x08\x00\x00\x00"
        });
        page[264..272].copy_from_slice(&(7_u64 - index as u64).to_le_bytes());
        page[280..284].copy_from_slice(&13_u32.to_le_bytes());
    }
    let storage_words = |values: &[u32]| {
        values
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let words = |values: &[u32]| {
        values
            .iter()
            .flat_map(|word| {
                if legacy {
                    word.to_be_bytes()
                } else {
                    word.to_le_bytes()
                }
            })
            .collect::<Vec<_>>()
    };
    let short = |value: u16| {
        if legacy {
            value.to_be_bytes().to_vec()
        } else {
            value.to_le_bytes().to_vec()
        }
    };
    let doubles = |values: &[f64]| {
        values
            .iter()
            .flat_map(|word| {
                if legacy {
                    word.to_be_bytes()
                } else {
                    word.to_le_bytes()
                }
            })
            .collect::<Vec<_>>()
    };
    let chunk = |kind: u32, bytes: Vec<u8>| [words(&[kind, bytes.len() as u32]), bytes].concat();
    let (count, mode, body) = if legacy {
        let text = b"Cove proof\rNext line\r";
        (text.len(), 0x4000, text.to_vec())
    } else {
        let text = "Cove café\rNext line\r".encode_utf16().collect::<Vec<_>>();
        (
            text.len(),
            0x8000,
            text.into_iter().flat_map(u16::to_le_bytes).collect(),
        )
    };
    let characters = count as u32;
    let text_run = [short(mode | count as u16), body].concat();
    let block = [
        words(&[0x202, 6]),
        short(1),
        words(&[4 + text_run.len() as u32, characters]),
        text_run,
    ]
    .concat();
    let shape = [
        words(&[1, 4]),
        [(0.0, 0.0), (0.0, 60.0), (240.0, 60.0), (240.0, 0.0)]
            .into_iter()
            .flat_map(|(x, y)| [words(&[2]), doubles(&[x, y])].concat())
            .collect::<Vec<_>>(),
        vec![0, 0],
    ]
    .concat();
    let mut manifest = [chunk(0x501, words(&[1, 2])), chunk(0x222, words(&[1, 4]))].concat();
    let grouped = legacy || cs6_group.is_some();
    if linked_asset {
        manifest.extend(if legacy {
            chunk(0x8c01, words(&[2, 20, 25]))
        } else {
            chunk(0x8c91, words(&[1, 21, 2, 20, 25]))
        });
    }
    let mut objects = vec![
        (1, 0xe01, manifest),
        (
            2,
            0x501,
            chunk(
                if legacy { 0x151 } else { 0x56e },
                doubles(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            ),
        ),
        (
            3,
            0x50f,
            [
                chunk(0x15b, words(&[2, if legacy { 13 } else { 0 }, 0])),
                chunk(
                    if legacy { 0x154 } else { 0x5dd },
                    doubles(&[0.0, 0.0, 612.0, 792.0]),
                ),
                chunk(
                    if legacy { 0x151 } else { 0x5cc },
                    doubles(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                ),
            ]
            .concat(),
        ),
        (
            4,
            0x201,
            chunk(
                0x223,
                [
                    words(&[characters]),
                    short(u16::from(legacy)),
                    if legacy {
                        words(&[14, 1, 6, 5])
                    } else {
                        words(&[1, 6, 5])
                    },
                ]
                .concat(),
            ),
        ),
        (5, 0x228, chunk(0x205, words(&[4, 1, 8]))),
        (
            6,
            0x234,
            [
                chunk(0x210, words(&[7, 4])),
                chunk(0x261, [short(1), words(&[characters, 7])].concat()),
            ]
            .concat(),
        ),
        (7, 0xca18, chunk(0x262, block)),
        (
            8,
            0x227,
            [
                chunk(0x220, words(&[5, 0])),
                chunk(0x15b, words(&[2, 9, 0])),
            ]
            .concat(),
        ),
        (9, 0x263, chunk(0x15b, words(&[2, 10, 1, 8]))),
        (
            10,
            0x6201,
            [
                chunk(0x15b, words(&[2, if grouped { 12 } else { 11 }, 1, 9])),
                chunk(0x151, doubles(&[1.0, 0.0, 0.0, 1.0, 12.0, 24.0])),
                chunk(0x162b, shape.clone()),
            ]
            .concat(),
        ),
        (
            11,
            0x301,
            [
                chunk(0x303, words(&[2, 2, 1, if grouped { 12 } else { 10 }])),
                if legacy {
                    Vec::new()
                } else {
                    chunk(0x151, doubles(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]))
                },
            ]
            .concat(),
        ),
        (99, 0x201, chunk(0x223, b"Unreferenced stale text".to_vec())),
    ];
    if grouped {
        let (matrix, child) = cs6_group.unwrap_or(([1.0, 0.0, 0.0, 1.0, 18.0, 36.0], 10));
        objects.push((
            12,
            0x401,
            [
                chunk(0x15b, words(&[2, 11, 1, child])),
                chunk(0x40d, doubles(&matrix)),
            ]
            .concat(),
        ));
    }
    if legacy {
        objects.extend([
            (13, 0x301, chunk(0x303, words(&[2, 2, 1, 3]))),
            (14, 0x236, chunk(0x210, words(&[7, 4]))),
        ]);
    }
    if linked_asset {
        let mut graphic = chunk(0x15b, words(&[2, 23, 0]));
        if legacy {
            graphic.extend(chunk(0x8c1b, words(&[20])));
            let mut link_metadata = vec![0; 20];
            let name = b"proof-plate.tif";
            link_metadata.extend(b"TIFF\x02");
            link_metadata.extend(words(&[name.len() as u32]));
            link_metadata.extend(short(0x4000 | name.len() as u16));
            link_metadata.extend(name);
            objects.extend([
                (
                    20,
                    0x8c01,
                    [chunk(0x8c2a, words(&[22])), chunk(0x8c04, link_metadata)].concat(),
                ),
                (25, 0x8c01, chunk(0x8c2a, words(&[99]))),
            ]);
        } else {
            graphic.extend(chunk(0x8cbc, words(&[0x0101, 1, 20])));
            let uri = b"file://fixture.invalid/private/graphics/proof-plate.png";
            let format = b"Portable Network Graphics (PNG)";
            let resource = [
                vec![1],
                words(&[uri.len() as u32]),
                uri.to_vec(),
                words(&[0x0101, 0, 0, 0, 0]),
                short(0x4000),
                vec![0; 16],
                vec![1, 2, 0],
                short(format.len() as u16),
                short(0x4000 | format.len() as u16),
                format.to_vec(),
            ]
            .concat();
            objects.extend([
                (20, 0x8c42, chunk(0x8c9b, words(&[0, 0x0101, 21, 1, 22]))),
                (21, 0x8c41, chunk(0x8c92, resource)),
                (25, 0x8c42, chunk(0x8c9b, words(&[0, 0x0101, 21, 1, 99]))),
            ]);
        }
        if let Some((bytes, [width, height])) = cached {
            let dimensions = |width, height| {
                [
                    words(&[2, 0x64, 4]),
                    vec![0],
                    words(&[width, 0x65, 4]),
                    vec![0],
                    words(&[height, 0]),
                ]
                .concat()
            };
            graphic.extend(chunk(0x1708, dimensions(width * 2, height * 2)));
            graphic.extend(chunk(0x170d, words(&[27])));
            objects.extend([
                (
                    27,
                    0x1708,
                    [
                        chunk(0x1708, dimensions(width, height)),
                        chunk(0x119, words(&[28])),
                    ]
                    .concat(),
                ),
                (28, 0x0129, bytes.to_vec()),
            ]);
        }
        objects.extend([
            (22, 0x1702, graphic),
            (
                23,
                0x6201,
                [
                    chunk(0x15b, words(&[2, 24, 1, 22])),
                    chunk(0x151, doubles(&[1.0, 0.0, 0.0, 1.0, 54.0, 66.0])),
                    chunk(0x162b, shape),
                ]
                .concat(),
            ),
            (
                24,
                0x301,
                [
                    chunk(0x303, words(&[2, 2, 1, 23])),
                    chunk(0x151, doubles(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0])),
                ]
                .concat(),
            ),
        ]);
    }
    let mut leaf = storage_words(&[(2 * objects.len()) as u32]);
    let mut offset = 0;
    source[12 * PAGE + 4060..12 * PAGE + 4064]
        .copy_from_slice(&(objects.len() as u32).to_le_bytes());
    for (index, (uid, class, body)) in objects.into_iter().enumerate() {
        let slot = (index + 1) as u32;
        leaf.extend(storage_words(&[
            0,
            uid,
            class,
            0,
            1,
            uid,
            (slot << 16) | body.len() as u32,
            2,
        ]));
        let directory = 12 * PAGE + 4060 - 4 * slot as usize;
        source[directory..directory + 4].copy_from_slice(&(offset as u32).to_le_bytes());
        let base = 12 * PAGE + offset;
        let length = (body.len() + 4) as u16;
        source[base..base + 2].copy_from_slice(&length.to_le_bytes());
        source[base + 2..base + 4].copy_from_slice(&(slot as u16).to_le_bytes());
        source[base + 4..base + usize::from(length)].copy_from_slice(&body);
        offset += usize::from(length);
    }
    source[10 * PAGE..10 * PAGE + leaf.len()].copy_from_slice(&leaf);
    for (physical, kind, tag) in [(8, 5, 9), (10, 6, 1), (12, 9, 2)] {
        let field = physical * PAGE + 4084;
        source[field..field + 8].copy_from_slice(&storage_words(&[kind, tag]));
    }
    source[8 * PAGE..8 * PAGE + 4].copy_from_slice(&986_u32.to_le_bytes());
    source[8 * PAGE + 132..8 * PAGE + 140].copy_from_slice(&storage_words(&[10, 12]));
    source
}

pub fn native_dual_map_story_fixture(active_map: usize) -> Vec<u8> {
    native_dual_map_story_variant(active_map, false, false, None, None)
}

pub fn native_legacy_story_fixture(active_map: usize) -> Vec<u8> {
    native_dual_map_story_variant(active_map, true, false, None, None)
}

pub fn native_grouped_cs6_story_fixture(matrix: [f64; 6], child: u32) -> Vec<u8> {
    native_dual_map_story_variant(8, false, false, None, Some((matrix, child)))
}

pub fn native_linked_story_fixture(legacy: bool) -> Vec<u8> {
    native_dual_map_story_variant(8, legacy, true, None, None)
}

pub fn native_cached_raster_story_fixture() -> (Vec<u8>, Vec<u8>) {
    let pixels = weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8)
        .encode(&[51, 185])
        .unwrap();
    let fields = [
        (256_u16, 3_u16, 2_u32),
        (257, 3, 1),
        (258, 3, 8),
        (259, 3, 5),
        (262, 3, 1),
        (273, 4, 122),
        (277, 3, 1),
        (278, 3, 1),
        (279, 4, pixels.len() as u32),
    ];
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend((fields.len() as u16).to_le_bytes());
    for (tag, kind, value) in fields {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend(1_u32.to_le_bytes());
        tiff.extend(value.to_le_bytes());
    }
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(pixels);
    (
        native_dual_map_story_variant(8, false, true, Some((&tiff, [2, 1])), None),
        tiff,
    )
}

pub fn native_cached_jpeg_story_fixture(bytes: &[u8]) -> Vec<u8> {
    native_dual_map_story_variant(8, false, true, Some((bytes, [3, 2])), None)
}

fn native_dual_map_story_variant(
    active_map: usize,
    legacy: bool,
    linked_asset: bool,
    cached: Option<(&[u8], [u32; 2])>,
    cs6_group: Option<([f64; 6], u32)>,
) -> Vec<u8> {
    const PAGE: usize = 4096;
    const COUNT: usize = 16;
    let mut bytes = native_story_storage_fixture(legacy, linked_asset, cached, cs6_group);
    bytes.resize((COUNT + 1) * PAGE, 0);
    for master in 0..=1 {
        bytes[master * PAGE + 280..master * PAGE + 284]
            .copy_from_slice(&(COUNT as u32).to_le_bytes());
    }
    bytes.copy_within(8 * PAGE..9 * PAGE, 9 * PAGE);
    bytes[9 * PAGE + 4088..9 * PAGE + 4092].copy_from_slice(&8_u32.to_le_bytes());
    bytes[9 * PAGE + 132..9 * PAGE + 136].copy_from_slice(&13_u32.to_le_bytes());
    bytes[9 * PAGE + 136..9 * PAGE + 140].copy_from_slice(&15_u32.to_le_bytes());
    bytes.copy_within(10 * PAGE..11 * PAGE, 13 * PAGE);
    bytes.copy_within(12 * PAGE..13 * PAGE, 15 * PAGE);

    let packet = |is_paged: bool, is_active: bool| {
        let wrapper: &[u8] = match (legacy, is_paged) {
            (false, false) => b"<?xpacket begin=\"\xef\xbb\xbf\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>",
            (false, true) => b"<?xpacket begin=\"\xef\xbb\xbf\" id=\"W6M1MpCehiHzreSzNTczkc0d\"?>",
            (true, false) => b"<?xpacket begin='\xef\xbb\xbf' id='W5M0MpCehiHzreSzNTczkc9d'?>",
            (true, true) => b"<?xpacket begin='\xef\xbb\xbf' id='W6M1MpCehiHzreSzNTczkc0d'?>",
        };
        let xml = if is_active {
            b"\n<metadata>saved version</metadata>\n"
        } else {
            b"\n<metadata>prior version</metadata>\n"
        };
        let end = if legacy {
            b"<?xpacket end='w'?>"
        } else {
            b"<?xpacket end=\"w\"?>"
        };
        let size = (wrapper.len() + xml.len() + end.len()) as u32;
        let field = if legacy {
            size.to_be_bytes()
        } else {
            size.to_le_bytes()
        };
        [&field[..], wrapper, xml, end].concat()
    };
    let uid = 0x8000_0001_u32;
    let class = 0xc000_0000_u32;
    for (map, leaf, data, overflow) in [(8, 10, 12, 11), (9, 13, 15, 14)] {
        bytes[map * PAGE..map * PAGE + 4].copy_from_slice(&985_u32.to_le_bytes());
        bytes[map * PAGE + 140..map * PAGE + 144].copy_from_slice(&(overflow as u32).to_le_bytes());
        let record = packet(true, map == active_map);
        let page = &mut bytes[data * PAGE..(data + 1) * PAGE];
        let slot = u32::from_le_bytes(page[4060..4064].try_into().unwrap()) + 1;
        let text_slot = 7;
        let text_dir = 4060 - 4 * text_slot;
        let text_offset =
            u32::from_le_bytes(page[text_dir..text_dir + 4].try_into().unwrap()) as usize;
        if map != active_map {
            page[text_offset + 32] = b'D';
        }
        let text_length = usize::from(u16::from_le_bytes(
            page[text_offset..text_offset + 2].try_into().unwrap(),
        ));
        let text = page[text_offset + 4..text_offset + text_length].to_vec();
        let (first, rest) = text.split_at(33);
        let chained_length = 12 + first.len();
        page[text_offset..text_offset + 2].copy_from_slice(&(chained_length as u16).to_le_bytes());
        page[text_offset + 2..text_offset + 4]
            .copy_from_slice(&(0x8000_u16 | text_slot as u16).to_le_bytes());
        page[text_offset + 4..text_offset + 8].copy_from_slice(&0x0001_0000_u32.to_le_bytes());
        page[text_offset + 8..text_offset + 12].copy_from_slice(&3_u32.to_le_bytes());
        page[text_offset + 12..text_offset + chained_length].copy_from_slice(first);
        let record_offset = 3000;
        page[4060..4064].copy_from_slice(&slot.to_le_bytes());
        let directory = 4060 - 4 * slot as usize;
        page[directory..directory + 4].copy_from_slice(&(record_offset as u32).to_le_bytes());
        let allocation = (record.len() + 4) as u16;
        page[record_offset..record_offset + 2].copy_from_slice(&allocation.to_le_bytes());
        page[record_offset + 2..record_offset + 4].copy_from_slice(&(slot as u16).to_le_bytes());
        page[record_offset + 4..record_offset + usize::from(allocation)].copy_from_slice(&record);
        let page = &mut bytes[overflow * PAGE..(overflow + 1) * PAGE];
        page[..2].copy_from_slice(&((rest.len() + 4) as u16).to_le_bytes());
        page[2..4].copy_from_slice(&1_u16.to_le_bytes());
        page[4..4 + rest.len()].copy_from_slice(rest);
        page[4060..4064].copy_from_slice(&1_u32.to_le_bytes());
        page[4084..4088].copy_from_slice(&9_u32.to_le_bytes());
        page[4088..4092].copy_from_slice(&3_u32.to_le_bytes());
        let page = &mut bytes[leaf * PAGE..(leaf + 1) * PAGE];
        let rows = u32::from_le_bytes(page[..4].try_into().unwrap());
        page[..4].copy_from_slice(&(rows + 2).to_le_bytes());
        let start = 4 + rows as usize * 16;
        for (index, field) in [
            0,
            uid,
            class,
            0,
            1,
            uid,
            (slot << 16) | record.len() as u32,
            2,
        ]
        .into_iter()
        .enumerate()
        {
            page[start + 4 * index..start + 4 * index + 4].copy_from_slice(&field.to_le_bytes());
        }
    }
    let saved = packet(false, true);
    let base = COUNT * PAGE;
    bytes[base..base + 16]
        .copy_from_slice(b"\xde\x39\x39\x79\x51\x88\x4b\x6c\x8e\x63\xee\xf8\xae\xe0\xdd\x38");
    bytes[base + 16..base + 20].copy_from_slice(&uid.to_le_bytes());
    bytes[base + 20..base + 24].copy_from_slice(&class.to_le_bytes());
    bytes[base + 24..base + 28].copy_from_slice(&(saved.len() as u32).to_le_bytes());
    let end = base + 32 + saved.len();
    bytes[base + 32..end].copy_from_slice(&saved);
    bytes[end..end + 16]
        .copy_from_slice(b"\xfd\xce\xdb\x70\xf7\x86\x4b\x4f\xa4\xd3\xc7\x28\xb3\x41\x71\x06");
    bytes.copy_within(base + 16..base + 32, end + 16);
    bytes
}
