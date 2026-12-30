use crate::crawler::url_analyzer::DEFAULT_USER_AGENT;
use crate::parser::{html, jsonpath};
use crate::util::hash::md5_hex;
use crate::util::text::{apply_regex_replace, strip_whitespace};
use aes::Aes128;
use base64::Engine;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use chrono::{Local, TimeZone, Utc};
use encoding_rs::Encoding;
use once_cell::sync::Lazy;
use reqwest::blocking::Client;
use reqwest::Method;
use rquickjs::function::Func;
use rquickjs::{Context, Module, Object, Runtime, Value};
use serde_json::{json, Value as JsonValue};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use uuid::Uuid;

static JS_KV: Lazy<Mutex<HashMap<String, String>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static JS_COOKIES: Lazy<Mutex<HashMap<String, String>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static JS_LIB_CACHE: Lazy<Mutex<HashMap<String, String>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static JS_HTTP_CLIENT: Lazy<Client> = Lazy::new(|| {
    Client::builder()
        .cookie_store(true)
        .timeout(std::time::Duration::from_secs(15))
        .connect_timeout(std::time::Duration::from_secs(8))
        .user_agent(DEFAULT_USER_AGENT)
        .gzip(true)
        .brotli(true)
        .deflate(true)
        .danger_accept_invalid_certs(true)
        .build()
        .expect("failed to build JS HTTP client")
});
static JS_DEVICE_ID: Lazy<String> = Lazy::new(|| {
    let mut map = JS_KV.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = map.get("__device_id") {
        return existing.clone();
    }
    let generated = Uuid::new_v4().to_string();
    map.insert("__device_id".to_string(), generated.clone());
    generated
});
/// The prelude never changes, but parsing it dominated the cost of every script
/// evaluation. Compile it once and load the bytecode into each fresh context.
static PRELUDE_BYTECODE: Lazy<Option<Vec<u8>>> = Lazy::new(|| match compile_prelude() {
    Ok(bytecode) => Some(bytecode),
    Err(err) => {
        tracing::warn!("failed to precompile JS prelude, using source: {:?}", err);
        None
    }
});
type Aes128CbcDecryptor = cbc::Decryptor<Aes128>;
thread_local! {
    static ACTIVE_JS_LIB: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn with_js_lib<T>(js_lib: Option<&str>, f: impl FnOnce() -> T) -> T {
    ACTIVE_JS_LIB.with(|cell| {
        let previous = cell.replace(js_lib.map(|value| value.to_string()));
        let result = f();
        cell.replace(previous);
        result
    })
}

pub fn eval_js(script: &str, input: &str, base_url: &str) -> anyhow::Result<String> {
    eval_js_inner(script, Some(input), Some(base_url), None, None, None)
}

pub fn eval_js_with_bindings(
    script: &str,
    input: &str,
    base_url: &str,
    bindings: &HashMap<String, JsonValue>,
) -> anyhow::Result<String> {
    eval_js_inner(
        script,
        Some(input),
        Some(base_url),
        None,
        None,
        Some(bindings),
    )
}

pub fn eval_js_search_with_source(
    script: &str,
    key: &str,
    page: i32,
    source_key: &str,
) -> anyhow::Result<String> {
    eval_js_inner_with_source(
        script,
        None,
        None,
        Some(key),
        Some(page),
        Some(source_key),
        None,
    )
}

pub fn eval_js_url(
    script: &str,
    result: &str,
    key: &str,
    page: i32,
    source_key: &str,
    base_url: &str,
) -> anyhow::Result<String> {
    eval_js_inner_with_source(
        script,
        Some(result),
        Some(base_url),
        Some(key),
        Some(page),
        Some(source_key),
        None,
    )
}

fn eval_js_inner(
    script: &str,
    input: Option<&str>,
    base_url: Option<&str>,
    key: Option<&str>,
    page: Option<i32>,
    bindings: Option<&HashMap<String, JsonValue>>,
) -> anyhow::Result<String> {
    eval_js_inner_with_source(script, input, base_url, key, page, None, bindings)
}

const LEGADO_JS_PRELUDE: &str = r#"
(function() {
  var __ruleVars = Object.create(null);
  var __currentContent = String(typeof result !== 'undefined' && result !== null ? result : '');
  var __defaultUA = __rust_default_ua();
  var __sourceKey = String(typeof __source_key_init !== 'undefined' ? __source_key_init : '');
  var __baseUrl = String(typeof baseUrl !== 'undefined' ? baseUrl : '');

  function __toStr(v) {
    if (v === null || v === undefined) return '';
    return String(v);
  }

  function __headersToJson(headers) {
    if (!headers) return '';
    if (typeof headers === 'string') return headers;
    try { return JSON.stringify(headers); } catch (e) { return ''; }
  }

  function __makeResponse(rawJson) {
    var parsed;
    try { parsed = JSON.parse(rawJson); } catch (e) { parsed = { body: '', status: 0, url: '', headers: {}, cookies: {} }; }
    var bodyStr = __toStr(parsed.body);
    var res = new String(bodyStr);
    res.body = function() { return bodyStr; };
    res.text = function() { return bodyStr; };
    res.statusCode = function() { return parsed.status || 0; };
    res.code = function() { return parsed.status || 0; };
    res.url = function() { return __toStr(parsed.url); };
    res.headers = function() { return parsed.headers || {}; };
    res.header = function(k) {
      var h = parsed.headers || {};
      var lk = __toStr(k).toLowerCase();
      for (var name in h) {
        if (name.toLowerCase() === lk) return h[name];
      }
      return '';
    };
    res.cookies = function() { return parsed.cookies || {}; };
    res.cookie = function(k) { return (parsed.cookies || {})[k] || ''; };
    res.toString = function() { return bodyStr; };
    res.valueOf = function() { return bodyStr; };
    return res;
  }

  function __makeElement(htmlStr) {
    var raw = __toStr(htmlStr);
    return {
      _html: raw,
      html: function() { return __rust_el_extract(raw, 'innerHtml'); },
      outerHtml: function() { return raw; },
      text: function() { return __rust_el_extract(raw, 'text'); },
      ownText: function() { return __rust_el_extract(raw, 'ownText'); },
      tagName: function() { return __rust_el_extract(raw, 'tagName'); },
      attr: function(name) { return __rust_el_extract(raw, 'attr:' + __toStr(name)); },
      hasAttr: function(name) { return __rust_el_extract(raw, 'hasAttr:' + __toStr(name)) === '1'; },
      select: function(css) { return __makeElements(__rust_select_elements(raw, __toStr(css))); },
      selectFirst: function(css) {
        var list = __makeElements(__rust_select_elements(raw, __toStr(css)));
        return list.length > 0 ? list[0] : null;
      },
      getElementById: function(id) {
        return this.selectFirst('#' + __toStr(id));
      },
      getElementsByClass: function(cls) {
        return this.select('.' + __toStr(cls).trim().split(/\s+/).join('.'));
      },
      getElementsByTag: function(tag) {
        return this.select(__toStr(tag));
      },
      children: function() {
        return __makeElements(__rust_select_elements(raw, 'children'));
      },
      toString: function() { return raw; }
    };
  }

  function __makeElements(rawJson) {
    var arr;
    try { arr = JSON.parse(rawJson); } catch (e) { arr = []; }
    if (!Array.isArray(arr)) arr = [];
    var list = arr.map(function(item) { return __makeElement(item); });
    list.size = function() { return list.length; };
    list.isEmpty = function() { return list.length === 0; };
    list.get = function(i) { return list[i] || null; };
    list.first = function() { return list.length > 0 ? list[0] : null; };
    list.last = function() { return list.length > 0 ? list[list.length - 1] : null; };
    list.toArray = function() { return list.slice(); };
    list.text = function() { return list.map(function(el) { return el.text(); }).join(' '); };
    list.html = function() { return list.map(function(el) { return el.html(); }).join('\n'); };
    list.outerHtml = function() { return list.map(function(el) { return el.outerHtml(); }).join('\n'); };
    list.attr = function(name) { return list.length > 0 ? list[0].attr(name) : ''; };
    list.select = function(css) {
      var out = [];
      for (var i = 0; i < list.length; i++) {
        var sub = list[i].select(css);
        for (var j = 0; j < sub.length; j++) out.push(sub[j]);
      }
      var wrapped = out;
      wrapped.size = function() { return wrapped.length; };
      wrapped.get = function(i) { return wrapped[i] || null; };
      wrapped.first = function() { return wrapped.length > 0 ? wrapped[0] : null; };
      wrapped.last = function() { return wrapped.length > 0 ? wrapped[wrapped.length - 1] : null; };
      wrapped.toArray = function() { return wrapped.slice(); };
      wrapped.text = function() { return wrapped.map(function(el) { return el.text(); }).join(' '); };
      wrapped.attr = function(name) { return wrapped.length > 0 ? wrapped[0].attr(name) : ''; };
      return wrapped;
    };
    return list;
  }

  globalThis.org = globalThis.org || {};
  globalThis.org.jsoup = {
    Jsoup: {
      parse: function(html) {
        var doc = __makeElement(html);
        doc.body = function() { return doc.selectFirst('body') || doc; };
        doc.title = function() {
          var t = doc.selectFirst('title');
          return t ? t.text() : '';
        };
        return doc;
      }
    }
  };

  function __makeXhr() {
    var xhr = {
      _method: 'GET',
      _url: '',
      _headers: {},
      status: 0,
      readyState: 0,
      responseText: '',
      response: '',
      open: function(method, url) {
        this._method = __toStr(method || 'GET').toUpperCase();
        this._url = __toStr(url);
        this.readyState = 1;
      },
      setRequestHeader: function(k, v) {
        this._headers[__toStr(k)] = __toStr(v);
      },
      send: function(body) {
        var raw = __rust_http_request(
          this._method,
          this._url,
          body !== undefined && body !== null ? __toStr(body) : '',
          JSON.stringify(this._headers),
          __baseUrl
        );
        var parsed;
        try { parsed = JSON.parse(raw); } catch (e) { parsed = { body: '', status: 0 }; }
        this.status = parsed.status || 0;
        this.responseText = __toStr(parsed.body);
        this.response = this.responseText;
        this.readyState = 4;
        if (typeof this.onload === 'function') this.onload();
        if (typeof this.onreadystatechange === 'function') this.onreadystatechange();
      }
    };
    return xhr;
  }

  globalThis.XMLHttpRequest = function() { return __makeXhr(); };

  globalThis.source = {
    key: __sourceKey,
    bookSourceUrl: __sourceKey,
    bookSourceName: '',
    bookSourceComment: '',
    getKey: function() { return __sourceKey; },
    getVariable: function() { return __rust_kv_get('__source_var:' + __sourceKey) || ''; },
    setVariable: function(v) { __rust_kv_put('__source_var:' + __sourceKey, __toStr(v)); return __toStr(v); },
    putVariable: function(k, v) { __rust_kv_put('__source_var:' + __sourceKey + ':' + __toStr(k), __toStr(v)); },
    put: function(k, v) { __rust_kv_put('__source_kv:' + __sourceKey + ':' + __toStr(k), __toStr(v)); return __toStr(v); },
    get: function(k) { return __rust_kv_get('__source_kv:' + __sourceKey + ':' + __toStr(k)) || ''; },
    getLoginHeader: function() { return __rust_kv_get('__source_login_hdr:' + __sourceKey) || ''; },
    getLoginHeaderMap: function() {
      var raw = __rust_kv_get('__source_login_hdr:' + __sourceKey) || '';
      try { return raw ? JSON.parse(raw) : {}; } catch (e) { return {}; }
    },
    putLoginHeader: function(h) {
      var s = typeof h === 'string' ? h : JSON.stringify(h || {});
      __rust_kv_put('__source_login_hdr:' + __sourceKey, s);
    },
    getLoginInfoMap: function() {
      var raw = __rust_kv_get('__source_login_info:' + __sourceKey) || '';
      try { return raw ? JSON.parse(raw) : {}; } catch (e) { return {}; }
    },
    putLoginInfo: function(info) {
      var s = typeof info === 'string' ? info : JSON.stringify(info || {});
      __rust_kv_put('__source_login_info:' + __sourceKey, s);
    },
    refreshExplore: function() {}
  };

  globalThis.cookie = {
    getCookie: function(url) { return __rust_cookie_get(__toStr(url || __sourceKey || __baseUrl)); },
    getKey: function(url, key) {
      var raw = __rust_cookie_get(__toStr(url || __sourceKey || __baseUrl));
      if (!raw) return '';
      var target = __toStr(key).trim();
      var parts = raw.split(';');
      for (var i = 0; i < parts.length; i++) {
        var idx = parts[i].indexOf('=');
        if (idx > 0 && parts[i].slice(0, idx).trim() === target) {
          return parts[i].slice(idx + 1).trim();
        }
      }
      return '';
    },
    setCookie: function(url, val) { __rust_cookie_set(__toStr(url || __sourceKey || __baseUrl), __toStr(val)); },
    setWebCookie: function(url, val) { __rust_cookie_set(__toStr(url || __sourceKey || __baseUrl), __toStr(val)); },
    removeCookie: function(url) { __rust_cookie_del(__toStr(url || __sourceKey || __baseUrl)); return ''; }
  };

  globalThis.cache = {
    get: function(k) { return __rust_kv_get(__toStr(k)); },
    put: function(k, v) { __rust_kv_put(__toStr(k), __toStr(v)); return true; },
    delete: function(k) { __rust_kv_del(__toStr(k)); },
    remove: function(k) { __rust_kv_del(__toStr(k)); },
    getFromMemory: function(k) { return __rust_kv_get('__mem:' + __toStr(k)); },
    putMemory: function(k, v) { __rust_kv_put('__mem:' + __toStr(k), __toStr(v)); return true; },
    deleteMemory: function(k) { __rust_kv_del('__mem:' + __toStr(k)); },
    getFile: function(k) { return __rust_kv_get('__file:' + __toStr(k)) || ''; },
    putFile: function(k, v) { __rust_kv_put('__file:' + __toStr(k), __toStr(v)); }
  };

  globalThis.book = {
    name: '',
    author: '',
    bookUrl: __baseUrl,
    tocUrl: '',
    getVariable: function(k) { return __rust_kv_get('__book_var:' + __toStr(k)) || ''; },
    putVariable: function(k, v) { __rust_kv_put('__book_var:' + __toStr(k), __toStr(v)); }
  };

  globalThis.java = {
    setContent: function(content, base) {
      __currentContent = __toStr(content);
      if (base !== undefined && base !== null) __baseUrl = __toStr(base);
      return this;
    },
    getString: function(rule, isUrl) {
      return __rust_select_string(__currentContent, __toStr(rule), __baseUrl, Boolean(isUrl));
    },
    getStringList: function(rule, isUrl) {
      try {
        return JSON.parse(__rust_select_list(__currentContent, __toStr(rule), __baseUrl, Boolean(isUrl)));
      } catch (e) {
        return [];
      }
    },
    getElements: function(rule) {
      return __makeElements(__rust_select_elements(__currentContent, __toStr(rule)));
    },
    getElement: function(rule) {
      var list = this.getElements(rule);
      return list.length > 0 ? list[0] : null;
    },
    put: function(k, v) {
      var val = __toStr(v);
      __ruleVars[__toStr(k)] = val;
      return val;
    },
    get: function(keyOrUrl, headers) {
      var first = __toStr(keyOrUrl);
      if (arguments.length >= 2) {
        return __makeResponse(__rust_http_request('GET', first, '', __headersToJson(headers), __baseUrl));
      }
      if (Object.prototype.hasOwnProperty.call(__ruleVars, first)) {
        return __ruleVars[first];
      }
      if (/^https?:\/\//i.test(first)) {
        return __makeResponse(__rust_http_request('GET', first, '', '', __baseUrl));
      }
      return '';
    },
    connect: function(url, headers) {
      return __makeResponse(__rust_http_request('GET', __toStr(url), '', __headersToJson(headers), __baseUrl));
    },
    post: function(url, body, headers) {
      var bodyStr = typeof body === 'string' ? body : (body === undefined || body === null ? '' : JSON.stringify(body));
      return __makeResponse(__rust_http_request('POST', __toStr(url), bodyStr, __headersToJson(headers), __baseUrl));
    },
    head: function(url, headers) {
      return __makeResponse(__rust_http_request('HEAD', __toStr(url), '', __headersToJson(headers), __baseUrl));
    },
    ajax: function(spec) {
      if (Array.isArray(spec)) {
        return spec.length > 0 ? __rust_ajax(__toStr(spec[0]), __baseUrl) : '';
      }
      return __rust_ajax(__toStr(spec), __baseUrl);
    },
    ajaxAll: function(urls) {
      if (!Array.isArray(urls)) return [];
      return urls.map(function(u) {
        return __makeResponse(__rust_ajax_response(__toStr(u), __baseUrl));
      });
    },
    webView: function(html, url, js) {
      var script = __toStr(js);
      if (script) {
        try {
          var prevBase = __baseUrl;
          if (url) __baseUrl = __toStr(url);
          var out = eval(script);
          __baseUrl = prevBase;
          return out === undefined || out === null ? '' : String(out);
        } catch (e) {
          return 'ERR:' + (e && e.message ? e.message : String(e));
        }
      }
      if (url) return __rust_ajax(__toStr(url), __baseUrl);
      return __toStr(html);
    },
    getWebViewUA: function() { return __defaultUA; },
    log: function(msg) { __rust_log(__toStr(msg)); return msg; },
    toast: function() {},
    longToast: function() {},
    startBrowser: function() {},
    startBrowserAwait: function(url) { return __makeResponse(__rust_http_request('GET', __toStr(url), '', '', __baseUrl)); },
    openUrl: function() {},
    copyText: function() {},
    refreshExplore: function() {},
    refreshContent: function() {},
    refreshTocUrl: function() {},
    reLoginView: function() {},
    md5Encode: function(s) { return __rust_md5(__toStr(s)); },
    md5Encode16: function(s) { return __rust_md5(__toStr(s)).slice(8, 24); },
    base64Encode: function(s) { return __rust_base64_encode(__toStr(s)); },
    base64Decode: function(s) { return __rust_base64_decode(__toStr(s)); },
    hexEncodeToString: function(s) { return __rust_hex_encode(__toStr(s)); },
    hexDecodeToString: function(s) { return __rust_hex_decode(__toStr(s)); },
    aesBase64DecodeToString: function(input, key, algo, iv) {
      return __rust_aes_decrypt(__toStr(input), __toStr(key), __toStr(algo), __toStr(iv));
    },
    timeFormat: function(ts) { return __rust_time_format(Number(ts) || 0); },
    timeFormatUTC: function(ts, fmt) { return __rust_time_format_utc(Number(ts) || 0, __toStr(fmt)); },
    encodeURI: function(s) { return __rust_url_encode(__toStr(s)); },
    decodeURI: function(s) { return __rust_url_decode(__toStr(s)); },
    encodeURIComponent: function(s) { return __rust_url_encode(__toStr(s)); },
    decodeURIComponent: function(s) { return __rust_url_decode(__toStr(s)); },
    t2s: function(s) { return __toStr(s); },
    s2t: function(s) { return __toStr(s); },
    toNumChapter: function(s) { return __toStr(s); },
    htmlFormat: function(s) {
      return __toStr(s)
        .replace(/<br\s*\/?>/gi, '\n')
        .replace(/<\/p>/gi, '\n')
        .replace(/<[^>]+>/g, '')
        .replace(/&nbsp;/gi, ' ')
        .trim();
    },
    getCookie: function(tag, key) {
      return key ? cookie.getKey(tag, key) : cookie.getCookie(tag);
    },
    androidId: function() { return __rust_device_id(); },
    deviceID: function() { return __rust_device_id(); },
    now: function() { return Date.now(); },
    uuid: function() { return __rust_uuid(); }
  };
})();
"#;

fn eval_js_inner_with_source(
    script: &str,
    input: Option<&str>,
    base_url: Option<&str>,
    key: Option<&str>,
    page: Option<i32>,
    source_key: Option<&str>,
    bindings: Option<&HashMap<String, JsonValue>>,
) -> anyhow::Result<String> {
    let rt = Runtime::new()?;
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| {
        let globals = ctx.globals();
        let input_value = input.unwrap_or("");
        let base_url_value = base_url.unwrap_or("");
        let shared_js = active_js_lib_script()?;

        globals.set("input", input_value)?;
        globals.set("result", input_value)?;
        globals.set("src", input_value)?;
        globals.set("base_url", base_url_value)?;
        globals.set("baseUrl", base_url_value)?;
        globals.set("url", base_url_value)?;
        globals.set("__source_key_init", source_key.unwrap_or(""))?;
        if let Some(key) = key {
            globals.set("key", key)?;
        }
        if let Some(page) = page {
            globals.set("page", page)?;
        }

        // Register Rust primitive bridges used by LEGADO_JS_PRELUDE
        globals.set(
            "__rust_default_ua",
            Func::new(|| -> String { DEFAULT_USER_AGENT.to_string() }),
        )?;
        globals.set(
            "__rust_log",
            Func::new(|msg: String| {
                tracing::debug!("legado js log: {}", msg);
            }),
        )?;
        globals.set(
            "__rust_kv_get",
            Func::new(|key: String| -> Option<String> {
                let map = JS_KV.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&key).cloned()
            }),
        )?;
        globals.set(
            "__rust_kv_put",
            Func::new(|key: String, val: String| -> bool {
                let mut map = JS_KV.lock().unwrap_or_else(|e| e.into_inner());
                map.insert(key, val);
                true
            }),
        )?;
        globals.set(
            "__rust_kv_del",
            Func::new(|key: String| {
                let mut map = JS_KV.lock().unwrap_or_else(|e| e.into_inner());
                map.remove(&key);
            }),
        )?;
        globals.set(
            "__rust_cookie_get",
            Func::new(|url: String| -> String {
                let domain = normalize_cookie_key(&url);
                let map = JS_COOKIES.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&domain).cloned().unwrap_or_default()
            }),
        )?;
        globals.set(
            "__rust_cookie_set",
            Func::new(|url: String, val: String| {
                let domain = normalize_cookie_key(&url);
                let mut map = JS_COOKIES.lock().unwrap_or_else(|e| e.into_inner());
                map.insert(domain, val);
            }),
        )?;
        globals.set(
            "__rust_cookie_del",
            Func::new(|url: String| {
                let domain = normalize_cookie_key(&url);
                let mut map = JS_COOKIES.lock().unwrap_or_else(|e| e.into_inner());
                map.remove(&domain);
            }),
        )?;
        globals.set(
            "__rust_http_request",
            Func::new(
                |method: String, url: String, body: String, headers: String, base: String| -> String {
                    js_http_request_json(&method, &url, &body, &headers, &base)
                },
            ),
        )?;
        globals.set(
            "__rust_ajax",
            Func::new(|spec: String, base: String| -> String {
                java_ajax(&spec, &base).unwrap_or_default()
            }),
        )?;
        globals.set(
            "__rust_ajax_response",
            Func::new(|spec: String, base: String| -> String {
                java_ajax_response_json(&spec, &base)
            }),
        )?;
        globals.set(
            "__rust_select_string",
            Func::new(|content: String, rule: String, base: String, is_url: bool| -> String {
                js_select_string(&content, &rule, &base, is_url)
            }),
        )?;
        globals.set(
            "__rust_select_list",
            Func::new(|content: String, rule: String, base: String, is_url: bool| -> String {
                let list = js_select_list(&content, &rule, &base, is_url);
                serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
            }),
        )?;
        globals.set(
            "__rust_select_elements",
            Func::new(|content: String, rule: String| -> String {
                let list = js_select_elements_html(&content, &rule);
                serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
            }),
        )?;
        globals.set(
            "__rust_el_extract",
            Func::new(|el_html: String, op: String| -> String { js_element_extract(&el_html, &op) }),
        )?;
        globals.set(
            "__rust_md5",
            Func::new(|input: String| -> String { md5_hex(&input) }),
        )?;
        globals.set(
            "__rust_base64_encode",
            Func::new(|input: String| -> String {
                base64::engine::general_purpose::STANDARD.encode(input)
            }),
        )?;
        globals.set(
            "__rust_base64_decode",
            Func::new(|input: String| -> String {
                base64::engine::general_purpose::STANDARD
                    .decode(input.trim())
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .unwrap_or_default()
            }),
        )?;
        globals.set(
            "__rust_hex_encode",
            Func::new(|input: String| -> String { hex::encode(input.as_bytes()) }),
        )?;
        globals.set(
            "__rust_hex_decode",
            Func::new(|input: String| -> String {
                hex::decode(input.trim())
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .unwrap_or_default()
            }),
        )?;
        globals.set(
            "__rust_aes_decrypt",
            Func::new(
                |input: String, key: String, algorithm: String, iv: String| -> String {
                    java_aes_base64_decode_to_string(&input, &key, &algorithm, &iv)
                },
            ),
        )?;
        globals.set(
            "__rust_time_format",
            Func::new(|timestamp: i64| -> String { java_time_format(timestamp) }),
        )?;
        globals.set(
            "__rust_time_format_utc",
            Func::new(|timestamp: i64, fmt: String| -> String {
                java_time_format_utc(timestamp, &fmt)
            }),
        )?;
        globals.set(
            "__rust_url_encode",
            Func::new(|input: String| -> String { urlencoding::encode(&input).into_owned() }),
        )?;
        globals.set(
            "__rust_url_decode",
            Func::new(|input: String| -> String {
                urlencoding::decode(&input)
                    .map(|s| s.into_owned())
                    .unwrap_or_default()
            }),
        )?;
        globals.set(
            "__rust_device_id",
            Func::new(|| -> String { JS_DEVICE_ID.clone() }),
        )?;
        globals.set(
            "__rust_uuid",
            Func::new(|| -> String { Uuid::new_v4().to_string() }),
        )?;

        // Backwards-compatible legacy helpers
        globals.set(
            "kv_get",
            Func::new(|key: String| -> Option<String> {
                let map = JS_KV.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&key).cloned()
            }),
        )?;
        globals.set(
            "kv_put",
            Func::new(|key: String, val: String| -> bool {
                let mut map = JS_KV.lock().unwrap_or_else(|e| e.into_inner());
                map.insert(key, val);
                true
            }),
        )?;
        globals.set(
            "regex_replace",
            Func::new(
                |input: String, pattern: String, replace: String| -> String {
                    apply_regex_replace(&input, &pattern, &replace)
                },
            ),
        )?;
        globals.set(
            "strip_ws",
            Func::new(|input: String| -> String { strip_whitespace(&input) }),
        )?;

        globals.set("chapter", Object::new(ctx.clone())?)?;
        globals.set("title", "")?;
        globals.set("nextChapterUrl", "")?;
        globals.set("rssArticle", Object::new(ctx.clone())?)?;

        load_prelude(&ctx)?;

        if let Some(bindings) = bindings {
            for (key, value) in bindings {
                let js_value = ctx.json_parse(value.to_string())?;
                globals.set(key.as_str(), js_value)?;
            }
        }

        if !shared_js.trim().is_empty() {
            eval_script(ctx.clone(), &shared_js)?;
        }

        let v = eval_script(ctx.clone(), script)?;

        let result = if v.is_null() || v.is_undefined() {
            String::new()
        } else if let Some(s) = v.clone().into_string() {
            let s: rquickjs::String<'_> = s;
            s.to_string()
                .map(|value| value.to_string())
                .unwrap_or_default()
        } else {
            match ctx.json_stringify(v) {
                Ok(Some(json)) => json.to_string().unwrap_or_default(),
                _ => String::new(),
            }
        };
        Ok(result)
    })
}

