# Third-party notices

true-code is released under the MIT licence (see [`LICENSE`](LICENSE)).
It depends on the open-source crates below. Each crate remains under its own
licence; the licence expressions are copied from the crates' manifests and the
full texts are available from each project.

## Direct dependencies

| Crate | Licence | Used for |
|---|---|---|
| [anyhow](https://crates.io/crates/anyhow) | MIT OR Apache-2.0 | Contextual errors in the binary |
| [async-trait](https://crates.io/crates/async-trait) | MIT OR Apache-2.0 | Async traits for providers and tools |
| [chrono](https://crates.io/crates/chrono) | MIT OR Apache-2.0 | Timestamps in session logs |
| [clap](https://crates.io/crates/clap) | MIT OR Apache-2.0 | Command-line parsing |
| [crossterm](https://crates.io/crates/crossterm) | MIT | Terminal input and events |
| [directories](https://crates.io/crates/directories) | MIT OR Apache-2.0 | User config directory per OS |
| [eventsource-stream](https://crates.io/crates/eventsource-stream) | MIT OR Apache-2.0 | Server-sent event parsing |
| [futures](https://crates.io/crates/futures) | MIT OR Apache-2.0 | Async streams |
| [globset](https://crates.io/crates/globset) | MIT OR Apache-2.0 | Glob matching for file tools |
| [ignore](https://crates.io/crates/ignore) | MIT OR Apache-2.0 | `.gitignore`-aware traversal |
| [keyring](https://crates.io/crates/keyring) | MIT OR Apache-2.0 | API keys in the OS keyring |
| [ratatui](https://crates.io/crates/ratatui) | MIT | Terminal user interface |
| [regex](https://crates.io/crates/regex) | MIT OR Apache-2.0 | Search and project rules |
| [reqwest](https://crates.io/crates/reqwest) | MIT OR Apache-2.0 | Provider and web HTTP client |
| [rmcp](https://crates.io/crates/rmcp) | Apache-2.0 | MCP client for external tools |
| [rpassword](https://crates.io/crates/rpassword) | Apache-2.0 | Masked API key input |
| [serde](https://crates.io/crates/serde) | MIT OR Apache-2.0 | Serialisation |
| [serde_json](https://crates.io/crates/serde_json) | MIT OR Apache-2.0 | JSON for tools, logs and providers |
| [similar](https://crates.io/crates/similar) | Apache-2.0 | Unified diffs for change previews |
| [tempfile](https://crates.io/crates/tempfile) | MIT OR Apache-2.0 | Temporary files and tests |
| [thiserror](https://crates.io/crates/thiserror) | MIT OR Apache-2.0 | Typed library errors |
| [tokio](https://crates.io/crates/tokio) | MIT | Async runtime |
| [toml](https://crates.io/crates/toml) | MIT OR Apache-2.0 | Configuration and rule files |
| [tracing](https://crates.io/crates/tracing) | MIT | Diagnostics |
| [tracing-subscriber](https://crates.io/crates/tracing-subscriber) | MIT | Diagnostic output |
| [uuid](https://crates.io/crates/uuid) | MIT OR Apache-2.0 | Session identifiers |

Platform TLS comes from the operating system: Schannel on Windows,
Security.framework on macOS, OpenSSL on Linux (via `native-tls`).

Transitive dependencies are listed with versions in `Cargo.lock`. To audit them
locally, use `cargo tree` or a licence scanner such as `cargo-deny`.

## Design references (no source copied)

The TrueCode Pilot first slice is original code inspired by the following
open-source projects. No source code from these projects is copied or vendored;
their names, licences and the ideas that informed the design are recorded here.
Latency figures mentioned in the backlog are project claims and are not measured
by true-code.

| Project | Licence | Referenced for |
|---|---|---|
| DeskDive | MIT OR Apache-2.0 | Rust core/platform/adapter boundaries: session limits, capture/audio/input/takeover, protocol, MCP, memory, CLI/HUD |
| freefall | MIT | Fast-path for deterministic commands, safety gate, provider abstraction, MCP server, streamed action execution, live voice/vision |
| opensky | MIT | Cross-platform desktop helpers, fast-path, label overlay, local Whisper/Qwen, latency tests |
| open-skydive | MIT | Dry-run/Background/Drive/Guide modes, line-wise streamed commands, change-gated downscaled screenshots, Guide drawing/showing, safety gate |
| clicky | MIT | Push-to-talk with streaming STT, multi-monitor cursor overlay, `[POINT:x,y:label:screenN]` tags, SSE streaming, TTS, keeping keys out of the app |

## Data

No third-party data sets, catalogs or model files are bundled with true-code.
The model catalogue in `crates/tc-config/src/catalog.rs` contains only public
model names and indicative list prices; the live list comes from the provider.

## Licences in full

- MIT: <https://opensource.org/license/mit>
- Apache License 2.0: <https://www.apache.org/licenses/LICENSE-2.0>
