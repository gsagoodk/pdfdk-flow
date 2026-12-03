//! The open model (model.rs) run by llama.cpp inside the app – for Windows and Macs without
//! Apple's model. Only built with the cargo feature `llama` (llama.cpp needs cmake to compile).
//! Written against llama-cpp-2 0.1.161.
//!
//! The model file (about 2.5 GB) is loaded the first time it is needed and kept while the app
//! runs; each answer gets a fresh context, so nothing from one document leaks into the next.

use super::{AiError, GenOptions, Piece};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// How much the model reads at once, in tokens (instructions, text and answer together). Qwen3
/// takes far more, but 8k keeps memory around 1 GB on top of the model and answers quick.
pub const CONTEXT_TOKENS: u32 = 8192;

fn backend() -> Result<&'static LlamaBackend, AiError> {
    static B: OnceLock<LlamaBackend> = OnceLock::new();
    if let Some(b) = B.get() {
        return Ok(b);
    }
    let mut b = LlamaBackend::init().map_err(|e| AiError::Other(e.to_string()))?;
    b.void_logs();
    Ok(B.get_or_init(|| b))
}

/// The loaded model (and which file it came from). One answer at a time uses it.
static MODEL: Mutex<Option<(PathBuf, LlamaModel)>> = Mutex::new(None);

/// llama.cpp's default puts every layer on the graphics card (Metal on a Mac; on Windows only with a
/// GPU backend built in). PDFDK_LLAMA_GPU_LAYERS sets the count instead (0 = processor only), to time.
fn model_params() -> LlamaModelParams {
    let p = LlamaModelParams::default();
    match std::env::var("PDFDK_LLAMA_GPU_LAYERS").ok().and_then(|v| v.parse::<u32>().ok()) {
        Some(n) => p.with_n_gpu_layers(n),
        None => p,
    }
}

/// Lets the model go (at exit: llama.cpp's Metal clean-up aborts while its buffers are alive).
pub fn free() {
    if let Ok(mut m) = MODEL.lock() {
        *m = None;
    }
}

fn load_into(slot: &mut Option<(PathBuf, LlamaModel)>, backend: &LlamaBackend, path: &Path) -> Result<(), AiError> {
    if slot.as_ref().map(|(p, _)| p.as_path()) == Some(path) {
        return Ok(());
    }
    *slot = None;
    let m = LlamaModel::load_from_file(backend, path, &model_params()).map_err(|e| AiError::Other(e.to_string()))?;
    *slot = Some((path.to_path_buf(), m));
    Ok(())
}

/// The model read and placed now (ai_prewarm), so the first answer doesn't wait for it.
pub fn preload(path: &Path) -> Result<(), AiError> {
    let backend = backend()?;
    let mut slot = MODEL.lock().unwrap_or_else(|p| p.into_inner());
    load_into(&mut slot, backend, path)
}

pub fn generate(path: &Path, system: &str, prompt: &str, opts: GenOptions, on_piece: &mut dyn FnMut(Piece) -> bool) -> Result<String, AiError> {
    let other = |e: &dyn std::fmt::Display| AiError::Other(e.to_string());
    let backend = backend()?;
    let mut slot = MODEL.lock().unwrap_or_else(|p| p.into_inner());
    load_into(&mut slot, backend, path)?;
    let model = &slot.as_ref().unwrap().1;

    // The model's own chat format (Qwen's ChatML), from the file.
    let tmpl = model.chat_template(None).map_err(|e| other(&e))?;
    let chat = [
        LlamaChatMessage::new("system".into(), system.into()).map_err(|e| other(&e))?,
        LlamaChatMessage::new("user".into(), prompt.into()).map_err(|e| other(&e))?,
    ];
    let text = model.apply_chat_template(&tmpl, &chat, true).map_err(|e| other(&e))?;

    let threads = std::thread::available_parallelism().map(|n| n.get().min(8) as i32).unwrap_or(4);
    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(CONTEXT_TOKENS))
        .with_n_batch(512)
        .with_n_threads(threads)
        .with_n_threads_batch(threads);
    let mut ctx = model.new_context(backend, params).map_err(|e| other(&e))?;
    let vocab = model.vocab();

    // The chat text already has the special tokens written out: parse them, add none.
    let tokens = vocab.tokenize(text.as_bytes(), false, true);
    let max_new = opts.max_tokens.unwrap_or(1024) as usize;
    if tokens.len() + max_new.min(256) > CONTEXT_TOKENS as usize {
        return Err(AiError::TooLong);
    }

    // Read the prompt in batches of 512.
    let mut batch = LlamaBatch::new(512, 1);
    let last = tokens.len() - 1;
    for (start, part) in tokens.chunks(512).enumerate().map(|(i, c)| (i * 512, c)) {
        batch.clear();
        for (k, t) in part.iter().enumerate() {
            let pos = start + k;
            batch.add(*t, pos as i32, &[0], pos == last).map_err(|e| other(&e))?;
        }
        ctx.decode(&mut batch).map_err(|e| other(&e))?;
    }

    // Qwen's recommended settings for its instruct model; temperature 0 = always the likeliest word.
    let temp = opts.temperature.unwrap_or(0.7) as f32;
    let mut sampler = if temp <= 0.0 {
        LlamaSampler::greedy()
    } else {
        LlamaSampler::chain_simple([
            LlamaSampler::top_k(20),
            LlamaSampler::top_p(0.8, 1),
            LlamaSampler::temp(temp),
            LlamaSampler::dist(rand_seed()),
        ])
    };

    let mut out = String::new();
    // Bytes of a character split over two tokens wait here until it is whole.
    let mut pending: Vec<u8> = Vec::new();
    let mut pos = tokens.len();
    for _ in 0..max_new {
        if pos >= CONTEXT_TOKENS as usize {
            break;
        }
        let tok = sampler.sample(&ctx, batch.n_tokens() - 1);
        if vocab.is_eog(tok) {
            break;
        }
        pending.extend(vocab.token_to_piece(tok, false, None));
        let piece = match std::str::from_utf8(&pending) {
            Ok(s) => s.to_string(),
            Err(e) if e.error_len().is_none() => String::new(), // unfinished character: wait
            Err(_) => String::from_utf8_lossy(&pending).into_owned(),
        };
        if !piece.is_empty() {
            pending.clear();
            out.push_str(&piece);
            if !on_piece(Piece::Add(piece)) {
                break;
            }
        }
        batch.clear();
        batch.add(tok, pos as i32, &[0], true).map_err(|e| other(&e))?;
        pos += 1;
        ctx.decode(&mut batch).map_err(|e| other(&e))?;
    }
    Ok(out)
}

fn rand_seed() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(1234)
}
