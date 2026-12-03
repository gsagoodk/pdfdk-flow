//! Copied from PDF.dk Desktop (ai/model.rs); in Flow, Desktop's downloaded copy is used when there.
//!
//! The open model file for computers without Apple's model (Windows, Macs before macOS 26):
//! downloaded once from pdf.dk – only when the user says yes – into the app's data folder, and
//! checked against its SHA-256 before it is used. A download that breaks off continues where it
//! stopped next time. Afterwards everything runs offline.
//!
//! The model: Qwen3-4B-Instruct-2507, quantised to 4 bits (Q4_K_M, GGUF). Apache-2.0 licence (may be
//! shipped and used commercially), writes Danish and 100+ other languages well for its size, and
//! 4B parameters run on an ordinary laptop's processor at reading speed.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

pub const MODEL_FILE: &str = "Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
/// Where it is fetched from. pdf.dk serves a copy so the app never talks to anyone else.
pub const MODEL_URL: &str = "https://pdf.dk/ai/Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
/// The file's SHA-256 (hex): unsloth/Qwen3-4B-Instruct-2507-GGUF's Q4_K_M as published on Hugging
/// Face (the same as its LFS id there). The copy on pdf.dk must be that very file – the download is
/// refused otherwise. (Set 2026-11-22; until the file is uploaded the download fails with a 404.)
pub const MODEL_SHA256: &str = "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597";
/// Its size (shown in the question before the download; the real size comes from the server).
pub const MODEL_BYTES: u64 = 2_497_281_120;

static DOWNLOADING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

/// Flow's own folder: where it downloads to.
fn dir(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("pdfdk-flow")).join("ai")
}
/// PDF.dk Desktop's copy (app data folder dk.pdf.client), when it is the whole file. Read only.
fn desktop_file() -> Option<PathBuf> {
    let p = dirs::data_dir()?.join("dk.pdf.client").join("ai").join(MODEL_FILE);
    std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == MODEL_BYTES).then_some(p)
}
/// Flow's own copy, else Desktop's.
pub fn path(app: &AppHandle) -> PathBuf {
    let own = dir(app).join(MODEL_FILE);
    if own.is_file() {
        return own;
    }
    desktop_file().unwrap_or(own)
}
/// Whether the model in use is PDF.dk Desktop's copy (nothing of Flow's to delete).
pub fn shared(app: &AppHandle) -> bool {
    !dir(app).join(MODEL_FILE).is_file() && desktop_file().is_some()
}
fn part(app: &AppHandle) -> PathBuf {
    dir(app).join(format!("{MODEL_FILE}.part"))
}
pub fn installed(app: &AppHandle) -> bool {
    path(app).is_file()
}
pub fn downloading() -> bool {
    DOWNLOADING.load(Ordering::Relaxed)
}

/// Progress for the window: bytes so far and in all.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    done: u64,
    total: u64,
    /// "download", then "check" while the checksum is computed.
    phase: &'static str,
}

/// Fetches the model (continuing a broken-off download), checks it and puts it in place.
#[tauri::command]
pub async fn ai_model_download(app: AppHandle, on_progress: Channel<Progress>) -> Result<(), String> {
    if MODEL_SHA256.is_empty() {
        return Err(l!("Sprogmodellen kan ikke hentes endnu.", "The language model can't be downloaded yet.").into());
    }
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err(l!("Sprogmodellen hentes allerede.", "The language model is already downloading.").into());
    }
    CANCEL.store(false, Ordering::SeqCst);
    let r = fetch(&app, &on_progress).await;
    DOWNLOADING.store(false, Ordering::SeqCst);
    r
}

/// Stops a download (what was fetched is kept, to continue later).
#[tauri::command]
pub fn ai_model_cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

/// Removes the model file (and any half download) to free the space.
#[tauri::command]
pub fn ai_model_delete(app: AppHandle) -> Result<(), String> {
    if downloading() {
        return Err(l!("Vent til hentningen er stoppet.", "Wait until the download has stopped.").into());
    }
    // only Flow's own copy: Desktop's file is Desktop's
    for p in [dir(&app).join(MODEL_FILE), part(&app)] {
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

async fn fetch(app: &AppHandle, on_progress: &Channel<Progress>) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| lf!("Kunne ikke hente sprogmodellen: {e}", "Couldn't download the language model: {e}");
    std::fs::create_dir_all(dir(app)).map_err(|e| failed(&e))?;
    let part = part(app);
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);

    let client = reqwest::Client::builder().build().map_err(|e| failed(&e))?;
    let mut req = client.get(MODEL_URL);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut resp = req.send().await.map_err(|e| failed(&e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(failed(&status));
    }
    // 206: the server continues where we stopped; 200: it sends the whole file, so start over.
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT && have > 0;
    let mut done = if resumed { have } else { 0 };
    let total = resp.content_length().map(|n| n + done).unwrap_or(MODEL_BYTES);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&part)
        .map_err(|e| failed(&e))?;
    let mut last = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| failed(&e))? {
        if CANCEL.load(Ordering::SeqCst) {
            return Err("ai:cancelled".into());
        }
        file.write_all(&chunk).map_err(|e| failed(&e))?;
        done += chunk.len() as u64;
        // Not every chunk: about every 4 MB is plenty for a progress bar.
        if done - last >= 4 << 20 {
            last = done;
            let _ = on_progress.send(Progress { done, total, phase: "download" });
        }
    }
    file.flush().map_err(|e| failed(&e))?;
    drop(file);

    // The whole file is checked, also the part fetched before a break.
    let _ = on_progress.send(Progress { done, total, phase: "check" });
    let p2 = part.clone();
    let sum = tauri::async_runtime::spawn_blocking(move || sha256(&p2)).await.map_err(|e| failed(&e))?.map_err(|e| failed(&e))?;
    if !sum.eq_ignore_ascii_case(MODEL_SHA256) {
        let _ = std::fs::remove_file(&part);
        return Err(l!(
            "Den hentede sprogmodel var ikke den rigtige (kontrolsummen passer ikke) og er slettet. Prøv igen.",
            "The downloaded language model wasn't the right one (the checksum doesn't match) and was deleted. Try again."
        )
        .into());
    }
    std::fs::rename(&part, dir(app).join(MODEL_FILE)).map_err(|e| failed(&e))?;
    let _ = on_progress.send(Progress { done, total, phase: "done" });
    Ok(())
}

fn sha256(p: &std::path::Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(ctx.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn checksum_of_a_known_text() {
        let p = std::env::temp_dir().join("pdfdk-ai-sha-test.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(super::sha256(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(&p);
    }
}