fn normalize_cookie_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        if let Some(host) = parsed.host_str() {
            return host.to_ascii_lowercase();
        }
    }
    trimmed.to_ascii_lowercase()
}

fn resolve_js_url(base: &str, raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.starts_with("http://")
        || raw.starts_with("https://")
        || raw.starts_with("data:")
    {
        return raw.to_string();
    }
    if raw.starts_with("//") {
        return format!("https:{}", raw);
    }
    if let Ok(parsed_base) = url::Url::parse(base.trim()) {
        if let Ok(joined) = parsed_base.join(raw) {
            return joined.to_string();
        }
    }
    raw.to_string()
}

fn strip_rule_prefix(rule: &str) -> (&str, &str) {
    let r = rule.trim();
    for (prefix, mode) in [
        ("@css:", "css"),
        ("@CSS:", "css"),
        ("@xpath:", "xpath"),
        ("@XPath:", "xpath"),
        ("@XPATH:", "xpath"),
        ("@json:", "json"),
        ("@Json:", "json"),
        ("@JSON:", "json"),
    ] {
        if let Some(rest) = r.strip_prefix(prefix) {
            return (mode, rest.trim());
        }
    }
    if r.starts_with('/') || r.starts_with("./") {
        return ("xpath", r);
    }
    if r.starts_with("$.") || r.starts_with("$[") {
        return ("json", r);
    }
    ("auto", r)
}

