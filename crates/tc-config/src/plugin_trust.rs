//! Plugin signing and provenance for the `plugin-trust` Labs feature.
//!
//! The module is static and read-only with respect to plugins: it hashes a
//! plugin directory, creates and verifies Ed25519 signatures over the manifest
//! digest, and records explicit trust-on-first-use decisions under
//! `.truecode/plugin-trust.json`. It never executes hooks, MCP servers or other
//! plugin code, and a valid signature never grants permissions.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_FILES: usize = 1_000;
const MAX_BYTES: u64 = 20 * 1024 * 1024;
const SIGNATURE_FILE: &str = "plugin-signature.json";
const TRUST_FILE: &str = "plugin-trust.json";
const TRUST_SCHEMA: u32 = 1;

/// Result of checking a plugin signature on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSignature {
    /// Plugin name from the signature file.
    pub plugin: String,
    /// Digest that was signed.
    pub digest: String,
    /// Ed25519 public key as lowercase hex.
    pub public_key: String,
    /// Optional pinned source URL or identifier.
    pub source: Option<String>,
}

/// Why a plugin is or is not trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    /// Signed by a key already recorded for this plugin, with matching digest
    /// and source.
    Valid,
    /// No signature file exists.
    Unsigned,
    /// The files changed after signing, or the recorded digest differs.
    DigestMismatch,
    /// Signature is valid, but the public key is not in the trust store.
    UnknownKey,
    /// The signature bytes or public key are malformed or forged.
    InvalidSignature,
    /// The plugin source differs from the pinned source in the trust store.
    SourceMismatch,
}

/// Report for one plugin verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginTrustReport {
    /// Plugin name.
    pub plugin: String,
    /// Current manifest digest.
    pub digest: String,
    /// Signature state.
    pub status: SignatureStatus,
    /// Whether the plugin may be used under the current trust decision.
    pub allowed: bool,
    /// Whether the user must explicitly confirm trust or acceptance.
    pub requires_confirmation: bool,
    /// Human-readable warning or explanation.
    pub warning: String,
}

/// One trusted plugin entry in the project trust store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedPlugin {
    /// Trusted Ed25519 public key (empty for an explicitly accepted unsigned plugin).
    pub public_key: String,
    /// Digest of the trusted contents.
    pub digest: String,
    /// Optional pinned source.
    #[serde(default)]
    pub source: Option<String>,
    /// When this entry was first or last trusted.
    pub first_seen: String,
    /// Whether this entry records an unsigned acceptance.
    #[serde(default)]
    pub unsigned: bool,
}

/// Project-local trust store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginTrustStore {
    /// Schema version.
    pub schema: u32,
    /// Trusted plugins by name.
    pub plugins: BTreeMap<String, TrustedPlugin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignatureFile {
    schema: u32,
    plugin: String,
    digest: String,
    public_key: String,
    signature: String,
    #[serde(default)]
    source: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ManifestName {
    name: String,
}

fn manifest_path(dir: &Path) -> Option<PathBuf> {
    let native = dir.join("plugin.json");
    if native.is_file() {
        return Some(native);
    }
    let compat = dir.join(".claude-plugin").join("plugin.json");
    if compat.is_file() {
        return Some(compat);
    }
    None
}

fn relative_path(base: &Path, path: &Path) -> Result<String, String> {
    let relative = path
        .strip_prefix(base)
        .map_err(|_| format!("path {} is outside {}", path.display(), base.display()))?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return Err(format!("unsafe plugin path {}", path.display())),
        }
    }
    Ok(parts.join("/"))
}

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let read = std::fs::read_dir(dir)
        .map_err(|err| format!("cannot read plugin directory {}: {err}", dir.display()))?;
    let mut entries: Vec<_> = read
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("cannot list {}: {err}", dir.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let file_type =
            entry.file_type().map_err(|err| format!("cannot inspect {}: {err}", path.display()))?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if file_type.is_dir() {
            if matches!(name.as_ref(), ".git" | "target" | "node_modules") {
                continue;
            }
            collect_files(base, &path, out)?;
        } else if file_type.is_file() {
            let relative = relative_path(base, &path)?;
            if relative == SIGNATURE_FILE {
                continue;
            }
            out.push((relative, path));
            if out.len() > MAX_FILES {
                return Err(format!("plugin has more than {MAX_FILES} files; refusing to hash"));
            }
        }
    }
    Ok(())
}

