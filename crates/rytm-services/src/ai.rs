//! AI provider configuration, OAuth 2.0 + PKCE authentication, and unified
//! multi-provider tool-calling chat client.
//!
//! Security boundary: this module never reads external CLI/browser auth caches
//! (Antigravity, Gemini CLI, Claude Code, Claude.ai, or browser cookies).
//! Credentials enter exclusively as user-supplied API keys or official
//! user-initiated OAuth 2.0 + PKCE grants stored via Windows DPAPI.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::error::{Result, ServiceError};

pub const AI_SECRETS_FILE: &str = "ai-secrets.dpapi";
pub const AI_SECRETS_ENTROPY: &[u8] = b"rytm-ai-secrets-v1";

pub const OPENAI_API_BASE_URL: &str = "https://api.openai.com/v1";
pub const OPENROUTER_API_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const OLLAMA_DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434/v1";
pub const GEMINI_API_BASE_URL: &str = "https://generativelanguage.googleapis.com";
pub const ANTHROPIC_API_BASE_URL: &str = "https://api.anthropic.com";
pub const ANTHROPIC_API_VERSION: &str = "2023-06-01";

pub const CODEX_CLI_DEFAULT_MODEL: &str = "auto";
pub const OLLAMA_DEFAULT_MODEL: &str = "gpt-oss:20b";
pub const CUSTOM_OPENAI_DEFAULT_MODEL: &str = "gpt-oss-20b";

pub const OPENAI_OAUTH_AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
pub const OPENAI_OAUTH_TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
pub const OPENAI_OAUTH_DEFAULT_SCOPES: &str = "openid profile email offline_access";

pub const OPENROUTER_OAUTH_AUTHORIZE_URL: &str = "https://openrouter.ai/auth";
pub const OPENROUTER_OAUTH_TOKEN_URL: &str = "https://openrouter.ai/api/v1/auth/keys";

const PKCE_METHOD_S256: &str = "S256";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const LOCAL_REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
const ANTHROPIC_MAX_TOKENS: u32 = 4096;
const MAX_AI_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
/// How much of a failed response is read; the status line matters more than the page.
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;
const MAX_ERROR_DETAIL_CHARS: usize = 500;
const MAX_NON_JSON_EXCERPT_CHARS: usize = 160;

fn invalid_input(msg: impl Into<String>) -> ServiceError {
    ServiceError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        msg.into(),
    ))
}

fn invalid_data(msg: impl Into<String>) -> ServiceError {
    ServiceError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        msg.into(),
    ))
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Computes the FIPS 180-4 SHA-256 digest of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let big_s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(big_s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let big_s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = big_s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut digest = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        digest[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// Encodes `data` with RFC 4648 §5 Base64URL without padding.
pub fn base64url_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut chunks = data.chunks_exact(3);
    for chunk in &mut chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }
    match chunks.remainder() {
        [b0] => {
            let n = (*b0 as u32) << 16;
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        }
        [b0, b1] => {
            let n = ((*b0 as u32) << 16) | ((*b1 as u32) << 8);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        }
        _ => {}
    }
    out
}

#[cfg(windows)]
fn fill_random_bytes(buf: &mut [u8]) -> Result<()> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;

    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }

    let len =
        u32::try_from(buf.len()).map_err(|_| invalid_input("random buffer length exceeds u32"))?;
    // SAFETY: `buf` points to `len` writable bytes and `h_algorithm` is NULL
    // as required when `BCRYPT_USE_SYSTEM_PREFERRED_RNG` is passed.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(ServiceError::Io(std::io::Error::other(format!(
            "BCryptGenRandom failed with NTSTATUS 0x{:08X}",
            status as u32
        ))));
    }
    Ok(())
}

#[cfg(not(windows))]
fn fill_random_bytes(buf: &mut [u8]) -> Result<()> {
    use std::io::Read as _;

    let mut file = std::fs::File::open("/dev/urandom")?;
    file.read_exact(buf)?;
    Ok(())
}

/// PKCE verifier/challenge pair and CSRF state generated from the OS CSPRNG.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkceChallenge {
    pub code_verifier: String,
    pub code_challenge: String,
    pub state: String,
}

impl PkceChallenge {
    pub const METHOD: &'static str = PKCE_METHOD_S256;

    /// Generates a fresh 256-bit PKCE S256 verifier/challenge and CSRF state.
    pub fn generate() -> Result<Self> {
        let mut verifier_bytes = [0u8; 32];
        let mut state_bytes = [0u8; 24];
        fill_random_bytes(&mut verifier_bytes)?;
        fill_random_bytes(&mut state_bytes)?;
        Ok(Self::from_verifier(
            base64url_encode(&verifier_bytes),
            base64url_encode(&state_bytes),
        ))
    }

    /// Derives the S256 `code_challenge` from an explicit `code_verifier` and `state`.
    pub fn from_verifier(code_verifier: impl Into<String>, state: impl Into<String>) -> Self {
        let code_verifier = code_verifier.into();
        let code_challenge = base64url_encode(&sha256(code_verifier.as_bytes()));
        Self {
            code_verifier,
            code_challenge,
            state: state.into(),
        }
    }

    pub fn method(&self) -> &'static str {
        Self::METHOD
    }
}

/// Supported AI provider backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AiProviderKind {
    #[serde(rename = "codex_cli", alias = "codex")]
    CodexCli,
    #[serde(rename = "openai_oauth", alias = "open_ai_o_auth")]
    OpenAiOAuth,
    #[serde(rename = "openai_api", alias = "open_ai_api")]
    OpenAiApi,
    #[serde(rename = "openrouter", alias = "open_router")]
    OpenRouter,
    #[serde(rename = "gemini_api")]
    GeminiApi,
    #[serde(rename = "anthropic_api")]
    AnthropicApi,
    #[serde(rename = "ollama")]
    Ollama,
    #[serde(
        rename = "custom_openai_compatible",
        alias = "custom_open_ai_compatible"
    )]
    CustomOpenAiCompatible,
}

impl AiProviderKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::CodexCli => "codex_cli",
            Self::OpenAiOAuth => "openai_oauth",
            Self::OpenAiApi => "openai_api",
            Self::OpenRouter => "openrouter",
            Self::GeminiApi => "gemini_api",
            Self::AnthropicApi => "anthropic_api",
            Self::Ollama => "ollama",
            Self::CustomOpenAiCompatible => "custom_openai_compatible",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::CodexCli => CODEX_CLI_DEFAULT_MODEL,
            Self::OpenAiOAuth | Self::OpenAiApi => "gpt-4.1-mini",
            Self::OpenRouter => "anthropic/claude-sonnet-4",
            Self::GeminiApi => "gemini-2.5-flash",
            Self::AnthropicApi => "claude-sonnet-4-5",
            Self::Ollama => OLLAMA_DEFAULT_MODEL,
            Self::CustomOpenAiCompatible => CUSTOM_OPENAI_DEFAULT_MODEL,
        }
    }

    /// Parses canonical keys, legacy `snake_case` aliases, and kebab-case variants case-insensitively.
    pub fn parse_loose(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace('-', "_");
        match normalized.as_str() {
            "codex_cli" | "codex" | "codex_oss" | "openai_codex" => Some(Self::CodexCli),
            "openai_oauth" | "open_ai_o_auth" | "openaioauth" => Some(Self::OpenAiOAuth),
            "openai_api" | "open_ai_api" | "openaiapi" => Some(Self::OpenAiApi),
            "openrouter" | "open_router" => Some(Self::OpenRouter),
            "gemini_api" | "gemini" => Some(Self::GeminiApi),
            "anthropic_api" | "anthropic" => Some(Self::AnthropicApi),
            "ollama" => Some(Self::Ollama),
            "custom_openai_compatible" | "custom_open_ai_compatible" | "custom" => {
                Some(Self::CustomOpenAiCompatible)
            }
            _ => None,
        }
    }

    pub fn supports_oauth(self) -> bool {
        matches!(self, Self::CodexCli | Self::OpenAiOAuth | Self::OpenRouter)
    }
}

/// User-configurable settings for the active AI assistant provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiProviderSettings {
    pub provider: AiProviderKind,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_authorize_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_token_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_scopes: Option<String>,
    pub max_steps: usize,
    pub confirm_destructive: bool,
}

impl Default for AiProviderSettings {
    fn default() -> Self {
        Self {
            provider: AiProviderKind::CodexCli,
            model: CODEX_CLI_DEFAULT_MODEL.to_string(),
            base_url: None,
            oauth_client_id: None,
            oauth_authorize_url: None,
            oauth_token_url: None,
            oauth_scopes: None,
            max_steps: 8,
            confirm_destructive: true,
        }
    }
}

/// OAuth token payload stored encrypted inside Windows DPAPI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokenSet {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
}

