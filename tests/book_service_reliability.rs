use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::Html,
    routing::get,
    Router,
};
use reader_rust::{
    crawler::http_client::HttpClient,
    model::{
        book::Book,
        book_source::BookSource,
        rule::{ContentRule, TocRule},
    },
    parser::rule_engine::RuleEngine,
    service::book_service::BookService,
    storage::cache::file_cache::FileCache,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use uuid::Uuid;

const USER: &str = "default";

#[derive(Clone, Default)]
struct Site {
    hits: Arc<AtomicUsize>,
    broken: Arc<AtomicBool>,
}

struct Fixture {
    service: Arc<BookService>,
    source: BookSource,
    base: String,
    site: Site,
    storage_dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.storage_dir);
    }
}

async fn toc(
    State(site): State<Site>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, StatusCode> {
    if site.broken.load(Ordering::SeqCst) {
        return Ok(Html("<html><body>维护中</body></html>".to_string()));
    }
    let page: usize = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    // Later pages answer first, so any reordering would show.
    tokio::time::sleep(Duration::from_millis(100 - 20 * page as u64)).await;
    let chapters: String = (0..2)
        .map(|i| (page - 1) * 2 + i)
        .map(|n| format!("<li><a href='/chapter/{n}'>第{n}章</a></li>"))
        .collect();
    let pages: String = (1..=4)
        .map(|p| format!("<option value='/book/1?page={p}'></option>"))
        .collect();
    Ok(Html(format!(
        "<html><body><ul>{chapters}</ul><select>{pages}</select></body></html>"
    )))
}

async fn chapter(State(site): State<Site>, Path(id): Path<usize>) -> Html<String> {
    let hit = site.hits.fetch_add(1, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(50)).await;
    if site.broken.load(Ordering::SeqCst) {
        return Html("<html><body>维护中</body></html>".to_string());
    }
    Html(format!(
        "<html><body><div id='content'>正文{id} v{hit}</div></body></html>"
    ))
}

async fn cover(Path(name): Path<String>) -> ([(&'static str, &'static str); 1], &'static [u8]) {
    let (content_type, body): (_, &[u8]) = match name.as_str() {
        "mislabelled" => ("application/octet-stream", b"\x89PNG\r\n\x1a\n"),
        "disguised.png" => ("image/png", b"<html><script>alert(1)</script></html>"),
        "page" => ("text/html", b"<html></html>"),
        "drawing.svg" => ("image/svg+xml", b"<?xml version='1.0'?><svg></svg>"),
        _ => ("application/json", b"{\"secret\":1}"),
    };
    ([("content-type", content_type)], body)
}

async fn fixture() -> Fixture {
    let site = Site::default();
    let app = Router::new()
        .route("/book/1", get(toc))
        .route("/chapter/:id", get(chapter))
        .route("/cover/:name", get(cover))
        .with_state(site.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let storage_dir = std::env::temp_dir().join(format!("reader-rust-reliability-{}", Uuid::new_v4()));
    let service = Arc::new(BookService::new(
        HttpClient::new(5, None).unwrap(),
        RuleEngine::new().unwrap(),
        FileCache::new(storage_dir.join("cache")),
        storage_dir.to_str().unwrap(),
    ));
    let source = BookSource {
        book_source_name: "test".to_string(),
        book_source_url: base.clone(),
        rule_toc: Some(TocRule {
            chapter_list: Some("ul li".to_string()),
            chapter_name: Some("a@text".to_string()),
            chapter_url: Some("a@href".to_string()),
            next_toc_url: Some("option@value".to_string()),
            ..Default::default()
        }),
        rule_content: Some(ContentRule {
            content: Some("#content@text".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    Fixture {
        service,
        source,
        base,
        site,
        storage_dir,
    }
}

fn book(id: usize) -> Book {
    Book {
        name: format!("书{id}"),
        author: "作者".to_string(),
        book_url: format!("http://a.com/{id}"),
        origin: "http://a.com".to_string(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_saves_keep_every_book() {
    let f = fixture().await;
    let saves = (0..20).map(|id| {
        let service = f.service.clone();
        tokio::spawn(async move { service.save_book(USER, book(id)).await.unwrap() })
    });
    futures::future::join_all(saves).await;

    assert_eq!(f.service.get_bookshelf(USER).await.unwrap().len(), 20);
}

#[tokio::test]
async fn paged_catalog_is_complete_and_in_order() {
    let f = fixture().await;
    let toc_url = format!("{}/book/1", f.base);

    let (mut chapters, pagination) = f
        .service
        .get_chapter_list_first_page(USER, &f.source, &toc_url)
        .await
        .unwrap();
    chapters.extend(
        f.service
            .fetch_remaining_chapters(pagination)
            .await
            .unwrap(),
    );
    let full = f
        .service
        .get_chapter_list(USER, &f.source, &toc_url)
        .await
        .unwrap();

    for list in [&chapters, &full] {
        let titles: Vec<_> = list.iter().map(|c| c.title.clone()).collect();
        let expected: Vec<_> = (0..8).map(|n| format!("第{n}章")).collect();
        assert_eq!(titles, expected);
        assert!(list.iter().enumerate().all(|(i, c)| c.index == i as i32));
    }
}

#[tokio::test]
async fn concurrent_reads_of_a_chapter_fetch_it_once() {
    let f = fixture().await;
    let url = format!("{}/chapter/1", f.base);
    let reads = (0..5).map(|_| f.service.get_content(USER, "book", &f.source, &url));

    for content in futures::future::join_all(reads).await {
        assert_eq!(content.unwrap(), "正文1 v0");
    }
    assert_eq!(f.site.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn empty_catalog_does_not_replace_a_cached_one() {
    let f = fixture().await;
    let toc_url = format!("{}/book/1", f.base);
    f.service
        .get_chapter_list(USER, &f.source, &toc_url)
        .await
        .unwrap();

    f.site.broken.store(true, Ordering::SeqCst);
    let _ = f
        .service
        .get_chapter_list_with_cache(USER, &f.source, &toc_url, true)
        .await;

    let cached = f
        .service
        .get_chapter_list(USER, &f.source, &toc_url)
        .await
        .unwrap();
    assert_eq!(cached.len(), 8);
}

mod new_api {
    use super::*;

    #[tokio::test]
    async fn covers_are_images_or_nothing() {
        let f = fixture().await;
        let types = |names: &'static [&'static str]| {
            let f = &f;
            futures::future::join_all(names.iter().map(move |name| async move {
                let url = format!("{}/cover/{name}", f.base);
                f.service.get_cover("public", &url).await.ok().map(|c| c.1)
            }))
        };

        // Asked twice, as the second answer comes from the disk cache.
        for _ in 0..2 {
            assert_eq!(
                types(&["mislabelled", "drawing.svg"]).await,
                [Some("image/png".into()), Some("image/svg+xml".into())]
            );
            assert_eq!(
                types(&["disguised.png", "page", "data.json"]).await,
                [None, None, None]
            );
        }
    }

    #[tokio::test]
    async fn cached_chapters_are_counted_against_the_catalog() {
        let f = fixture().await;
        let toc_url = format!("{}/book/1", f.base);
        let shelf_book = Book {
            book_url: toc_url.clone(),
            ..book(1)
        };
        assert_eq!(f.service.cached_chapter_count(USER, &shelf_book).await, None);

        f.service
            .get_chapter_list(USER, &f.source, &toc_url)
            .await
            .unwrap();
        assert_eq!(f.service.cached_chapter_count(USER, &shelf_book).await, Some(0));

        // Chapter 99 is cached but no longer listed.
        for id in [1, 2, 99] {
            f.service
                .get_content(USER, &toc_url, &f.source, &format!("{}/chapter/{id}", f.base))
                .await
                .unwrap();
        }
        assert_eq!(f.service.cached_chapter_count(USER, &shelf_book).await, Some(2));
    }

    #[tokio::test]
    async fn refresh_replaces_one_chapter_and_survives_failure() {
        let f = fixture().await;
        let urls = [1, 2].map(|id| format!("{}/chapter/{id}", f.base));
        for url in &urls {
            f.service
                .get_content(USER, "book", &f.source, url)
                .await
                .unwrap();
        }

        let refreshed = f
            .service
            .refresh_content(USER, "book", &f.source, &urls[0])
            .await
            .unwrap();
        assert_eq!(refreshed, "正文1 v2");
        assert!(f.service.is_chapter_cached(USER, "book", &urls[1]).await);

        f.site.broken.store(true, Ordering::SeqCst);
        let _ = f
            .service
            .refresh_content(USER, "book", &f.source, &urls[0])
            .await;
        let cached = f
            .service
            .get_content(USER, "book", &f.source, &urls[0])
            .await
            .unwrap();
        assert_eq!(cached, "正文1 v2");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn concurrent_updates_to_one_book_do_not_undo_each_other() {
        let f = fixture().await;
        f.service.save_book(USER, book(1)).await.unwrap();

        let edits = (0..16).map(|bit| {
            let service = f.service.clone();
            tokio::spawn(async move {
                service
                    .update_shelf_books(USER, |book| {
                        book.group = Some(book.group.unwrap_or(0) | 1 << bit);
                        true
                    })
                    .await
                    .unwrap()
            })
        });
        futures::future::join_all(edits).await;

        let shelf = f.service.get_bookshelf(USER).await.unwrap();
        assert_eq!(shelf[0].group, Some((1 << 16) - 1));
    }

    #[tokio::test]
    async fn default_sources_are_copied_in_full() {
        use reader_rust::storage::db::{init_pool, repo::BookSourceRepo};
        let f = fixture().await;
        std::fs::create_dir_all(&f.storage_dir).unwrap();
        let url = format!("sqlite:{}/reader.db?mode=rwc", f.storage_dir.display());
        let pool = init_pool(&url).await.unwrap();
        let repo = BookSourceRepo::new(pool.clone());
        repo.upsert("a", &f.source, "{\"v\":2}").await.unwrap();
        repo.upsert("b", &f.source, "{\"v\":1}").await.unwrap();

        assert_eq!(repo.copy_to("a", "b").await.unwrap(), 1);
        assert_eq!(repo.list("b").await.unwrap(), ["{\"v\":2}"]);
        assert_eq!(repo.copy_to("nobody", "b").await.unwrap(), 0);
        pool.close().await;
    }
}
