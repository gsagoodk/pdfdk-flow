//! Apple's on-device model (macOS 26+), through apple_bridge.swift. build.rs sets `pdfdk_apple_ai`
//! when the bridge was compiled in; without it (Windows, or a Mac build without Swift 6.2/Xcode 26)
//! the model is simply reported as not there.

use super::{AiError, GenOptions, Piece};

/// Apple's model takes about 4,096 tokens at once – instructions, text and answer together.
pub const CONTEXT_TOKENS: u32 = 4096;

#[cfg(all(target_os = "macos", pdfdk_apple_ai))]
mod ffi {
    use std::ffi::{c_char, c_void};
    pub type Callback = extern "C" fn(*mut c_void, i32, *const c_char) -> i32;
    extern "C" {
        pub fn pdfdk_ai_availability() -> i32;
        pub fn pdfdk_ai_prewarm();
        pub fn pdfdk_ai_generate(system: *const c_char, prompt: *const c_char, temperature: f64, max_tokens: i32, ctx: *mut c_void, cb: Callback);
    }
}

/// "available", or why not (see AiStatus.apple).
pub fn availability() -> &'static str {
    #[cfg(all(target_os = "macos", pdfdk_apple_ai))]
    {
        // SAFETY: a plain C function with no arguments.
        match unsafe { ffi::pdfdk_ai_availability() } {
            0 => "available",
            1 => "notEligible",
            2 => "notEnabled",
            3 => "notReady",
            5 => "oldMac",
            6 => "notBuilt",
            _ => "unavailable",
        }
    }
    #[cfg(all(target_os = "macos", not(pdfdk_apple_ai)))]
    {
        "notBuilt"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "otherOs"
    }
}

#[cfg(all(target_os = "macos", pdfdk_apple_ai))]
pub fn generate(system: &str, prompt: &str, opts: GenOptions, on_piece: &mut dyn FnMut(Piece) -> bool) -> Result<String, AiError> {
    use std::ffi::{c_char, c_void, CStr, CString};

    /// What the callback needs while the Swift side writes (only touched from there, while
    /// `generate` waits for it).
    struct State<'a> {
        on_piece: &'a mut dyn FnMut(Piece) -> bool,
        text: String,
        end: Option<Result<(), AiError>>,
    }
    extern "C" fn callback(ctx: *mut c_void, kind: i32, text: *const c_char) -> i32 {
        // SAFETY: ctx is the State below, alive (and not otherwise used) until pdfdk_ai_generate
        // returns; text is a C string valid for this call (or null).
        let st = unsafe { &mut *(ctx as *mut State) };
        let s = if text.is_null() { String::new() } else { unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned() };
        match kind {
            0 => {
                let go = if let Some(all) = s.strip_prefix('\0') {
                    st.text = all.to_string();
                    (st.on_piece)(Piece::All(st.text.clone()))
                } else {
                    st.text.push_str(&s);
                    (st.on_piece)(Piece::Add(s))
                };
                if go {
                    0
                } else {
                    1
                }
            }
            1 => {
                st.end = Some(Ok(()));
                0
            }
            3 => {
                st.end = Some(Err(AiError::TooLong));
                0
            }
            4 => {
                st.end = Some(Err(AiError::Refused));
                0
            }
            5 => {
                st.end = Some(Err(AiError::Language));
                0
            }
            _ => {
                st.end = Some(Err(if s == "unavailable" { AiError::Unavailable } else { AiError::Other(s) }));
                0
            }
        }
    }

    // A NUL inside the text would end the C string early: taken out.
    let clean = |s: &str| CString::new(s.replace('\0', " ")).unwrap();
    let (sys, p) = (clean(system), clean(prompt));
    let mut st = State { on_piece, text: String::new(), end: None };
    // SAFETY: the strings and the state outlive the call, which returns only when the Swift side
    // has finished calling back.
    unsafe {
        ffi::pdfdk_ai_generate(
            sys.as_ptr(),
            p.as_ptr(),
            opts.temperature.unwrap_or(-1.0),
            opts.max_tokens.map(|n| n.min(i32::MAX as u32) as i32).unwrap_or(0),
            &mut st as *mut State as *mut c_void,
            callback,
        );
    }
    match st.end {
        Some(Err(e)) => Err(e),
        _ => Ok(st.text),
    }
}

#[cfg(not(all(target_os = "macos", pdfdk_apple_ai)))]
pub fn generate(_system: &str, _prompt: &str, _opts: GenOptions, _on_piece: &mut dyn FnMut(Piece) -> bool) -> Result<String, AiError> {
    Err(AiError::Unavailable)
}

/// Asks macOS to load the model now (it answers sooner the first time). Returns at once.
pub fn prewarm() {
    #[cfg(all(target_os = "macos", pdfdk_apple_ai))]
    if availability() == "available" {
        unsafe { ffi::pdfdk_ai_prewarm() }
    }
}
