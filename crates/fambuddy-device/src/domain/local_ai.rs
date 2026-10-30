//! The on-device AI service the installer sets up where the hardware allows it
//! (docs/local-ai.md): a pinned llama.cpp server with one pinned model, reachable only
//! by the hub over loopback. No platform I/O here.

/// Qwen2.5-1.5B-Instruct, 4-bit `Q4_K_M` (docs/local-ai-benchmark.md).
pub const MODEL_FILE: &str = "qwen2.5-1.5b-instruct-q4_k_m.gguf";
pub const MODEL_URL: &str = "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf";
pub const MODEL_SHA256: &str = "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e";
/// Where the model is kept, below the system root. Outside the application tree, so
/// upgrades and rollbacks neither copy nor lose it.
pub const MODEL_DIRECTORY: &str = "var/lib/fambuddy-ai/models";
/// The service and its source in a release.
pub const UNIT: &str = "fambuddy-ai.service";
pub const UNIT_SOURCE: &str = "devices/fambuddy/linux/systemd/fambuddy-ai.service";
/// The llama.cpp server builds in a release's native bundle (and below `/opt/fambuddy`):
/// the baseline Armv8 build, and one using the Armv8.2 dot-product instructions.
pub const SERVER: &str = "libexec/llama-server";
pub const SERVER_DOT_PRODUCT: &str = "libexec/llama-server-dotprod";
/// The loopback address the server listens on and the hub asks.
pub const HOST: &str = "127.0.0.1";
pub const PORT: u16 = 8095;
/// Drop-ins: the hub's address of the server, and the server build for this CPU.
pub const HUB_DROPIN: &str = "fambuddy-hub.service.d/local-ai.conf";
pub const SERVER_DROPIN: &str = "fambuddy-ai.service.d/server.conf";
/// One core stays free for speech and playback on a four-core Pi.
const THREADS: u32 = 3;
/// Room for the instructions, a question and a spoken answer.
const CONTEXT_TOKENS: u32 = 2048;

/// The server's command line; `dot_product` picks the Armv8.2 build.
pub fn server_command(dot_product: bool) -> String {
    format!(
        "/opt/fambuddy/{} --model /{MODEL_DIRECTORY}/{MODEL_FILE} --host {HOST} --port {PORT} --ctx-size {CONTEXT_TOKENS} --threads {THREADS} --parallel 1",
        if dot_product { SERVER_DOT_PRODUCT } else { SERVER }
    )
}
/// The server drop-in for this CPU.
pub fn server_dropin(dot_product: bool) -> String {
    format!(
        "[Service]\nExecStart=\nExecStart={}\n",
        server_command(dot_product)
    )
}
/// The hub's drop-in: where it asks the on-device AI, or nothing when it has none.
pub fn hub_dropin(enabled: bool) -> String {
    if enabled {
        format!("[Service]\nEnvironment=FAMBUDDY_LOCAL_AI=http://{HOST}:{PORT}\n")
    } else {
        "[Service]\n".into()
    }
}
/// The CPU has the Armv8.2 dot-product instructions (`asimddp` in `/proc/cpuinfo`):
/// a Pi 5's Cortex-A76 does, a Pi 4's Cortex-A72 does not.
pub fn dot_product(cpuinfo: &str) -> bool {
    cpuinfo.lines().any(|line| {
        line.split_once(':').is_some_and(|(key, value)| {
            key.trim() == "Features" && value.split_whitespace().any(|flag| flag == "asimddp")
        })
    })
}

/// How this device runs its on-device AI server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiServer {
    /// Use the Armv8.2 dot-product build.
    pub dot_product: bool,
}