impl OAuthTokenSet {
    pub fn is_expired(&self, now_unix: i64, leeway_secs: i64) -> bool {
        self.expires_at_unix
            .is_some_and(|exp| now_unix.saturating_add(leeway_secs) >= exp)
    }
}

/// Encrypted credential container persisted to [`AI_SECRETS_FILE`] via DPAPI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSecretStore {
    pub api_keys: HashMap<String, String>,
    pub oauth_tokens: HashMap<String, OAuthTokenSet>,
}

impl AiSecretStore {
    pub fn get_api_key(&self, provider: AiProviderKind) -> Option<&str> {
        self.api_keys
            .get(provider.key())
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }

    pub fn set_api_key(&mut self, provider: AiProviderKind, key: impl Into<String>) {
        self.api_keys.insert(provider.key().to_string(), key.into());
    }

    pub fn remove_api_key(&mut self, provider: AiProviderKind) -> Option<String> {
        self.api_keys.remove(provider.key())
    }

    pub fn get_oauth_token(&self, provider: AiProviderKind) -> Option<&OAuthTokenSet> {
        self.oauth_tokens.get(provider.key())
    }

    pub fn set_oauth_token(&mut self, provider: AiProviderKind, token: OAuthTokenSet) {
        self.oauth_tokens.insert(provider.key().to_string(), token);
    }

    pub fn remove_oauth_token(&mut self, provider: AiProviderKind) -> Option<OAuthTokenSet> {
        self.oauth_tokens.remove(provider.key())
    }

    /// Returns the bearer/API secret for `provider`, preferring OAuth tokens on
    /// OAuth-capable providers when present.
    pub fn resolve_secret(&self, provider: AiProviderKind) -> Option<&str> {
        if provider == AiProviderKind::OpenAiOAuth {
            return self
                .get_oauth_token(provider)
                .map(|t| t.access_token.as_str())
                .filter(|s| !s.trim().is_empty());
        }
        if provider == AiProviderKind::OpenRouter
            && let Some(token) = self.get_oauth_token(provider)
            && !token.access_token.trim().is_empty()
        {
            return Some(token.access_token.as_str());
        }
        self.get_api_key(provider)
    }
}

/// JSON Schema tool definition passed to the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Tool invocation emitted by a model turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// Role of a message in the unified conversation transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiChatRole {
    System,
    User,
    Assistant,
    Tool,
}

/// Unified chat message normalized across OpenAI, Gemini, and Anthropic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiChatMessage {
    pub role: AiChatRole,
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<AiToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl AiChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: AiChatRole::System,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: AiChatRole::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: AiChatRole::Assistant,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant_tool_calls(content: impl Into<String>, tool_calls: Vec<AiToolCall>) -> Self {
        Self {
            role: AiChatRole::Assistant,
            content: content.into(),
            tool_calls,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: AiChatRole::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
            name: Some(name.into()),
        }
    }
}

/// Parsed response from a single model turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiTurnResponse {
    pub content: String,
    pub tool_calls: Vec<AiToolCall>,
    pub finish_reason: Option<String>,
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OAuthProtocol {
    StandardOAuth2,
    OpenRouterPkce,
}

struct OAuthConfig {
    protocol: OAuthProtocol,
    authorize_url: String,
    token_url: String,
    client_id: Option<String>,
    scopes: Option<String>,
}

pub fn validate_ai_base_url(settings: &AiProviderSettings) -> Result<()> {
    let Some(base) = non_empty_trimmed(settings.base_url.as_deref()) else {
        return Ok(());
    };
    let official = match settings.provider {
        AiProviderKind::OpenAiApi | AiProviderKind::OpenAiOAuth => OPENAI_API_BASE_URL,
        AiProviderKind::OpenRouter => OPENROUTER_API_BASE_URL,
        AiProviderKind::CodexCli => "https://chatgpt.com/backend-api/codex",
        AiProviderKind::GeminiApi => GEMINI_API_BASE_URL,
        AiProviderKind::AnthropicApi => ANTHROPIC_API_BASE_URL,
        AiProviderKind::Ollama | AiProviderKind::CustomOpenAiCompatible => return Ok(()),
    };
    let base = base.trim_end_matches('/');
    let valid = base == official
        || match settings.provider {
            AiProviderKind::GeminiApi => base.strip_suffix("/v1beta") == Some(official),
            AiProviderKind::AnthropicApi => {
                base.strip_suffix("/v1")
                    .or_else(|| base.strip_suffix("/v1/messages"))
                    == Some(official)
            }
            _ => false,
        };
    if !valid {
        return Err(invalid_input(format!(
            "base_url for {} must use its official HTTPS endpoint",
            settings.provider.key()
        )));
    }
    Ok(())
}

fn official_oauth_urls(provider: AiProviderKind) -> Option<(&'static str, &'static str)> {
    match provider {
        AiProviderKind::OpenAiOAuth | AiProviderKind::CodexCli => {
            Some((OPENAI_OAUTH_AUTHORIZE_URL, OPENAI_OAUTH_TOKEN_URL))
        }
        AiProviderKind::OpenRouter => {
            Some((OPENROUTER_OAUTH_AUTHORIZE_URL, OPENROUTER_OAUTH_TOKEN_URL))
        }
        _ => None,
    }
}

pub fn validate_ai_oauth_urls(settings: &AiProviderSettings) -> Result<()> {
    if let Some((authorize_url, token_url)) = official_oauth_urls(settings.provider) {
        for (key, value, official) in [
            (
                "oauth_authorize_url",
                settings.oauth_authorize_url.as_deref(),
                authorize_url,
            ),
            (
                "oauth_token_url",
                settings.oauth_token_url.as_deref(),
                token_url,
            ),
        ] {
            if non_empty_trimmed(value).is_some_and(|url| url != official) {
                return Err(invalid_input(format!(
                    "{key} for {} must use its official HTTPS endpoint",
                    settings.provider.key()
                )));
            }
        }
    }
    Ok(())
}

fn resolve_oauth_config(settings: &AiProviderSettings) -> Result<OAuthConfig> {
    validate_ai_base_url(settings)?;
    validate_ai_oauth_urls(settings)?;
    let client_id = non_empty_trimmed(settings.oauth_client_id.as_deref()).map(str::to_owned);
    let scopes = non_empty_trimmed(settings.oauth_scopes.as_deref()).map(str::to_owned);
    let (protocol, client_id, scopes) = match settings.provider {
        AiProviderKind::OpenRouter => (OAuthProtocol::OpenRouterPkce, client_id, scopes),
        AiProviderKind::OpenAiOAuth => {
            let client_id = client_id.ok_or_else(|| {
                invalid_input("oauth_client_id is required for OpenAI OAuth PKCE")
            })?;
            (
                OAuthProtocol::StandardOAuth2,
                Some(client_id),
                Some(scopes.unwrap_or_else(|| OPENAI_OAUTH_DEFAULT_SCOPES.to_owned())),
            )
        }
        _ => {
            return Err(invalid_input(format!(
                "provider '{}' does not support in-app OAuth",
                settings.provider.key()
            )));
        }
    };
    let (authorize_url, token_url) =
        official_oauth_urls(settings.provider).expect("in-app OAuth providers have official URLs");
    Ok(OAuthConfig {
        protocol,
        authorize_url: authorize_url.to_owned(),
        token_url: token_url.to_owned(),
        client_id,
        scopes,
    })
}

fn pinned_http_client() -> Result<&'static reqwest::Client> {
    static CLIENT: std::sync::OnceLock<std::result::Result<reqwest::Client, reqwest::Error>> =
        std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
        })
        .as_ref()
        .map_err(|err| ServiceError::Io(std::io::Error::other(err.to_string())))
}

fn append_query_param(url: &mut String, key: &str, value: &str) {
    let sep = if url.contains('?') { '&' } else { '?' };
    url.push(sep);
    url.push_str(key);
    url.push('=');
    url.push_str(&urlencoding::encode(value));
}

fn build_authorize_url(config: &OAuthConfig, redirect_uri: &str, pkce: &PkceChallenge) -> String {
    let mut url = config.authorize_url.clone();
    match config.protocol {
        OAuthProtocol::OpenRouterPkce => {
            // Embed CSRF state inside callback_url so OpenRouter preserves it on redirect.
            let mut callback_with_state = redirect_uri.to_string();
            append_query_param(&mut callback_with_state, "state", &pkce.state);
            append_query_param(&mut url, "callback_url", &callback_with_state);
            append_query_param(&mut url, "code_challenge", &pkce.code_challenge);
            append_query_param(&mut url, "code_challenge_method", pkce.method());
        }
        OAuthProtocol::StandardOAuth2 => {
            append_query_param(&mut url, "response_type", "code");
            if let Some(client_id) = &config.client_id {
                append_query_param(&mut url, "client_id", client_id);
            }
            append_query_param(&mut url, "redirect_uri", redirect_uri);
            append_query_param(&mut url, "code_challenge", &pkce.code_challenge);
            append_query_param(&mut url, "code_challenge_method", pkce.method());
            append_query_param(&mut url, "state", &pkce.state);
            if let Some(scopes) = &config.scopes {
                append_query_param(&mut url, "scope", scopes);
            }
        }
    }
    url
}

