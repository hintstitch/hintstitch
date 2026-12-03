//! Project-scoped submission contract shared by the service and its storage adapter.

use std::future::Future;
use uuid::Uuid;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InvalidSubmission {
    #[error("comment must contain text and fit within 16 KiB")]
    Comment,
    #[error("idempotency key must contain 1 to 256 visible ASCII bytes")]
    Key,
}

/// The server obtains this identity exclusively from a verified session.
pub struct Visitor {
    pub project: Uuid,
    pub email: String,
}

pub struct Submission<'a> {
    pub visitor: &'a Visitor,
    key: &'a str,
    comment: &'a str,
}

impl<'a> Submission<'a> {
    pub fn new(
        visitor: &'a Visitor,
        key: &'a str,
        comment: &'a str,
    ) -> Result<Self, InvalidSubmission> {
        Self::with_attachment(visitor, key, comment, false)
    }

    pub fn with_attachment(
        visitor: &'a Visitor,
        key: &'a str,
        comment: &'a str,
        has_evidence: bool,
    ) -> Result<Self, InvalidSubmission> {
        if (!has_evidence && comment.trim().is_empty()) || comment.len() > 16 * 1024 {
            return Err(InvalidSubmission::Comment);
        }
        if key.is_empty() || key.len() > 256 || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(InvalidSubmission::Key);
        }
        Ok(Self {
            visitor,
            key,
            comment,
        })
    }

    pub fn key(&self) -> &str {
        self.key
    }
    pub fn comment(&self) -> &str {
        self.comment
    }

    pub fn replay(&self, stored_comment: &str, feedback_id: String) -> SubmitResult {
        if self.comment == stored_comment {
            SubmitResult::Accepted(feedback_id)
        } else {
            SubmitResult::Conflict
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SubmitResult {
    Accepted(String),
    Limited,
    Conflict,
}

/// Implementations commit the report, receipt and delivery intent atomically.
pub trait FeedbackStore {
    type Error;
    fn submit(
        &self,
        submission: Submission<'_>,
    ) -> impl Future<Output = Result<SubmitResult, Self::Error>> + Send;
}

/// The inbox allows reopening a report from any state.
pub const REPORT_STATUSES: [&str; 3] = ["Open", "In progress", "Resolved"];

pub fn valid_reply(body: &str, draft: &str) -> bool {
    valid_reply_with_files(body, false, draft)
}
pub fn valid_reply_with_files(body: &str, has_files: bool, draft: &str) -> bool {
    (has_files || !body.trim().is_empty())
        && body.len() <= 16 * 1024
        && !draft.is_empty()
        && draft.len() <= 256
        && draft.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_submission_without_changing_the_visitors_text() {
        let visitor = Visitor {
            project: Uuid::nil(),
            email: "a@example.org".into(),
        };
        for key in ["", "two words", "line\nbreak", &"k".repeat(257)] {
            assert!(matches!(
                Submission::new(&visitor, key, "text"),
                Err(InvalidSubmission::Key)
            ));
        }
        for comment in [" \n\t", &"é".repeat(8193)] {
            assert!(matches!(
                Submission::new(&visitor, "key", comment),
                Err(InvalidSubmission::Comment)
            ));
        }
        let submission = Submission::new(&visitor, "key", " text\n").unwrap();
        assert_eq!(submission.comment(), " text\n");
        assert_eq!(
            submission.replay("text", "id".into()),
            SubmitResult::Conflict
        );
    }
}
