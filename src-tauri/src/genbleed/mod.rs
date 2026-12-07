//! Add Bleed › Generative (AI, local): the bleed is made on this computer, not by pdf.dk.
//!
//! The work is PDF.dk Desktop's own Tilføj bleed – its headless engine, built from Desktop's
//! source (`npx vite build -c vite.engine.config.ts` there) and copied into public/engine by
//! scripts/sync-engine.mjs. Flow runs that page in a hidden window ("engine") and hands it one job
//! at a time through the engine_* commands below; the page asks for the model through the same
//! commands as in Desktop (fillmodel.rs, lama.rs – copied from Desktop).
//!
//! The catalogue's Add Bleed gets the method here (`add_method`): the server doesn't know it, and
//! a job with it never goes to the server.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use tauri::{AppHandle, Manager};
use tokio::sync::{oneshot, Notify};

/// Messages in the app's language (Flow: Danish or English), as Desktop's `l!`/`lf!`.
macro_rules! l {
    ($da:literal, $en:literal) => {
        if $crate::genbleed::english() { $en } else { $da }
    };
}
macro_rules! lf {
    ($da:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::genbleed::english() { format!($en $(, $arg)*) } else { format!($da $(, $arg)*) }
    };
}

pub mod ai;
pub mod fillmodel;
pub mod lama;

/// The catalogue's value for the method.
pub const METHOD: &str = "generative";

static ENGLISH: AtomicBool = AtomicBool::new(false);
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}
/// Flow's language ("da" or "en"), kept up to date by lib.rs.
pub fn set_lang(code: &str) {
    ENGLISH.store(code == "en", Ordering::Relaxed);
}

pub fn client_header() -> String {
    format!("flow/{}", env!("CARGO_PKG_VERSION"))
}

static APP: OnceLock<AppHandle> = OnceLock::new();

/** When the engine page was last heard from (any engine_* call). A job whose engine is silent for
 *  ten minutes fails, so one bad file can't hold up every hot folder; the page is made anew for the next. */
