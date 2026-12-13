# Research: `transcribe.cpp` Bindings & macOS Metal Build for `pianissimo-sv-Q8_0.gguf`

**Ticket:** #2 — Research `transcribe.cpp` bindings and macOS Metal build for `pianissimo-sv-Q8_0.gguf`  
**Scope:** Evaluate `handy-computer/transcribe.cpp` on Apple Silicon macOS with Metal GPU acceleration for the **Bridge** process, comparing the official Rust and Python bindings for build ergonomics, in-memory 16 kHz PCM transcription across **Dictation Sessions**, clipboard-safe `Cmd+V` pasting, and Bonjour/mDNS (`_m5ptt._tcp.local.`) advertisement.

---

## 1. Model & `transcribe.cpp` macOS Metal Build

### 1.1 `KlangAI/pianissimo-sv-gguf` (`pianissimo-sv-Q8_0.gguf`)
* **Model:** Klang Pianissimo (`pianissimo-sv`), a 600M-parameter NVIDIA Parakeet v3 fine-tune for Swedish ASR converted to GGUF for `transcribe.cpp`, licensed under CC BY 4.0.  
  *Source:* [Hugging Face — `KlangAI/pianissimo-sv-gguf`](https://huggingface.co/KlangAI/pianissimo-sv-gguf)
* **Quantization:** `pianissimo-sv-Q8_0.gguf` is ~740 MB (vs. 2.51 GB for FP32) and is the creator-recommended quantization for local inference because it cuts size by ~3x while preserving near-FP32 WER.  
  *Source:* [Hugging Face — `KlangAI/pianissimo-sv-gguf`](https://huggingface.co/KlangAI/pianissimo-sv-gguf)
* **Language flag:** Always pass `-l sv` (CLI) / `language = "sv"` (bindings) for Swedish transcription, with 16 kHz mono audio input.  
  *Source:* [Hugging Face — `KlangAI/pianissimo-sv-gguf`](https://huggingface.co/KlangAI/pianissimo-sv-gguf)

### 1.2 Building & Running `handy-computer/transcribe.cpp` with Metal on Apple Silicon
* **Engine:** `handy-computer/transcribe.cpp` is a C/C++17 speech-to-text inference library built on `ggml` with a single-header C API (`include/transcribe.h`).  
  *Source:* [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp)
* **Apple Metal auto-enablement:** On Apple Silicon macOS, CMake enables Apple Metal GPU acceleration automatically (`-DTRANSCRIBE_METAL=ON` by default on macOS arm64).  
  *Source:* [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp)
* **Exact build prerequisites for compiling from source (C++ CLI or Rust `transcribe-cpp-sys`):**
  1. **Xcode Command Line Tools** (`xcode-select --install`) — provides Apple Clang (C++17 compiler) and the macOS Metal/Foundation frameworks.
  2. **CMake** (e.g., `brew install cmake`) — drives the `transcribe.cpp` + `ggml` C/C++ build.
  3. *(Not required)* `libclang` is **not** required for the Rust bindings because `transcribe-cpp-sys` commits pre-generated `bindgen` FFI bindings.  
  *Sources:* [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp), [crates.io — `transcribe-cpp-sys`](https://crates.io/crates/transcribe-cpp-sys), [docs.rs — `transcribe-cpp-sys`](https://docs.rs/transcribe-cpp-sys)
* **Reference native build & CLI smoke test:**
  ```bash
  git clone --recursive https://github.com/handy-computer/transcribe.cpp
  cd transcribe.cpp
  cmake -B build
  cmake --build build --config Release

  # Smoke test with pianissimo-sv-Q8_0.gguf
  build/bin/transcribe-cli -m models/pianissimo-sv-Q8_0.gguf -l sv audio.wav
  ```
  *Sources:* [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp), [Hugging Face — `KlangAI/pianissimo-sv-gguf`](https://huggingface.co/KlangAI/pianissimo-sv-gguf)

---

## 2. Official Bindings Comparison: Rust vs. Python

Both official bindings live in `handy-computer/transcribe.cpp` (`bindings/rust` and `bindings/python`) and wrap the same `include/transcribe.h` C API.  
*Source:* [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp)

### 2.1 Build & Dependency Ergonomics on This Mac
*(Current local state: `cargo` and `python3` installed; `cmake` and `uv` not yet installed.)*

| Dimension | Rust (`transcribe-cpp` crate) | Python (`transcribe-cpp` package) |
| :--- | :--- | :--- |
| **Packages** | `transcribe-cpp` (safe wrapper, v0.5.x–0.6.x), `transcribe-cpp-sys` (vendored C/C++ + pre-generated FFI), `transcribe-cpp-types` | `transcribe-cpp` (pure-Python `ctypes` wrapper) + `transcribe-cpp-native` (prebuilt native wheels) |
| **Metal enablement** | Opt-in Cargo feature: `transcribe-cpp = { version = "0.6", features = ["metal"] }` (forwards to `transcribe-cpp-sys/metal`) | **Bundled out of the box** in the `transcribe-cpp-native` macOS `arm64` wheel (embeds Metal shaders + CPU fallback) |
| **Needs `cmake`?** | **Yes** — `transcribe-cpp-sys` compiles the vendored `transcribe.cpp`/`ggml` C++ source via CMake at `cargo build` time | **No** — prebuilt `macos_arm64` wheels on PyPI install directly via `pip` with zero C/C++ build step |
| **Needs `uv`?** | No | No — standard `python3 -m venv .venv && .venv/bin/pip install transcribe-cpp` works |
| **Needs `libclang`?** | No (FFI bindings are pre-generated and committed) | No (`ctypes` loads `libtranscribe` dynamically) |
| **Deployment artifact** | Single self-contained native Mach-O binary (ideal for `launchd` and macOS TCC Accessibility grants) | Python `.venv` + interpreter + `numpy` + `pyobjc` wheels |

*Sources:* [crates.io — `transcribe-cpp`](https://crates.io/crates/transcribe-cpp), [docs.rs — `transcribe-cpp`](https://docs.rs/transcribe-cpp), [crates.io — `transcribe-cpp-sys`](https://crates.io/crates/transcribe-cpp-sys), [PyPI — `transcribe-cpp`](https://pypi.org/project/transcribe-cpp/), [PyPI — `transcribe-cpp-native`](https://pypi.org/project/transcribe-cpp-native/), [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp)

---

### 2.2 In-Memory 16 kHz Mono PCM, Warm Model Lifecycle, and `language = "sv"`

Both bindings accept 16 kHz mono `float32` samples normalized to `[-1.0, 1.0]` directly in memory (no temporary WAV files), keep the loaded GGUF model resident in unified memory/RAM across **Dictation Sessions**, and accept `language = "sv"`.

#### Rust (`transcribe-cpp`)
* **Warm model & concurrency:** `Model::load("models/pianissimo-sv-Q8_0.gguf")` (or `Model::load_with` with `ModelOptions`) returns an `Arc`-backed `Model` that is `Send + Sync` and cheap to clone; the native weights stay warm in RAM until the last `Model` and `Session` drop. `model.session()?` returns a `Session` (`Send`, `!Sync`, mutating calls take `&mut self`, with an internal per-model mutex for multi-session safety).  
  *Source:* [docs.rs — `transcribe-cpp`](https://docs.rs/transcribe-cpp)
* **In-memory `int16` → `float32` + Swedish language:**
  ```rust
  use transcribe_cpp::{Model, RunOptions};

  // Once at Bridge startup (stays warm in RAM across Dictation Sessions)
  let model = Model::load("models/pianissimo-sv-Q8_0.gguf")?;
  let mut session = model.session()?;

  // Per Dictation Session: convert 16 kHz mono i16 PCM from Handset in memory
  let pcm_f32: Vec<f32> = pcm_i16.iter().map(|&s| s as f32 / 32768.0).collect();
  let opts = RunOptions {
      language: Some("sv".to_string()),
      ..Default::default()
  };
  let result = session.run(&pcm_f32, &opts)?;
  let transcript = result.text;
  ```
  *Source:* [docs.rs — `transcribe-cpp`](https://docs.rs/transcribe-cpp)

#### Python (`transcribe-cpp`)
* **Warm model & session:** `transcribe_cpp.Model("models/pianissimo-sv-Q8_0.gguf")` loads the model once; keeping `model` and `session = model.session()` open for the **Bridge** process lifetime avoids reload latency between **Dictation Sessions**. Also supports incremental streaming via `session.stream()` if ever needed.  
  *Sources:* [PyPI — `transcribe-cpp`](https://pypi.org/project/transcribe-cpp/), [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp)
* **In-memory `int16` → `float32` + Swedish language:**
  ```python
  import numpy as np
  import transcribe_cpp

  # Once at Bridge startup (stays warm in RAM across Dictation Sessions)
  model = transcribe_cpp.Model("models/pianissimo-sv-Q8_0.gguf")
  session = model.session()

  # Per Dictation Session: convert 16 kHz mono int16 PCM bytes from Handset in memory
  pcm_f32 = np.frombuffer(raw_i16_bytes, dtype=np.int16).astype(np.float32) / 32768.0
  result = session.run(pcm_f32, task="transcribe", language="sv")
  transcript = result.text
  ```
  *Sources:* [PyPI — `transcribe-cpp`](https://pypi.org/project/transcribe-cpp/), [GitHub — `handy-computer/transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp)

---

### 2.3 Native macOS Clipboard-Safe `Cmd+V` & Bonjour/mDNS (`_m5ptt._tcp.local.`)

#### Clipboard-Safe `Cmd+V` (`NSPasteboard` Save/Restore + `CGEvent`)
To avoid clobbering images, rich text, or file references on the user's clipboard during a **Dictation Session**, the **Bridge** must:
1. Snapshot all `NSPasteboardItem` entries from `NSPasteboard.generalPasteboard()` (recording every UTI type and its raw `NSData` bytes per item).
2. Clear the pasteboard and write the transcript as `NSPasteboardTypeString` (UTF-8).
3. Synthesize `Cmd+V` (virtual keycode `0x09` with `CGEventFlagMaskCommand`) via `CGEventCreateKeyboardEvent` + `CGEventPost(kCGHIDEventTap, ...)` for key-down and key-up.
4. Wait briefly (~50–150 ms) for the frontmost app to consume the pasteboard asynchronously, then restore the saved `NSPasteboardItem`s.

* **macOS permissions (applies to both Rust and Python):**
  * **Accessibility (TCC):** Global event injection via `CGEventPost` requires **System Settings → Privacy & Security → Accessibility** (checkable via `AXIsProcessTrusted` / `AXIsProcessTrustedWithOptions`).  
    *Source:* [Apple Developer Documentation — `CGEventCreateKeyboardEvent`](https://developer.apple.com/documentation/coregraphics/cgeventcreatekeyboardevent)
  * **Pasteboard privacy:** Modern macOS enforces `NSPasteboard.AccessBehavior` for programmatic reads of `pasteboardItems`; users may be prompted or can set Always Allow in System Settings.  
    *Source:* [Apple Developer Documentation — `NSPasteboard`](https://developer.apple.com/documentation/appkit/nspasteboard)
  * **TCC ergonomics advantage for Rust:** macOS grants Accessibility permission per executable identity. A compiled Rust **Bridge** binary receives a clean, dedicated TCC entry, whereas a Python **Bridge** ties the Accessibility grant to the `python3` binary (or the launching Terminal app), which is more fragile across interpreter upgrades and `launchd` setups.
* **Library comparison:**
  * **Rust:** `objc2-app-kit` (`NSPasteboard`, feature `"NSPasteboard"`) + `objc2-foundation` for lossless multi-type save/restore; `core-graphics` (`CGEvent::new_keyboard_event`, `CGEventFlags::CGEventFlagCommand`, `CGEventTapLocation::HID`) or `objc2-core-graphics` for `Cmd+V`.  
    *Sources:* [docs.rs — `objc2_app_kit::NSPasteboard`](https://docs.rs/objc2-app-kit/latest/objc2_app_kit/struct.NSPasteboard.html), [docs.rs — `core_graphics::event::CGEvent`](https://docs.rs/core-graphics/latest/core_graphics/event/struct.CGEvent.html), [docs.rs — `objc2_core_graphics::CGEvent`](https://docs.rs/objc2-core-graphics/latest/objc2_core_graphics/struct.CGEvent.html)
  * **Python:** `pyobjc-framework-Cocoa` (`AppKit.NSPasteboard`, `NSPasteboardItem`, `NSPasteboardTypeString`) + `pyobjc-framework-Quartz` (`Quartz.CGEventCreateKeyboardEvent`, `CGEventSetFlags`, `CGEventPost`). Both ship prebuilt macOS wheels on PyPI and map 1:1 to Apple's Objective-C/C APIs.  
    *Sources:* [PyPI — `pyobjc-framework-Cocoa`](https://pypi.org/project/pyobjc-framework-Cocoa/), [PyPI — `pyobjc-framework-Quartz`](https://pypi.org/project/pyobjc-framework-Quartz/)

#### Bonjour/mDNS Service Advertisement (`_m5ptt._tcp.local.`)
* **Native `mDNSResponder` vs. userspace mDNS:** On macOS, registering via Apple's native `DNSServiceRegister` delegates advertising, UDP 5353 sharing, interface transitions, and name-conflict resolution directly to the system `mDNSResponder` daemon. Pure userspace responders also work on macOS (tested against `dns-sd`), though native `DNSServiceRegister` avoids dual-responder edge cases.  
  *Source:* [Apple Developer Documentation — `DNSServiceRegister`](https://developer.apple.com/documentation/dnssd/dnsserviceregister(_:_:_:_:_:_:_:_:_:_:_:_:))
* **Library comparison:**
  * **Rust:**
    * `mdns-sd` — pure Rust, zero C deps, runtime-agnostic (internal thread + channels), tested against macOS `dns-sd`.  
      *Source:* [crates.io — `mdns-sd`](https://crates.io/crates/mdns-sd)
    * `zeroconf` or `dns-sd-native` — wraps Apple's native Bonjour (`DNSServiceRegister` / `mDNSResponder`) directly on macOS.  
      *Sources:* [crates.io — `zeroconf`](https://crates.io/crates/zeroconf), [crates.io — `dns-sd-native`](https://crates.io/crates/dns-sd-native)
  * **Python:**
    * `zeroconf` — pure-Python mDNS/DNS-SD library on PyPI, zero build deps, simple `Zeroconf.register_service(ServiceInfo("_m5ptt._tcp.local.", ...))`.  
      *Source:* [PyPI — `zeroconf`](https://pypi.org/project/zeroconf/)
    * *(Optional native path)* `ctypes` call into `libSystem`'s `DNSServiceRegister` or a managed `dns-sd -R` subprocess if `mDNSResponder` delegation is ever needed.

---

## 3. Recommendation for the Bridge

Both Rust and Python have official, first-class `transcribe.cpp` bindings that support Metal GPU acceleration, warm in-memory `pianissimo-sv-Q8_0.gguf` inference, `16 kHz` `float32` PCM without temp WAV files, and `language = "sv"`. The decision comes down to **immediate zero-install friction vs. long-term macOS daemon ergonomics**:

1. **Recommended for production **Bridge**: Rust (`transcribe-cpp` with `features = ["metal"]`)** — *requires one-time `brew install cmake`*.
   * Produces a single native Mach-O binary with deterministic memory footprint, clean macOS Accessibility TCC identity for `CGEventPost`, native `mDNSResponder` or pure-Rust `mdns-sd` Bonjour advertisement, and straightforward `launchd` background operation.
   * `cargo` and Xcode CLI tools are already standard; `libclang` is not needed.
2. **Viable zero-install alternative / fast prototype: Python (`transcribe-cpp` + `pyobjc-framework-Cocoa` + `pyobjc-framework-Quartz` + `zeroconf`)** — *works immediately with no `cmake` or `uv` install*.
   * `transcribe-cpp-native` bundles prebuilt macOS `arm64` Metal wheels on PyPI, making it the fastest way to smoke-test `pianissimo-sv-Q8_0.gguf` on Apple Silicon before installing `cmake`.
   * Trade-off: requires maintaining a `.venv` and granting macOS Accessibility permission to the `python3` executable rather than a dedicated **Bridge** binary.

---

## Primary Sources
* `handy-computer/transcribe.cpp` — https://github.com/handy-computer/transcribe.cpp
* `KlangAI/pianissimo-sv-gguf` — https://huggingface.co/KlangAI/pianissimo-sv-gguf
* `transcribe-cpp` (crates.io / docs.rs) — https://crates.io/crates/transcribe-cpp, https://docs.rs/transcribe-cpp
* `transcribe-cpp-sys` (crates.io / docs.rs) — https://crates.io/crates/transcribe-cpp-sys, https://docs.rs/transcribe-cpp-sys
* `transcribe-cpp` & `transcribe-cpp-native` (PyPI) — https://pypi.org/project/transcribe-cpp/, https://pypi.org/project/transcribe-cpp-native/
* `objc2-app-kit` / `core-graphics` / `objc2-core-graphics` (docs.rs) — https://docs.rs/objc2-app-kit/latest/objc2_app_kit/struct.NSPasteboard.html, https://docs.rs/core-graphics/latest/core_graphics/event/struct.CGEvent.html, https://docs.rs/objc2-core-graphics/latest/objc2_core_graphics/struct.CGEvent.html
* `mdns-sd` / `zeroconf` / `dns-sd-native` (crates.io) — https://crates.io/crates/mdns-sd, https://crates.io/crates/zeroconf, https://crates.io/crates/dns-sd-native
* `pyobjc-framework-Cocoa` / `pyobjc-framework-Quartz` / `zeroconf` (PyPI) — https://pypi.org/project/pyobjc-framework-Cocoa/, https://pypi.org/project/pyobjc-framework-Quartz/, https://pypi.org/project/zeroconf/
* Apple Developer Documentation — `NSPasteboard` (https://developer.apple.com/documentation/appkit/nspasteboard), `CGEventCreateKeyboardEvent` (https://developer.apple.com/documentation/coregraphics/cgeventcreatekeyboardevent), `DNSServiceRegister` (https://developer.apple.com/documentation/dnssd/dnsserviceregister(_:_:_:_:_:_:_:_:_:_:_:_:))
