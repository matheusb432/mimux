use std::path::PathBuf;

use gtl_models::paths::AbsoluteFilePath;

use super::viewer::{
    ViewerCodecError, decode_viewer_diff_file_id, decode_viewer_view_identity,
    encode_viewer_view_identity, required,
};
use crate::{
    v1,
    viewer::review_comments::{
        CreateViewerReviewComment, DeleteViewerReviewComment, EditViewerReviewComment,
        ExportViewerReview, ReviewCommentAnchor, ReviewCommentExcerpt, ReviewCommentId,
        ReviewCommentLines, ReviewCommentSide, ReviewCommentText, ViewerReviewComment,
        ViewerReviewCommentPlacement, ViewerReviewExport, ViewerReviewExportFormat, ViewerRowSpan,
    },
};

fn encode_anchor(anchor: ReviewCommentAnchor) -> v1::ReviewCommentAnchor {
    v1::ReviewCommentAnchor {
        side: match anchor.side {
            ReviewCommentSide::Old => v1::ReviewCommentSide::Old,
            ReviewCommentSide::New => v1::ReviewCommentSide::New,
        } as i32,
        first_line: anchor.lines.first().get(),
        last_line: anchor.lines.last().get(),
    }
}

fn decode_anchor(anchor: v1::ReviewCommentAnchor) -> Result<ReviewCommentAnchor, ViewerCodecError> {
    Ok(ReviewCommentAnchor {
        side: match v1::ReviewCommentSide::try_from(anchor.side) {
            Ok(v1::ReviewCommentSide::Old) => ReviewCommentSide::Old,
            Ok(v1::ReviewCommentSide::New) => ReviewCommentSide::New,
            Ok(v1::ReviewCommentSide::Unspecified) | Err(_) => {
                return Err(ViewerCodecError::InvalidField { field: "anchor" });
            }
        },
        lines: ReviewCommentLines::try_new(anchor.first_line, anchor.last_line)
            .map_err(|_| ViewerCodecError::InvalidField { field: "anchor" })?,
    })
}

fn decode_id(id: i64) -> Result<ReviewCommentId, ViewerCodecError> {
    ReviewCommentId::try_new(id).map_err(|_| ViewerCodecError::InvalidField { field: "id" })
}

fn decode_text(text: String) -> Result<ReviewCommentText, ViewerCodecError> {
    ReviewCommentText::try_new(text).map_err(|_| ViewerCodecError::InvalidField { field: "text" })
}

#[must_use]
pub fn encode_comment(comment: ViewerReviewComment) -> v1::ViewerReviewComment {
    use v1::viewer_review_comment::Placement;
    v1::ViewerReviewComment {
        id: comment.id.into(),
        anchor: Some(encode_anchor(comment.anchor)),
        text: comment.text.into_inner(),
        placement: Some(match comment.placement {
            ViewerReviewCommentPlacement::Current {
                thread_row,
                covered_rows,
            } => Placement::Current(v1::ViewerReviewCommentCurrent {
                thread_row,
                covered_rows: covered_rows.map(|span| v1::ViewerRowSpan {
                    first: span.first(),
                    last: span.last(),
                }),
            }),
            ViewerReviewCommentPlacement::Outdated { excerpt } => {
                Placement::Outdated(v1::ViewerReviewCommentOutdated {
                    excerpt: excerpt.into(),
                })
            }
        }),
    }
}

pub fn decode_comment(
    comment: v1::ViewerReviewComment,
) -> Result<ViewerReviewComment, ViewerCodecError> {
    use v1::viewer_review_comment::Placement;
    Ok(ViewerReviewComment {
        id: ReviewCommentId::try_new(comment.id).map_err(|_| ViewerCodecError::InvalidMessage)?,
        anchor: decode_anchor(required(comment.anchor)?)
            .map_err(|_| ViewerCodecError::InvalidMessage)?,
        text: ReviewCommentText::try_new(comment.text)
            .map_err(|_| ViewerCodecError::InvalidMessage)?,
        placement: match required(comment.placement)? {
            Placement::Current(current) => ViewerReviewCommentPlacement::Current {
                thread_row: current.thread_row,
                covered_rows: current
                    .covered_rows
                    .map(|span| {
                        ViewerRowSpan::try_new(span.first, span.last)
                            .map_err(|_| ViewerCodecError::InvalidMessage)
                    })
                    .transpose()?,
            },
            Placement::Outdated(outdated) => ViewerReviewCommentPlacement::Outdated {
                excerpt: ReviewCommentExcerpt::from(outdated.excerpt),
            },
        },
    })
}