/// Computes the deterministic SHA-256 digest of the plugin manifest and files.
///
/// The signature file itself is excluded so signing does not change the digest.
pub fn manifest_digest(dir: &Path) -> Result<String, String> {
    let manifest = manifest_path(dir).ok_or_else(|| {
        format!("{} has no plugin.json or .claude-plugin/plugin.json", dir.display())
    })?;
    let _ = relative_path(dir, &manifest)?;
    let mut files = Vec::new();
    collect_files(dir, dir, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    if !files
        .iter()
        .any(|(relative, _)| relative == "plugin.json" || relative == ".claude-plugin/plugin.json")
    {
        return Err("plugin manifest was not included in the digest".to_owned());
    }
    let mut total: u64 = 0;
    let mut hasher = Sha256::new();
    hasher.update(b"truecode-plugin-manifest-v1\0");
    for (relative, path) in &files {
        let bytes =
            std::fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        total = total.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if total > MAX_BYTES {
            return Err(format!(
                "plugin is larger than {} MiB; refusing to hash",
                MAX_BYTES / (1024 * 1024)
            ));
        }
        hasher.update((relative.len() as u64).to_le_bytes());
        hasher.update(relative.as_bytes());
        hasher.update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hex_encode(&hasher.finalize()))
}

/// Generates a new random Ed25519 signing key as 64 lowercase hex characters.
#[must_use]
pub fn generate_signing_key() -> String {
    let mut seed = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut seed);
    hex_encode(&seed)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn hex_decode(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return Err("hex value has an odd length".to_owned());
    }
    let mut bytes = Vec::with_capacity(text.len() / 2);
    let raw = text.as_bytes();
    for index in (0..raw.len()).step_by(2) {
        let high = hex_digit(raw[index])?;
        let low = hex_digit(raw[index + 1])?;
        bytes.push((high << 4) | low);
    }
    Ok(bytes)
}

fn hex_digit(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("hex value contains a non-hex character".to_owned()),
    }
}

fn signing_key(text: &str) -> Result<SigningKey, String> {
    let bytes = hex_decode(text)?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "signing key must be 64 hex characters (32 bytes)".to_owned())?;
    Ok(SigningKey::from_bytes(&seed))
}

fn verifying_key(text: &str) -> Result<VerifyingKey, String> {
    let bytes = hex_decode(text)?;
    let key: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "public key must be 64 hex characters (32 bytes)".to_owned())?;
    VerifyingKey::from_bytes(&key).map_err(|err| format!("invalid public key: {err}"))
}

fn manifest_name(dir: &Path) -> String {
    let name = manifest_path(dir)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str::<ManifestName>(&raw).ok())
        .map(|manifest| manifest.name.trim().to_owned())
        .filter(|name| !name.is_empty());
    name.unwrap_or_else(|| {
        dir.file_name().and_then(|name| name.to_str()).unwrap_or("plugin").to_owned()
    })
}

fn source_pin(dir: &Path) -> Option<String> {
    let path = dir.join("plugin-source.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("source")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|source| !source.is_empty())
        .map(str::to_owned)
}

/// Writes a signature file for the current contents of a plugin directory.
pub fn sign_plugin(
    dir: &Path,
    signing_key_hex: &str,
    source: Option<&str>,
) -> Result<PathBuf, String> {
    let key = signing_key(signing_key_hex)?;
    let digest = manifest_digest(dir)?;
    let digest_bytes = hex_decode(&digest)?;
    let signature = key.sign(&digest_bytes);
    let file = SignatureFile {
        schema: TRUST_SCHEMA,
        plugin: manifest_name(dir),
        digest,
        public_key: hex_encode(key.verifying_key().as_bytes()),
        signature: hex_encode(&signature.to_bytes()),
        source: source.map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned),
    };
    let path = dir.join(SIGNATURE_FILE);
    let mut text = serde_json::to_string_pretty(&file)
        .map_err(|err| format!("cannot encode signature: {err}"))?;
    text.push('\n');
    std::fs::write(&path, text).map_err(|err| format!("cannot write {}: {err}", path.display()))?;
    Ok(path)
}

