//! What went wrong, kept so it can be found again – as in PDF.dk Desktop (src/lib/errlog.ts). A job
//! that fails gets a short code ("E-7F3A2C"), shown on the job in Aktivitet and in the notification.
//! The same code is in errors.log in Flow's log folder (kept across restarts, under 2 MB) and in a
//! report the user sends from the job (`report_send`, to pdf.dk's /api/client/report – the same list
//! as Desktop's reports). A customer's "it failed" then leads to the tool, its settings, the app
//! version, system, language and licence state, the kind of file and – for the tools that run on this
//! computer (Desktop's engine) – where in the code it stopped.
//!
//! Never written or sent from here: file names, paths, the file's text or text typed into a tool
//! (`safe_opts`, `scrub`). The file itself goes only in a report the user sends, and only when they
//! tick it; its path is kept in memory, never in the log.

use crate::AppState;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

/// code → the failed file's path (for a report with the file; never written anywhere)
static PATHS: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);

pub struct Ctx<'a> {
    pub tool_id: &'a str,
    pub tool: &'a str,
    pub options: &'a Value,
    pub input: &'a Path,
    pub message: &'a str,
    /// "folder", "widget" or "drop" – how the file came in
    pub via: &'a str,
}

fn new_code() -> String {
    let u = uuid::Uuid::new_v4();
    let b = u.as_bytes();
    format!("E-{:02X}{:02X}{:02X}", b[0], b[1], b[2])
}

/// A tool's settings with only what can't be personal: numbers, yes/no and short fixed choices (a
/// lowercase identifier: "fill", "a4"), nothing under a key that may hold text or secrets, lists only
/// as their length, nested settings one level down. As Desktop's safeopts.ts.
pub fn safe_opts(v: &Value) -> Value {
    fn secret(k: &str) -> bool {
        let k = k.to_ascii_lowercase();
        ["pass", "pwd", "secret", "token", "cert", "p12", "pfx", "key", "sign", "email", "mail", "name", "title", "text", "label", "path", "dir", "url", "author", "subject", "keyword", "note", "comment", "header", "footer", "stamp", "prefix", "suffix", "pattern", "find", "replace", "query"]
            .iter()
            .any(|s| k.contains(s))
    }
    fn word(s: &str) -> bool {
        let mut c = s.chars();
        matches!(c.next(), Some(f) if f.is_ascii_lowercase()) && s.len() <= 24 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }
    fn walk(v: &Value, prefix: &str, depth: u8, out: &mut Map<String, Value>) {
        let Some(o) = v.as_object() else { return };
        for (k, x) in o {
            if k.is_empty() || k.len() > 32 || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || secret(k) {
                continue;
            }
            let key = format!("{prefix}{k}");
            match x {
                Value::Number(_) | Value::Bool(_) => {
                    out.insert(key, x.clone());
                }
                Value::String(s) if word(s) => {
                    out.insert(key, x.clone());
                }
                Value::Array(a) => {
                    out.insert(format!("{key}#"), json!(a.len()));
                }
                Value::Object(_) if depth == 0 => walk(x, &format!("{key}."), 1, out),
                _ => {}
            }
        }
    }
    let mut out = Map::new();
    walk(v, "", 0, &mut out);
    Value::Object(out)
}

