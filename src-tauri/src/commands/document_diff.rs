use crate::core::document_diff::{self, DocumentDiff};
use crate::core::error::AppError;

/// The side-by-side diff of two versions of a document, ready to render. Runs
/// off the main thread: a large pair can take tens of milliseconds.
#[tauri::command]
pub async fn diff_documents(original: String, updated: String) -> Result<DocumentDiff, AppError> {
    Ok(tauri::async_runtime::spawn_blocking(move || {
        document_diff::diff_documents(&original, &updated)
    })
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_the_documents_diff() {
        let diff = |original: &str, updated: &str| {
            tauri::async_runtime::block_on(diff_documents(original.into(), updated.into())).unwrap()
        };
        // One line only on the updated side: the same however slow the machine is.
        let hunks = diff("a", "a\nnew line").hunks;
        assert_eq!(hunks[0].rows[1].right_content, "new line");
        assert_eq!((hunks[0].left_count, hunks[0].right_count), (1, 2));
        let same = diff("same", "same");
        assert!(!same.too_large && same.hunks.is_empty());
    }
}