static HEARD: Mutex<Option<std::time::Instant>> = Mutex::new(None);
const STUCK_SECS: u64 = 10 * 60;
/// Test runs may shorten it (PDFDK_ENGINE_STUCK_SECS).
fn stuck() -> std::time::Duration {
    std::time::Duration::from_secs(std::env::var("PDFDK_ENGINE_STUCK_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(STUCK_SECS))
}
fn heard() {
    if let Ok(mut h) = HEARD.lock() {
        *h = Some(std::time::Instant::now());
    }
}
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// Is this tool config Add Bleed with the local method?
pub fn wants_local(tool_id: &str, options: &serde_json::Value) -> bool {
    tool_id == "bleed" && options.get("method").and_then(|v| v.as_str()) == Some(METHOD)
}

/// Adds the local method to the catalogue's Add Bleed (live, cached or built in), once.
pub fn add_method(tools: &mut [crate::config::ToolDefinition]) {
    let Some(t) = tools.iter_mut().find(|t| t.id == "bleed") else { return };
    let Some(o) = t.options.iter_mut().find(|o| o.name == "method") else { return };
    if !o.choices.iter().any(|c| c.value.as_str() == Some(METHOD)) {
        o.choices.push(crate::config::OptionChoice {
        value: serde_json::Value::String(METHOD.to_string()),
        label: crate::config::Bilingual { da: "Generativ (AI, på computeren)".into(), en: "Generative (AI, on this computer)".into() },
        });
    }
    if !t.options.iter().any(|o| o.name == MARKS) {
        t.options.push(crate::config::ToolOption {
            name: MARKS.into(),
            kind: "boolean".into(),
            label: Some(crate::config::Bilingual { da: "Skæremærker".into(), en: "Crop marks".into() }),
            default: serde_json::Value::Bool(true),
            choices: vec![],
            min: None,
            max: None,
            step: None,
            required: false,
            secret: false,
        });
    }
}

// ── the job queue between the watcher and the engine page ──

#[derive(serde::Serialize, Clone, Default)]
pub struct Job {
    id: String,
    /// "bleed" or "preflight" (Tjek til tryk, see localcheck.rs).
    kind: &'static str,
    path: String,
    mm: f64,
    how: &'static str,
    marks: bool,
    lang: String,
    profile: String,
    text: bool,
    pdf: bool,
    json: bool,
    /// Check: fix what can be fixed, then check again (bleed made as `how` says).
    fix: bool,
    /// Check: the AI's message for the customer in this language ("auto": the document's); "": none.
    summary: String,
    /// Impose (step & repeat): the sheet and its settings, as the engine page's Job.impose.
    #[serde(skip_serializing_if = "Option::is_none")]
    impose: Option<serde_json::Value>,
    /// Bleed › Generativ: most minutes left before the page makes it with Fyld instead (test runs
    /// set it with PDFDK_GEN_LIMIT_MIN; else the page's own 10).
    #[serde(rename = "genLimitMin", skip_serializing_if = "Option::is_none")]
    gen_limit_min: Option<f64>,
}

#[derive(Default)]
pub struct Done {
    /// Bleed: the PDF with bleed. Check: the fixed file (empty when nothing was fixed).
    pub bytes: Vec<u8>,
    /// Bleed: notes. Check: the findings as lines (errors and warnings).
    pub notes: Vec<String>,
    /// Check: "ok", "warn" or "error".
    pub verdict: Option<String>,
    pub errors: u32,
    pub warnings: u32,
    /// Check: the profile's name as the engine shows it.
    pub profile: String,
    /// Check: the PDF report, when asked for.
    pub report: Option<Vec<u8>>,
    /// Check: the data report (JSON), when asked for.
    pub json: Option<Vec<u8>>,
    /// Check: what the fixes did, in words ("" when nothing was fixed).
    pub fixed: String,
    /// Check: the AI's message for the customer, when asked for and written.
    pub message: Option<String>,
}

/// What Tjek til tryk is asked to do.
pub struct CheckJob<'a> {
    pub profile: &'a str,
    pub text: bool,
    pub pdf: bool,
    pub json: bool,
    pub fix: bool,
    /// "gen", "fill" or "mirror".
    pub how: &'static str,
    /// With fix: crop marks around every page's trim.
    pub marks: bool,
    /// The AI's message for the customer: a language code, "auto", or "" for none.
    pub summary: &'a str,
}

struct Queue {
    waiting: VecDeque<Job>,
    answers: std::collections::HashMap<String, oneshot::Sender<Result<Done, String>>>,
    progress: std::collections::HashMap<String, (String, Option<f64>)>,
    stopped: HashSet<String>,
    /// Checks' reports ("report", "json"), until their engine_done.
    attached: std::collections::HashMap<String, Vec<(String, Vec<u8>)>>,
}

fn queue() -> &'static Mutex<Queue> {
    static Q: OnceLock<Mutex<Queue>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(Queue { waiting: VecDeque::new(), answers: Default::default(), progress: Default::default(), stopped: Default::default(), attached: Default::default() }))
}
fn wake() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

/// The hidden window with the engine page, made the first time it is needed.
fn ensure_engine(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window("engine").is_some() {
        return Ok(());
    }
    let w = tauri::WebviewWindowBuilder::new(app, "engine", tauri::WebviewUrl::App("engine/engine.html".into()))
        .title("PDF.dk Flow engine")
        .visible(false)
        .skip_taskbar(true)
        // hidden, it must not be slowed down: it is the one doing the work
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        .build()
        .map_err(|e| e.to_string())?;
    full_priority(&w);
    Ok(())
}

/// macOS: WebKit runs a hidden page's process at background priority ("process suppression") –
/// on the slow cores, 4–5 times slower (a 26 MB check: 2.5 s against 11; a whole Tjek til tryk
/// with bleed some 40 s longer). The engine page is hidden by design, so suppression is turned off
/// for it. (WKPreferences' _setPageVisibilityBasedProcessSuppressionEnabled:, asked for first.)
fn full_priority(w: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    let _ = w.with_webview(|wv| unsafe {
        use objc2::runtime::{AnyObject, Sel};
        use objc2::{msg_send, sel};
        let view = wv.inner() as *mut AnyObject;
        if view.is_null() {
            return;
        }
        let config: *mut AnyObject = msg_send![view, configuration];
        if config.is_null() {
            return;
        }
        let prefs: *mut AnyObject = msg_send![config, preferences];
        let set: Sel = sel!(_setPageVisibilityBasedProcessSuppressionEnabled:);
        if !prefs.is_null() && msg_send![prefs, respondsToSelector: set] {
            let _: () = msg_send![prefs, _setPageVisibilityBasedProcessSuppressionEnabled: false];
        }
    });
    #[cfg(not(target_os = "macos"))]
    let _ = w;
}