fn read_signature(dir: &Path) -> Result<Option<SignatureFile>, String> {
    let path = dir.join(SIGNATURE_FILE);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let file: SignatureFile = serde_json::from_str(&raw)
        .map_err(|err| format!("{} is invalid: {err}", path.display()))?;
    if file.schema != TRUST_SCHEMA {
        return Err(format!("unsupported plugin signature schema {}", file.schema));
    }
    if file.plugin.trim().is_empty() {
        return Err("plugin signature has no plugin name".to_owned());
    }
    Ok(Some(file))
}

/// Verifies the cryptographic signature and checks that it covers the current files.
///
/// Returns `Ok(None)` when the plugin is unsigned. A signature over a different
/// digest (files changed after signing) or an invalid signature is an error.
pub fn verify_signature(dir: &Path) -> Result<Option<VerifiedSignature>, String> {
    let Some(file) = read_signature(dir)? else {
        return Ok(None);
    };
    if file.plugin != manifest_name(dir) {
        return Err(format!(
            "signature names plugin `{}` but manifest names `{}`",
            file.plugin,
            manifest_name(dir)
        ));
    }
    let digest = manifest_digest(dir)?;
    if file.digest != digest {
        return Err("plugin files changed after signing (digest mismatch)".to_owned());
    }
    let key = verifying_key(&file.public_key)?;
    let signature_bytes = hex_decode(&file.signature)?;
    let signature_array: [u8; 64] = signature_bytes
        .try_into()
        .map_err(|_| "signature must be 128 hex characters (64 bytes)".to_owned())?;
    let signature = Signature::from_bytes(&signature_array);
    let digest_bytes = hex_decode(&file.digest)?;
    key.verify_strict(&digest_bytes, &signature)
        .map_err(|err| format!("plugin signature is invalid: {err}"))?;
    Ok(Some(VerifiedSignature {
        plugin: file.plugin,
        digest: file.digest,
        public_key: file.public_key,
        source: file.source,
    }))
}

fn trust_path(root: &Path) -> PathBuf {
    root.join(crate::PROJECT_DIR).join(TRUST_FILE)
}

/// Loads the project plugin trust store. A missing file is an empty store.
pub fn load_trust_store(root: &Path) -> Result<PluginTrustStore, String> {
    let path = trust_path(root);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PluginTrustStore { schema: TRUST_SCHEMA, plugins: BTreeMap::new() });
        }
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let mut store: PluginTrustStore = serde_json::from_str(&raw)
        .map_err(|err| format!("{} is invalid: {err}", path.display()))?;
    if store.schema == 0 {
        store.schema = TRUST_SCHEMA;
    }
    if store.schema != TRUST_SCHEMA {
        return Err(format!("unsupported plugin trust schema {}", store.schema));
    }
    Ok(store)
}

/// Saves the trust store atomically under `.truecode/plugin-trust.json`.
pub fn save_trust_store(root: &Path, store: &PluginTrustStore) -> Result<PathBuf, String> {
    let path = trust_path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(store)
        .map_err(|err| format!("cannot encode trust store: {err}"))?;
    text.push('\n');
    let temp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&temp, text).map_err(|err| format!("cannot write {}: {err}", temp.display()))?;
    if let Err(err) = std::fs::rename(&temp, &path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("cannot replace {}: {err}", path.display()));
    }
    Ok(path)
}

fn current_source(dir: &Path, signature: Option<&VerifiedSignature>) -> Option<String> {
    signature.and_then(|sig| sig.source.clone()).or_else(|| source_pin(dir))
}