fn js_select_list(content: &str, rule: &str, base: &str, is_url: bool) -> Vec<String> {
    let rule = rule.trim();
    if rule.is_empty() {
        return vec![];
    }
    let (mode, expr) = strip_rule_prefix(rule);
    let mut results = match mode {
        "json" => {
            if let Ok(v) = serde_json::from_str::<JsonValue>(content.trim()) {
                jsonpath::jsonpath_query(&v, expr)
                    .into_iter()
                    .filter_map(|item| jsonpath::value_to_string(&item))
                    .collect()
            } else {
                vec![]
            }
        }
        "xpath" => html::select_xpath(content, expr),
        "css" => {
            let doc = html::parse_document(content);
            html::select_text_list(&doc, expr)
        }
        _ => {
            let trimmed = content.trim();
            if (trimmed.starts_with('{') || trimmed.starts_with('['))
                && serde_json::from_str::<JsonValue>(trimmed).is_ok()
            {
                let v = serde_json::from_str::<JsonValue>(trimmed).unwrap();
                let path = if expr.starts_with('$') {
                    expr.to_string()
                } else {
                    format!("$.{}", expr)
                };
                jsonpath::jsonpath_query(&v, &path)
                    .into_iter()
                    .filter_map(|item| jsonpath::value_to_string(&item))
                    .collect()
            } else {
                let doc = html::parse_document(content);
                html::select_text_list(&doc, expr)
            }
        }
    };

    if is_url {
        results = results
            .into_iter()
            .map(|u| resolve_js_url(base, &u))
            .collect();
    }
    results
}