#[derive(Debug, PartialEq, Eq)]
enum CallbackOutcome {
    Ignore,
    Code(String),
    Rejected(String),
}

fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut params = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_k, raw_v) = pair.split_once('=').unwrap_or((pair, ""));
        let k = urlencoding::decode(raw_k).map_or_else(|_| raw_k.to_string(), |v| v.into_owned());
        let v = urlencoding::decode(raw_v).map_or_else(|_| raw_v.to_string(), |v| v.into_owned());
        params.insert(k, v);
    }
    params
}

fn parse_callback_request_target(target: &str, expected_state: &str) -> CallbackOutcome {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        return CallbackOutcome::Ignore;
    }

    let params = parse_query_params(query);
    if let Some(err) = params.get("error") {
        let detail = params
            .get("error_description")
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(err.as_str());
        return CallbackOutcome::Rejected(format!("OAuth provider returned error: {detail}"));
    }

    let Some(state) = params.get("state") else {
        return CallbackOutcome::Rejected("OAuth callback missing CSRF state".to_string());
    };
    if state != expected_state {
        return CallbackOutcome::Rejected("OAuth callback CSRF state mismatch".to_string());
    }

    let Some(code) = params.get("code").filter(|c| !c.is_empty()) else {
        return CallbackOutcome::Rejected("OAuth callback missing authorization code".to_string());
    };
    CallbackOutcome::Code(code.clone())
}

fn extract_http_request_target(raw_request: &str) -> Option<&str> {
    let line = raw_request.lines().next()?;
    let mut parts = line.split_whitespace();
    let _method = parts.next()?;
    parts.next()
}

fn callback_html_response(status_line: &str, title: &str, body_message: &str) -> String {
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font-family:system-ui,sans-serif;background:#111;color:#eee;\
         display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0;}}\
         main{{max-width:440px;padding:24px 28px;border:1px solid #333;border-radius:12px;\
         background:#1a1a1a;}}h1{{font-size:18px;margin:0 0 8px;}}p{{margin:0;color:#bbb;line-height:1.5;}}</style>\
         </head><body><main><h1>{title}</h1><p>{body_message}</p></main></body></html>"
    );
    format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    )
}

/// Loopback OAuth 2.0 + PKCE authorization session.
///
/// Binds an ephemeral `127.0.0.1` listener, constructs the consent URL for the
/// user's system browser, verifies the CSRF `state` on callback, and exchanges
/// the authorization code for an [`OAuthTokenSet`].
pub struct OAuthPkceSession {
    listener: TcpListener,
    pub provider: AiProviderKind,
    pub redirect_uri: String,
    pub authorize_url: String,
    token_url: String,
    pub client_id: Option<String>,
    pub pkce: PkceChallenge,
    protocol: OAuthProtocol,
}

impl OAuthPkceSession {
    /// Starts a new loopback OAuth + PKCE session bound to `127.0.0.1:0`.
    pub async fn start(settings: &AiProviderSettings) -> Result<Self> {
        let config = resolve_oauth_config(settings)?;
        let pkce = PkceChallenge::generate()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");
        let authorize_url = build_authorize_url(&config, &redirect_uri, &pkce);

        Ok(Self {
            listener,
            provider: settings.provider,
            redirect_uri,
            authorize_url,
            token_url: config.token_url,
            client_id: config.client_id,
            pkce,
            protocol: config.protocol,
        })
    }

    /// Waits for the browser redirect to `/callback` and validates CSRF `state`.
    pub async fn wait_for_callback(&self, timeout: Duration) -> Result<String> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(|| {
                    ServiceError::Io(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "timed out waiting for OAuth browser callback",
                    ))
                })?;

            let (mut stream, _) = tokio::time::timeout(remaining, self.listener.accept())
                .await
                .map_err(|_| {
                    ServiceError::Io(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "timed out waiting for OAuth browser callback",
                    ))
                })??;

            let mut buf = [0u8; 8192];
            let mut raw = Vec::new();
            loop {
                let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                    .await
                    .map_err(|_| {
                        ServiceError::Io(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "timed out reading OAuth callback HTTP request",
                        ))
                    })??;
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if raw.windows(4).any(|w| w == b"\r\n\r\n") || raw.len() >= 16_384 {
                    break;
                }
            }

            let req_text = String::from_utf8_lossy(&raw);
            let target = extract_http_request_target(&req_text).unwrap_or("");
            match parse_callback_request_target(target, &self.pkce.state) {
                CallbackOutcome::Ignore => {
                    let resp =
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                }
                CallbackOutcome::Code(code) => {
                    let resp = callback_html_response(
                        "200 OK",
                        "Authorization complete",
                        "You have signed in successfully. You can close this browser tab and return to UltraFastYT.",
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    return Ok(code);
                }
                CallbackOutcome::Rejected(msg) => {
                    let resp = callback_html_response(
                        "400 Bad Request",
                        "Authorization failed",
                        "Authorization did not complete. You can close this browser tab and retry from UltraFastYT.",
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    return Err(invalid_data(msg));
                }
            }
        }
    }

    /// Exchanges the authorization `code` + PKCE `code_verifier` for tokens.
    pub async fn exchange_code(&self, code: &str) -> Result<OAuthTokenSet> {
        if code.trim().is_empty() {
            return Err(invalid_input("authorization code cannot be empty"));
        }

        let http = pinned_http_client()?;
        let response = match self.protocol {
            OAuthProtocol::OpenRouterPkce => {
                http.post(&self.token_url)
                    .timeout(REQUEST_TIMEOUT)
                    .json(&json!({
                        "code": code,
                        "code_verifier": self.pkce.code_verifier,
                        "code_challenge_method": self.pkce.method(),
                    }))
                    .send()
                    .await?
            }
            OAuthProtocol::StandardOAuth2 => {
                let mut form: Vec<(&str, &str)> = vec![
                    ("grant_type", "authorization_code"),
                    ("code", code),
                    ("redirect_uri", &self.redirect_uri),
                    ("code_verifier", &self.pkce.code_verifier),
                ];
                if let Some(client_id) = &self.client_id {
                    form.push(("client_id", client_id));
                }
                http.post(&self.token_url)
                    .timeout(REQUEST_TIMEOUT)
                    .form(&form)
                    .send()
                    .await?
            }
        };

        parse_oauth_token_response(response, None).await
    }

    /// Waits for the browser callback and exchanges the code in one step.
    pub async fn finish(self, timeout: Duration) -> Result<OAuthTokenSet> {
        let code = self.wait_for_callback(timeout).await?;
        self.exchange_code(&code).await
    }
}

/// Refreshes an expired or expiring [`OAuthTokenSet`] using `refresh_token`.
pub async fn refresh_oauth_token(
    settings: &AiProviderSettings,
    refresh_token: &str,
) -> Result<OAuthTokenSet> {
    if refresh_token.trim().is_empty() {
        return Err(invalid_input("refresh_token cannot be empty"));
    }
    let config = resolve_oauth_config(settings)?;
    if config.protocol == OAuthProtocol::OpenRouterPkce {
        return Err(invalid_input(
            "OpenRouter PKCE keys do not support OAuth refresh_token grants",
        ));
    }

    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    if let Some(client_id) = config.client_id.as_deref() {
        form.push(("client_id", client_id));
    }

    let response = pinned_http_client()?
        .post(&config.token_url)
        .timeout(REQUEST_TIMEOUT)
        .form(&form)
        .send()
        .await?;

    parse_oauth_token_response(response, Some(refresh_token)).await
}

#[derive(Debug, Deserialize)]
struct OAuthTokenDto {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    user_id: Option<String>,
}

async fn parse_oauth_token_response(
    response: reqwest::Response,
    fallback_refresh_token: Option<&str>,
) -> Result<OAuthTokenSet> {
    let status = response.status();
    let text = crate::lyrics::read_bounded_text(response, MAX_AI_RESPONSE_BYTES).await?;
    if !status.is_success() {
        return Err(ServiceError::Status {
            status: status.as_u16(),
            body: text,
        });
    }

    let dto: OAuthTokenDto = serde_json::from_str(&text)?;
    let access_token = dto
        .access_token
        .or(dto.key)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid_data("OAuth token response missing access_token/key"))?;
    let expires_at_unix = dto
        .expires_in
        .filter(|&secs| secs > 0)
        .map(|secs| unix_now().saturating_add(secs));
    let refresh_token = dto
        .refresh_token
        .filter(|s| !s.trim().is_empty())
        .or_else(|| fallback_refresh_token.map(ToString::to_string));

    Ok(OAuthTokenSet {
        access_token,
        refresh_token,
        expires_at_unix,
        token_type: dto.token_type,
        account_label: dto.user_id,
    })
}