/// Bleed made on this computer: the result's bytes and notes (e.g. the model wasn't there, so
/// it was filled from the picture). `mm` from the catalogue's bleed_mm.
pub async fn bleed(input: &Path, mm: f64, marks: bool, lang: &str) -> Result<Done, String> {
    run(Job { kind: "bleed", path: input.to_string_lossy().to_string(), mm, how: "gen", marks, lang: lang.to_string(), ..Default::default() }, input).await
}

/// Step & repeat on this computer (Desktop's Udskydning): one sheet per page, each page as many times
/// as fits. `settings`: {paper, gapMm, marginMm, minMarginMm, bleed, marks}.
pub async fn impose(input: &Path, settings: serde_json::Value, lang: &str) -> Result<Done, String> {
    run(Job { kind: "impose", path: input.to_string_lossy().to_string(), lang: lang.to_string(), impose: Some(settings), ..Default::default() }, input).await
}

/// The catalogue's N-up Layout (`impose`) runs here when it is step & repeat ("repeat") one-sided:
/// Desktop's Udskydning turns the pages when that fits more, marks the cuts between the copies, and
/// may take the margin down a little to fit one more copy (it says so). Other orders and duplex go
/// to pdf.dk as before.
pub fn wants_local_impose(tool_id: &str, options: &serde_json::Value) -> bool {
    let s = |k: &str| options.get(k).and_then(|v| v.as_str()).unwrap_or("");
    tool_id == "impose" && s("order") == "repeat" && matches!(s("duplex"), "" | "none")
}

/// Crop marks on Add Bleed made on this computer (the server's methods add their own).
pub const MARKS: &str = "marks";

/// Tjek til tryk on this computer (Desktop's check, in the engine page): the verdict, the findings,
/// the reports asked for.
pub async fn preflight(input: &Path, c: &CheckJob<'_>, lang: &str) -> Result<Done, String> {
    let job = Job { kind: "preflight", path: input.to_string_lossy().to_string(), lang: lang.to_string(), profile: c.profile.to_string(), text: c.text, pdf: c.pdf, json: c.json, fix: c.fix, how: c.how, marks: c.marks, summary: c.summary.to_string(), ..Default::default() };
    run(job, input).await
}

async fn run(mut job: Job, input: &Path) -> Result<Done, String> {
    let app = APP.get().ok_or("engine: not started")?;
    let app2 = app.clone();
    // windows are made on the main thread
    let (tx_made, rx_made) = oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx_made.send(ensure_engine(&app2));
    })
    .map_err(|e| e.to_string())?;
    rx_made.await.map_err(|e| e.to_string())??;

    let id = uuid::Uuid::new_v4().to_string();
    job.gen_limit_min = std::env::var("PDFDK_GEN_LIMIT_MIN").ok().and_then(|v| v.parse().ok());
    allow_path(input);
    let (tx, rx) = oneshot::channel();
    {
        let mut q = queue().lock().map_err(|e| e.to_string())?;
        q.answers.insert(id.clone(), tx);
        job.id = id.clone();
        q.waiting.push_back(job);
    }
    wake().notify_one();
    heard();
    let mut rx = rx;
    loop {
        tokio::select! {
            r = &mut rx => return r.map_err(|_| l!("Motoren stoppede.", "The engine stopped.").to_string())?,
            _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {
                let silent = HEARD.lock().ok().and_then(|h| *h).map(|t| t.elapsed() > stuck()).unwrap_or(false);
                let gone = app.get_webview_window("engine").is_none();
                if silent || gone {
                    if let Ok(mut q) = queue().lock() {
                        q.answers.remove(&id);
                        q.waiting.retain(|j| j.id != id);
                        q.progress.remove(&id);
                    }
                    // a fresh page for the next job
                    if let Some(w) = app.get_webview_window("engine") {
                        let _ = w.destroy();
                    }
                    return Err(if gone { l!("Motoren lukkede.", "The engine closed.") } else { l!("Motoren svarede ikke i 10 minutter og blev genstartet.", "The engine didn't answer for 10 minutes and was restarted.") }.to_string());
                }
            }
        }
    }
}

// ── the engine page's side ──

#[derive(serde::Serialize)]
pub struct Next {
    job: Option<Job>,
    cancel: Vec<String>,
}

