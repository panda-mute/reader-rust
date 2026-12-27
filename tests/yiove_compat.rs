use reader_rust::crawler::http_client::HttpClient;
use reader_rust::model::book_source::{book_source_from_value, BookSource};
use reader_rust::model::rule::{BookInfoRule, ContentRule, TocRule};
use reader_rust::parser::js::eval_js;
use reader_rust::parser::rule_engine::RuleEngine;
use reader_rust::service::book_service::BookService;
use reader_rust::storage::cache::file_cache::FileCache;
use serde_json::{json, Value};
use std::env;
use std::time::Duration;
use tokio::time::sleep;
use uuid::Uuid;

#[test]
fn yiove_deserializes_integer_booleans_and_stringified_rules() {
    let raw = json!({
        "bookSourceName": "Yiove Integer Flags",
        "bookSourceUrl": "https://example.yiove.test",
        "bookSourceType": "0",
        "enabled": 1,
        "enabledExplore": 0,
        "enabledCookieJar": 1,
        "customOrder": "5",
        "weight": 10,
        "lastUpdateTime": 1795162606249.0,
        "ruleSearch": "{\"bookList\":\".item\",\"name\":\"a@text\",\"bookUrl\":\"a@href\"}"
    });

    let source = book_source_from_value(raw).expect("should deserialize Yiove source");
    assert_eq!(source.enabled, Some(true));
    assert_eq!(source.enabled_explore, Some(false));
    assert_eq!(source.enabled_cookie_jar, Some(true));
    assert_eq!(source.book_source_type, Some(0));
    assert_eq!(source.custom_order, Some(5));
    assert_eq!(
        source
            .rule_search
            .as_ref()
            .and_then(|r| r.book_list.as_deref()),
        Some(".item")
    );
}