fn js_select_string(content: &str, rule: &str, base: &str, is_url: bool) -> String {
    js_select_list(content, rule, base, is_url)
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn js_select_elements_html(content: &str, rule: &str) -> Vec<String> {
    let (_, expr) = strip_rule_prefix(rule);
    if expr.is_empty() {
        return vec![];
    }
    let doc = html::parse_document(content);
    html::select_list(&doc, expr)
        .into_iter()
        .map(|el| el.html())
        .collect()
}

fn js_element_extract(el_html: &str, op: &str) -> String {
    let fragment = scraper::Html::parse_fragment(el_html);
    let root = fragment.root_element();
    // Fragment root is an implicit wrapper; pick its first element child when present
    let target = root
        .children()
        .find_map(scraper::ElementRef::wrap)
        .unwrap_or(root);

    match op {
        "text" => html::extract_text(&target, "text").unwrap_or_default(),
        "ownText" => html::extract_text(&target, "ownText").unwrap_or_default(),
        "innerHtml" => target.inner_html(),
        "tagName" => target.value().name().to_string(),
        other => {
            if let Some(attr) = other.strip_prefix("attr:") {
                target.value().attr(attr).unwrap_or_default().to_string()
            } else if let Some(attr) = other.strip_prefix("hasAttr:") {
                if target.value().attr(attr).is_some() {
                    "1".to_string()
                } else {
                    "0".to_string()
                }
            } else {
                String::new()
            }
        }
    }
}

fn decode_http_bytes(bytes: &[u8], charset: Option<&str>, content_type: Option<&str>) -> String {
    let label = charset
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or_else(|| {
            content_type.and_then(|ct| {
                ct.split(';').find_map(|part| {
                    let (k, v) = part.split_once('=')?;
                    if k.trim().eq_ignore_ascii_case("charset") {
                        let v = v.trim().trim_matches('"').trim_matches('\'');
                        (!v.is_empty()).then(|| v.to_string())
                    } else {
                        None
                    }
                })
            })
        });
    if let Some(label) = label {
        if let Some(enc) = Encoding::for_label(label.as_bytes()) {
            let (text, _, _) = enc.decode(bytes);
            return text.into_owned();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn js_http_request_json(
    method: &str,
    raw_url: &str,
    body: &str,
    headers_json: &str,
    base_url: &str,
) -> String {
    let resolved_url = resolve_js_url(base_url, raw_url);
    if resolved_url.is_empty() {
        return json!({ "body": "", "status": 0, "url": "", "headers": {}, "cookies": {} })
            .to_string();
    }

    let req_method = Method::from_bytes(method.trim().to_ascii_uppercase().as_bytes())
        .unwrap_or(Method::GET);
    let mut req = JS_HTTP_CLIENT.request(req_method.clone(), &resolved_url);

    let mut has_ua = false;
    let mut has_cookie = false;
    let mut charset: Option<String> = None;

    if !headers_json.trim().is_empty() {
        if let Ok(JsonValue::Object(map)) = serde_json::from_str::<JsonValue>(headers_json) {
            for (k, v) in map {
                let val = match v {
                    JsonValue::String(s) => s,
                    JsonValue::Null => continue,
                    other => other.to_string(),
                };
                if k.eq_ignore_ascii_case("user-agent") {
                    has_ua = true;
                }
                if k.eq_ignore_ascii_case("cookie") {
                    has_cookie = true;
                }
                if k.eq_ignore_ascii_case("charset") {
                    charset = Some(val);
                    continue;
                }
                req = req.header(&k, val);
            }
        }
    }
    if !has_ua {
        req = req.header("User-Agent", DEFAULT_USER_AGENT);
    }
    if !has_cookie {
        let cookie_key = normalize_cookie_key(&resolved_url);
        if let Some(cookie) = JS_COOKIES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cookie_key)
            .cloned()
        {
            if !cookie.is_empty() {
                req = req.header("Cookie", cookie);
            }
        }
    }
    if !body.is_empty() && req_method != Method::GET && req_method != Method::HEAD {
        req = req.body(body.to_string());
    }

    match req.send() {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let final_url = resp.url().to_string();
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let mut resp_headers = serde_json::Map::new();
            let mut resp_cookies = serde_json::Map::new();
            for (k, v) in resp.headers() {
                if let Ok(val) = v.to_str() {
                    resp_headers.insert(k.to_string(), JsonValue::String(val.to_string()));
                    if k.as_str().eq_ignore_ascii_case("set-cookie") {
                        if let Some((pair, _)) = val.split_once(';') {
                            if let Some((ck, cv)) = pair.split_once('=') {
                                resp_cookies.insert(
                                    ck.trim().to_string(),
                                    JsonValue::String(cv.trim().to_string()),
                                );
                            }
                        }
                    }
                }
            }
            let bytes = resp.bytes().unwrap_or_default();
            let text = decode_http_bytes(&bytes, charset.as_deref(), content_type.as_deref());
            json!({
                "body": text,
                "status": status,
                "url": final_url,
                "headers": resp_headers,
                "cookies": resp_cookies
            })
            .to_string()
        }
        Err(err) => {
            tracing::debug!("js_http_request_json error for {}: {}", resolved_url, err);
            json!({ "body": "", "status": 0, "url": resolved_url, "headers": {}, "cookies": {} })
                .to_string()
        }
    }
}

fn java_aes_base64_decode_to_string(input: &str, key: &str, algorithm: &str, iv: &str) -> String {
    let algorithm = algorithm.to_ascii_uppercase();
    if algorithm != "AES/CBC/PKCS5PADDING" && algorithm != "AES/CBC/PKCS7PADDING" {
        return String::new();
    }

    let Ok(mut encrypted) = base64::engine::general_purpose::STANDARD.decode(input.trim()) else {
        return String::new();
    };

    let Ok(cipher) = Aes128CbcDecryptor::new_from_slices(key.as_bytes(), iv.as_bytes()) else {
        return String::new();
    };

    cipher
        .decrypt_padded_mut::<Pkcs7>(&mut encrypted)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
        .unwrap_or_default()
}

fn compile_prelude() -> anyhow::Result<Vec<u8>> {
    let rt = Runtime::new()?;
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| Ok(Module::declare(ctx, "legado-prelude", LEGADO_JS_PRELUDE)?.write_le()?))
}

fn load_prelude(ctx: &rquickjs::Ctx<'_>) -> anyhow::Result<()> {
    let bytecode = if cfg!(target_endian = "little") {
        PRELUDE_BYTECODE.as_deref()
    } else {
        None
    };
    let Some(bytecode) = bytecode else {
        eval_script(ctx.clone(), LEGADO_JS_PRELUDE)?;
        return Ok(());
    };
    // SAFETY: the bytes were produced by this very QuickJS build in `compile_prelude`,
    // and live in a static, as required because QuickJS may reference them in place.
    let module = unsafe { Module::load(ctx.clone(), bytecode)? };
    let (_, promise) = module.eval()?;
    // The prelude has no top-level await, so the promise is already settled.
    if let Some(Err(err)) = promise.result::<Value>() {
        return Err(anyhow::anyhow!("JS prelude failed: {err}: {:?}", ctx.catch()));
    }
    Ok(())
}

fn eval_script<'js>(ctx: rquickjs::Ctx<'js>, script: &str) -> anyhow::Result<Value<'js>> {
    match ctx.eval(script) {
        Ok(v) => Ok(v),
        Err(e) => {
            if let Some(exception) = ctx.catch().into_exception() {
                return Err(anyhow::anyhow!("JS Exception: {:?}", exception));
            }
            Err(e.into())
        }
    }
}

