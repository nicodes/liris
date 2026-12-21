//! Resolve a saved artboard without creating or persisting a camera.

use std::path::Path;

use serde::Serialize;

use crate::{Artboard, Document, ProjectError, Snapshot, ViewBounds};

const MAX_SELECTOR_BYTES: usize = 1024;

#[derive(Debug, Serialize)]
pub struct ArtboardDestination {
    pub revision: u64,
    pub number: usize,
    pub total: usize,
    pub board: Artboard,
    pub from: Option<usize>,
    pub previous: Option<String>,
    pub next: Option<String>,
    pub at_boundary: bool,
    pub bounds: ViewBounds,
    pub center: [f64; 2],
    pub proof: Proof,
}

#[derive(Debug, Serialize)]
pub struct Proof {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

fn board_number(boards: &[Artboard], value: &str) -> Result<usize, String> {
    let number = value
        .parse::<usize>()
        .ok()
        .filter(|_| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()));
    number
        .and_then(|number| number.checked_sub(1))
        .filter(|index| *index < boards.len())
        .ok_or_else(|| format!("Artboard number must be from 1 to {}", boards.len()))
}

fn board_selector(boards: &[Artboard], selector: &str) -> Result<usize, String> {
    if selector.is_empty() || selector.len() > MAX_SELECTOR_BYTES {
        return Err("Choose a bounded artboard number, ID or exact name".into());
    }
    let (kind, value) = match selector.split_once(':') {
        Some((kind @ ("id" | "name" | "number"), value)) => (Some(kind), value),
        _ => (None, selector),
    };
    if kind == Some("number") || kind.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return board_number(boards, value);
    }
    let mut matching = boards.iter().enumerate().filter(|(_, board)| match kind {
        Some("id") => board.id == value,
        Some("name") => board.name == value,
        _ => board.id == value || board.name == value,
    });
    let Some((index, _)) = matching.next() else {
        return Err(format!("Unknown artboard {selector:?}"));
    };
    if matching.next().is_some() {
        return Err(format!(
            "Artboard {selector:?} is ambiguous. Choose its explicit id:ID"
        ));
    }
    Ok(index)
}

impl Snapshot {
    /// Resolves a read-only destination in this saved revision's artboard order.
    pub fn navigate_artboard(
        &self,
        target: &str,
        from: Option<&str>,
    ) -> Result<ArtboardDestination, String> {
        let boards = self.document.artboards();
        let start = from.map(|spec| board_selector(&boards, spec)).transpose()?;
        let relative = matches!(target, "first" | "previous" | "next" | "last");
        let index = if relative {
            let start = start
                .ok_or("Directional artboard navigation requires an explicit starting point")?;
            match target {
                "first" => 0,
                "previous" => start.saturating_sub(1),
                "next" => (start + 1).min(boards.len() - 1),
                _ => boards.len() - 1,
            }
        } else {
            board_selector(&boards, target)?
        };
        let board = &boards[index];
        let bounds = self.document.view_bounds(Some(&board.id), "artboard")?;
        let proof = proof_dimensions(bounds.width, bounds.height);
        Ok(ArtboardDestination {
            revision: self.revision,
            number: index + 1,
            total: boards.len(),
            board: board.clone(),
            from: start.map(|index| index + 1),
            previous: index.checked_sub(1).map(|index| boards[index].id.clone()),
            next: boards.get(index + 1).map(|board| board.id.clone()),
            at_boundary: matches!(target, "previous" | "next") && start == Some(index),
            bounds,
            center: [
                bounds.x + bounds.width / 2.0,
                bounds.y + bounds.height / 2.0,
            ],
            proof,
        })
    }

    /// Renders the resolved still artboard, using the native bounded artwork proof scale.
    pub fn render_artboard_proof(
        &self,
        target: &str,
        from: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let destination = self.navigate_artboard(target, from)?;
        self.document.artboard_navigation_proof(&destination)
    }