#[test]
fn css_descendant_selectors_and_regex_without_trailing_delimiter_work() {
    let engine = RuleEngine::new().unwrap();
    let source = BookSource {
        book_source_name: "CSS Descendant".to_string(),
        book_source_url: "https://books.example".to_string(),
        rule_book_info: Some(BookInfoRule {
            name: Some("@css:div.container > div > h1@text".to_string()),
            author: Some("#info p:nth-of-type(2)@text##作\\s*者：".to_string()),
            intro: Some("#intro@text##各位书友要是觉得[\\s\\S]*".to_string()),
            ..Default::default()
        }),
        rule_toc: Some(TocRule {
            chapter_list: Some("@css:ul.chapter li".to_string()),
            chapter_name: Some("@css:a@text".to_string()),
            chapter_url: Some("@css:a@href".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };

    let html = r#"
        <!doctype html>
        <html>
        <body>
            <div class="container"><div><h1>斗破苍穹</h1></div></div>
            <div id="info"><p>分类：玄幻</p><p>作 者：天蚕土豆</p></div>
            <div id="intro">少年萧炎的故事。各位书友要是觉得好看请收藏</div>
            <ul class="chapter">
                <li><a href="/c/1.html">第一章 陨落的天才</a></li>
                <li><a href="/c/2.html">第二章 斗气大陆</a></li>
            </ul>
        </body>
        </html>
    "#;

    let info = engine.book_info(&source, html, "https://books.example/b/1", "https://books.example/b/1");
    assert_eq!(info.name, "斗破苍穹");
    assert_eq!(info.author, "天蚕土豆");
    assert_eq!(info.intro.as_deref(), Some("少年萧炎的故事。"));

    let (chapters, _) = engine.chapter_list(&source, html, "https://books.example/b/1");
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].title, "第一章 陨落的天才");
    assert_eq!(chapters[0].url, "https://books.example/c/1.html");
}

#[test]
fn xpath_works_on_real_world_html5_with_shorthand_extractors() {
    let engine = RuleEngine::new().unwrap();
    let source = BookSource {
        book_source_name: "91wxw Style XPath".to_string(),
        book_source_url: "https://books.example".to_string(),
        rule_toc: Some(TocRule {
            chapter_list: Some(
                r#"//div[@class="listmain"]//dt[2]/following-sibling::dd/a"#.to_string(),
            ),
            chapter_name: Some("text".to_string()),
            chapter_url: Some("href".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };

    // Real-world unclosed HTML5 tags (`<meta>`, `<br>`, `<img>`, unescaped `&`)
    let html = r#"
        <!DOCTYPE html>
        <html>
        <head><meta charset="gbk"><link rel="stylesheet" href="/a.css?x=1&y=2"></head>
        <body>
            <img src="/logo.png"><br>
            <div class="listmain">
                <dl>
                    <dt>最新章节</dt>
                    <dd><a href="/999.html">最新章</a></dd>
                    <dt>正文卷</dt>
                    <dd><a href="/1.html">第一章</a></dd>
                    <dd><a href="/2.html">第二章</a></dd>
                </dl>
            </div>
        </body>
        </html>
    "#;

    let (chapters, _) = engine.chapter_list(&source, html, "https://books.example/book/1/");
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].title, "第一章");
    assert_eq!(chapters[0].url, "https://books.example/1.html");
    assert_eq!(chapters[1].title, "第二章");
}

#[test]
fn book_info_js_rules_and_init_json_transform_receive_html_result() {
    let engine = RuleEngine::new().unwrap();

    // Case 1: direct @js: fields on HTML page
    let source = BookSource {
        book_source_name: "JS BookInfo".to_string(),
        book_source_url: "https://books.example".to_string(),
        rule_book_info: Some(BookInfoRule {
            name: Some(
                r#"@js:(function(){var h=String(result||'');var m=h.match(/<h1>([^<]+)<\/h1>/);return m?m[1]:'';})()"#
                    .to_string(),
            ),
            author: Some(
                r#"@js:(function(){var h=String(result||'');var m=h.match(/作者：([^<]+)/);return m?m[1].trim():'';})()"#
                    .to_string(),
            ),
            toc_url: Some(
                r#"@js:(function(){var h=String(result||'');var m=h.match(/href="(\/toc\/[^"]+)"/);return m?m[1]:'';})()"#
                    .to_string(),
            ),
            ..Default::default()
        }),
        ..Default::default()
    };

    let html = r#"<html><body><h1>大奉打更人</h1><p>作者：卖报小郎君</p><a href="/toc/42/">目录</a></body></html>"#;
    let info = engine.book_info(&source, html, "https://books.example/book/42", "https://books.example/book/42");
    assert_eq!(info.name, "大奉打更人");
    assert_eq!(info.author, "卖报小郎君");
    assert_eq!(info.toc_url.as_deref(), Some("https://books.example/toc/42/"));

    // Case 2: ruleBookInfo.init returns JSON and fields use $.xxx
    let source_init = BookSource {
        book_source_name: "JS Init JSON".to_string(),
        book_source_url: "https://books.example".to_string(),
        rule_book_info: Some(BookInfoRule {
            init: Some(
                r#"@js:(function(){
                    var doc = org.jsoup.Jsoup.parse(result);
                    return JSON.stringify({
                        name: doc.selectFirst('h1').text(),
                        author: doc.selectFirst('p').text().replace('作者：', '')
                    });
                })()"#
                    .to_string(),
            ),
            name: Some("$.name".to_string()),
            author: Some("$.author".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };

    let info2 = engine.book_info(&source_init, html, "https://books.example/book/42", "https://books.example/book/42");
    assert_eq!(info2.name, "大奉打更人");
    assert_eq!(info2.author, "卖报小郎君");
}

#[test]
fn js_toc_next_url_and_content_lookahead_regex_work() {
    let engine = RuleEngine::new().unwrap();
    let source = BookSource {
        book_source_name: "JS TOC + Lookahead".to_string(),
        book_source_url: "https://books.example".to_string(),
        rule_toc: Some(TocRule {
            chapter_list: Some(
                r#"@js:JSON.stringify([{name:'Ch1',url:'/c/1.html'}])"#.to_string(),
            ),
            chapter_name: Some("$.name".to_string()),
            chapter_url: Some("$.url".to_string()),
            next_toc_url: Some("@css:#indexselect option@value".to_string()),
            ..Default::default()
        }),
        rule_content: Some(ContentRule {
            content: Some(r#"@js:String(result).match(/<div id="c">([\s\S]*?)<\/div>/)[1]"#.to_string()),
            replace_regex: Some("##<script>[\\s\\S]*?</script>##".to_string()),
            next_content_url: Some(r#"id.linkNext@href##^(?!.+_\d+\.html$).*$##"#.to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };

    let toc_html = r#"<select id="indexselect"><option value="/toc/1.html">1</option><option value="/toc/2.html">2</option></select>"#;
    let (chapters, next_urls) = engine.chapter_list(&source, toc_html, "https://books.example/toc/1.html");
    assert_eq!(chapters.len(), 1);
    assert_eq!(next_urls.len(), 2);
    assert_eq!(next_urls[1], "https://books.example/toc/2.html");

    let page1_html = r#"<div id="c"><p>正文内容</p><script>bad()</script></div><a id="linkNext" href="/c/1_2.html">下一页</a>"#;
    let content = engine.content(&source, page1_html, "https://books.example/c/1.html");
    assert_eq!(content, "<p>正文内容</p>");
    assert_eq!(
        engine.next_content_url(&source, page1_html, "https://books.example/c/1.html"),
        Some("https://books.example/c/1_2.html".to_string())
    );

    let page2_html = r#"<div id="c"><p>第二页</p></div><a id="linkNext" href="/c/2.html">下一章</a>"#;
    assert_eq!(
        engine.next_content_url(&source, page2_html, "https://books.example/c/1_2.html"),
        None
    );

    // JS returning array of HTML fragments with @css: item field rules (e.g. 圣墟小说网)
    let html_frag_source = BookSource {
        book_source_name: "JS HTML Fragments TOC".to_string(),
        book_source_url: "https://books.example".to_string(),
        rule_toc: Some(TocRule {
            chapter_list: Some(
                r#"@js:['<li><a href="/c/10.html">第十章</a></li>','<li><a href="/c/11.html">第十一章</a></li>']"#
                    .to_string(),
            ),
            chapter_name: Some("@css:a@text".to_string()),
            chapter_url: Some("@css:a@href".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let (frag_chapters, _) =
        engine.chapter_list(&html_frag_source, "<html></html>", "https://books.example");
    assert_eq!(frag_chapters.len(), 2);
    assert_eq!(frag_chapters[0].title, "第十章");
    assert_eq!(frag_chapters[0].url, "https://books.example/c/10.html");
}

#[test]
fn legado_js_runtime_supports_java_getstring_jsoup_cookie_cache_and_source() {
    let html = r#"<li class="iname"><a class="blue" href="/b/1">《测试小说》</a><a href="/a/1">测试作者</a></li>"#;
    let out = eval_js(
        r#"
        java.log('testing');
        java.put('k1', 'v1');
        cache.put('ck', 'cv', 600);
        var c1 = cache.get('ck');
        cache.delete('ck');
        var title = java.getString('@css:a.blue@text').replace(/[《》]/g, '');
        var doc = org.jsoup.Jsoup.parse(result);
        var author = doc.select('a').get(1).text();
        cookie.setCookie('https://books.example', 'sid=abc123; theme=dark');
        var sid = cookie.getKey('https://books.example', 'sid');
        JSON.stringify({ k1: java.get('k1'), c1: c1, title: title, author: author, sid: sid });
        "#,
        html,
        "https://books.example",
    )
    .expect("JS should evaluate without errors");

    let parsed: Value = serde_json::from_str(&out).expect("valid JSON output");
    assert_eq!(parsed["k1"], "v1");
    assert_eq!(parsed["c1"], "cv");
    assert_eq!(parsed["title"], "测试小说");
    assert_eq!(parsed["author"], "测试作者");
    assert_eq!(parsed["sid"], "abc123");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "hits live shuyuan.yiove.com and public book sites"]
async fn yiove_live_sources_end_to_end() {
    let http = HttpClient::new(20, None).expect("http client");
    let cache_root = env::temp_dir().join(format!("reader-rust-yiove-{}", Uuid::new_v4()));
    let service = BookService::new(
        http.clone(),
        RuleEngine::new().expect("rule engine"),
        FileCache::new(cache_root.join("cache")),
        cache_root.to_string_lossy().as_ref(),
    );

    // 1. Fetch page 1 of book-sources from Yiove API (same URL as shuyuan.yiove.com/book-sources?page=1&page_size=20)
    let p1_sources: Vec<Value> = http
        .client()
        .get("https://shuyuan-api.yiove.com/import/book-sources/1-20")
        .send()
        .await
        .expect("fetch yiove book-sources")
        .json()
        .await
        .expect("parse yiove book-sources json");
    assert!(!p1_sources.is_empty(), "yiove book-sources should not be empty");

    // 2. Fetch page 1 of book-source-collections and import first non-empty text collection
    let collections: Value = http
        .client()
        .get("https://shuyuan-api.yiove.com/shuyuan/book-source-collections?page=1&page_size=20")
        .send()
        .await
        .expect("fetch yiove collections")
        .json()
        .await
        .expect("parse yiove collections json");
    let col_items = collections["items"]
        .as_array()
        .expect("collections items array");
    assert!(!col_items.is_empty(), "yiove collections should not be empty");

    let mut all_candidates: Vec<BookSource> = Vec::new();
    for raw in p1_sources {
        if let Ok(src) = book_source_from_value(raw) {
            if src.book_source_type.unwrap_or(0) == 0
                && src.search_url.as_deref().is_some_and(|u| !u.trim().is_empty())
            {
                all_candidates.push(src);
            }
        }
    }

    // Also pull from collections (e.g. 精品书源 / 墨书阁三源合集)
    for col in col_items.iter().take(5) {
        if let Some(id) = col.get("id").and_then(Value::as_str) {
            if let Ok(resp) = http
                .client()
                .get(format!(
                    "https://shuyuan-api.yiove.com/import/book-source-collection/{id}"
                ))
                .send()
                .await
            {
                if let Ok(items) = resp.json::<Vec<Value>>().await {
                    for raw in items {
                        if let Ok(src) = book_source_from_value(raw) {
                            if src.book_source_type.unwrap_or(0) == 0
                                && src.search_url.as_deref().is_some_and(|u| !u.trim().is_empty())
                            {
                                all_candidates.push(src);
                            }
                        }
                    }
                }
            }
        }
    }

    let mut passed = 0usize;
    let mut tested = 0usize;

    for source in all_candidates.into_iter().take(20) {
        tested += 1;
        let keyword = source
            .rule_search
            .as_ref()
            .and_then(|r| r.check_key_word.as_deref())
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .unwrap_or("斗破");

        match tokio::time::timeout(
            Duration::from_secs(25),
            smoke_yiove_source(&service, &source, keyword),
        )
        .await
        {
            Ok(Ok((book_name, chapters, chars))) => {
                println!(
                    "PASS [{}]: book={}, chapters={}, content_chars={}",
                    source.book_source_name, book_name, chapters, chars
                );
                passed += 1;
                if passed >= 5 {
                    break;
                }
            }
            Ok(Err(err)) => {
                println!("FAIL [{}]: {}", source.book_source_name, err);
            }
            Err(_) => {
                println!("TIMEOUT [{}]", source.book_source_name);
            }
        }
        sleep(Duration::from_millis(200)).await;
    }

    let _ = tokio::fs::remove_dir_all(&cache_root).await;
    assert!(
        passed >= 3,
        "expected at least 3 live Yiove sources to pass end-to-end search+toc+read, passed {passed}/{tested}"
    );
}

async fn smoke_yiove_source(
    service: &BookService,
    source: &BookSource,
    keyword: &str,
) -> Result<(String, usize, usize), String> {
    let books = service
        .search_book("yiove-live", source, keyword, 1)
        .await
        .map_err(|e| format!("search error: {e:?}"))?;
    let book = books
        .into_iter()
        .find(|b| !b.name.trim().is_empty() && !b.book_url.trim().is_empty())
        .ok_or_else(|| "search returned 0 books".to_string())?;

    let (info, fetched) = service
        .get_book_info_with_response("yiove-live", source, &book.book_url)
        .await
        .map_err(|e| format!("book_info error: {e:?}"))?;
    let toc_url = info
        .toc_url
        .clone()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| book.book_url.clone());

    let (chapters, _) = if toc_url == book.book_url || toc_url == fetched.url {
        service
            .parse_chapter_list_first_page_from_response("yiove-live", source, &toc_url, fetched)
            .await
    } else {
        service
            .get_chapter_list_first_page("yiove-live", source, &toc_url)
            .await
    }
    .map_err(|e| format!("toc error for {toc_url}: {e:?}"))?;

    let chapter = chapters
        .iter()
        .find(|c| !c.is_volume && !c.title.trim().is_empty() && !c.url.trim().is_empty())
        .ok_or_else(|| "toc returned 0 chapters".to_string())?;

    let content = service
        .get_content("yiove-live", &book.book_url, source, &chapter.url)
        .await
        .map_err(|e| format!("content error for {}: {e:?}", chapter.url))?;

    let chars = content.trim().chars().count();
    if chars < 20 {
        return Err(format!("content too short ({chars} chars)"));
    }

    let final_name = if info.name.trim().is_empty() {
        book.name
    } else {
        info.name
    };
    Ok((final_name, chapters.len(), chars))
}
