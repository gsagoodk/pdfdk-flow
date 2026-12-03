//! Copied from PDF.dk Desktop (src-tauri/src/ai/ – keep the two alike); in Flow it writes Tjek til
//! tryk's summary for the customer (localcheck.rs). The open model file is Desktop's when Desktop
//! has downloaded it (model.rs).
//!
//! On-device AI: a language model that runs on the computer itself – nothing about the documents
//! is sent anywhere. Two engines behind one door (`generate`):
//!
//! * **Apple** – the model built into macOS 26 and later (Apple Intelligence), through a small
//!   Swift bridge (apple.rs, apple_bridge.swift). Nothing to download.
//! * **llama** – an open model file (model.rs: fetched once from pdf.dk) run by llama.cpp inside the
//!   app (llama.rs). For Windows and older Macs. Only in builds with the cargo feature `llama`.
//!
//! The window asks `ai_status` which engine is there, then `ai_generate` with the instructions and
//! the text; the answer comes back piece by piece through a channel as it is written.

mod apple;
#[cfg(feature = "llama")]
mod llama;
pub mod model;

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Mutex;
use tauri::ipc::Channel;
use tauri::AppHandle;

/// What can go wrong while the model writes. The window shows its own text for the first four.
#[derive(Debug)]
pub enum AiError {
    /// No engine on this computer (or AI switched off for this build).
    Unavailable,
    /// The text sent was longer than the model can take in at once.
    TooLong,
    /// The model's safety rules declined the request.
    Refused,
    /// The model doesn't support the language asked for.
    Language,
    Other(String),
}

impl AiError {
    /// As sent to the window: a fixed code it translates, or a message.
    fn to_wire(&self) -> String {
        match self {
            AiError::Unavailable => "ai:unavailable".into(),
            AiError::TooLong => "ai:too-long".into(),
            AiError::Refused => "ai:refused".into(),
            AiError::Language => "ai:language".into(),
            AiError::Other(m) => m.clone(),
        }
    }
}

/// Options for one answer. Missing values: the engine's own defaults.
#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub struct GenOptions {
    /// 0 = always the most likely words; higher = more varied.
    pub temperature: Option<f64>,
    /// The longest answer, in tokens (about ¾ of a word each).
    pub max_tokens: Option<u32>,
}

/// A piece of the answer for the window: more text, or (rarely) the whole answer so far again.
#[derive(Serialize, Clone)]
#[serde(tag = "t", content = "s")]
pub enum Piece {
    #[serde(rename = "add")]
    Add(String),
    #[serde(rename = "all")]
    All(String),
}

/// Which engine is used, and why the others aren't.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    /// "apple", "llama" or null (none ready).
    backend: Option<&'static str>,
    /// Apple's model: "available", "notEligible", "notEnabled", "notReady", "unavailable",
    /// "oldMac", "notBuilt" or "otherOs".
    apple: &'static str,
    /// This build can run an open model file (the `llama` feature).
    llama_built: bool,
    /// The open model file is on this computer.
    model_installed: bool,
    /// Flow: it is PDF.dk Desktop's copy.
    model_shared: bool,
    model_file: &'static str,
    model_bytes: u64,
    /// The download is ready on pdf.dk (its checksum is known to the app).
    model_published: bool,
    downloading: bool,
    /// How much text (in tokens) the engine in use takes at once – the window cuts long documents
    /// to fit.
    context_tokens: u32,
}

/// Apple's model, unless PDFDK_AI_BACKEND=llama asks for the open model (to try and time it on a
/// Mac that has both).
fn use_apple() -> bool {
    apple::availability() == "available" && std::env::var("PDFDK_AI_BACKEND").as_deref() != Ok("llama")
}

fn llama_ready(app: &AppHandle) -> bool {
    cfg!(feature = "llama") && model::installed(app) && vulkan_ok()
}

/// A Vulkan build (Windows) can run the model only where a graphics driver installed the Vulkan
/// loader: vulkan-1.dll is loaded late (build.rs), and calling into a missing one would crash.
fn vulkan_ok() -> bool {
    #[cfg(all(windows, feature = "vulkan"))]
    {
        let sys = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
        return sys.join("System32").join("vulkan-1.dll").exists();
    }
    #[allow(unreachable_code)]
    true
}