/// Multi-provider AI chat client supporting OpenAI, Gemini, and Anthropic tool calls.
pub struct AiClient {
    http: reqwest::Client,
}

impl AiClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    /// Runs one model turn.
    ///
    /// A turn is returned only if it can be acted on: a reply with neither
    /// text nor tool calls, a refusal, and tool calls from a reply that ended
    /// early or whose arguments are not a JSON object are errors. The one
    /// exception is an empty reply right after tool results, which means the
    /// model has nothing to add. Returned tool calls always carry ids that are
    /// non-empty and unique within `messages`.
    pub async fn chat_with_tools(
        &self,
        settings: &AiProviderSettings,
        auth_secret: Option<&str>,
        messages: &[AiChatMessage],
        tools: &[AiToolSpec],
    ) -> Result<AiTurnResponse> {
        if settings.provider == AiProviderKind::CodexCli {
            return Err(invalid_input(
                "codex_cli provider must be invoked via Codex CLI runner",
            ));
        }
        if settings.model.trim().is_empty() {
            return Err(invalid_input("AI model name cannot be empty"));
        }

        validate_ai_base_url(settings)?;
        let secret = non_empty_trimmed(auth_secret);
        let turn = match settings.provider {
            AiProviderKind::OpenAiOAuth
            | AiProviderKind::OpenAiApi
            | AiProviderKind::OpenRouter
            | AiProviderKind::Ollama
            | AiProviderKind::CustomOpenAiCompatible => {
                self.chat_openai(settings, secret, messages, tools).await
            }
            AiProviderKind::GeminiApi => self.chat_gemini(settings, secret, messages, tools).await,
            AiProviderKind::AnthropicApi => {
                self.chat_anthropic(settings, secret, messages, tools).await
            }
            AiProviderKind::CodexCli => unreachable!("handled above"),
        }?;
        let mut turn = vet_turn(turn, messages)?;
        ensure_unique_call_ids(&mut turn.tool_calls, messages);
        Ok(turn)
    }

    async fn chat_openai(
        &self,
        settings: &AiProviderSettings,
        secret: Option<&str>,
        messages: &[AiChatMessage],
        tools: &[AiToolSpec],
    ) -> Result<AiTurnResponse> {
        let requires_auth = !matches!(
            settings.provider,
            AiProviderKind::Ollama | AiProviderKind::CustomOpenAiCompatible
        );
        if requires_auth && secret.is_none() {
            return Err(invalid_input(format!(
                "missing API key or OAuth token for provider '{}'",
                settings.provider.key()
            )));
        }

        let url = openai_endpoint_url(settings)?;
        let body = build_openai_payload(settings, messages, tools)?;
        let http = if requires_auth {
            pinned_http_client()?
        } else {
            &self.http
        };
        let timeout = request_timeout_for(settings.provider);
        let mut req = http.post(&url).timeout(timeout).json(&body);
        if let Some(token) = secret {
            req = req.bearer_auth(token);
        }

        let response = req
            .send()
            .await
            .map_err(|err| transport_error(err, timeout))?;
        let text = read_success_body(response, secret).await?;
        let parsed = parse_json_body(&text, secret)?;
        let has_choice = parsed
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| !choices.is_empty());
        if !has_choice && let Some(message) = error_message(&parsed) {
            return Err(invalid_data(format!(
                "AI provider returned an error: {}",
                clip_detail(&message, secret, MAX_ERROR_DETAIL_CHARS)
            )));
        }
        parse_openai_response(&parsed)
    }

    async fn chat_gemini(
        &self,
        settings: &AiProviderSettings,
        secret: Option<&str>,
        messages: &[AiChatMessage],
        tools: &[AiToolSpec],
    ) -> Result<AiTurnResponse> {
        let api_key = secret.ok_or_else(|| invalid_input("missing Gemini API key"))?;
        let url = gemini_endpoint_url(settings);
        let body = build_gemini_payload(messages, tools);

        let response = pinned_http_client()?
            .post(&url)
            .timeout(REQUEST_TIMEOUT)
            .header("x-goog-api-key", api_key)
            .json(&body)
            .send()
            .await
            .map_err(|err| transport_error(err, REQUEST_TIMEOUT))?;

        let text = read_success_body(response, secret).await?;
        let parsed = parse_json_body(&text, secret)?;
        parse_gemini_response(&parsed)
    }

    async fn chat_anthropic(
        &self,
        settings: &AiProviderSettings,
        secret: Option<&str>,
        messages: &[AiChatMessage],
        tools: &[AiToolSpec],
    ) -> Result<AiTurnResponse> {
        let api_key = secret.ok_or_else(|| invalid_input("missing Anthropic API key"))?;
        let url = anthropic_endpoint_url();
        let body = build_anthropic_payload(settings, messages, tools);

        let response = pinned_http_client()?
            .post(&url)
            .timeout(REQUEST_TIMEOUT)
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_API_VERSION)
            .json(&body)
            .send()
            .await
            .map_err(|err| transport_error(err, REQUEST_TIMEOUT))?;

        let text = read_success_body(response, secret).await?;
        let parsed = parse_json_body(&text, secret)?;
        parse_anthropic_response(&parsed)
    }
}

/// Returns the body of a 2xx response, size-capped. Any other status becomes a
/// [`ServiceError::Status`] whose `body` is one short, redacted line.
async fn read_success_body(response: reqwest::Response, secret: Option<&str>) -> Result<String> {
    let status = response.status();
    if status.is_success() {
        return crate::lyrics::read_bounded_text(response, MAX_AI_RESPONSE_BYTES).await;
    }
    let excerpt = read_error_excerpt(response).await;
    let mut detail = summarize_error_body(&excerpt, secret);
    if detail.is_empty() {
        detail = status
            .canonical_reason()
            .unwrap_or("no details")
            .to_string();
    }
    Err(ServiceError::Status {
        status: status.as_u16(),
        body: detail,
    })
}

/// Reads at most [`MAX_ERROR_BODY_BYTES`] of a failed response. A hostile or
/// broken server can only shorten the excerpt, never hide the status.
async fn read_error_excerpt(mut response: reqwest::Response) -> String {
    let mut buf = Vec::new();
    while buf.len() < MAX_ERROR_BODY_BYTES {
        match response.chunk().await {
            Ok(Some(chunk)) => buf.extend_from_slice(&chunk),
            Ok(None) | Err(_) => break,
        }
    }
    buf.truncate(MAX_ERROR_BODY_BYTES);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Message carried by the error shapes of OpenAI, Ollama, Gemini, Anthropic
/// and common gateways: `{"error":{"message":..}}`, `{"error":".."}`,
/// `{"message":..}` and `{"detail":..}`.
fn error_message(body: &Value) -> Option<String> {
    let error = body.get("error");
    [
        error.and_then(|e| e.get("message")),
        error,
        body.get("message"),
        body.get("detail"),
    ]
    .into_iter()
    .flatten()
    .find_map(Value::as_str)
    .map(str::to_owned)
}

fn summarize_error_body(body: &str, secret: Option<&str>) -> String {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|parsed| error_message(&parsed));
    clip_detail(
        message.as_deref().unwrap_or(body),
        secret,
        MAX_ERROR_DETAIL_CHARS,
    )
}

/// Makes upstream text safe to show: the credential is masked before anything
/// is cut, control characters and line breaks collapse to single spaces, and
/// the result is at most `max_chars` long.
fn clip_detail(text: &str, secret: Option<&str>, max_chars: usize) -> String {
    let masked = match secret {
        Some(secret) if !secret.is_empty() => text.replace(secret, "[REDACTED]"),
        _ => text.to_string(),
    };
    let flat = masked
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= max_chars {
        return flat;
    }
    let mut clipped: String = flat.chars().take(max_chars).collect();
    clipped.push('…');
    clipped
}

fn parse_json_body(text: &str, secret: Option<&str>) -> Result<Value> {
    serde_json::from_str(text).map_err(|_| {
        let shown = clip_detail(text, secret, MAX_NON_JSON_EXCERPT_CHARS);
        let shown = if shown.is_empty() {
            "(empty body)"
        } else {
            &shown
        };
        invalid_data(format!(
            "AI endpoint returned a response that is not JSON: {shown}"
        ))
    })
}