fn active_js_lib_script() -> anyhow::Result<String> {
    let js_lib = ACTIVE_JS_LIB.with(|cell| cell.borrow().clone());
    let Some(js_lib) = js_lib.filter(|value| !value.trim().is_empty()) else {
        return Ok(String::new());
    };
    let cache_key = md5_hex(&js_lib);
    if let Some(cached) = JS_LIB_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&cache_key)
        .cloned()
    {
        return Ok(cached);
    }

    let compiled = compile_js_lib(&js_lib)?;
    JS_LIB_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(cache_key, compiled.clone());
    Ok(compiled)
}

fn compile_js_lib(js_lib: &str) -> anyhow::Result<String> {
    let trimmed = js_lib.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<JsonValue>(trimmed) {
            if let Some(map) = value.as_object() {
                let mut scripts = Vec::new();
                for entry in map.values() {
                    if let Some(raw) = entry.as_str() {
                        scripts.push(resolve_js_lib_entry(raw)?);
                    }
                }
                return Ok(scripts.join("\n"));
            }
        }
    }
    Ok(trimmed.to_string())
}

fn resolve_js_lib_entry(entry: &str) -> anyhow::Result<String> {
    let value = entry.trim();
    if value.starts_with("http://") || value.starts_with("https://") {
        let response = JS_HTTP_CLIENT.get(value).send()?;
        return Ok(response.text().unwrap_or_default());
    }
    Ok(value.to_string())
}