#[tauri::command]
pub fn ai_status(app: AppHandle) -> AiStatus {
    let apple = apple::availability();
    let backend = if use_apple() {
        Some("apple")
    } else if llama_ready(&app) {
        Some("llama")
    } else {
        None
    };
    AiStatus {
        backend,
        apple,
        llama_built: cfg!(feature = "llama"),
        model_installed: model::installed(&app),
        model_shared: model::shared(&app),
        model_file: model::MODEL_FILE,
        model_bytes: model::MODEL_BYTES,
        model_published: !model::MODEL_SHA256.is_empty(),
        downloading: model::downloading(),
        context_tokens: match backend {
            Some("apple") => apple::CONTEXT_TOKENS,
            #[cfg(feature = "llama")]
            Some("llama") => llama::CONTEXT_TOKENS,
            _ => 0,
        },
    }
}

/// Answers being written that the window has asked to stop.
static STOPPED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
fn stopped(id: &str) -> bool {
    STOPPED.lock().unwrap().as_ref().is_some_and(|s| s.contains(id))
}
fn forget(id: &str) {
    if let Some(s) = STOPPED.lock().unwrap().as_mut() {
        s.remove(id);
    }
}

/// Writes an answer with whichever engine is ready. `on_piece` gets the text as it comes and
/// returns false to stop early (what was written so far is then the answer).
pub fn generate(app: &AppHandle, system: &str, prompt: &str, opts: GenOptions, on_piece: &mut dyn FnMut(Piece) -> bool) -> Result<String, AiError> {
    if use_apple() {
        return apple::generate(system, prompt, opts, on_piece);
    }
    #[cfg(feature = "llama")]
    if model::installed(app) && vulkan_ok() {
        return llama::generate(&model::path(app), system, prompt, opts, on_piece);
    }
    let _ = app;
    Err(AiError::Unavailable)
}

/// The window's door: `id` names this answer (for `ai_stop`); the pieces go to `on_piece`, and the
/// whole answer is returned at the end.
#[tauri::command]
pub async fn ai_generate(app: AppHandle, id: String, system: String, prompt: String, options: Option<GenOptions>, on_piece: Channel<Piece>) -> Result<String, String> {
    let opts = options.unwrap_or_default();
    let run = tauri::async_runtime::spawn_blocking(move || {
        let r = generate(&app, &system, &prompt, opts, &mut |p| {
            let _ = on_piece.send(p);
            !stopped(&id)
        });
        forget(&id);
        r
    });
    match run.await {
        Ok(r) => r.map_err(|e| e.to_wire()),
        Err(e) => Err(e.to_string()),
    }
}

/// Gets the engine ready before the first answer, when an AI tool opens: Apple's model loaded into
/// memory, or the open model file read and put on the graphics card (some seconds, once). Says
/// which ("apple", "llama", "none"); returns when done.
#[tauri::command]
pub async fn ai_prewarm(app: AppHandle) -> String {
    tauri::async_runtime::spawn_blocking(move || {
        if use_apple() {
            apple::prewarm();
            return "apple".to_string();
        }
        #[cfg(feature = "llama")]
        if model::installed(&app) && vulkan_ok() {
            return match llama::preload(&model::path(&app)) {
                Ok(()) => "llama".to_string(),
                Err(e) => format!("llama failed: {}", e.to_wire()),
            };
        }
        let _ = app;
        "none".to_string()
    })
    .await
    .unwrap_or_else(|e| e.to_string())
}

/// Lets the open model go (at exit – see lib.rs). Nothing to do for Apple's.
pub fn free() {
    #[cfg(feature = "llama")]
    llama::free();
}

/// Stops the answer `id` (it ends with what was written so far).
#[tauri::command]
pub fn ai_stop(id: String) {
    STOPPED.lock().unwrap().get_or_insert_with(HashSet::new).insert(id);
}

