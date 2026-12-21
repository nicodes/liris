//! Project-bound editorial review for a picture attribute paste.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{ProjectError, ProjectFile};
use crate::VideoAttributePaste;

impl ProjectFile {
    pub(super) fn bind_video_attribute_review(
        &self,
        revision: u64,
        report: &Value,
    ) -> Result<String, ProjectError> {
        let path = self
            .path()
            .canonicalize()
            .map_err(|_| ProjectError::InvalidPath("Picture review project path is unavailable"))?;
        let mut hash = Sha256::new();
        hash.update(b"liris-video-attribute-paste-v1\0");
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(revision.to_le_bytes());
        hash.update(report.to_string().as_bytes());
        Ok(format!("{:x}", hash.finalize()))
    }

    /// Review the selected picture attributes and, optionally, composite one target's first frame.
    pub fn preview_video_attribute_paste(
        &self,
        revision: u64,
        request: &VideoAttributePaste,
        proof: Option<&str>,
    ) -> Result<Value, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let review = snapshot
            .document
            .review_video_attributes(request)
            .map_err(ProjectError::InvalidEdit)?;
        let mut response = json!({"revision":revision,"review":review.report});
        if let Some(edited) = review.candidate {
            let token = self.bind_video_attribute_review(revision, &response["review"])?;
            response["plan"] = json!(token);
            if let Some(target) = proof {
                let frame = response["review"]["targets"]
                    .get(target)
                    .and_then(|row| row["start"].as_u64())
                    .ok_or_else(|| {
                        ProjectError::InvalidEdit(
                            "Proof target must be part of the reviewed selection".into(),
                        )
                    })? as u32;
                let before = snapshot
                    .document
                    .attribute_frame(frame)
                    .map_err(ProjectError::InvalidEdit)?;
                let after = edited
                    .attribute_frame(frame)
                    .map_err(ProjectError::InvalidEdit)?;
                response["proof"] = json!({"target":target,"frame":frame,
                    "before":STANDARD.encode(before),"after":STANDARD.encode(after)});
            }
        } else if proof.is_some() {
            return Err(ProjectError::InvalidEdit(
                "Picture proof requires a selection ready to apply".into(),
            ));
        }
        Ok(response)
    }
}
