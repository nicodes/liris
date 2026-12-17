use std::{fmt::Write as _, io::Write as _};

use sha2::{Digest, Sha256};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::bounded_output::LimitedOutput;

use super::{
    BookStory, BookTable, Edition, MAX_BYTES, PublicationEditionFormat, check_cancelled, escape,
    page_png,
};

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;
const CONTAINER: &str = r#"<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

pub(super) fn write(
    edition: &Edition<'_>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<u8>, String> {
    let fixed = edition.options.format == PublicationEditionFormat::FixedEpub;
    let title = escape(&edition.options.title);
    let author = escape(&edition.options.author);
    let language = &edition.options.language;
    let mut archive =
        ZipWriter::new_stream(LimitedOutput::new(MAX_BYTES as u64, "publication EPUB"));
    let stored = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default());
    archive.start_file("mimetype", stored).map_err(zip_error)?;
    archive
        .write_all(b"application/epub+zip")
        .map_err(io_error)?;
    let mut entry = |path: &str, bytes: &[u8]| -> Result<(), String> {
        archive
            .start_file(path, stored.compression_method(CompressionMethod::Deflated))
            .map_err(zip_error)?;
        archive.write_all(bytes).map_err(io_error)
    };
    entry(
        "META-INF/container.xml",
        format!("{XML}{CONTAINER}").as_bytes(),
    )?;
    let mut manifest = String::from(
        r#"<item id="nav" href="navigation.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#,
    );
    let mut spine = String::new();
    let mut toc = String::new();
    let mut work = 0;
    let mut fingerprint = Sha256::new();
    fingerprint.update(edition.options.title.as_bytes());
    fingerprint.update(edition.options.author.as_bytes());
    let mut body = String::new();
    let stories = edition
        .layout
        .stories
        .edition_stories(&edition.layout.pages);
    for (ordinal, page) in edition.pages() {
        check_cancelled(cancelled)?;
        let name = escape(&page.name);
        fingerprint.update(page.name.as_bytes());
        if fixed {
            let document = edition.scene.projected(edition.layout, &page.id, false)?;
            let png = page_png(&document, &mut work, true)?;
            fingerprint.update(&png);
            let [width, height] = edition.size().map(f64::round);
            let transcript = edition
                .flow
                .edition_text(&page.id)
                .map(|line| format!("<p>{}</p>", escape(line.text)))
                .collect::<String>();
            let _ = write!(
                manifest,
                r#"<item id="page-{ordinal}" href="page-{ordinal}.xhtml" media-type="application/xhtml+xml"/><item id="art-{ordinal}" href="page-{ordinal}.png" media-type="image/png"/>"#
            );
            let _ = write!(spine, r#"<itemref idref="page-{ordinal}"/>"#);
            let _ = write!(toc, r#"<li><a href="page-{ordinal}.xhtml">{name}</a></li>"#);
            let head = format!(
                r#"<meta name="viewport" content="width={width}, height={height}"/><style>body{{margin:0;width:{width}px;height:{height}px;position:relative}}img{{position:absolute;inset:0;width:100%;height:100%}}.transcript{{position:absolute;inset:0;color:transparent;pointer-events:none;overflow:hidden}}</style>"#
            );
            let contents = format!(
                r#"<img src="page-{ordinal}.png" alt=""/><div class="transcript">{transcript}</div>"#
            );
            entry(
                &format!("EPUB/page-{ordinal}.xhtml"),
                xhtml(language, &name, &head, &contents).as_bytes(),
            )?;
            entry(&format!("EPUB/page-{ordinal}.png"), &png)?;
        } else {
            let _ = write!(body, r#"<section id="page-{ordinal}" aria-label="{name}">"#);
            let mut chapters = stories
                .iter()
                .enumerate()
                .filter(|(_, story)| story.page == Some(ordinal - 1))
                .peekable();
            if chapters.peek().is_none() {
                let _ = write!(
                    toc,
                    r#"<li><a href="book.xhtml#page-{ordinal}">{name}</a></li>"#
                );
            }
            for (index, story) in chapters {
                append_story(&mut body, &mut toc, index + 1, story);
            }
            let artwork = edition.scene.artwork(edition.layout, &page.id)?;
            if artwork
                .layers
                .iter()
                .any(|layer| layer.visible && !layer.guide && layer.opacity > 0.0)
            {
                let png = page_png(&artwork, &mut work, false)?;
                fingerprint.update(&png);
                let _ = write!(
                    manifest,
                    r#"<item id="art-{ordinal}" href="page-{ordinal}.png" media-type="image/png"/>"#
                );
                let _ = write!(
                    body,
                    r#"<figure><img src="page-{ordinal}.png" alt=""/><figcaption>{name}</figcaption></figure>"#
                );
                entry(&format!("EPUB/page-{ordinal}.png"), &png)?;
            }
            body.push_str("</section>");
        }
    }
    if !fixed {
        for (index, story) in stories
            .iter()
            .enumerate()
            .filter(|(_, story)| story.page.is_none())
        {
            append_story(&mut body, &mut toc, index + 1, story);
        }
        fingerprint.update(body.as_bytes());
        manifest
            .push_str(r#"<item id="book" href="book.xhtml" media-type="application/xhtml+xml"/>"#);
        spine.push_str(r#"<itemref idref="book"/>"#);
        let style = "<style>body{font-family:serif;line-height:1.45;margin:1em}p{white-space:pre-wrap}img{max-width:100%;height:auto}td,th{padding:.25em;border:1px solid gray}</style>";
        entry(
            "EPUB/book.xhtml",
            xhtml(language, &title, style, &body).as_bytes(),
        )?;
    }
    let book_id = format!("urn:sha256:{:x}", fingerprint.finalize());
    let creator = if author.is_empty() {
        String::new()
    } else {
        format!("<dc:creator>{author}</dc:creator>")
    };
    let rendition = if fixed {
        r#"<meta property="rendition:layout">pre-paginated</meta><meta property="rendition:spread">none</meta>"#
    } else {
        ""
    };
    let package = format!(
        r#"{XML}<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="{language}" prefix="rendition: http://www.idpf.org/vocab/rendition/#"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book-id">{book_id}</dc:identifier><dc:title>{title}</dc:title><dc:language>{language}</dc:language>{creator}<meta property="dcterms:modified">2000-01-01T00:00:00Z</meta>{rendition}</metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
    );
    entry("EPUB/package.opf", package.as_bytes())?;
    let navigation = format!(r#"<nav epub:type="toc"><h1>Contents</h1><ol>{toc}</ol></nav>"#);
    entry(
        "EPUB/navigation.xhtml",
        xhtml(language, &title, "", &navigation).as_bytes(),
    )?;
    check_cancelled(cancelled)?;
    Ok(archive.finish().map_err(zip_error)?.into_inner().bytes)
}

fn xhtml(language: &str, title: &str, head: &str, body: &str) -> String {
    format!(
        r#"{XML}<!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="{language}" lang="{language}"><head><meta charset="utf-8"/><title>{title}</title>{head}</head><body>{body}</body></html>"#
    )
}

fn append_story(output: &mut String, toc: &mut String, index: usize, story: &BookStory<'_>) {
    let label = escape(story.name);
    let _ = write!(
        output,
        r#"<section id="story-{index}" aria-label="{label}">"#
    );
    let _ = write!(
        toc,
        r#"<li><a href="book.xhtml#story-{index}">{label}</a></li>"#
    );
    let mut at = 0;
    for table in &story.tables {
        append_paragraphs(output, &story.text[at..table.anchor]);
        append_table(output, table);
        at = table.anchor;
    }
    append_paragraphs(output, &story.text[at..]);
    output.push_str("</section>");
}

fn append_paragraphs(output: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            output.push_str("<p>&#160;</p>");
        } else {
            let _ = write!(output, "<p>{}</p>", escape(paragraph));
        }
    }
}

fn append_table(output: &mut String, table: &BookTable<'_>) {
    let _ = write!(output, "<table><caption>{}</caption>", escape(table.name));
    for (row, cells) in table.rows.iter().enumerate() {
        output.push_str("<tr>");
        for (column, text) in cells.iter().enumerate() {
            let point = [row + 1, column + 1];
            let merge = table.merges.iter().find(|(first, last)| {
                (0..2).all(|axis| (first[axis]..=last[axis]).contains(&point[axis]))
            });
            if merge.is_some_and(|(first, _)| *first != point) {
                continue;
            }
            let tag = if row < table.header { "th" } else { "td" };
            let _ = write!(output, "<{tag}");
            if let Some((first, last)) = merge {
                let _ = write!(
                    output,
                    r#" rowspan="{}" colspan="{}""#,
                    last[0] - first[0] + 1,
                    last[1] - first[1] + 1
                );
            }
            let _ = write!(output, ">{}</{tag}>", escape(text).replace('\n', "<br/>"));
        }
        output.push_str("</tr>");
    }
    output.push_str("</table>");
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("cannot write publication EPUB package: {error}")
}

fn io_error(error: std::io::Error) -> String {
    format!("cannot write publication EPUB part: {error}")
}