#[cfg(test)]
mod tests {
    /// Proves the bridge to Apple's model works on this Mac: asks a short question and prints the
    /// answer as it is written. Run by hand (needs macOS 26 with Apple Intelligence switched on):
    ///   cargo test --lib ai::tests::apple_answers -- --ignored --nocapture
    #[test]
    #[ignore]
    fn apple_answers() {
        let status = super::apple::availability();
        println!("Apple's model: {status}");
        if status != "available" {
            return;
        }
        let mut pieces = 0;
        let started = std::time::Instant::now();
        let out = super::apple::generate(
            "You are a helpful assistant. Answer briefly, in Danish.",
            "Hvad er en PDF-fil? Svar i én sætning.",
            super::GenOptions { temperature: Some(0.2), max_tokens: Some(120) },
            &mut |p| {
                if let super::Piece::Add(s) = &p {
                    print!("{s}");
                }
                pieces += 1;
                true
            },
        )
        .expect("an answer");
        println!("\n— {pieces} pieces, {} ms", started.elapsed().as_millis());
        assert!(!out.trim().is_empty());

        // Stopping after the first piece ends the answer early.
        let mut n = 0;
        let short = super::apple::generate("Answer in English.", "Count from 1 to 50, separated by commas.", super::GenOptions::default(), &mut |_| {
            n += 1;
            n < 2
        })
        .expect("an answer");
        println!("stopped after {n} pieces: {short:?}");
        assert!(n <= 2);
    }

    /// Times the open model (llama.cpp) on a long prompt: model load, time to the first piece and
    /// speed. PDFDK_LLAMA_MODEL = the .gguf; PDFDK_LLAMA_GPU_LAYERS=0 for the processor only.
    ///   PDFDK_LLAMA_MODEL=~/Tools/qwen/….gguf cargo test --release --features llama --lib ai::tests::llama_speed -- --ignored --nocapture
    #[cfg(feature = "llama")]
    #[test]
    #[ignore]
    fn llama_speed() {
        let path = std::path::PathBuf::from(std::env::var("PDFDK_LLAMA_MODEL").expect("PDFDK_LLAMA_MODEL"));
        let t = std::time::Instant::now();
        super::llama::preload(&path).expect("load");
        println!("load {} ms", t.elapsed().as_millis());
        let para = "Kontrakten mellem parterne gælder fra 1. januar 2027 og kan opsiges med tre måneders varsel til udgangen af et kvartal. Leverandøren skal levere varerne senest fem arbejdsdage efter bestilling, og fakturaen forfalder til betaling 30 dage netto. ";
        let prompt = format!("{}\n\nHvornår kan kontrakten opsiges, og hvornår forfalder fakturaen?", para.repeat(40));
        for run in 0..2 {
            let t = std::time::Instant::now();
            let mut first = None;
            let mut pieces = 0;
            let out = super::llama::generate(&path, "Svar kort på dansk ud fra teksten.", &prompt, super::GenOptions { temperature: Some(0.2), max_tokens: Some(200) }, &mut |_| {
                first.get_or_insert(t.elapsed());
                pieces += 1;
                true
            })
            .expect("answer");
            let total = t.elapsed();
            let gen = total - first.unwrap_or_default();
            println!("run {run}: prompt {} chars · first {} ms · total {} ms · {pieces} pieces ({:.1}/s) · {:?}", prompt.len(), first.unwrap_or_default().as_millis(), total.as_millis(), pieces as f64 / gen.as_secs_f64().max(0.001), out.chars().take(80).collect::<String>());
        }
        // as the app does at exit: without it llama.cpp's Metal clean-up aborts the process
        super::free();
    }

    /// For trying the window's instructions on the real model while developing: the instructions
    /// and the text from the files AI_SYSTEM and AI_PROMPT, the answer printed between markers.
    ///   AI_SYSTEM=sys.txt AI_PROMPT=prompt.txt cargo test --lib ai::tests::apple_files -- --ignored --nocapture
    #[test]
    #[ignore]
    fn apple_files() {
        let (Ok(s), Ok(p)) = (std::env::var("AI_SYSTEM"), std::env::var("AI_PROMPT")) else {
            return;
        };
        let system = std::fs::read_to_string(s).unwrap();
        let prompt = std::fs::read_to_string(p).unwrap();
        let temperature = std::env::var("AI_TEMPERATURE").ok().and_then(|t| t.parse().ok());
        let max_tokens = std::env::var("AI_MAX_TOKENS").ok().and_then(|t| t.parse().ok());
        let r = super::apple::generate(&system, &prompt, super::GenOptions { temperature, max_tokens }, &mut |_| true);
        match r {
            Ok(out) => println!("<<<OUT\n{out}\nOUT>>>"),
            Err(e) => println!("<<<OUT\nERR:{}\nOUT>>>", e.to_wire()),
        }
    }
}
