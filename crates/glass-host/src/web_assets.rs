//! The viewer's own files, served so a browser loads them once. Its page names its scripts
//! under `v/<version>/`, where the version changes whenever a file does: those answers may
//! be kept for good, so opening Glass again fetches the page and nothing else. The page
//! also lists every module its scripts import, so a first visit fetches them side by side
//! instead of finding them one import at a time, a round trip each.
//!
//! Without the prefix every file is still there, never cached, as before.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use tower::ServiceExt;
use tower_http::services::ServeDir;

/// Kept a year, and never asked about again: a changed file has another address.
const FOREVER: &str = "public, max-age=31536000, immutable";
/// The scripts the page starts from (`main.js` starts `worker.js`).
const ROOTS: [&str; 3] = ["boot.js", "main.js", "worker.js"];
const MODULE_TAG: &str = "<script type=\"module\" src=\"";

/// Changes when any of the viewer's files does (the newest one's time).
pub fn version(dir: &Path) -> String {
    let newest = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .unwrap_or_default();
    format!("{}", newest.as_millis())
}

/// `config`: what `/config.json` answers, which the page carries too (`CONFIG_META`).
pub fn routes<C, F>(web_dir: PathBuf, config: C) -> axum::Router
where
    C: Fn() -> F + Clone + Send + Sync + 'static,
    F: Future<Output = serde_json::Value> + Send,
{
    let (index_dir, file_dir) = (web_dir.clone(), web_dir);
    let page = move || {
        let (dir, config) = (index_dir.clone(), config.clone());
        async move { index(&dir, &config().await).await }
    };
    axum::Router::new()
        .route("/", get(page.clone()))
        .route("/index.html", get(page))
        .route(
            "/v/{version}/{*path}",
            get(move |axum::extract::Path((asked, path)): axum::extract::Path<(String, String)>, request: Request| {
                let dir = file_dir.clone();
                async move { versioned(&dir, &asked, &path, request).await }
            }),
        )
}