fn java_time_format(timestamp: i64) -> String {
    let secs = if timestamp > 1_000_000_000_000 {
        timestamp / 1000
    } else {
        timestamp
    };
    match Local.timestamp_opt(secs, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => String::new(),
    }
}

fn java_time_format_utc(timestamp: i64, fmt: &str) -> String {
    let secs = if timestamp > 1_000_000_000_000 {
        timestamp / 1000
    } else {
        timestamp
    };
    let chrono_fmt = if fmt.trim().is_empty() {
        "%Y-%m-%d %H:%M:%S".to_string()
    } else {
        fmt.replace("yyyy", "%Y")
            .replace("MM", "%m")
            .replace("dd", "%d")
            .replace("HH", "%H")
            .replace("mm", "%M")
            .replace("ss", "%S")
    };
    match Utc.timestamp_opt(secs, 0).single() {
        Some(dt) => dt.format(&chrono_fmt).to_string(),
        None => String::new(),
    }
}

fn java_ajax_response_json(spec: &str, base_url: &str) -> String {
    let (url, options) = split_ajax_spec(spec);
    if url.trim().is_empty() {
        return json!({ "body": "", "status": 0, "url": "", "headers": {}, "cookies": {} })
            .to_string();
    }

    let options_json = options
        .and_then(|raw| serde_json::from_str::<JsonValue>(raw).ok())
        .unwrap_or(JsonValue::Null);

    let method = options_json
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET");
    let mut headers_map = options_json
        .get("headers")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    if let Some(charset) = options_json.get("charset").and_then(|v| v.as_str()) {
        headers_map.insert("charset".to_string(), JsonValue::String(charset.to_string()));
    }
    let headers_str = if headers_map.is_empty() {
        String::new()
    } else {
        JsonValue::Object(headers_map).to_string()
    };
    let body = options_json
        .get("body")
        .map(|b| match b {
            JsonValue::String(s) => s.clone(),
            JsonValue::Null => String::new(),
            other => other.to_string(),
        })
        .unwrap_or_default();

    js_http_request_json(method, url.trim(), &body, &headers_str, base_url)
}

fn java_ajax(spec: &str, base_url: &str) -> anyhow::Result<String> {
    let raw = java_ajax_response_json(spec, base_url);
    let parsed: JsonValue = serde_json::from_str(&raw).unwrap_or(JsonValue::Null);
    Ok(parsed
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string())
}

fn split_ajax_spec(spec: &str) -> (&str, Option<&str>) {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut quote = '\0';
    let mut escaped = false;

    for (idx, ch) in spec.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }

        match ch {
            '\\' if in_string => {
                escaped = true;
            }
            '"' | '\'' if in_string && ch == quote => {
                in_string = false;
                quote = '\0';
            }
            '"' | '\'' if !in_string => {
                in_string = true;
                quote = ch;
            }
            '{' | '[' if !in_string => depth += 1,
            '}' | ']' if !in_string => depth -= 1,
            ',' if !in_string && depth == 0 => {
                let left = &spec[..idx];
                let right = &spec[idx + ch.len_utf8()..];
                return (left, Some(right.trim()));
            }
            _ => {}
        }
    }

    (spec, None)
}