/// Turns a failed `send()` into something a person can act on, and drops the
/// query string and fragment from the URL reqwest would otherwise print: those
/// are where gateways keep API keys.
fn transport_error(mut err: reqwest::Error, timeout: Duration) -> ServiceError {
    let origin = err
        .url()
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|| "the AI endpoint".to_string());
    if let Some(url) = err.url_mut() {
        url.set_query(None);
        url.set_fragment(None);
    }
    if err.is_timeout() {
        return ServiceError::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("request to {origin} timed out after {}s", timeout.as_secs()),
        ));
    }
    if err.is_connect() {
        return ServiceError::Io(std::io::Error::other(format!(
            "could not connect to {origin}"
        )));
    }
    ServiceError::Http(err)
}

/// A finish reason that says the reply stopped before the model was done.
fn is_cut_off(finish_reason: &str) -> bool {
    ["length", "max_tokens", "content_filter"]
        .iter()
        .any(|reason| finish_reason.eq_ignore_ascii_case(reason))
}

fn vet_turn(turn: AiTurnResponse, history: &[AiChatMessage]) -> Result<AiTurnResponse> {
    let reason = turn.finish_reason.as_deref().unwrap_or("").trim();
    if matches!(
        reason.to_ascii_lowercase().as_str(),
        "content_filter"
            | "refusal"
            | "safety"
            | "recitation"
            | "blocklist"
            | "prohibited_content"
            | "spii"
            | "malformed_function_call"
            | "unexpected_tool_call"
            | "cancelled"
            | "error"
    ) {
        return Err(invalid_data(format!(
            "model stopped without completing the request (finish_reason: {reason})"
        )));
    }
    if !turn.tool_calls.is_empty() {
        if is_cut_off(reason) {
            return Err(invalid_data(format!(
                "model reply ended early (finish_reason: {reason}); not running tool calls that may be incomplete"
            )));
        }
        return Ok(turn);
    }
    let follows_tool_results = history
        .last()
        .is_some_and(|message| message.role == AiChatRole::Tool);
    if turn.content.trim().is_empty() && (!follows_tool_results || is_cut_off(reason)) {
        let detail = if reason.is_empty() {
            String::new()
        } else {
            format!(" (finish_reason: {reason})")
        };
        return Err(invalid_data(format!(
            "model returned an empty reply{detail}"
        )));
    }
    Ok(turn)
}

/// Locally served models often leave tool-call ids out or repeat them, and
/// results are matched to calls by id. Give every call an id that is neither
/// blank nor used anywhere else in the conversation.
fn ensure_unique_call_ids(calls: &mut [AiToolCall], history: &[AiChatMessage]) {
    let mut taken: HashSet<String> = history
        .iter()
        .flat_map(|message| {
            message
                .tool_calls
                .iter()
                .map(|call| call.id.clone())
                .chain(message.tool_call_id.clone())
        })
        .collect();
    for (idx, call) in calls.iter_mut().enumerate() {
        if call.id.trim().is_empty() || taken.contains(&call.id) {
            let mut fresh = format!("call_{}_{idx}", history.len());
            while taken.contains(&fresh) {
                fresh.push('_');
            }
            call.id = fresh;
        }
        taken.insert(call.id.clone());
    }
}

fn request_timeout_for(provider: AiProviderKind) -> Duration {
    match provider {
        AiProviderKind::Ollama | AiProviderKind::CustomOpenAiCompatible => LOCAL_REQUEST_TIMEOUT,
        _ => REQUEST_TIMEOUT,
    }
}

fn openai_endpoint_url(settings: &AiProviderSettings) -> Result<String> {
    let custom = non_empty_trimmed(settings.base_url.as_deref());
    let base = match (settings.provider, custom) {
        (_, Some(url)) => url,
        (AiProviderKind::OpenAiOAuth | AiProviderKind::OpenAiApi, None) => OPENAI_API_BASE_URL,
        (AiProviderKind::OpenRouter, None) => OPENROUTER_API_BASE_URL,
        (AiProviderKind::Ollama, None) => OLLAMA_DEFAULT_BASE_URL,
        (AiProviderKind::CustomOpenAiCompatible, None) => {
            return Err(invalid_input(
                "base_url is required for custom_openai_compatible provider",
            ));
        }
        (
            AiProviderKind::CodexCli | AiProviderKind::GeminiApi | AiProviderKind::AnthropicApi,
            None,
        ) => {
            return Err(invalid_input("non-OpenAI provider routed to OpenAI helper"));
        }
    };
    let trimmed = base.trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("{trimmed}/chat/completions"))
    }
}

fn gemini_endpoint_url(settings: &AiProviderSettings) -> String {
    let encoded_model = urlencoding::encode(settings.model.trim());
    format!("{GEMINI_API_BASE_URL}/v1beta/models/{encoded_model}:generateContent")
}

fn anthropic_endpoint_url() -> String {
    format!("{ANTHROPIC_API_BASE_URL}/v1/messages")
}

fn build_openai_payload(
    settings: &AiProviderSettings,
    messages: &[AiChatMessage],
    tools: &[AiToolSpec],
) -> Result<Value> {
    let mut encoded_messages = Vec::with_capacity(messages.len());
    for msg in messages {
        match msg.role {
            AiChatRole::System => encoded_messages.push(json!({
                "role": "system",
                "content": msg.content,
            })),
            AiChatRole::User => encoded_messages.push(json!({
                "role": "user",
                "content": msg.content,
            })),
            AiChatRole::Assistant => {
                let mut obj = serde_json::Map::new();
                obj.insert("role".to_string(), json!("assistant"));
                if msg.content.is_empty() && !msg.tool_calls.is_empty() {
                    obj.insert("content".to_string(), Value::Null);
                } else {
                    obj.insert("content".to_string(), json!(msg.content));
                }
                if !msg.tool_calls.is_empty() {
                    let mut calls = Vec::with_capacity(msg.tool_calls.len());
                    for tc in &msg.tool_calls {
                        calls.push(json!({
                            "id": tc.id,
                            "type": "function",
                            "function": {
                                "name": tc.name,
                                "arguments": serde_json::to_string(&tc.arguments)?,
                            }
                        }));
                    }
                    obj.insert("tool_calls".to_string(), Value::Array(calls));
                }
                encoded_messages.push(Value::Object(obj));
            }
            AiChatRole::Tool => {
                let mut obj = serde_json::Map::new();
                obj.insert("role".to_string(), json!("tool"));
                obj.insert("content".to_string(), json!(msg.content));
                if let Some(id) = &msg.tool_call_id {
                    obj.insert("tool_call_id".to_string(), json!(id));
                }
                if let Some(name) = &msg.name {
                    obj.insert("name".to_string(), json!(name));
                }
                encoded_messages.push(Value::Object(obj));
            }
        }
    }

    let mut payload = serde_json::Map::new();
    payload.insert("model".to_string(), json!(settings.model.trim()));
    payload.insert("messages".to_string(), Value::Array(encoded_messages));
    if !tools.is_empty() {
        let tool_defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    }
                })
            })
            .collect();
        payload.insert("tools".to_string(), Value::Array(tool_defs));
    }
    Ok(Value::Object(payload))
}

fn parse_openai_response(body: &Value) -> Result<AiTurnResponse> {
    let choice = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| invalid_data("OpenAI response missing choices[0]"))?;

    let finish_reason = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let message = choice
        .get("message")
        .ok_or_else(|| invalid_data("OpenAI response missing choices[0].message"))?;

    if let Some(refusal) = non_empty_trimmed(message.get("refusal").and_then(Value::as_str)) {
        return Err(invalid_data(format!(
            "model refused the request: {}",
            clip_detail(refusal, None, MAX_ERROR_DETAIL_CHARS)
        )));
    }

    let content = match message.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };

    let mut tool_calls = Vec::new();
    if let Some(raw_calls) = message.get("tool_calls").and_then(Value::as_array) {
        for (idx, tc) in raw_calls.iter().enumerate() {
            let func = tc
                .get("function")
                .ok_or_else(|| invalid_data("OpenAI tool_call missing function object"))?;
            let name = func
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| invalid_data("OpenAI tool_call missing function.name"))?
                .to_string();
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("openai-call-{idx}"));
            let arguments = tool_arguments(&name, func.get("arguments"), finish_reason.as_deref())?;
            tool_calls.push(AiToolCall {
                id,
                name,
                arguments,
            });
        }
    }

    Ok(AiTurnResponse {
        content,
        tool_calls,
        finish_reason,
    })
}