fn evaluate(root: &Path, dir: &Path, plugin_name: &str) -> Result<PluginTrustReport, String> {
    let digest = manifest_digest(dir)?;
    let store = load_trust_store(root)?;
    let trusted = store.plugins.get(plugin_name);
    let signature_result = verify_signature(dir);
    let (signature, signature_error) = match signature_result {
        Ok(signature) => (signature, None),
        Err(err) => (None, Some(err)),
    };

    if let Some(err) = signature_error {
        let status = if err.contains("digest mismatch") || err.contains("changed after signing") {
            SignatureStatus::DigestMismatch
        } else {
            SignatureStatus::InvalidSignature
        };
        return Ok(PluginTrustReport {
            plugin: plugin_name.to_owned(),
            digest,
            status,
            allowed: false,
            requires_confirmation: true,
            warning: format!(
                "Plugin `{plugin_name}` cannot be trusted: {err}. Fix or re-sign the plugin; this state cannot be accepted."
            ),
        });
    }

    if let Some(sig) = signature {
        let source = current_source(dir, Some(&sig));
        let (status, warning) = match trusted {
            None => (
                SignatureStatus::UnknownKey,
                format!(
                    "Plugin `{plugin_name}` is signed by an unknown key. Review it, then run `truecode plugins trust {plugin_name}` to pin this key and digest."
                ),
            ),
            Some(entry) if entry.unsigned || entry.public_key != sig.public_key => (
                SignatureStatus::UnknownKey,
                format!(
                    "Plugin `{plugin_name}` is signed by a different key than the trusted one. Review it and re-trust explicitly if expected."
                ),
            ),
            Some(entry) if entry.digest != sig.digest => (
                SignatureStatus::DigestMismatch,
                format!(
                    "Plugin `{plugin_name}` changed since it was trusted. Review the changes and re-trust explicitly."
                ),
            ),
            Some(entry) if entry.source.is_some() && entry.source != source => (
                SignatureStatus::SourceMismatch,
                format!(
                    "Plugin `{plugin_name}` source does not match the pinned source. Review it and re-trust explicitly if expected."
                ),
            ),
            Some(_) => (SignatureStatus::Valid, String::new()),
        };
        let allowed = status == SignatureStatus::Valid;
        return Ok(PluginTrustReport {
            plugin: plugin_name.to_owned(),
            digest,
            status,
            allowed,
            requires_confirmation: !allowed,
            warning,
        });
    }

    let source = current_source(dir, None);
    let stored_unsigned_matches = trusted.is_some_and(|entry| {
        entry.unsigned
            && entry.digest == digest
            && entry.public_key.is_empty()
            && (entry.source.is_none() || entry.source == source)
    });
    let allowed = stored_unsigned_matches;
    Ok(PluginTrustReport {
        plugin: plugin_name.to_owned(),
        digest,
        status: SignatureStatus::Unsigned,
        allowed,
        requires_confirmation: !allowed,
        warning: format!(
            "Plugin `{plugin_name}` is unsigned. Unsigned plugins run hooks and MCP servers with your privileges; a signature would not replace approvals or permissions either."
        ),
    })
}

/// Verifies a plugin against the project trust store without changing it.
///
/// `accept_unsigned` only controls whether an unsigned plugin is reported as
/// allowed; it never records trust. Use [`trust_plugin`] for an explicit decision.
pub fn verify_plugin(
    root: &Path,
    plugin_dir: &Path,
    plugin_name: &str,
    accept_unsigned: bool,
) -> Result<PluginTrustReport, String> {
    let mut report = evaluate(root, plugin_dir, plugin_name)?;
    if report.status == SignatureStatus::Unsigned && accept_unsigned && !report.allowed {
        report.allowed = true;
        report.requires_confirmation = false;
        report.warning.push_str(
            " This run explicitly accepts the unsigned plugin, but no project trust entry was written.",
        );
    }
    Ok(report)
}