/// The next job, waiting up to 30 s for one (the page asks again).
#[tauri::command]
pub async fn engine_next() -> Next {
    heard();
    for _ in 0..2 {
        if let Ok(mut q) = queue().lock() {
            if let Some(job) = q.waiting.pop_front() {
                let cancel = q.stopped.iter().cloned().collect();
                return Next { job: Some(job), cancel };
            }
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(30), wake().notified()).await;
    }
    Next { job: None, cancel: vec![] }
}

/// The input file. Only a file a job names – the page can't read anything else.
#[tauri::command]
pub fn engine_read(path: String) -> Result<tauri::ipc::Response, String> {
    let asked = JOB_PATHS.lock().map(|s| s.contains(&path)).unwrap_or(false);
    if !asked {
        return Err("engine: not a job's file".into());
    }
    std::fs::read(&path).map(tauri::ipc::Response::new).map_err(|e| e.to_string())
}

/// Files jobs were given (engine_read lets only these through).
static JOB_PATHS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Progress; the answer says whether the job was stopped.
#[tauri::command]
pub fn engine_progress(id: String, text: String, frac: Option<f64>) -> bool {
    heard();
    // test runs: each step with the time it started, to see where a job's minutes go
    if std::env::var("PDFDK_PREFLIGHT_TEST").is_ok() || std::env::var("PDFDK_GENBLEED_TEST").is_ok() {
        static T0: OnceLock<std::time::Instant> = OnceLock::new();
        println!("ENGINE {:>7.1} s  {text}", T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64());
    }
    // the windows show it (a dropped file's widget: what is being done now)
    if let Some(app) = APP.get() {
        use tauri::Emitter;
        let _ = app.emit("engine-progress", EngineProgress { text: text.clone(), frac });
    }
    let Ok(mut q) = queue().lock() else { return false };
    q.progress.insert(id.clone(), (text, frac));
    q.stopped.contains(&id)
}

/// What the engine is doing now (the activity list asks when it opens; the events say the rest).
#[tauri::command]
pub fn engine_step() -> Option<String> {
    let q = queue().lock().ok()?;
    q.progress.values().next().map(|(t, _)| t.clone())
}

#[derive(Clone, serde::Serialize)]
struct EngineProgress {
    text: String,
    frac: Option<f64>,
}

/// The result: the raw body is the PDF; the job and its notes come as headers.
#[tauri::command]
pub fn engine_done(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("expected raw body".into());
    };
    let h = request.headers();
    let id = h.get("x-job").and_then(|v| v.to_str().ok()).ok_or("no job")?.to_string();
    let notes: Vec<String> = h
        .get("x-notes")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| urlencoding_decode(s))
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let verdict = h.get("x-verdict").and_then(|v| v.to_str().ok()).map(String::from);
    let (errors, warnings) = h
        .get("x-counts")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split_once(','))
        .map(|(e, w)| (e.parse().unwrap_or(0), w.parse().unwrap_or(0)))
        .unwrap_or((0, 0));
    let profile = h.get("x-profile").and_then(|v| v.to_str().ok()).and_then(urlencoding_decode).unwrap_or_default();
    let fixed = h.get("x-fixed").and_then(|v| v.to_str().ok()).and_then(urlencoding_decode).unwrap_or_default();
    let att = queue().lock().ok().and_then(|mut q| q.attached.remove(&id)).unwrap_or_default();
    let take = |k: &str| att.iter().find(|(kind, _)| kind == k).map(|(_, b)| b.clone());
    let (report, json) = (take("report"), take("json"));
    let message = take("message").and_then(|b| String::from_utf8(b).ok());
    finish(&id, Ok(Done { bytes: data.clone(), notes, verdict, errors, warnings, profile, report, json, fixed, message }));
    Ok(())
}

/// A check's report before its engine_done: the raw body, the job and its kind ("report" – the PDF –
/// or "json") as headers.
#[tauri::command]
pub fn engine_attach(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    heard();
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("expected raw body".into());
    };
    let h = request.headers();
    let id = h.get("x-job").and_then(|v| v.to_str().ok()).ok_or("no job")?.to_string();
    let kind = h.get("x-kind").and_then(|v| v.to_str().ok()).unwrap_or("report").to_string();
    if let Ok(mut q) = queue().lock() {
        q.attached.entry(id).or_default().push((kind, data.clone()));
    }
    Ok(())
}