/// The error message without anything that could be personal: the file's own name, paths, e-mail
/// and web addresses, quoted text, file names and longer numbers; at most 200 characters.
pub fn scrub(msg: &str, file: &Path) -> String {
    let mut s = msg.to_string();
    for part in [file.file_name(), file.file_stem()].into_iter().flatten() {
        let p = part.to_string_lossy();
        if p.len() > 2 {
            s = s.replace(p.as_ref(), "…");
        }
    }
    // quoted text («…», "…", '…', „…“)
    let mut out = String::new();
    let mut quote: Option<char> = None;
    for c in s.chars() {
        match quote {
            Some(q) if c == q || (q == '„' && c == '“') || (q == '«' && c == '»') => {
                quote = None;
                out.push('…');
            }
            Some(_) => {}
            None if matches!(c, '"' | '«' | '„' | '“') => quote = Some(if c == '“' { '”' } else { c }),
            None => out.push(c),
        }
    }
    if quote.is_some() {
        out.push('…');
    }
    let exts = [".pdf", ".ai", ".eps", ".ps", ".docx", ".doc", ".xlsx", ".pptx", ".jpg", ".jpeg", ".png", ".tif", ".tiff", ".heic", ".txt", ".json"];
    let words: Vec<String> = out
        .split_whitespace()
        .map(|w| {
            let l = w.to_ascii_lowercase();
            let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
            if w.contains('/') || w.contains('\\') || w.contains('@') || l.starts_with("http") || exts.iter().any(|e| l.trim_end_matches(|c: char| !c.is_alphanumeric()).ends_with(e)) || w.contains('_') {
                "…".to_string()
            } else if digits >= 3 && digits * 2 >= w.len() {
                "#".to_string()
            } else {
                w.to_string()
            }
        })
        .collect();
    let mut s = words.join(" ");
    if s.chars().count() > 200 {
        s = s.chars().take(200).collect();
    }
    s
}

fn size_band(b: u64) -> &'static str {
    match b {
        b if b < 1 << 20 => "<1MB",
        b if b < 10 << 20 => "1-10MB",
        b if b < 100 << 20 => "10-100MB",
        _ => ">100MB",
    }
}

fn log_file(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_log_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("errors.log"))
}

/// A job failed: kept in errors.log; its code is returned for the job and the notification.
pub async fn record(app: &AppHandle, c: Ctx<'_>) -> String {
    let code = new_code();
    let state = app.state::<AppState>();
    let (lang, pro, signed_in, plan) = {
        let cfg = state.config.read().await;
        let auth = state.auth.read().await;
        (cfg.general.language.clone(), auth.is_pro, auth.token.is_some(), auth.plan.clone().unwrap_or_default())
    };
    let ext = c.input.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let size = std::fs::metadata(c.input).map(|m| m.len()).unwrap_or(0);
    // the engine's own detail (Desktop's code on this computer): where it stopped, which backend drew
    let detail = crate::genbleed::take_detail(&c.input.to_string_lossy());
    let mut env = json!({
        "app": app.package_info().version.to_string(),
        "flow": true,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "lang": lang,
        "licence": if pro { "pro" } else if signed_in { "free" } else { "signedOut" },
        "plan": plan.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(24).collect::<String>(),
        "via": c.via,
    });
    if let Some(b) = detail.as_ref().and_then(|d| d.get("genBackend")).and_then(|v| v.as_str()) {
        env["genBackend"] = json!(b);
    }
    let inc = json!({
        "id": code,
        "time": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "tool": c.tool.chars().take(60).collect::<String>(),
        "op": c.tool_id,
        "stage": detail.as_ref().and_then(|d| d.get("stage")).cloned(),
        "shown": scrub(c.message, c.input),
        "error": {
            "name": detail.as_ref().and_then(|d| d.get("name")).and_then(|v| v.as_str()).unwrap_or("Error"),
            "message": scrub(c.message, c.input),
            "stack": detail.as_ref().and_then(|d| d.get("stack")).cloned(),
        },
        "opts": safe_opts(c.options),
        "env": env,
        "file": { "kind": ext, "size": size_band(size) },
        "trail": [],
    });
    if let Some(f) = log_file(app) {
        if std::fs::metadata(&f).map(|m| m.len() > 2 << 20).unwrap_or(false) {
            let _ = std::fs::rename(&f, f.with_file_name("errors.1.log"));
        }
        use std::io::Write;
        if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
            let _ = writeln!(fh, "{inc}");
        }
    }
    set_path(&code, c.input);
    crate::add_log(&format!("FEJL {code}: {} – {}", c.tool, scrub(c.message, c.input)));
    code
}

/// The failed file moved (parked in Fejl/): the report's file follows it.
pub fn set_path(code: &str, path: &Path) {
    if let Ok(mut m) = PATHS.lock() {
        m.get_or_insert_with(HashMap::new).insert(code.to_string(), path.to_path_buf());
    }
}

fn path_of(code: &str) -> Option<PathBuf> {
    PATHS.lock().ok()?.as_ref()?.get(code).cloned().filter(|p| p.is_file())
}

