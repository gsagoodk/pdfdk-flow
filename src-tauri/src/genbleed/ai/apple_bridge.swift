// The bridge to Apple's own on-device language model (the FoundationModels framework, macOS 26
// and later). build.rs compiles this file into a small static library that Rust calls through
// the two C functions below. The framework is linked weakly, so the app still starts on older
// macOS – there the functions just say the model is not available.
//
// Nothing leaves the Mac: the model runs on the computer itself.

import Foundation
#if canImport(FoundationModels)
import FoundationModels
#endif

/// Called for every piece of the answer as it is written (kind 0), and once at the end:
/// kind 1 = finished, 2 = error (text = message), 3 = the text was too long for the model,
/// 4 = the model's safety rules refused, 5 = the language isn't supported.
/// Returning 1 from a kind-0 call stops the answer.
public typealias PdfdkAiCallback = @convention(c) (UnsafeMutableRawPointer?, Int32, UnsafePointer<CChar>?) -> Int32

/// 0 = ready · 1 = this Mac can't run Apple Intelligence · 2 = Apple Intelligence is switched off
/// · 3 = the model is still being downloaded by macOS · 4 = not available, other reason
/// · 5 = macOS older than 26 · 6 = the app was built without the framework (old Xcode)
@_cdecl("pdfdk_ai_availability")
public func pdfdkAiAvailability() -> Int32 {
    #if canImport(FoundationModels)
    if #available(macOS 26.0, *) {
        switch SystemLanguageModel.default.availability {
        case .available:
            return 0
        case .unavailable(let reason):
            switch reason {
            case .deviceNotEligible: return 1
            case .appleIntelligenceNotEnabled: return 2
            case .modelNotReady: return 3
            @unknown default: return 4
            }
        }
    }
    return 5
    #else
    return 6
    #endif
}

private func send(_ cb: PdfdkAiCallback, _ ctx: UnsafeMutableRawPointer?, _ kind: Int32, _ text: String?) -> Int32 {
    guard let text else { return cb(ctx, kind, nil) }
    return text.withCString { cb(ctx, kind, $0) }
}

/// A raw pointer handed through a Task (it is only used while pdfdk_ai_generate waits).
private struct Ctx: @unchecked Sendable { let ptr: UnsafeMutableRawPointer? }

#if canImport(FoundationModels)
/// The session kept alive after prewarm(), so what it loaded stays loaded until the first answer.
@available(macOS 26.0, *)
private final class Warm: @unchecked Sendable {
    static let shared = Warm()
    var session: LanguageModelSession?
}
#endif

/// Loads the model's resources ahead of the first answer (prewarm). Returns at once.
@_cdecl("pdfdk_ai_prewarm")
public func pdfdkAiPrewarm() {
    #if canImport(FoundationModels)
    if #available(macOS 26.0, *) {
        let s = LanguageModelSession()
        s.prewarm()
        Warm.shared.session = s
    }
    #endif
}

/// Writes an answer to `prompt` following `system` (the instructions), calling `cb` with each new
/// piece. Returns when the answer is finished (or failed, or was stopped) – the caller runs it on
/// a thread of its own.
@_cdecl("pdfdk_ai_generate")
public func pdfdkAiGenerate(
    _ system: UnsafePointer<CChar>,
    _ prompt: UnsafePointer<CChar>,
    _ temperature: Double,
    _ maxTokens: Int32,
    _ ctx: UnsafeMutableRawPointer?,
    _ cb: PdfdkAiCallback
) {
    let sys = String(cString: system)
    let text = String(cString: prompt)
    #if canImport(FoundationModels)
    if #available(macOS 26.0, *) {
        let done = DispatchSemaphore(value: 0)
        let c = Ctx(ptr: ctx)
        Task.detached {
            await stream(sys, text, temperature, maxTokens, c, cb)
            done.signal()
        }
        done.wait()
        return
    }
    #endif
    _ = send(cb, ctx, 2, "unavailable")
}

#if canImport(FoundationModels)
@available(macOS 26.0, *)
private func stream(_ sys: String, _ prompt: String, _ temperature: Double, _ maxTokens: Int32, _ c: Ctx, _ cb: PdfdkAiCallback) async {
    // A fresh session per request: each request carries all it needs (no chat memory here –
    // the app sends the earlier questions along itself when they matter).
    let session = LanguageModelSession(instructions: sys)
    var options = GenerationOptions()
    if temperature >= 0 { options.temperature = temperature }
    if maxTokens > 0 { options.maximumResponseTokens = Int(maxTokens) }
    var sent = ""
    do {
        for try await snapshot in session.streamResponse(to: prompt, options: options) {
            // Each snapshot is the whole answer so far: send what is new.
            let now = snapshot.content
            if now.hasPrefix(sent) {
                let piece = String(now.dropFirst(sent.count))
                if !piece.isEmpty, send(cb, c.ptr, 0, piece) == 1 {
                    _ = send(cb, c.ptr, 1, nil)
                    return
                }
            } else if send(cb, c.ptr, 0, "\u{0}" + now) == 1 {
                // The model rewrote what it had (rare): the whole text again, marked by a NUL first.
                _ = send(cb, c.ptr, 1, nil)
                return
            }
            sent = now
        }
        _ = send(cb, c.ptr, 1, nil)
    } catch let e as LanguageModelSession.GenerationError {
        switch e {
        case .exceededContextWindowSize: _ = send(cb, c.ptr, 3, "\(e)")
        case .guardrailViolation, .refusal: _ = send(cb, c.ptr, 4, "\(e)")
        case .unsupportedLanguageOrLocale: _ = send(cb, c.ptr, 5, "\(e)")
        default: _ = send(cb, c.ptr, 2, e.localizedDescription)
        }
    } catch {
        _ = send(cb, c.ptr, 2, error.localizedDescription)
    }
}
#endif
