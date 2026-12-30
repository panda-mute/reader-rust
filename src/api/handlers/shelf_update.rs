use super::book::{is_local_book, resolve_book_source};
use crate::api::auth::AuthContext;
use crate::api::AppState;
use crate::error::error::{ApiResponse, AppError};
use crate::model::{book::Book, book_chapter::BookChapter};
use crate::util::text::repair_encoded_url;
use axum::{extract::State, Json};
use futures::StreamExt;
use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::{timeout, timeout_at, Instant};

const CHECK_CONCURRENCY: usize = 8;
const BOOK_TIMEOUT: Duration = Duration::from_secs(20);
/// Reverse proxies commonly give up on a request after 60 seconds.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfUpdateReport {
    /// Books that gained chapters.
    updated: usize,
    failed: usize,
    /// Books left for the next call because time ran out.
    remaining: usize,
}

/// Look for new chapters of every book on the shelf that comes from a book source.
pub async fn check_book_updates(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Json<ApiResponse<ShelfUpdateReport>>, AppError> {
    let user_ns = state
        .user_service
        .resolve_user_ns_with_override(auth.access_token(), auth.secure_key(), auth.user_ns())
        .await
        .map_err(|_| AppError::BadRequest("NEED_LOGIN".to_string()))?;
    // A task of its own, so that leaving the page does not discard the results.
    let report = tokio::spawn(check_shelf(state, user_ns))
        .await
        .map_err(|e| AppError::Internal(e.into()))??;
    Ok(Json(ApiResponse::ok(report)))
}

async fn check_shelf(state: AppState, user_ns: String) -> Result<ShelfUpdateReport, AppError> {
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    let mut books = state.book_service.get_bookshelf(&user_ns).await?;
    books.retain(|book| !is_local_book(book) && book.can_update != Some(false));
    // Longest unchecked first, so that repeated calls get through a large shelf.
    books.sort_by_key(|book| book.last_check_time.unwrap_or(0));
    let total = books.len();

    let mut checks = futures::stream::iter(books)
        .map(|book| {
            let (state, user_ns) = (state.clone(), user_ns.clone());
            async move {
                let result = timeout(BOOK_TIMEOUT, fetch_catalog(&state, &user_ns, &book)).await;
                let catalog = match result {
                    Ok(Ok(chapters)) => Some((
                        chapters.len() as i32,
                        chapters.last().map(|chapter| chapter.title.clone()),
                    )),
                    Ok(Err(err)) => {
                        tracing::warn!("update check of {} failed: {:?}", book.book_url, err);
                        None
                    }
                    Err(_) => {
                        tracing::warn!("update check of {} timed out", book.book_url);
                        None
                    }
                };
                (book.book_url, catalog)
            }
        })
        .buffer_unordered(CHECK_CONCURRENCY);
    let mut checked = HashMap::new();
    while let Ok(Some((book_url, catalog))) = timeout_at(deadline, checks.next()).await {
        checked.insert(book_url, catalog);
    }
    drop(checks);

    let mut report = ShelfUpdateReport {
        failed: checked.values().filter(|catalog| catalog.is_none()).count(),
        remaining: total.saturating_sub(checked.len()),
        ..Default::default()
    };
    let now = crate::util::time::now_ts();
    state
        .book_service
        .update_shelf_books(&user_ns, |book| {
            let Some(catalog) = checked.get(&book.book_url) else {
                return false;
            };
            // Failures count as checked too, or dead sources would always go first.
            book.last_check_time = Some(now);
            if let Some((count, latest)) = catalog {
                if book.total_chapter_num.is_some_and(|known| *count > known) {
                    report.updated += 1;
                }
                book.total_chapter_num = Some(*count);
                book.latest_chapter_title = latest.clone().or(book.latest_chapter_title.take());
            }
            true
        })
        .await?;
    Ok(report)
}

async fn fetch_catalog(
    state: &AppState,
    user_ns: &str,
    book: &Book,
) -> Result<Vec<BookChapter>, AppError> {
    let source = resolve_book_source(
        state,
        user_ns,
        Some(book.origin.clone()),
        None,
        Some(&book.book_url),
    )
    .await?;
    let service = &state.book_service;
    let book_url = repair_encoded_url(&book.book_url);
    // The same address the reader uses, so that it finds the refreshed catalog.
    let toc_url = match book.toc_url.as_deref().filter(|url| !url.trim().is_empty()) {
        Some(url) => repair_encoded_url(url),
        None => {
            let info = service.get_book_info(user_ns, &source, &book_url).await?;
            repair_encoded_url(info.toc_url.as_deref().unwrap_or(&book_url))
        }
    };
    let chapters = service
        .get_chapter_list_with_cache(user_ns, &source, &toc_url, true)
        .await?;
    if chapters.is_empty() {
        return Err(AppError::BadRequest("书源未返回目录".to_string()));
    }
    Ok(chapters)
}