/// Decodes the arguments of one tool call into a JSON object.
///
/// OpenAI-style servers send JSON text, Ollama-native and llama.cpp style
/// servers an object, and many small models nothing (`""`, `"null"`) for tools
/// without parameters. Text that holds an object, an object, and a missing or
/// null value (no arguments) are accepted. Anything else, such as broken JSON
/// or an array, is refused so that a garbled call can never run as an empty one.
fn tool_arguments(name: &str, raw: Option<&Value>, finish_reason: Option<&str>) -> Result<Value> {
    let parsed = match raw {
        Some(Value::String(text)) if !text.trim().is_empty() => {
            serde_json::from_str(text.trim()).map_err(|err| format!("not valid JSON ({err})"))
        }
        Some(Value::String(_)) | None => Ok(Value::Null),
        Some(other) => Ok(other.clone()),
    };
    parsed
        .and_then(|value| match value {
            Value::Null => Ok(json!({})),
            Value::Object(_) => Ok(value),
            other => Err(format!(
                "expected a JSON object but got {}",
                json_kind(&other)
            )),
        })
        .map_err(|reason| {
            let ended_early = finish_reason
                .filter(|reason| is_cut_off(reason))
                .map(|reason| format!("; the reply ended early (finish_reason: {reason})"))
                .unwrap_or_default();
            invalid_data(format!(
                "model sent unusable arguments for tool call '{name}': {reason}{ended_early}"
            ))
        })
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn collect_system_instruction(messages: &[AiChatMessage]) -> Option<String> {
    let parts: Vec<&str> = messages
        .iter()
        .filter(|m| m.role == AiChatRole::System)
        .map(|m| m.content.as_str())
        .filter(|s| !s.trim().is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

fn build_gemini_payload(messages: &[AiChatMessage], tools: &[AiToolSpec]) -> Value {
    let mut contents = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        let msg = &messages[i];
        match msg.role {
            AiChatRole::System => {
                i += 1;
            }
            AiChatRole::User => {
                contents.push(json!({
                    "role": "user",
                    "parts": [{ "text": msg.content }],
                }));
                i += 1;
            }
            AiChatRole::Assistant => {
                let mut parts = Vec::new();
                if !msg.content.is_empty() {
                    parts.push(json!({ "text": msg.content }));
                }
                for tc in &msg.tool_calls {
                    parts.push(json!({
                        "functionCall": {
                            "name": tc.name,
                            "args": tc.arguments,
                        }
                    }));
                }
                if !parts.is_empty() {
                    contents.push(json!({
                        "role": "model",
                        "parts": parts,
                    }));
                }
                i += 1;
            }
            AiChatRole::Tool => {
                // Gemini expects the results of one model turn in a single user
                // turn, with one response part per call.
                let mut parts = Vec::new();
                while i < messages.len() && messages[i].role == AiChatRole::Tool {
                    let tool_msg = &messages[i];
                    let tool_name = tool_msg
                        .name
                        .as_deref()
                        .or(tool_msg.tool_call_id.as_deref())
                        .unwrap_or("tool");
                    let response_value = match serde_json::from_str::<Value>(&tool_msg.content) {
                        Ok(Value::Object(map)) => Value::Object(map),
                        Ok(val) => json!({ "result": val }),
                        Err(_) => json!({ "content": tool_msg.content }),
                    };
                    parts.push(json!({
                        "functionResponse": {
                            "name": tool_name,
                            "response": response_value,
                        }
                    }));
                    i += 1;
                }
                contents.push(json!({
                    "role": "user",
                    "parts": parts,
                }));
            }
        }
    }

    let mut payload = serde_json::Map::new();
    if let Some(system_text) = collect_system_instruction(messages) {
        payload.insert(
            "systemInstruction".to_string(),
            json!({ "parts": [{ "text": system_text }] }),
        );
    }
    payload.insert("contents".to_string(), Value::Array(contents));
    if !tools.is_empty() {
        let decls: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                })
            })
            .collect();
        payload.insert(
            "tools".to_string(),
            json!([{ "functionDeclarations": decls }]),
        );
    }
    Value::Object(payload)
}

fn parse_gemini_response(body: &Value) -> Result<AiTurnResponse> {
    let candidate = body
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| {
            match body
                .get("promptFeedback")
                .and_then(|feedback| feedback.get("blockReason"))
                .and_then(Value::as_str)
            {
                Some(reason) => {
                    invalid_data(format!("Gemini blocked the prompt (blockReason: {reason})"))
                }
                None => invalid_data("Gemini response missing candidates[0]"),
            }
        })?;

    let finish_reason = candidate
        .get("finishReason")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let mut content = String::new();
    let mut tool_calls = Vec::new();
    if let Some(parts) = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
    {
        for (idx, part) in parts.iter().enumerate() {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                content.push_str(text);
            }
            if let Some(fc) = part.get("functionCall") {
                let name = fc
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid_data("Gemini functionCall missing name"))?
                    .to_string();
                let id = fc
                    .get("id")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("gemini-call-{idx}"));
                let arguments = tool_arguments(&name, fc.get("args"), finish_reason.as_deref())?;
                tool_calls.push(AiToolCall {
                    id,
                    name,
                    arguments,
                });
            }
        }
    }

    Ok(AiTurnResponse {
        content,
        tool_calls,
        finish_reason,
    })
}

fn build_anthropic_payload(
    settings: &AiProviderSettings,
    messages: &[AiChatMessage],
    tools: &[AiToolSpec],
) -> Value {
    let mut encoded_messages: Vec<Value> = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        let msg = &messages[i];
        match msg.role {
            AiChatRole::System => {
                i += 1;
            }
            AiChatRole::User => {
                encoded_messages.push(json!({
                    "role": "user",
                    "content": msg.content,
                }));
                i += 1;
            }
            AiChatRole::Assistant => {
                if msg.tool_calls.is_empty() {
                    encoded_messages.push(json!({
                        "role": "assistant",
                        "content": msg.content,
                    }));
                } else {
                    let mut blocks = Vec::new();
                    if !msg.content.is_empty() {
                        blocks.push(json!({
                            "type": "text",
                            "text": msg.content,
                        }));
                    }
                    for tc in &msg.tool_calls {
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": tc.id,
                            "name": tc.name,
                            "input": tc.arguments,
                        }));
                    }
                    encoded_messages.push(json!({
                        "role": "assistant",
                        "content": blocks,
                    }));
                }
                i += 1;
            }
            AiChatRole::Tool => {
                // Group consecutive tool results into a single user turn per Anthropic's schema.
                let mut blocks = Vec::new();
                while i < messages.len() && messages[i].role == AiChatRole::Tool {
                    let tool_msg = &messages[i];
                    blocks.push(json!({
                        "type": "tool_result",
                        "tool_use_id": tool_msg.tool_call_id.clone().unwrap_or_default(),
                        "content": tool_msg.content,
                    }));
                    i += 1;
                }
                encoded_messages.push(json!({
                    "role": "user",
                    "content": blocks,
                }));
            }
        }
    }

    let mut payload = serde_json::Map::new();
    payload.insert("model".to_string(), json!(settings.model.trim()));
    payload.insert("max_tokens".to_string(), json!(ANTHROPIC_MAX_TOKENS));
    if let Some(system_text) = collect_system_instruction(messages) {
        payload.insert("system".to_string(), json!(system_text));
    }
    payload.insert("messages".to_string(), Value::Array(encoded_messages));
    if !tools.is_empty() {
        let tool_defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                })
            })
            .collect();
        payload.insert("tools".to_string(), Value::Array(tool_defs));
    }
    Value::Object(payload)
}