    /// Writes the same proof as the browser without replacing an existing file.
    pub fn write_artboard_proof(
        &self,
        path: &Path,
        target: &str,
        from: Option<&str>,
    ) -> Result<usize, ProjectError> {
        let png = self
            .render_artboard_proof(target, from)
            .map_err(ProjectError::InvalidEdit)?;
        crate::project::store(path, &png, false)?;
        Ok(png.len())
    }
}

impl Document {
    fn artboard_navigation_proof(
        &self,
        destination: &ArtboardDestination,
    ) -> Result<Vec<u8>, String> {
        let board = &destination.board.id;
        if let Some(projected) = self.publication_projection(Some(board))? {
            return projected.render_artwork_view_png(board, destination.proof.scale);
        }
        self.render_artwork_view_png(board, destination.proof.scale)
    }
}

fn proof_dimensions(width: f64, height: f64) -> Proof {
    let scale = crate::artwork_views::proof_scale(width, height);
    Proof {
        width: (width * scale).round().max(1.0) as u32,
        height: (height * scale).round().max(1.0) as u32,
        scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshot() -> Snapshot {
        let mut document = Document::new(100, 80).unwrap();
        document.edit(&[
            json!({"op":"add_board","id":"detail","name":"Shared","x":-50.5,"y":30,"width":30.25,"height":20.5}),
            json!({"op":"add_board","id":"review","name":"Shared","x":180,"y":20,"width":3072,"height":1024}),
            json!({"op":"set_board","id":"detail","locked":true}),
        ]).unwrap();
        Snapshot {
            revision: 11,
            document,
        }
    }

    #[test]
    fn navigation_resolves_saved_order_names_bounds_and_locked_targets() {
        let mut snapshot = snapshot();
        let destination = snapshot.navigate_artboard("next", Some("main")).unwrap();
        assert_eq!(destination.number, 2);
        assert_eq!(destination.board.id, "detail");
        assert!(destination.board.locked);
        assert_eq!(destination.bounds.width, 30.25);
        assert_eq!(destination.bounds.x, -50.5);
        assert_eq!(destination.center, [-35.375, 40.25]);
        assert_eq!(destination.previous.as_deref(), Some("main"));
        assert_eq!(destination.next.as_deref(), Some("review"));
        assert_eq!(destination.proof.width, 30);
        assert_eq!(destination.proof.height, 21);
        assert!(
            snapshot
                .navigate_artboard("Shared", None)
                .unwrap_err()
                .contains("ambiguous")
        );
        assert!(
            snapshot
                .navigate_artboard("name:Shared", None)
                .unwrap_err()
                .contains("ambiguous")
        );
        assert!(
            snapshot
                .navigate_artboard("next", None)
                .unwrap_err()
                .contains("starting point")
        );
        assert!(snapshot.navigate_artboard("0", None).is_err());
        assert!(snapshot.navigate_artboard("1", Some("unknown")).is_err());
        let last = snapshot
            .navigate_artboard("next", Some("id:review"))
            .unwrap();
        assert_eq!(last.number, 3);
        assert!(last.at_boundary);
        assert_eq!(last.proof.scale, 0.5);
        assert_eq!((last.proof.width, last.proof.height), (1536, 512));
        snapshot
            .document
            .edit(&[json!({"op":"reorder_board","id":"review","index":0})])
            .unwrap();
        assert_eq!(
            snapshot.navigate_artboard("1", None).unwrap().board.id,
            "review"
        );
        assert_eq!(
            snapshot
                .navigate_artboard("name:Artboard 1", None)
                .unwrap()
                .number,
            2
        );
    }

    #[test]
    fn proof_reuses_original_board_render_at_full_scale() {
        let snap = snapshot();
        assert_eq!(
            snap.render_artboard_proof("number:2", None).unwrap(),
            snap.document.render_png(Some("detail"), 1, None).unwrap()
        );
        let native = snap.render_artboard_proof("1", None).unwrap();
        assert!(native.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(snap.revision, 11);
    }
}