/// The page, with its scripts under this version's prefix and their imports listed.
async fn index(dir: &Path, config: &serde_json::Value) -> Response {
    let with_config = |page: &str| Html(page.replacen(CONFIG_AT, &format!("{}{CONFIG_AT}", config_meta(config)), 1)).into_response();
    static PAGE: Mutex<Option<(String, String)>> = Mutex::new(None);
    let version = version(dir);
    if let Some((v, page)) = PAGE.lock().unwrap().as_ref()
        && *v == version
    {
        return with_config(page);
    }
    let dir = dir.to_owned();
    let built = tokio::task::spawn_blocking(move || {
        let html = std::fs::read_to_string(dir.join("index.html")).ok()?;
        Some((version.clone(), rewrite(&html, &version, &modules(&dir, &ROOTS))))
    })
    .await
    .ok()
    .flatten();
    match built {
        Some((version, page)) => {
            let response = with_config(&page);
            *PAGE.lock().unwrap() = Some((version, page));
            response
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Where the page's copy of the config goes: ahead of everything that could want it.
const CONFIG_AT: &str = "<title>";

/// The config as the page carries it (boot.js reads it), so connecting doesn't wait for a
/// request of its own.
fn config_meta(config: &serde_json::Value) -> String {
    let text = config.to_string().replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    format!("<meta name=\"glass-config\" content=\"{text}\">\n  ")
}

/// One of the viewer's files by its versioned address.
async fn versioned(dir: &Path, asked: &str, path: &str, mut request: Request) -> Response {
    // (ServeDir refuses these too; this is only what the prefix is taken off.)
    let plain = Path::new(path).components().all(|c| matches!(c, Component::Normal(_)));
    let Ok(uri) = format!("/{path}").parse::<Uri>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !plain {
        return StatusCode::NOT_FOUND.into_response();
    }
    *request.uri_mut() = uri;
    let Ok(mut response) = ServeDir::new(dir).oneshot(request).await;
    // An older page still running asks by its own version: it gets today's file, to use
    // but not to keep under that name.
    if response.status().is_success() && asked == version(dir) {
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(FOREVER));
    }
    response.into_response()
}

/// `html` with its module scripts under `v/<version>/`, and `modules` listed for fetching
/// right away.
fn rewrite(html: &str, version: &str, modules: &[String]) -> String {
    let prefix = format!("v/{version}/");
    let preload: String =
        modules.iter().map(|m| format!("<link rel=\"modulepreload\" href=\"{prefix}{m}\">\n  ")).collect();
    let mut out = String::with_capacity(html.len() + preload.len() + 256);
    let mut rest = html;
    let mut first = true;
    while let Some(at) = rest.find(MODULE_TAG) {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        if std::mem::take(&mut first) {
            out.push_str(&preload);
        }
        let src = &tag[MODULE_TAG.len()..];
        out.push_str(MODULE_TAG);
        // Only the viewer's own files: nothing with a scheme, a host or a path from the root.
        if !src.starts_with('/') && !src.split('"').next().unwrap_or_default().contains(':') {
            out.push_str(&prefix);
        }
        rest = src;
    }
    out.push_str(rest);
    out
}

/// Every module `roots` import, directly or through another, as paths under `dir`.
fn modules(dir: &Path, roots: &[&str]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut queue: Vec<String> = roots.iter().map(|r| r.to_string()).collect();
    while let Some(path) = queue.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(dir.join(&path)) else {
            seen.remove(&path);
            continue;
        };
        let folder = path.rsplit_once('/').map(|(f, _)| f).unwrap_or_default();
        queue.extend(imports(&source).filter_map(|i| resolve(folder, i)));
    }
    seen.into_iter().collect()
}

/// What a module imports as it loads (`import … from '…'`, `export … from '…'`,
/// `import '…'`), relative ones only. One it misses only loads a moment later.
fn imports(source: &str) -> impl Iterator<Item = &str> {
    source.lines().filter_map(|line| {
        let line = line.trim().trim_end_matches(';').trim_end();
        let statement = line.starts_with("import ") || line.starts_with("export ") || line.starts_with("} from ");
        let quote = line.chars().last().filter(|c| *c == '\'' || *c == '"')?;
        let name = line[..line.len() - 1].rsplit_once(quote)?;
        let from = name.0.trim_end();
        (statement && (from.ends_with(" from") || from == "import") && name.1.starts_with('.')).then_some(name.1)
    })
}

/// `import` as written in a module in `folder`, as a path from the top (None: outside it).
fn resolve(folder: &str, import: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in import.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_a_module_imports() {
        let source = "import { a } from './a.js';\nimport {\n  b,\n} from \"../b.js\"\nimport './c.js'\nexport * from './d.js';\n\
                      import x from 'bare';\nconst s = 'not an import from \\'./e.js\\'';\n  await import('./lazy.js');\n";
        assert_eq!(imports(source).collect::<Vec<_>>(), ["./a.js", "../b.js", "./c.js", "./d.js"]);
    }

    #[test]
    fn resolves_against_the_importing_module() {
        assert_eq!(resolve("", "./a.js").as_deref(), Some("a.js"));
        assert_eq!(resolve("vendor/x", "../y/z.js").as_deref(), Some("vendor/y/z.js"));
        assert_eq!(resolve("", "../outside.js"), None);
    }

    #[test]
    fn follows_imports_through_the_files() {
        let dir = std::env::temp_dir().join(format!("glass-web-assets-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("main.js"), "import './lib/a.js'\nimport { gone } from './gone.js'\n").unwrap();
        std::fs::write(dir.join("lib/a.js"), "import { b } from '../b.js'\n").unwrap();
        std::fs::write(dir.join("b.js"), "import './main.js'\n").unwrap();
        assert_eq!(modules(&dir, &["main.js"]), ["b.js", "lib/a.js", "main.js"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_page_names_its_scripts_by_version() {
        let html = "<head>\n  <script type=\"module\" src=\"vendor/ui.js\"></script>\n</head><body>\n\
                    <script type=\"module\" src=\"main.js\"></script>\n<script type=\"module\" src=\"https://x/y.js\"></script>\n\
                    <script src=\"plain.js\"></script></body>";
        let page = rewrite(html, "42", &["a.js".into(), "main.js".into()]);
        assert!(page.contains("<link rel=\"modulepreload\" href=\"v/42/a.js\">\n  <link rel=\"modulepreload\" href=\"v/42/main.js\">\n  <script type=\"module\" src=\"v/42/vendor/ui.js\">"));
        assert!(page.contains("<script type=\"module\" src=\"v/42/main.js\">"));
        assert!(page.contains("<script type=\"module\" src=\"https://x/y.js\">"));
        assert!(page.contains("<script src=\"plain.js\">"));
        assert_eq!(page.matches("modulepreload").count(), 2);
    }
}