/// Explicitly records trust for a plugin (trust-on-first-use) after review.
///
/// Unsigned plugins require `accept_unsigned = true` and produce a warning in the
/// report. A tampered or invalid signature is refused; a validly signed update
/// may be re-trusted by calling this function.
pub fn trust_plugin(
    root: &Path,
    plugin_dir: &Path,
    plugin_name: &str,
    accept_unsigned: bool,
) -> Result<PluginTrustReport, String> {
    let digest = manifest_digest(plugin_dir)?;
    let store = load_trust_store(root)?;
    let now = chrono::Utc::now().to_rfc3339();
    let signature = verify_signature(plugin_dir)?;
    let (entry, report) = if let Some(sig) = signature {
        let source = current_source(plugin_dir, Some(&sig));
        let entry = TrustedPlugin {
            public_key: sig.public_key.clone(),
            digest: digest.clone(),
            source,
            first_seen: now,
            unsigned: false,
        };
        let warning = if store.plugins.get(plugin_name).is_some_and(|old| {
            old.unsigned
                || old.public_key != entry.public_key
                || old.digest != entry.digest
                || old.source != entry.source
        }) {
            format!(
                "Plugin `{plugin_name}` trust was updated. Signatures never replace approvals, permission rules or secret redaction."
            )
        } else {
            String::new()
        };
        (
            entry,
            PluginTrustReport {
                plugin: plugin_name.to_owned(),
                digest: digest.clone(),
                status: SignatureStatus::Valid,
                allowed: true,
                requires_confirmation: false,
                warning,
            },
        )
    } else {
        if !accept_unsigned {
            return Err(format!(
                "plugin `{plugin_name}` is unsigned — pass explicit acceptance (accept_unsigned) to trust it"
            ));
        }
        let source = current_source(plugin_dir, None);
        let entry = TrustedPlugin {
            public_key: String::new(),
            digest: digest.clone(),
            source,
            first_seen: now,
            unsigned: true,
        };
        (
            entry,
            PluginTrustReport {
                plugin: plugin_name.to_owned(),
                digest: digest.clone(),
                status: SignatureStatus::Unsigned,
                allowed: true,
                requires_confirmation: false,
                warning: format!(
                    "Plugin `{plugin_name}` is unsigned and was explicitly accepted. Unsigned plugins run with your privileges and can execute hooks or MCP servers; signatures would not bypass permissions either. Re-trust is required after it changes."
                ),
            },
        )
    };

    let mut updated = store;
    updated.schema = TRUST_SCHEMA;
    updated.plugins.insert(plugin_name.to_owned(), entry);
    save_trust_store(root, &updated)?;
    Ok(report)
}

fn project_plugin_dirs(root: &Path) -> Vec<(String, PathBuf)> {
    let mut plugins = Vec::new();
    for base in
        [root.join(crate::PROJECT_DIR).join("plugins"), root.join(".claude").join("plugins")]
    {
        let Ok(read) = std::fs::read_dir(base) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = read
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && manifest_path(path).is_some())
            .collect();
        dirs.sort();
        for dir in dirs {
            let name =
                dir.file_name().and_then(|name| name.to_str()).unwrap_or("plugin").to_owned();
            plugins.push((name, dir));
        }
    }
    plugins
}

