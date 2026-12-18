use std::path::Path;

use liris::{PHOTO_PRINT_TEMPLATE_MAX_BYTES, PhotoPrintEdit, Snapshot};
use serde_json::{Value, json};

use crate::{Result, read_source, write_binary_stdout};

pub(crate) fn help() -> Value {
    json!({
        "geometry":"All paper, margin and cell dimensions are inches. The origin is the physical upper-left corner. Page numbers start at one. Cell geometry is constrained to the printable area.",
        "fit":"Fit preserves the full image. Fill uses an explicit centered crop. Both use the committed Photo development.",
        "limits":{"pages":liris::PHOTO_PRINT_MAX_PAGES,"cells":liris::PHOTO_PRINT_MAX_CELLS,
            "templates":liris::PHOTO_PRINT_MAX_TEMPLATES,"template_bytes":PHOTO_PRINT_TEMPLATE_MAX_BYTES,
            "ppi":[72,300]},
        "actions":["set_settings","add_page","remove_page","add_cell","set_cell","remove_cell",
            "stack_cell","clear_layout","save_template","apply_template","remove_template","import_template"],
        "add_cell":{"action":"add_cell","cell":{"id":"hero","page":1,
            "rect":{"x":1,"y":1,"width":4,"height":3},"photo":"lake"}},
        "move_cell":{"action":"set_cell","cell":{"id":"hero","page":2,
            "rect":{"x":1,"y":1,"width":4,"height":3},"photo":"lake"}},
        "template":"Templates keep page settings, geometry and cell order. Applying a template replaces the layout with empty slots. Native template JSON can be moved to another project.",
        "route":{"layout":"GET /photo-print-layout?revision=N","render":"POST /photo-print-page.png",
            "pdf":"POST /photo-print.pdf"},
    })
}

pub(crate) fn edit(verb: &str, args: &[String]) -> Result<Vec<Value>> {
    let [source] = args else {
        return Err(format!(
            "Expected liris photo {verb} PROJECT and one JSON input"
        ));
    };
    let edit: PhotoPrintEdit = if verb == "import-print-template" {
        let bytes = read_source(source, PHOTO_PRINT_TEMPLATE_MAX_BYTES, "print template")?;
        let template = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        PhotoPrintEdit::ImportTemplate { template }
    } else {
        let bytes = if source == "-" {
            read_source(source, PHOTO_PRINT_TEMPLATE_MAX_BYTES, "print edit")?
        } else if source.len() <= PHOTO_PRINT_TEMPLATE_MAX_BYTES {
            source.as_bytes().to_vec()
        } else {
            return Err("Photo print edit exceeds 256 KiB".into());
        };
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?
    };
    Ok(vec![json!({"op":"edit_photo_print","edit":edit})])
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    if !args.is_empty() {
        return Err("Expected liris photo read-print-layout PROJECT".into());
    }
    let mut view = snapshot.document.photo_print_view()?;
    view["revision"] = json!(snapshot.revision);
    Ok(Some(view))
}

pub(crate) fn output(snapshot: &Snapshot, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (output, page, template, extension) = match (verb, args) {
        ("render-print-page", [output]) => (output, Some(1), None, "png"),
        ("render-print-page", [output, flag, page]) if flag == "--page" => (
            output,
            Some(page.parse().map_err(|_| "Use a one-based page number")?),
            None,
            "png",
        ),
        ("export-print-layout", [output]) => (output, None, None, "pdf"),
        ("export-print-template", [id, output]) => (output, None, Some(id.as_str()), "json"),
        _ => {
            return Err(format!(
                "See liris photo describe {verb} for output arguments"
            ));
        }
    };
    if output == "-" {
        let bytes = match (page, template) {
            (Some(page), _) => snapshot.document.render_photo_print_page(page)?,
            (_, Some(id)) => serde_json::to_vec_pretty(snapshot.document.photo_print_template(id)?)
                .map_err(|error| error.to_string())?,
            _ => snapshot.document.export_photo_print_cancellable(|| false)?,
        };
        return write_binary_stdout(&bytes);
    }
    let path = Path::new(output);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
    {
        return Err(format!("Print output requires a .{extension} extension"));
    }
    let bytes = match template {
        Some(id) => snapshot.write_photo_print_template(path, id),
        None => snapshot.write_photo_print_layout(path, page),
    }
    .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":output,"format":extension,
        "bytes":bytes,"page":page,"template":template}),
    ))
}