fn parse_anthropic_response(body: &Value) -> Result<AiTurnResponse> {
    let finish_reason = body
        .get("stop_reason")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let blocks = body
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_data("Anthropic response missing content array"))?;

    let mut content = String::new();
    let mut tool_calls = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    content.push_str(text);
                }
            }
            Some("tool_use") => {
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid_data("Anthropic tool_use missing id"))?
                    .to_string();
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid_data("Anthropic tool_use missing name"))?
                    .to_string();
                let arguments =
                    tool_arguments(&name, block.get("input"), finish_reason.as_deref())?;
                tool_calls.push(AiToolCall {
                    id,
                    name,
                    arguments,
                });
            }
            _ => {}
        }
    }

    Ok(AiTurnResponse {
        content,
        tool_calls,
        finish_reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn pkce_s256_matches_rfc7636_appendix_b() {
        let octets: [u8; 32] = [
            116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212,
            37, 77, 105, 214, 191, 240, 91, 88, 5, 88, 83, 132, 141, 121,
        ];
        let verifier = base64url_encode(&octets);
        assert_eq!(verifier, "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");

        let pkce = PkceChallenge::from_verifier(verifier, "test-state");
        assert_eq!(pkce.method(), "S256");
        assert_eq!(
            pkce.code_challenge,
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert!(!pkce.code_challenge.contains('='));
    }

    #[test]
    fn pkce_generate_produces_valid_unpadded_lengths() {
        let first = PkceChallenge::generate().expect("generate pkce");
        let second = PkceChallenge::generate().expect("generate pkce");
        assert_eq!(first.code_verifier.len(), 43);
        assert_eq!(first.code_challenge.len(), 43);
        assert_eq!(first.state.len(), 32);
        assert_ne!(first.code_verifier, second.code_verifier);
        assert_ne!(first.state, second.state);
        assert!(!first.code_verifier.contains('='));
        assert!(!first.code_challenge.contains('='));
    }

    #[test]
    fn settings_and_secret_store_round_trip_json() {
        let mut settings = AiProviderSettings::default();
        assert_eq!(settings.provider, AiProviderKind::CodexCli);
        assert_eq!(settings.model, CODEX_CLI_DEFAULT_MODEL);
        assert_eq!(AiProviderKind::Ollama.default_model(), "gpt-oss:20b");
        assert_eq!(
            AiProviderKind::CustomOpenAiCompatible.default_model(),
            "gpt-oss-20b"
        );
        assert_eq!(
            request_timeout_for(AiProviderKind::Ollama),
            Duration::from_secs(180)
        );
        assert_eq!(
            request_timeout_for(AiProviderKind::CustomOpenAiCompatible),
            Duration::from_secs(180)
        );
        assert_eq!(settings.max_steps, 8);
        assert!(settings.confirm_destructive);

        settings.provider = AiProviderKind::OpenAiOAuth;
        settings.oauth_client_id = Some("app-client".to_string());
        let json_settings = serde_json::to_string(&settings).expect("serialize settings");
        let decoded_settings: AiProviderSettings =
            serde_json::from_str(&json_settings).expect("deserialize settings");
        assert_eq!(decoded_settings, settings);

        let mut store = AiSecretStore::default();
        store.set_api_key(AiProviderKind::GeminiApi, "AIza-test");
        store.set_oauth_token(
            AiProviderKind::OpenAiOAuth,
            OAuthTokenSet {
                access_token: "oa-access".to_string(),
                refresh_token: Some("oa-refresh".to_string()),
                expires_at_unix: Some(1_900_000_000),
                token_type: Some("Bearer".to_string()),
                account_label: Some("user@example.com".to_string()),
            },
        );
        assert_eq!(
            store.resolve_secret(AiProviderKind::GeminiApi),
            Some("AIza-test")
        );
        assert_eq!(
            store.resolve_secret(AiProviderKind::OpenAiOAuth),
            Some("oa-access")
        );

        let encoded = serde_json::to_string(&store).expect("serialize store");
        let decoded: AiSecretStore = serde_json::from_str(&encoded).expect("deserialize store");
        assert_eq!(decoded, store);
    }

    #[test]
    fn callback_parser_validates_state_and_errors() {
        assert_eq!(
            parse_callback_request_target("/favicon.ico", "expected-state"),
            CallbackOutcome::Ignore
        );
        assert_eq!(
            parse_callback_request_target(
                "/callback?code=auth%2F123&state=expected-state",
                "expected-state"
            ),
            CallbackOutcome::Code("auth/123".to_string())
        );
        assert!(matches!(
            parse_callback_request_target("/callback?code=abc&state=wrong", "expected-state"),
            CallbackOutcome::Rejected(msg) if msg.contains("state mismatch")
        ));
        assert!(matches!(
            parse_callback_request_target("/callback?code=abc", "expected-state"),
            CallbackOutcome::Rejected(msg) if msg.contains("missing CSRF state")
        ));
        assert!(matches!(
            parse_callback_request_target(
                "/callback?error=access_denied&error_description=User%20cancelled",
                "expected-state"
            ),
            CallbackOutcome::Rejected(msg) if msg.contains("User cancelled")
        ));
    }

    #[test]
    fn openai_payload_and_tool_call_round_trip() {
        let settings = AiProviderSettings {
            provider: AiProviderKind::OpenAiApi,
            model: "gpt-4.1-mini".to_string(),
            ..Default::default()
        };
        let tools = vec![AiToolSpec {
            name: "play_track".to_string(),
            description: "Play a track by video ID".to_string(),
            parameters: json!({
                "type": "object",
                "properties": { "video_id": { "type": "string" } },
                "required": ["video_id"]
            }),
        }];
        let messages = vec![
            AiChatMessage::system("Be concise."),
            AiChatMessage::user("Play track abc"),
            AiChatMessage::assistant_tool_calls(
                "",
                vec![AiToolCall {
                    id: "call_1".to_string(),
                    name: "play_track".to_string(),
                    arguments: json!({ "video_id": "abc" }),
                }],
            ),
            AiChatMessage::tool_result("call_1", "play_track", r#"{"ok":true}"#),
        ];

        let payload = build_openai_payload(&settings, &messages, &tools).expect("openai payload");
        assert_eq!(payload["model"], "gpt-4.1-mini");
        assert_eq!(payload["tools"][0]["function"]["name"], "play_track");
        assert_eq!(payload["messages"][2]["content"], Value::Null);
        assert_eq!(payload["messages"][2]["tool_calls"][0]["id"], "call_1");
        assert_eq!(payload["messages"][3]["tool_call_id"], "call_1");

        let raw_response = json!({
            "choices": [{
                "finish_reason": "tool_calls",
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_99",
                        "type": "function",
                        "function": {
                            "name": "play_track",
                            "arguments": "{\"video_id\":\"xyz\"}"
                        }
                    }]
                }
            }]
        });
        let turn = parse_openai_response(&raw_response).expect("parse openai");
        assert_eq!(turn.finish_reason.as_deref(), Some("tool_calls"));
        assert_eq!(turn.content, "");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "call_99");
        assert_eq!(turn.tool_calls[0].name, "play_track");
        assert_eq!(turn.tool_calls[0].arguments, json!({ "video_id": "xyz" }));
    }

    #[test]
    fn gemini_payload_and_tool_call_round_trip() {
        let tools = vec![AiToolSpec {
            name: "search_library".to_string(),
            description: "Search liked songs".to_string(),
            parameters: json!({
                "type": "object",
                "properties": { "query": { "type": "string" } }
            }),
        }];
        let messages = vec![
            AiChatMessage::system("Music DJ assistant."),
            AiChatMessage::user("Find jazz"),
            AiChatMessage::assistant_tool_calls(
                "",
                vec![AiToolCall {
                    id: "gemini-call-0".to_string(),
                    name: "search_library".to_string(),
                    arguments: json!({ "query": "jazz" }),
                }],
            ),
            AiChatMessage::tool_result("gemini-call-0", "search_library", r#"{"count":3}"#),
        ];

        let payload = build_gemini_payload(&messages, &tools);
        assert_eq!(
            payload["systemInstruction"]["parts"][0]["text"],
            "Music DJ assistant."
        );
        assert_eq!(
            payload["tools"][0]["functionDeclarations"][0]["name"],
            "search_library"
        );
        assert_eq!(
            payload["contents"][1]["parts"][0]["functionCall"]["name"],
            "search_library"
        );
        assert_eq!(
            payload["contents"][2]["parts"][0]["functionResponse"]["response"]["count"],
            3
        );

        let raw_response = json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [
                        { "text": "Queueing jazz. " },
                        {
                            "functionCall": {
                                "name": "search_library",
                                "args": { "query": "miles davis" }
                            }
                        }
                    ]
                }
            }]
        });
        let turn = parse_gemini_response(&raw_response).expect("parse gemini");
        assert_eq!(turn.content, "Queueing jazz. ");
        assert_eq!(turn.finish_reason.as_deref(), Some("STOP"));
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].name, "search_library");
        assert_eq!(
            turn.tool_calls[0].arguments,
            json!({ "query": "miles davis" })
        );
    }

    #[test]
    fn anthropic_payload_and_tool_call_round_trip() {
        let settings = AiProviderSettings {
            provider: AiProviderKind::AnthropicApi,
            model: "claude-sonnet-4-5".to_string(),
            ..Default::default()
        };
        let tools = vec![AiToolSpec {
            name: "pause".to_string(),
            description: "Pause playback".to_string(),
            parameters: json!({ "type": "object", "properties": {} }),
        }];
        let messages = vec![
            AiChatMessage::system("System prompt."),
            AiChatMessage::user("Pause now"),
            AiChatMessage::assistant_tool_calls(
                "Pausing.",
                vec![AiToolCall {
                    id: "toolu_1".to_string(),
                    name: "pause".to_string(),
                    arguments: json!({}),
                }],
            ),
            AiChatMessage::tool_result("toolu_1", "pause", "paused"),
        ];

        let payload = build_anthropic_payload(&settings, &messages, &tools);
        assert_eq!(payload["system"], "System prompt.");
        assert_eq!(payload["tools"][0]["input_schema"]["type"], "object");
        assert_eq!(payload["messages"][1]["content"][1]["type"], "tool_use");
        assert_eq!(
            payload["messages"][2]["content"][0]["tool_use_id"],
            "toolu_1"
        );

        let raw_response = json!({
            "stop_reason": "tool_use",
            "content": [
                { "type": "text", "text": "Calling tool." },
                {
                    "type": "tool_use",
                    "id": "toolu_abc",
                    "name": "pause",
                    "input": { "fade": true }
                }
            ]
        });
        let turn = parse_anthropic_response(&raw_response).expect("parse anthropic");
        assert_eq!(turn.finish_reason.as_deref(), Some("tool_use"));
        assert_eq!(turn.content, "Calling tool.");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "toolu_abc");
        assert_eq!(turn.tool_calls[0].name, "pause");
        assert_eq!(turn.tool_calls[0].arguments, json!({ "fade": true }));
    }

    #[tokio::test]
    async fn oauth_pkce_session_authorize_url_and_loopback_callback() {
        let settings = AiProviderSettings {
            provider: AiProviderKind::OpenAiOAuth,
            oauth_client_id: Some("cid-123".to_string()),
            ..Default::default()
        };
        let session = OAuthPkceSession::start(&settings)
            .await
            .expect("start oauth session");
        assert!(
            session
                .authorize_url
                .starts_with(OPENAI_OAUTH_AUTHORIZE_URL)
        );
        assert!(session.authorize_url.contains("code_challenge_method=S256"));
        assert!(session.authorize_url.contains("client_id=cid-123"));

        let callback_url = format!(
            "{}?code=code-xyz&state={}",
            session.redirect_uri,
            urlencoding::encode(&session.pkce.state)
        );
        let http = reqwest::Client::new();
        let browser_task = tokio::spawn({
            let http = http.clone();
            async move { http.get(&callback_url).send().await }
        });

        let code = session
            .wait_for_callback(Duration::from_secs(5))
            .await
            .expect("wait callback");
        assert_eq!(code, "code-xyz");

        let browser_resp = browser_task
            .await
            .expect("join browser task")
            .expect("browser GET callback");
        assert_eq!(browser_resp.status(), 200);
        let html = browser_resp.text().await.expect("callback html");
        assert!(html.contains("close this browser tab"));

        assert_eq!(session.token_url, OPENAI_OAUTH_TOKEN_URL);
    }

    #[tokio::test]
    async fn oauth_rejects_custom_endpoints_before_authorization_or_refresh() {
        for (provider, authorize, token) in [
            (
                AiProviderKind::OpenAiOAuth,
                OPENAI_OAUTH_AUTHORIZE_URL,
                OPENAI_OAUTH_TOKEN_URL,
            ),
            (
                AiProviderKind::OpenRouter,
                OPENROUTER_OAUTH_AUTHORIZE_URL,
                OPENROUTER_OAUTH_TOKEN_URL,
            ),
            (
                AiProviderKind::CodexCli,
                OPENAI_OAUTH_AUTHORIZE_URL,
                OPENAI_OAUTH_TOKEN_URL,
            ),
        ] {
            let mut settings = AiProviderSettings {
                provider,
                oauth_client_id: Some("fixture-client".into()),
                oauth_authorize_url: Some(authorize.into()),
                oauth_token_url: Some(token.into()),
                ..Default::default()
            };
            validate_ai_oauth_urls(&settings).unwrap();
            for (field, auth, token) in [
                (
                    "oauth_authorize_url",
                    "https://example.invalid/authorize",
                    token,
                ),
                (
                    "oauth_token_url",
                    authorize,
                    "https://example.invalid/token",
                ),
            ] {
                settings.oauth_authorize_url = Some(auth.into());
                settings.oauth_token_url = Some(token.into());
                let Err(error) = OAuthPkceSession::start(&settings).await else {
                    panic!("{provider:?} accepted a custom {field}");
                };
                assert!(error.to_string().contains(field));
                let error = refresh_oauth_token(&settings, "fixture-refresh")
                    .await
                    .unwrap_err();
                assert!(error.to_string().contains(field));
            }
        }
    }

    #[tokio::test]
    async fn oauth_openrouter_authorize_url_and_loopback_rejects_bad_state() {
        let settings = AiProviderSettings {
            provider: AiProviderKind::OpenRouter,
            ..Default::default()
        };
        let session = OAuthPkceSession::start(&settings)
            .await
            .expect("start openrouter session");
        assert!(
            session
                .authorize_url
                .starts_with(OPENROUTER_OAUTH_AUTHORIZE_URL)
        );
        assert!(session.authorize_url.contains("callback_url="));
        assert!(session.authorize_url.contains("code_challenge_method=S256"));

        let bad_callback = format!("{}?code=c&state=tampered", session.redirect_uri);
        let http = reqwest::Client::new();
        let browser_task = tokio::spawn(async move { http.get(&bad_callback).send().await });

        let err = session
            .wait_for_callback(Duration::from_secs(5))
            .await
            .expect_err("mismatched state must error");
        assert!(err.to_string().contains("CSRF state mismatch"));

        let resp = browser_task
            .await
            .expect("join")
            .expect("callback error response");
        assert_eq!(resp.status(), 400);
    }

    #[tokio::test]
    async fn ai_client_pins_official_api_urls_and_supports_custom_openai_protocol() {
        let mock_base = testutil::spawn(vec![(
            200,
            r#"{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"hi from custom provider"}}]}"#.to_string(),
        )]);
        let client = AiClient::new(reqwest::Client::new());
        let msgs = [AiChatMessage::user("hello")];

        for provider in [
            AiProviderKind::OpenAiOAuth,
            AiProviderKind::OpenRouter,
            AiProviderKind::GeminiApi,
            AiProviderKind::AnthropicApi,
        ] {
            let settings = AiProviderSettings {
                provider,
                model: provider.default_model().into(),
                base_url: Some(mock_base.clone()),
                ..Default::default()
            };
            let error = client
                .chat_with_tools(&settings, Some("fixture-key"), &msgs, &[])
                .await
                .unwrap_err();
            assert!(error.to_string().contains("official HTTPS endpoint"));
        }

        let settings = AiProviderSettings {
            provider: AiProviderKind::CustomOpenAiCompatible,
            base_url: Some(format!("{mock_base}/v1")),
            ..Default::default()
        };
        let result = client
            .chat_with_tools(&settings, Some("fixture-key"), &msgs, &[])
            .await
            .unwrap();
        assert_eq!(result.content, "hi from custom provider");
    }

    #[test]
    fn provider_kind_serde_matches_key_and_accepts_legacy_aliases() {
        let all = [
            AiProviderKind::CodexCli,
            AiProviderKind::OpenAiOAuth,
            AiProviderKind::OpenAiApi,
            AiProviderKind::OpenRouter,
            AiProviderKind::GeminiApi,
            AiProviderKind::AnthropicApi,
            AiProviderKind::Ollama,
            AiProviderKind::CustomOpenAiCompatible,
        ];

        for kind in all {
            let serialized = serde_json::to_string(&kind).expect("serialize provider kind");
            assert_eq!(serialized, format!("\"{}\"", kind.key()));
            let roundtrip: AiProviderKind =
                serde_json::from_str(&serialized).expect("deserialize canonical key");
            assert_eq!(roundtrip, kind);
            assert_eq!(AiProviderKind::parse_loose(kind.key()), Some(kind));
        }

        let aliases = [
            ("codex", AiProviderKind::CodexCli),
            ("open_ai_o_auth", AiProviderKind::OpenAiOAuth),
            ("open_ai_api", AiProviderKind::OpenAiApi),
            ("open_router", AiProviderKind::OpenRouter),
            (
                "custom_open_ai_compatible",
                AiProviderKind::CustomOpenAiCompatible,
            ),
        ];
        for (alias, expected) in aliases {
            let deserialized: AiProviderKind =
                serde_json::from_str(&format!("\"{alias}\"")).expect("deserialize legacy alias");
            assert_eq!(deserialized, expected);
            assert_eq!(AiProviderKind::parse_loose(alias), Some(expected));
        }

        assert_eq!(
            AiProviderKind::parse_loose("  codex-cli "),
            Some(AiProviderKind::CodexCli)
        );
        assert_eq!(
            AiProviderKind::parse_loose("  OpenAI-OAuth "),
            Some(AiProviderKind::OpenAiOAuth)
        );
        assert_eq!(
            AiProviderKind::parse_loose("CUSTOM-OPENAI-COMPATIBLE"),
            Some(AiProviderKind::CustomOpenAiCompatible)
        );
        assert_eq!(
            AiProviderKind::parse_loose("gemini-api"),
            Some(AiProviderKind::GeminiApi)
        );
        assert_eq!(AiProviderKind::parse_loose("unknown-provider"), None);
    }
}

#[cfg(test)]
mod loopback;
#[cfg(test)]
mod provider_tests;