/// The newest incidents (newest first), from errors.log.
fn read_all(app: &AppHandle) -> Vec<Value> {
    let Some(f) = log_file(app) else { return vec![] };
    let text = std::fs::read_to_string(f).unwrap_or_default();
    let mut v: Vec<Value> = text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(30).collect();
    for i in v.iter_mut() {
        let id = i["id"].as_str().unwrap_or("").to_string();
        // what the report dialog may offer: the file's name and size (shown to the user, never logged)
        if let Some(p) = path_of(&id) {
            i["fileOffer"] = json!({ "name": p.file_name().map(|n| n.to_string_lossy().into_owned()), "bytes": std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) });
        }
    }
    v
}

#[tauri::command]
pub fn get_incidents(app: AppHandle) -> Vec<Value> {
    read_all(&app)
}

/// Flow's log folder (errors.log) in Finder / Explorer.
#[tauri::command]
pub fn open_log_dir(app: AppHandle) -> Result<(), String> {
    let f = log_file(&app).ok_or("no log folder")?;
    let dir = f.parent().ok_or("no log folder")?.to_path_buf();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(&dir).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(&dir).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(&dir).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

const MAX_FILE: u64 = 100 << 20;

/// A report the user chose to send: the incident, their comment and reply address, and – only when
/// they ticked it – the file. Works signed out (the login token goes along when there is one).
/// Returns pdf.dk's reference.
#[tauri::command]
pub async fn report_send(app: AppHandle, code: String, comment: String, email: String, with_file: bool) -> Result<String, String> {
    let mut inc = read_all(&app).into_iter().find(|i| i["id"] == code).ok_or("unknown code")?;
    let file = if with_file { path_of(&code).filter(|p| std::fs::metadata(p).map(|m| m.len() <= MAX_FILE).unwrap_or(false)) } else { None };
    if let Some(o) = inc.as_object_mut() {
        o.remove("fileOffer");
        o.insert("comment".into(), json!(comment.chars().take(4000).collect::<String>()));
        o.insert("email".into(), json!(email.trim().chars().take(200).collect::<String>()));
        o.insert("fileName".into(), json!(file.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())));
    }
    let mut form = reqwest::multipart::Form::new().text("report", inc.to_string());
    if let Some(p) = &file {
        let bytes = tokio::fs::read(p).await.map_err(|e| e.to_string())?;
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file.pdf".into());
        let mime = if name.to_ascii_lowercase().ends_with(".pdf") { "application/pdf" } else { "application/octet-stream" };
        form = form.part("file", reqwest::multipart::Part::bytes(bytes).file_name(name).mime_str(mime).map_err(|e| e.to_string())?);
    }
    let token = app.state::<AppState>().auth.read().await.token.clone();
    let client = reqwest::Client::builder()
        .default_headers(crate::api::default_headers())
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.post(format!("{}/client/report", crate::api::api_base())).header(reqwest::header::ACCEPT, "application/json").multipart(form);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let res = req.send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    let v: Value = res.json().await.unwrap_or_default();
    Ok(v.get("ref").and_then(|r| r.as_str()).unwrap_or(&code).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opts_keep_only_safe_values() {
        let v = json!({ "mm": 3, "marks": true, "how": "gen", "profile": "office", "fileName": "x", "password": "x", "text": "FORTROLIGT", "who": "Peter", "pages": [1, 2], "inner": { "dpi": 300, "title": "x" } });
        assert_eq!(safe_opts(&v), json!({ "mm": 3, "marks": true, "how": "gen", "profile": "office", "pages#": 2, "inner.dpi": 300 }));
    }

    #[test]
    fn scrub_takes_names_and_paths_out() {
        let f = Path::new("/Users/x/Kunde Hansen tilbud.pdf");
        let s = scrub("Kunne ikke læse Kunde Hansen tilbud.pdf i /Users/x/Kunde: \"hemmelig tekst\" (side 12345)", f);
        assert!(!s.contains("Hansen") && !s.contains("/Users") && !s.contains("hemmelig") && !s.contains("12345"), "{s}");
        assert!(s.starts_with("Kunne ikke læse"), "{s}");
    }
}