/// Lists project plugins and their static trust status without executing anything.
#[must_use]
pub fn plugin_trust_report(root: &Path) -> String {
    let plugins = project_plugin_dirs(root);
    let mut out =
        String::from("Plugin signing and provenance (read-only, never executes plugin code)\n");
    out.push_str(
        "Signatures prove which key signed a manifest digest. They never replace approvals, permission rules, workspace boundaries or secret redaction.\n",
    );
    if plugins.is_empty() {
        out.push_str("\nNo project plugins found under .truecode/plugins or .claude/plugins.\n");
        return out;
    }
    for (name, dir) in plugins {
        match verify_plugin(root, &dir, &name, false) {
            Ok(report) => {
                let state = if report.allowed {
                    "trusted"
                } else if report.requires_confirmation {
                    "needs explicit trust"
                } else {
                    "allowed"
                };
                let _ = writeln!(
                    out,
                    "\n- {name}: {state} ({:?}), digest {}",
                    report.status,
                    &report.digest[..report.digest.len().min(12)]
                );
                if !report.warning.is_empty() {
                    let _ = writeln!(out, "    {}", report.warning);
                }
            }
            Err(err) => {
                let _ = writeln!(out, "\n- {name}: error — {err}");
            }
        }
    }
    out.push_str(
        "\nManage trust explicitly with `truecode plugins trust <name> [--accept-unsigned]`; signing uses `truecode plugins sign <name> --key-file <file>`.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin_dir(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(crate::PROJECT_DIR).join("plugins").join(name);
        std::fs::create_dir_all(dir.join("commands")).expect("create plugin dir");
        std::fs::write(
            dir.join("plugin.json"),
            format!(r#"{{"name":"{name}","version":"1.0.0","description":"Test plugin"}}"#),
        )
        .expect("write manifest");
        std::fs::write(
            dir.join("commands").join("hello.md"),
            "---\ndescription: Hi\n---\nHello.\n",
        )
        .expect("write command");
        dir
    }

    #[test]
    fn sign_verify_and_trust_roundtrip() {
        let temp = tempfile::tempdir().expect("temp");
        let root = temp.path();
        let dir = plugin_dir(root, "demo");
        let key = generate_signing_key();
        let before = manifest_digest(&dir).expect("digest");
        let sig_path = sign_plugin(&dir, &key, Some("https://example.com/demo.git")).expect("sign");
        assert!(sig_path.ends_with(SIGNATURE_FILE));
        assert_eq!(manifest_digest(&dir).expect("digest after signing"), before);

        let verified = verify_signature(&dir).expect("verify").expect("signed");
        assert_eq!(verified.plugin, "demo");
        assert_eq!(verified.digest, before);
        assert_eq!(verified.source.as_deref(), Some("https://example.com/demo.git"));

        let untrusted = verify_plugin(root, &dir, "demo", false).expect("verify plugin");
        assert_eq!(untrusted.status, SignatureStatus::UnknownKey);
        assert!(!untrusted.allowed);
        assert!(untrusted.requires_confirmation);

        let trusted = trust_plugin(root, &dir, "demo", false).expect("trust");
        assert_eq!(trusted.status, SignatureStatus::Valid);
        assert!(trusted.allowed);

        let verified = verify_plugin(root, &dir, "demo", false).expect("verify trusted");
        assert_eq!(verified.status, SignatureStatus::Valid);
        assert!(verified.allowed);
        assert!(!verified.requires_confirmation);

        let text = plugin_trust_report(root);
        assert!(text.contains("demo"));
        assert!(text.contains("trusted"));
    }

    #[test]
    fn tampering_after_signing_is_refused_and_cannot_be_trusted() {
        let temp = tempfile::tempdir().expect("temp");
        let root = temp.path();
        let dir = plugin_dir(root, "demo");
        sign_plugin(&dir, &generate_signing_key(), None).expect("sign");
        std::fs::write(dir.join("commands").join("hello.md"), "tampered\n").expect("tamper");

        let report = verify_plugin(root, &dir, "demo", false).expect("report");
        assert_eq!(report.status, SignatureStatus::DigestMismatch);
        assert!(!report.allowed);
        assert!(report.requires_confirmation);

        let err = trust_plugin(root, &dir, "demo", true).expect_err("tampered must be refused");
        assert!(
            err.contains("changed after signing") || err.contains("digest"),
            "unexpected: {err}"
        );
        assert!(verify_signature(&dir).is_err());
    }

    #[test]
    fn a_modified_plugin_requires_retrust_and_changed_source_is_flagged() {
        let temp = tempfile::tempdir().expect("temp");
        let root = temp.path();
        let dir = plugin_dir(root, "demo");
        let key = generate_signing_key();
        sign_plugin(&dir, &key, Some("https://example.com/a.git")).expect("sign");
        trust_plugin(root, &dir, "demo", false).expect("trust");

        sign_plugin(&dir, &key, Some("https://example.com/b.git")).expect("resign source");
        let report = verify_plugin(root, &dir, "demo", false).expect("verify");
        assert_eq!(report.status, SignatureStatus::SourceMismatch);
        assert!(!report.allowed);

        std::fs::write(
            dir.join("plugin.json"),
            r#"{"name":"demo","version":"1.0.1","description":"Changed"}"#,
        )
        .expect("change manifest");
        let report = verify_plugin(root, &dir, "demo", false).expect("verify");
        assert_eq!(report.status, SignatureStatus::DigestMismatch);

        let err = trust_plugin(root, &dir, "demo", true).expect_err("must re-sign first");
        assert!(err.contains("changed") || err.contains("digest"));

        sign_plugin(&dir, &key, Some("https://example.com/b.git")).expect("resign");
        let report = trust_plugin(root, &dir, "demo", false).expect("explicit retrust");
        assert_eq!(report.status, SignatureStatus::Valid);
        assert!(report.allowed);
    }

    #[test]
    fn a_different_key_is_unknown_until_explicitly_retrusted() {
        let temp = tempfile::tempdir().expect("temp");
        let root = temp.path();
        let dir = plugin_dir(root, "demo");
        sign_plugin(&dir, &generate_signing_key(), None).expect("sign");
        trust_plugin(root, &dir, "demo", false).expect("trust");

        sign_plugin(&dir, &generate_signing_key(), None).expect("new key");
        let report = verify_plugin(root, &dir, "demo", false).expect("verify");
        assert_eq!(report.status, SignatureStatus::UnknownKey);
        assert!(!report.allowed);
        assert!(report.requires_confirmation);
    }

    #[test]
    fn unsigned_plugins_need_explicit_acceptance_and_change_requires_retrust() {
        let temp = tempfile::tempdir().expect("temp");
        let root = temp.path();
        let dir = plugin_dir(root, "plain");

        let report = verify_plugin(root, &dir, "plain", false).expect("verify");
        assert_eq!(report.status, SignatureStatus::Unsigned);
        assert!(!report.allowed);
        assert!(report.warning.contains("unsigned"));

        let err = trust_plugin(root, &dir, "plain", false).expect_err("needs acceptance");
        assert!(err.contains("unsigned"), "unexpected: {err}");

        let accepted = verify_plugin(root, &dir, "plain", true).expect("accept run");
        assert!(accepted.allowed);
        assert!(accepted.warning.contains("unsigned"));

        let trusted = trust_plugin(root, &dir, "plain", true).expect("trust unsigned");
        assert_eq!(trusted.status, SignatureStatus::Unsigned);
        assert!(trusted.allowed);
        assert!(trusted.warning.contains("unsigned"));

        let again = verify_plugin(root, &dir, "plain", false).expect("verify stored");
        assert!(again.allowed);
        assert_eq!(again.status, SignatureStatus::Unsigned);

        std::fs::write(dir.join("commands").join("hello.md"), "changed\n").expect("change");
        let changed = verify_plugin(root, &dir, "plain", false).expect("verify changed");
        assert!(!changed.allowed);
        assert!(changed.requires_confirmation);
    }

    #[test]
    fn signature_file_is_excluded_and_invalid_signatures_are_reported() {
        let temp = tempfile::tempdir().expect("temp");
        let root = temp.path();
        let dir = plugin_dir(root, "demo");
        let digest = manifest_digest(&dir).expect("digest");
        let fake = format!(
            r#"{{"schema":1,"plugin":"demo","digest":"{digest}","public_key":"00","signature":"00"}}"#
        );
        std::fs::write(dir.join(SIGNATURE_FILE), fake).expect("fake signature");
        assert_eq!(manifest_digest(&dir).expect("digest"), digest);

        let report = verify_plugin(root, &dir, "demo", false).expect("report");
        assert_eq!(report.status, SignatureStatus::InvalidSignature);
        assert!(!report.allowed);
        assert!(trust_plugin(root, &dir, "demo", true).is_err());
    }

    #[test]
    fn missing_manifest_and_invalid_keys_are_errors() {
        let temp = tempfile::tempdir().expect("temp");
        assert!(manifest_digest(temp.path()).is_err());
        assert!(sign_plugin(temp.path(), "not-hex", None).is_err());
        let dir = plugin_dir(temp.path(), "demo");
        assert!(sign_plugin(&dir, "ab", None).is_err());
        assert!(verify_signature(&dir).expect("unsigned").is_none());
    }
}