/// A job the engine page couldn't do: its message, and – since Desktop's errlog – `detail` (JSON:
/// the file's path, the error's kind and stack in Desktop's code, the step and the generative
/// backend), kept for errlog.rs by the file's path until the failure is recorded.
#[tauri::command]
pub fn engine_failed(id: String, message: String, detail: Option<String>) {
    if let Some(d) = detail.and_then(|d| serde_json::from_str::<serde_json::Value>(&d).ok()) {
        if let Some(path) = d.get("path").and_then(|p| p.as_str()).map(str::to_string) {
            if let Ok(mut m) = details().lock() {
                m.insert(path, d);
            }
        }
    }
    let msg = if message == "cancelled" { l!("Stoppet.", "Stopped.").to_string() } else { message };
    finish(&id, Err(msg));
}

fn details() -> &'static Mutex<std::collections::HashMap<String, serde_json::Value>> {
    static D: OnceLock<Mutex<std::collections::HashMap<String, serde_json::Value>>> = OnceLock::new();
    D.get_or_init(Default::default)
}

/// The engine's detail for a failed file (errlog.rs), once.
pub fn take_detail(path: &str) -> Option<serde_json::Value> {
    details().lock().ok()?.remove(path)
}

fn finish(id: &str, r: Result<Done, String>) {
    heard();
    if let Ok(mut q) = queue().lock() {
        q.progress.remove(id);
        q.stopped.remove(id);
        q.attached.remove(id);
        if let Some(tx) = q.answers.remove(id) {
            let _ = tx.send(r);
        }
    }
}

/// %XX decoding for the notes header (encodeURIComponent on the page).
fn urlencoding_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Notes for results, by output path, until the job list takes them (processor::Job::set_completed).
static NOTES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
pub fn put_note(output: &Path, note: String) {
    if let Ok(mut v) = NOTES.lock() {
        v.push((output.to_string_lossy().to_string(), note));
    }
}
/// Tjek til tryk's verdicts, by output path, until the job list takes them.
static VERDICTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
pub fn put_verdict(output: &Path, verdict: String) {
    if let Ok(mut v) = VERDICTS.lock() {
        v.push((output.to_string_lossy().to_string(), verdict));
    }
}
pub fn take_verdict(output: &str) -> Option<String> {
    let mut v = VERDICTS.lock().ok()?;
    let i = v.iter().position(|(p, _)| p == output)?;
    Some(v.remove(i).1)
}

/// A result's note without taking it (the notification shows it too).
pub fn peek_note(output: &str) -> Option<String> {
    NOTES.lock().ok()?.iter().find(|(p, _)| p == output).map(|(_, n)| n.clone())
}
pub fn take_note(output: &str) -> Option<String> {
    let mut v = NOTES.lock().ok()?;
    let i = v.iter().position(|(p, _)| p == output)?;
    Some(v.remove(i).1)
}

/// A job's input, let through engine_read (the last 200 kept).
fn allow_path(p: &Path) {
    if let Ok(mut v) = JOB_PATHS.lock() {
        v.push(p.to_string_lossy().to_string());
        let n = v.len();
        if n > 200 {
            v.drain(..n - 200);
        }
    }
}

/// Test runs: PDFDK_GENBLEED_TEST=<a PDF> (with PDFDK_FLOW_CONFIG_DIR, so no watched folder of the
/// user's starts) makes generative bleed of it next to it as "<name>-genbleed.pdf", prints how it
/// went and quits. PDFDK_GENBLEED_MM sets the bleed (default 3).
pub fn start_test_hook(app: &AppHandle) {
    let Ok(input) = std::env::var("PDFDK_GENBLEED_TEST") else { return };
    let mm: f64 = std::env::var("PDFDK_GENBLEED_MM").ok().and_then(|v| v.parse().ok()).unwrap_or(3.0);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let input = std::path::PathBuf::from(input);
        let t0 = std::time::Instant::now();
        let code = match bleed(&input, mm, false, "en").await {
            Ok(done) => {
                let out = input.with_file_name(format!("{}-genbleed.pdf", input.file_stem().and_then(|s| s.to_str()).unwrap_or("out")));
                match std::fs::write(&out, &done.bytes) {
                    Ok(()) => {
                        println!("GENBLEED_TEST ok: {} in {:.1} s{}", out.display(), t0.elapsed().as_secs_f64(), done.notes.iter().map(|n| format!(" · {n}")).collect::<String>());
                        0
                    }
                    Err(e) => {
                        println!("GENBLEED_TEST failed: {e}");
                        1
                    }
                }
            }
            Err(e) => {
                println!("GENBLEED_TEST failed: {e}");
                1
            }
        };
        handle.exit(code);
    });
}