#[must_use]
pub fn encode_create_request(
    request: CreateViewerReviewComment,
) -> v1::CreateViewerReviewCommentRequest {
    v1::CreateViewerReviewCommentRequest {
        identity: Some(encode_viewer_view_identity(request.identity)),
        file_id: request.file.as_str().to_owned(),
        anchor: Some(encode_anchor(request.anchor)),
        text: request.text.into_inner(),
    }
}

pub fn decode_create_request(
    request: v1::CreateViewerReviewCommentRequest,
) -> Result<CreateViewerReviewComment, ViewerCodecError> {
    Ok(CreateViewerReviewComment {
        identity: decode_viewer_view_identity(required(request.identity)?)?,
        file: decode_viewer_diff_file_id(request.file_id)?,
        anchor: decode_anchor(required(request.anchor)?)?,
        text: decode_text(request.text)?,
    })
}

pub fn decode_create_response(
    response: v1::CreateViewerReviewCommentResponse,
) -> Result<ReviewCommentId, ViewerCodecError> {
    ReviewCommentId::try_new(response.id).map_err(|_| ViewerCodecError::InvalidMessage)
}

#[must_use]
pub fn encode_edit_request(request: EditViewerReviewComment) -> v1::EditViewerReviewCommentRequest {
    v1::EditViewerReviewCommentRequest {
        id: request.id.into(),
        text: request.text.into_inner(),
    }
}

pub fn decode_edit_request(
    request: v1::EditViewerReviewCommentRequest,
) -> Result<EditViewerReviewComment, ViewerCodecError> {
    Ok(EditViewerReviewComment {
        id: decode_id(request.id)?,
        text: decode_text(request.text)?,
    })
}

#[must_use]
pub fn encode_delete_request(
    request: DeleteViewerReviewComment,
) -> v1::DeleteViewerReviewCommentRequest {
    v1::DeleteViewerReviewCommentRequest {
        id: request.id.into(),
    }
}

pub fn decode_delete_request(
    request: v1::DeleteViewerReviewCommentRequest,
) -> Result<DeleteViewerReviewComment, ViewerCodecError> {
    Ok(DeleteViewerReviewComment {
        id: decode_id(request.id)?,
    })
}

#[must_use]
pub fn encode_export_request(request: ExportViewerReview) -> v1::ExportViewerReviewRequest {
    v1::ExportViewerReviewRequest {
        identity: Some(encode_viewer_view_identity(request.identity)),
        format: match request.format {
            ViewerReviewExportFormat::Markdown => v1::ViewerReviewExportFormat::Markdown,
            ViewerReviewExportFormat::Artifact => v1::ViewerReviewExportFormat::Artifact,
        } as i32,
    }
}

pub fn decode_export_request(
    request: v1::ExportViewerReviewRequest,
) -> Result<ExportViewerReview, ViewerCodecError> {
    Ok(ExportViewerReview {
        identity: decode_viewer_view_identity(required(request.identity)?)?,
        format: match v1::ViewerReviewExportFormat::try_from(request.format) {
            Ok(v1::ViewerReviewExportFormat::Markdown) => ViewerReviewExportFormat::Markdown,
            Ok(v1::ViewerReviewExportFormat::Artifact) => ViewerReviewExportFormat::Artifact,
            Ok(v1::ViewerReviewExportFormat::Unspecified) | Err(_) => {
                return Err(ViewerCodecError::InvalidField { field: "format" });
            }
        },
    })
}

#[must_use]
pub fn encode_export_response(export: ViewerReviewExport) -> v1::ExportViewerReviewResponse {
    use v1::export_viewer_review_response::Export;
    v1::ExportViewerReviewResponse {
        export: Some(match export {
            ViewerReviewExport::Markdown(markdown) => Export::Markdown(markdown),
            ViewerReviewExport::Artifact(path) => {
                Export::ArtifactPath(path.as_path().to_string_lossy().into_owned())
            }
        }),
    }
}

pub fn decode_export_response(
    response: v1::ExportViewerReviewResponse,
) -> Result<ViewerReviewExport, ViewerCodecError> {
    use v1::export_viewer_review_response::Export;
    Ok(match required(response.export)? {
        Export::Markdown(markdown) => ViewerReviewExport::Markdown(markdown),
        Export::ArtifactPath(path) => ViewerReviewExport::Artifact(
            AbsoluteFilePath::try_new(PathBuf::from(path))
                .map_err(|_| ViewerCodecError::InvalidMessage)?,
        ),
    })
}

#[cfg(test)]
mod tests {
    use gtl_models::viewer::{ViewerRangeGeneration, ViewerSelectionGeneration, ViewerTabId};

    use super::*;
    use crate::viewer::{
        ViewerDiffDensity, ViewerDiffFileId, ViewerDiffLayout, ViewerRenderOptions,
        ViewerViewIdentity,
    };

    fn identity() -> ViewerViewIdentity {
        ViewerViewIdentity {
            tab_id: ViewerTabId::try_new(3).unwrap(),
            range_generation: ViewerRangeGeneration::new(4),
            selection_generation: ViewerSelectionGeneration::new(5),
            render_options: ViewerRenderOptions {
                wrap_lines: true,
                layout: ViewerDiffLayout::Split,
                density: ViewerDiffDensity::Compact,
            },
        }
    }

    fn anchor() -> ReviewCommentAnchor {
        ReviewCommentAnchor {
            side: ReviewCommentSide::Old,
            lines: ReviewCommentLines::try_new(40, 41).unwrap(),
        }
    }

    fn text() -> ReviewCommentText {
        ReviewCommentText::try_new("Keep `Eof`.".to_owned()).unwrap()
    }

    #[test]
    fn comments_round_trip_in_both_placements() {
        for placement in [
            ViewerReviewCommentPlacement::Current {
                thread_row: 9,
                covered_rows: ViewerRowSpan::try_new(7, 9).ok(),
            },
            ViewerReviewCommentPlacement::Current {
                thread_row: 0,
                covered_rows: None,
            },
            ViewerReviewCommentPlacement::Outdated {
                excerpt: ReviewCommentExcerpt::from_rows(["-a", "+b"]),
            },
        ] {
            let comment = ViewerReviewComment {
                id: ReviewCommentId::try_new(12).unwrap(),
                anchor: anchor(),
                text: text(),
                placement,
            };
            assert_eq!(decode_comment(encode_comment(comment.clone())), Ok(comment));
        }
    }

    #[test]
    fn requests_round_trip_and_reject_invalid_fields() {
        let create = CreateViewerReviewComment {
            identity: identity(),
            file: ViewerDiffFileId::for_index(2),
            anchor: anchor(),
            text: text(),
        };
        assert_eq!(
            decode_create_request(encode_create_request(create.clone())),
            Ok(create.clone())
        );
        let mut blank = encode_create_request(create.clone());
        blank.text = "  ".into();
        assert_eq!(
            decode_create_request(blank),
            Err(ViewerCodecError::InvalidField { field: "text" })
        );
        let mut descending = encode_create_request(create);
        descending.anchor = Some(v1::ReviewCommentAnchor {
            side: v1::ReviewCommentSide::New as i32,
            first_line: 9,
            last_line: 3,
        });
        assert_eq!(
            decode_create_request(descending),
            Err(ViewerCodecError::InvalidField { field: "anchor" })
        );
        let edit = EditViewerReviewComment {
            id: ReviewCommentId::try_new(4).unwrap(),
            text: text(),
        };
        assert_eq!(
            decode_edit_request(encode_edit_request(edit.clone())),
            Ok(edit)
        );
        assert_eq!(
            decode_delete_request(v1::DeleteViewerReviewCommentRequest { id: 0 }),
            Err(ViewerCodecError::InvalidField { field: "id" })
        );
        let export = ExportViewerReview {
            identity: identity(),
            format: ViewerReviewExportFormat::Artifact,
        };
        assert_eq!(
            decode_export_request(encode_export_request(export)),
            Ok(export)
        );
        let markdown = ViewerReviewExport::Markdown("# Review: main...feature\n".into());
        assert_eq!(
            decode_export_response(encode_export_response(markdown.clone())),
            Ok(markdown)
        );
    }
}
