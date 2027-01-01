//! Deployment detection and planning.
//!
//! The tool is deliberately conservative: detection and planning only read
//! project files and never contact a provider or spawn a process. Running a
//! deployment executes one fixed provider CLI command, requires an explicit
//! `dry_run: false`, and is previewed as a high-risk action so the normal
//! approval flow sees it first.
//!
//! Provider CLIs use the credentials already present in the user's local
//! environment. This module never reads, forwards or prints those credentials.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;

use crate::{Effect, Risk, Tool, ToolContext, ToolError, required_str};

/// How long one deployment command may run before it is killed.
const DEPLOY_TIMEOUT: Duration = Duration::from_secs(300);

/// Cap on combined stdout and stderr kept from a deployment command.
const MAX_CAPTURE_BYTES: usize = 30_000;

/// One detected deployment provider and what this tool knows about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDetection {
    /// Stable provider identifier used by the `run` action.
    pub provider: String,
    /// File or directory that caused the provider to be detected.
    pub evidence: String,
    /// Command for a preview or non-production deployment, when supported.
    pub preview_command: Option<String>,
    /// Command that deploys to production, when supported.
    pub production_command: Option<String>,
    /// Human-readable caveats about this provider.
    pub notes: String,
}

/// The result of inspecting a project for deployment configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployPlan {
    /// Detected providers in deterministic order.
    pub providers: Vec<ProviderDetection>,
    /// Checks the user or agent should confirm before deploying.
    pub checks: Vec<String>,
    /// Risks and caveats worth reading before deploying.
    pub warnings: Vec<String>,
    /// One-line summary of the detected providers.
    pub summary: String,
}

/// Known provider identifiers accepted by this tool.
const KNOWN_PROVIDERS: &[&str] =
    &["vercel", "netlify", "fly", "cloudflare", "railway", "render", "docker"];

/// First of `names` that exists directly under `root`.
fn first_existing(root: &Path, names: &[&str]) -> Option<String> {
    names.iter().find(|name| root.join(name).is_file()).map(|name| (*name).to_owned())
}

/// Derives a safe, lowercase Docker image name from the project directory.
fn docker_project_name(root: &Path) -> String {
    let raw = root.file_name().and_then(|name| name.to_str()).unwrap_or("");
    let mut name = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            name.push(ch.to_ascii_lowercase());
        } else if (ch.is_whitespace() || matches!(ch, '-' | '_' | '.'))
            && !name.is_empty()
            && !name.ends_with('-')
        {
            name.push('-');
        }
    }
    let trimmed = name.trim_matches('-');
    if trimmed.is_empty() { "true-code-app".to_owned() } else { trimmed.to_owned() }
}

/// Checks whether `package.json` defines a non-empty script with this name.
fn package_script(root: &Path, script: &str) -> Option<String> {
    let raw = std::fs::read_to_string(root.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("scripts")
        .and_then(serde_json::Value::as_object)
        .and_then(|scripts| scripts.get(script))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .map(str::to_owned)
}

/// Checks for `.github/workflows/*.yml` or `*.yaml`.
fn has_github_workflows(root: &Path) -> bool {
    let dir = root.join(".github").join("workflows");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_file()
            && path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
                ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml")
            })
    })
}

/// Checks whether the project has Blood source files or a `blood.toml` root.
fn is_blood_project(root: &Path) -> bool {
    if root.join("blood.toml").is_file() {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_file()
            && path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext == "blood")
    })
}

/// Detects deployment providers and suggests pre-deployment checks.
///
/// This function only reads files under `root`. It never runs a command, opens
/// a network connection or reads environment variables.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn detect(root: &Path) -> DeployPlan {
    let mut providers = Vec::new();
    let mut checks = Vec::new();
    let mut warnings = Vec::new();

    if let Some(evidence) = first_existing(root, &["vercel.json"]) {
        providers.push(ProviderDetection {
            provider: "vercel".to_owned(),
            evidence,
            preview_command: Some("vercel deploy".to_owned()),
            production_command: Some("vercel deploy --prod".to_owned()),
            notes: "Uses the local Vercel CLI and its existing login.".to_owned(),
        });
    }
    if let Some(evidence) = first_existing(root, &["netlify.toml", "netlify.json"]) {
        providers.push(ProviderDetection {
            provider: "netlify".to_owned(),
            evidence,
            preview_command: Some("netlify deploy".to_owned()),
            production_command: Some("netlify deploy --prod".to_owned()),
            notes: "Uses the local Netlify CLI and its existing login.".to_owned(),
        });
    }
    if let Some(evidence) = first_existing(root, &["fly.toml"]) {
        providers.push(ProviderDetection {
            provider: "fly".to_owned(),
            evidence,
            preview_command: None,
            production_command: Some("fly deploy".to_owned()),
            notes: "`fly deploy` always deploys to the configured app; there is no preview flag in this tool."
                .to_owned(),
        });
    }
    if let Some(evidence) =
        first_existing(root, &["wrangler.toml", "wrangler.json", "wrangler.jsonc"])
    {
        providers.push(ProviderDetection {
            provider: "cloudflare".to_owned(),
            evidence,
            preview_command: None,
            production_command: Some("wrangler deploy".to_owned()),
            notes: "`wrangler deploy` publishes the configured Worker or Pages project; there is no preview flag in this tool."
                .to_owned(),
        });
    }
    if let Some(evidence) = first_existing(root, &["railway.json", "railway.toml"]) {
        providers.push(ProviderDetection {
            provider: "railway".to_owned(),
            evidence,
            preview_command: None,
            production_command: Some("railway up".to_owned()),
            notes: "`railway up` uploads and deploys to the linked Railway project.".to_owned(),
        });
    }
    if let Some(evidence) = first_existing(root, &["render.yaml"]) {
        providers.push(ProviderDetection {
            provider: "render".to_owned(),
            evidence,
            preview_command: None,
            production_command: None,
            notes: "Render deploys from the connected Git repository or the dashboard; this tool provides no local Render CLI command."
                .to_owned(),
        });
    }

    if let Some(evidence) =
        first_existing(root, &["Dockerfile", "compose.yaml", "docker-compose.yml"])
    {
        let name = docker_project_name(root);
        providers.push(ProviderDetection {
            provider: "docker".to_owned(),
            evidence,
            preview_command: Some(format!("docker build -t {name} .")),
            production_command: None,
            notes: "Builds a local container image only. It does not push to a registry or start containers."
                .to_owned(),
        });
    }

    // Package scripts are reported, never treated as a provider command: an
    // arbitrary `scripts.deploy` entry is project code and needs a human to
    // review it before anything runs.
    if package_script(root, "deploy").is_some() {
        warnings.push(
            "package.json defines `scripts.deploy`; review it and run it manually only if you trust it. This tool does not execute custom scripts."
                .to_owned(),
        );
    }
    if package_script(root, "build").is_some() {
        checks.push("Run `npm run build` and confirm it succeeds before deploying.".to_owned());
    }

    let static_site = root.join("site").join("index.html").is_file()
        || root.join("dist").is_dir()
        || root.join("build").is_dir();
    if static_site {
        let rust_project = root.join("Cargo.toml").is_file();
        if rust_project {
            checks.push(
                "Static-site output and Cargo.toml detected; build the site and confirm the output directory is current before deploying."
                    .to_owned(),
            );
        } else {
            checks.push(
                "Static-site output detected (site/index.html, dist or build); confirm the output is current before deploying."
                    .to_owned(),
            );
        }
    }

    if has_github_workflows(root) {
        checks.push(
            "GitHub Actions workflows detected under .github/workflows; review the deploy workflow before deploying manually."
                .to_owned(),
        );
    }

    if is_blood_project(root) {
        warnings.push(
            "Blood project detected (blood.toml or *.blood). Blood is pre-alpha, young and may be unstable; run the local `blood` toolchain checks before deploying."
                .to_owned(),
        );
    }

    // Always-on checks. They are short and actionable rather than a generic
    // checklist, so a reader can act on each line.
    checks.push(
        "Run `truecode verify` (or the project's own build and test commands) and confirm it passes."
            .to_owned(),
    );
    checks.push(
        "Run `git status --short` and confirm the working tree is clean before deploying."
            .to_owned(),
    );
    checks.push("Confirm no secrets are tracked in the repository before deploying.".to_owned());

    if providers.is_empty() {
        warnings.push(
            "No deployment provider detected. Add a provider config file (for example vercel.json, netlify.toml, fly.toml or a Dockerfile) or deploy manually."
                .to_owned(),
        );
    }

    let production_providers: Vec<&str> = providers
        .iter()
        .filter(|provider| provider.production_command.is_some())
        .map(|provider| provider.provider.as_str())
        .collect();
    if production_providers.len() > 1 {
        warnings.push(format!(
            "Multiple production deployment providers detected ({}). Confirm which one should be used before running a deploy.",
            production_providers.join(", ")
        ));
    }
    for provider in &providers {
        if provider.production_command.is_some() && provider.preview_command.is_none() {
            warnings.push(format!(
                "{} deploys directly to production with no preview step; review the plan carefully.",
                provider.provider
            ));
        }
    }
    if providers.iter().any(|provider| provider.provider == "docker") {
        warnings.push(
            "Docker support only builds a local image. Pushing to a registry or starting containers requires a separate reviewed step."
                .to_owned(),
        );
    }
    if providers.iter().any(|provider| provider.provider == "render") {
        warnings.push(
            "Render has no local deploy command in this tool; deploying happens through the dashboard or a Git push."
                .to_owned(),
        );
    }

    let summary = if providers.is_empty() {
        "No deployment provider detected".to_owned()
    } else {
        let names: Vec<&str> =
            providers.iter().map(|provider| provider.provider.as_str()).collect();
        format!("Detected deployment providers: {}", names.join(", "))
    };

    DeployPlan { providers, checks, warnings, summary }
}

/// Renders a deployment plan as readable text for the model or a person.
#[must_use]
pub fn render_plan(plan: &DeployPlan) -> String {
    let mut out = String::from("Deployment plan\n\nProviders:\n");
    if plan.providers.is_empty() {
        out.push_str("- none detected\n");
    } else {
        for provider in &plan.providers {
            let _ = writeln!(
                out,
                "- {} (evidence: {})\n  preview: {}\n  production: {}\n  notes: {}",
                provider.provider,
                provider.evidence,
                provider.preview_command.as_deref().unwrap_or("none"),
                provider.production_command.as_deref().unwrap_or("none"),
                provider.notes
            );
        }
    }
    out.push_str("\nChecks:\n");
    for check in &plan.checks {
        let _ = writeln!(out, "- {check}");
    }
    out.push_str("\nWarnings:\n");
    if plan.warnings.is_empty() {
        out.push_str("- none\n");
    } else {
        for warning in &plan.warnings {
            let _ = writeln!(out, "- {warning}");
        }
    }
    let _ = writeln!(out, "\nSummary: {}", plan.summary);
    out
}

/// Returns the fixed executable and arguments for a provider.
///
/// No argument ever comes from the caller's free-form input. Unknown providers
/// and providers without a local command are rejected.
fn fixed_command(
    provider: &str,
    production: bool,
    root: &Path,
) -> Result<(String, Vec<String>), String> {
    let normalized = provider.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "vercel" => Ok((
            "vercel".to_owned(),
            if production {
                vec!["deploy".to_owned(), "--prod".to_owned()]
            } else {
                vec!["deploy".to_owned()]
            },
        )),
        "netlify" => Ok((
            "netlify".to_owned(),
            if production {
                vec!["deploy".to_owned(), "--prod".to_owned()]
            } else {
                vec!["deploy".to_owned()]
            },
        )),
        "fly" => Ok(("fly".to_owned(), vec!["deploy".to_owned()])),
        "cloudflare" => Ok(("wrangler".to_owned(), vec!["deploy".to_owned()])),
        "railway" => Ok(("railway".to_owned(), vec!["up".to_owned()])),
        "docker" => Ok((
            "docker".to_owned(),
            vec![
                "build".to_owned(),
                "-t".to_owned(),
                docker_project_name(root),
                ".".to_owned(),
            ],
        )),
        "render" => Err(
            "Render has no local deploy command in this tool; deploy via the Render dashboard or the connected Git repository."
                .to_owned(),
        ),
        _ => Err(format!(
            "unknown deployment provider `{provider}` — allowed: vercel, netlify, fly, cloudflare, railway, render, docker"
        )),
    }
}

/// Renders a command from its executable and arguments for display.
fn display_command(executable: &str, args: &[String]) -> String {
    let mut out = executable.to_owned();
    for arg in args {
        out.push(' ');
        out.push_str(arg);
    }
    out
}

/// Validates that `provider` is known and detected under `root`.
fn validate_detected(provider: &str, root: &Path) -> Result<String, ToolError> {
    let normalized = provider.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(ToolError::InvalidInput {
            tool: "deploy".to_owned(),
            detail: "`provider` must not be empty".to_owned(),
        });
    }
    // Check the fixed allowlist first, so an arbitrary string never reaches
    // detection or command construction.
    if !KNOWN_PROVIDERS.contains(&normalized.as_str()) {
        return Err(ToolError::InvalidInput {
            tool: "deploy".to_owned(),
            detail: format!(
                "unknown deployment provider `{provider}` — allowed: vercel, netlify, fly, cloudflare, railway, render, docker"
            ),
        });
    }
    let plan = detect(root);
    if !plan.providers.iter().any(|entry| entry.provider == normalized) {
        let detected: Vec<&str> =
            plan.providers.iter().map(|entry| entry.provider.as_str()).collect();
        let available = if detected.is_empty() { "none".to_owned() } else { detected.join(", ") };
        return Err(ToolError::InvalidInput {
            tool: "deploy".to_owned(),
            detail: format!(
                "provider `{normalized}` is not detected in this project — detected providers: {available}"
            ),
        });
    }
    Ok(normalized)
}

/// Reads an optional boolean argument with a default.
fn bool_arg(input: &serde_json::Value, key: &str, default: bool) -> Result<bool, ToolError> {
    match input.get(key) {
        None | Some(serde_json::Value::Null) => Ok(default),
        Some(serde_json::Value::Bool(value)) => Ok(*value),
        Some(_) => Err(ToolError::InvalidInput {
            tool: "deploy".to_owned(),
            detail: format!("`{key}` must be a boolean"),
        }),
    }
}

/// A parsed tool request.
#[derive(Debug)]
enum Request {
    /// Inspect the project and list detected providers.
    Detect,
    /// Render a plan, optionally focused on one provider.
    Plan {
        /// Provider to validate and focus on, if requested.
        provider: Option<String>,
    },
    /// Run or preview one fixed provider command.
    Run {
        /// Normalized provider name.
        provider: String,
        /// Whether production was requested.
        production: bool,
        /// Whether to only report the command instead of executing it.
        dry_run: bool,
        /// Fixed executable and arguments.
        executable: String,
        /// Fixed arguments.
        args: Vec<String>,
    },
}

/// Parses and validates one tool call without executing anything.
fn parse_request(input: &serde_json::Value, root: &Path) -> Result<Request, ToolError> {
    let action = required_str(input, "deploy", "action")?;
    match action.trim().to_ascii_lowercase().as_str() {
        "detect" => Ok(Request::Detect),
        "plan" => {
            let provider = input
                .get("provider")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| validate_detected(value, root))
                .transpose()?;
            Ok(Request::Plan { provider })
        }
        "run" => {
            let provider = required_str(input, "deploy", "provider")?;
            let provider = validate_detected(&provider, root)?;
            let production = bool_arg(input, "production", false)?;
            let dry_run = bool_arg(input, "dry_run", true)?;
            let (executable, args) = fixed_command(&provider, production, root)
                .map_err(|detail| ToolError::InvalidInput { tool: "deploy".to_owned(), detail })?;
            Ok(Request::Run { provider, production, dry_run, executable, args })
        }
        other => Err(ToolError::InvalidInput {
            tool: "deploy".to_owned(),
            detail: format!("unknown action `{other}` — use `detect`, `plan` or `run`"),
        }),
    }
}

/// Blocks a real deploy when the Labs secret gate finds credentials in the change.
fn deploy_secret_gate(root: &Path) -> Result<(), ToolError> {
    if !crate::labs::enabled(root, "secret-gate") {
        return Ok(());
    }
    let findings = crate::labs::secret_gate_workspace(root)
        .map_err(|detail| ToolError::InvalidInput { tool: "deploy".to_owned(), detail })?;
    crate::labs::render_secret_findings(&findings, "deploy")
        .map(|_| ())
        .map_err(|detail| ToolError::InvalidInput { tool: "deploy".to_owned(), detail })
}

/// Formats a finished deployment command for the model.
fn render_output(command: &str, output: &std::process::Output) -> String {
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut rendered = format!("$ {command}\nexit code: {code}\n");
    let has_stdout = !stdout.trim().is_empty();
    let has_stderr = !stderr.trim().is_empty();
    if has_stdout {
        rendered.push_str("\n--- stdout ---\n");
        rendered.push_str(&crate::truncate_to(stdout.into_owned(), MAX_CAPTURE_BYTES));
    }
    if has_stderr {
        rendered.push_str("\n--- stderr ---\n");
        rendered.push_str(&crate::truncate_to(stderr.into_owned(), MAX_CAPTURE_BYTES));
    }
    if !has_stdout && !has_stderr {
        rendered.push_str("\n(no output)\n");
    }
    rendered
}

/// Plans and runs deployments through locally installed provider CLIs.
#[derive(Debug)]
pub struct Deploy;

#[async_trait]
impl Tool for Deploy {
    fn name(&self) -> &'static str {
        "deploy"
    }

    fn description(&self) -> &'static str {
        "Detect deployment providers and plan deployments without side effects. The `run` action only runs a fixed provider CLI command and defaults to `dry_run: true`; set `dry_run: false` to deploy and expect an approval prompt. Never accepts arbitrary commands or scripts."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["detect", "plan", "run"],
                    "description": "`detect` lists providers, `plan` renders checks and warnings, `run` previews or runs one fixed provider command."
                },
                "provider": {
                    "type": "string",
                    "description": "Provider id: vercel, netlify, fly, cloudflare, railway, render or docker."
                },
                "production": {
                    "type": "boolean",
                    "description": "Use the provider's production command when supported. Defaults to false."
                },
                "dry_run": {
                    "type": "boolean",
                    "description": "For `run`: report the command without executing it. Defaults to true."
                }
            },
            "required": ["action"]
        })
    }

    fn is_read_only(&self) -> bool {
        false
    }

    async fn preview(
        &self,
        input: serde_json::Value,
        ctx: &ToolContext,
    ) -> Result<Effect, ToolError> {
        match parse_request(&input, ctx.root())? {
            Request::Detect | Request::Plan { .. } | Request::Run { dry_run: true, .. } => {
                Ok(Effect::ReadOnly)
            }
            Request::Run { provider, dry_run: false, executable, args, .. } => {
                deploy_secret_gate(ctx.root())?;
                Ok(Effect::Execute {
                    command: display_command(&executable, &args),
                    risk: Risk::High { reason: format!("deploys to {provider}") },
                })
            }
        }
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let request = parse_request(&input, ctx.root())?;
        match request {
            Request::Detect => Ok(render_plan(&detect(ctx.root()))),
            Request::Plan { provider } => {
                let plan = detect(ctx.root());
                let rendered = render_plan(&plan);
                if let Some(provider) = provider {
                    Ok(format!("Selected provider: {provider}\n\n{rendered}"))
                } else {
                    Ok(rendered)
                }
            }
            Request::Run { provider, production, dry_run, executable, args } => {
                let command = display_command(&executable, &args);
                if dry_run {
                    let plan = detect(ctx.root());
                    let mut out = format!(
                        "$ {command}\n(dry run: nothing was executed; set `dry_run: false` to deploy)\n\n"
                    );
                    if provider == "docker" {
                        out.push_str(
                            "Docker only builds a local image; pushing to a registry is a separate step.\n",
                        );
                    }
                    if production && matches!(provider.as_str(), "fly" | "cloudflare" | "railway") {
                        out.push_str(
                            "This provider command deploys directly to production even when `production` is false.\n",
                        );
                    }
                    out.push_str(&render_plan(&plan));
                    return Ok(ctx.truncate(out));
                }

                deploy_secret_gate(ctx.root())?;
                crate::labs::record_network(ctx.root(), "deploy", &provider, 0);
                let child = tokio::process::Command::new(&executable)
                    .args(&args)
                    .current_dir(ctx.root())
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|source| ToolError::Io {
                        operation: "run",
                        path: executable.clone(),
                        source,
                    })?;

                let output = match tokio::time::timeout(DEPLOY_TIMEOUT, child.wait_with_output())
                    .await
                {
                    Ok(result) => result.map_err(|source| ToolError::Io {
                        operation: "run",
                        path: executable.clone(),
                        source,
                    })?,
                    Err(_) => {
                        return Err(ToolError::InvalidInput {
                            tool: "deploy".to_owned(),
                            detail: format!(
                                "`{command}` did not finish within {} seconds and was killed. Run it yourself for interactive login or long deployments.",
                                DEPLOY_TIMEOUT.as_secs()
                            ),
                        });
                    }
                };

                Ok(ctx.truncate(render_output(&command, &output)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir is creatable")
    }

    fn write(root: &Path, name: &str, body: &str) {
        if let Some(parent) = root.join(name).parent() {
            std::fs::create_dir_all(parent).expect("parent directory is creatable");
        }
        std::fs::write(root.join(name), body).expect("test file is writable");
    }

    #[test]
    fn detects_vercel_fly_docker_and_package_scripts() {
        let dir = temp_project();
        write(dir.path(), "vercel.json", "{}");
        write(dir.path(), "fly.toml", "app = \"demo\"\n");
        write(dir.path(), "Dockerfile", "FROM scratch\n");
        write(
            dir.path(),
            "package.json",
            r#"{"scripts":{"build":"tsc","deploy":"custom-deploy-script"}}"#,
        );

        let plan = detect(dir.path());
        let names: Vec<&str> = plan.providers.iter().map(|p| p.provider.as_str()).collect();
        assert!(names.contains(&"vercel"), "providers: {names:?}");
        assert!(names.contains(&"fly"), "providers: {names:?}");
        assert!(names.contains(&"docker"), "providers: {names:?}");
        assert!(!names.contains(&"npm"), "custom scripts are never providers");

        let vercel = plan.providers.iter().find(|p| p.provider == "vercel").expect("vercel");
        assert_eq!(vercel.preview_command.as_deref(), Some("vercel deploy"));
        assert_eq!(vercel.production_command.as_deref(), Some("vercel deploy --prod"));

        let fly = plan.providers.iter().find(|p| p.provider == "fly").expect("fly");
        assert_eq!(fly.production_command.as_deref(), Some("fly deploy"));
        assert_eq!(fly.preview_command, None);

        let docker = plan.providers.iter().find(|p| p.provider == "docker").expect("docker");
        assert!(
            docker.preview_command.as_deref().is_some_and(|command| {
                command.starts_with("docker build -t ") && command.ends_with(" .")
            }),
            "docker command: {:?}",
            docker.preview_command
        );
        assert_eq!(docker.production_command, None);

        assert!(plan.checks.iter().any(|check| check.contains("npm run build")));
        assert!(plan.warnings.iter().any(|warning| warning.contains("scripts.deploy")));
        assert!(plan.warnings.iter().any(|warning| warning.contains("fly")));
        assert!(plan.summary.contains("vercel"));
    }

    #[test]
    fn a_project_without_a_provider_says_so() {
        let dir = temp_project();
        let plan = detect(dir.path());
        assert!(plan.providers.is_empty());
        assert_eq!(plan.summary, "No deployment provider detected");
        assert!(plan.warnings.iter().any(|warning| warning.contains("No deployment provider")));
        assert!(plan.checks.iter().any(|check| check.contains("truecode verify")));
        let rendered = render_plan(&plan);
        assert!(rendered.contains("none detected"));
        assert!(rendered.contains("No deployment provider detected"));
    }

    #[test]
    fn multiple_production_providers_and_preview_only_providers_are_flagged() {
        let dir = temp_project();
        write(dir.path(), "vercel.json", "{}");
        write(dir.path(), "netlify.toml", "");
        write(dir.path(), "wrangler.toml", "");
        let plan = detect(dir.path());
        assert!(plan.warnings.iter().any(|warning| warning.contains("Multiple production")));
        assert!(plan.warnings.iter().any(|warning| warning.contains("cloudflare")));
    }

    #[test]
    fn static_site_github_actions_and_blood_are_noted() {
        let dir = temp_project();
        write(dir.path(), "Cargo.toml", "[package]\nname = \"demo\"\n");
        write(dir.path(), "site/index.html", "<html></html>");
        write(dir.path(), ".github/workflows/deploy.yml", "name: deploy\n");
        write(dir.path(), "blood.toml", "[package]\n");
        let plan = detect(dir.path());
        assert!(plan.checks.iter().any(|check| check.contains("Static-site")));
        assert!(plan.checks.iter().any(|check| check.contains("GitHub Actions")));
        assert!(plan.warnings.iter().any(|warning| warning.contains("Blood")));
    }

    #[test]
    fn malformed_package_json_is_ignored() {
        let dir = temp_project();
        write(dir.path(), "package.json", "{not valid json");
        let plan = detect(dir.path());
        assert!(plan.providers.is_empty());
        assert!(!plan.checks.iter().any(|check| check.contains("npm run build")));
    }

    #[tokio::test]
    async fn unknown_provider_is_rejected_before_any_action() {
        let dir = temp_project();
        write(dir.path(), "vercel.json", "{}");
        let ctx = ToolContext::new(dir.path());
        let error = Deploy
            .run(
                serde_json::json!({ "action": "run", "provider": "not-a-provider", "dry_run": true }),
                &ctx,
            )
            .await
            .expect_err("unknown provider is rejected");
        assert!(error.to_string().contains("unknown deployment provider"), "error: {error}");
        let error = Deploy
            .preview(
                serde_json::json!({ "action": "run", "provider": "not-a-provider", "dry_run": false }),
                &ctx,
            )
            .await
            .expect_err("unknown provider is rejected at preview too");
        assert!(error.to_string().contains("unknown deployment provider"), "error: {error}");
    }

    #[tokio::test]
    async fn run_requires_a_detected_provider() {
        let dir = temp_project();
        let ctx = ToolContext::new(dir.path());
        let error = Deploy
            .run(
                serde_json::json!({ "action": "run", "provider": "vercel", "dry_run": true }),
                &ctx,
            )
            .await
            .expect_err("undetected provider is rejected");
        assert!(error.to_string().contains("not detected"), "error: {error}");
    }

    #[tokio::test]
    async fn dry_run_never_spawns_the_provider_cli() {
        let dir = temp_project();
        write(dir.path(), "vercel.json", "{}");
        let ctx = ToolContext::new(dir.path());

        let effect = Deploy
            .preview(
                serde_json::json!({ "action": "run", "provider": "vercel", "dry_run": true }),
                &ctx,
            )
            .await
            .expect("dry-run preview succeeds");
        assert_eq!(effect, Effect::ReadOnly);

        let output = Deploy
            .run(
                serde_json::json!({ "action": "run", "provider": "vercel", "dry_run": true }),
                &ctx,
            )
            .await
            .expect("dry-run never needs the CLI installed");
        assert!(output.contains("vercel deploy"), "output: {output}");
        assert!(output.contains("dry run"), "output: {output}");
        assert!(output.contains("nothing was executed"), "output: {output}");
    }

    #[tokio::test]
    async fn actual_run_preview_is_high_risk_and_uses_fixed_arguments() {
        let dir = temp_project();
        write(dir.path(), "vercel.json", "{}");
        let ctx = ToolContext::new(dir.path());
        let effect = Deploy
            .preview(
                serde_json::json!({
                    "action": "run",
                    "provider": "vercel",
                    "production": true,
                    "dry_run": false
                }),
                &ctx,
            )
            .await
            .expect("preview succeeds without running");
        assert_eq!(
            effect,
            Effect::Execute {
                command: "vercel deploy --prod".to_owned(),
                risk: Risk::High { reason: "deploys to vercel".to_owned() },
            }
        );
    }

    #[tokio::test]
    async fn render_and_docker_offer_no_registry_or_dashboard_run() {
        let dir = temp_project();
        write(dir.path(), "render.yaml", "services: []\n");
        write(dir.path(), "Dockerfile", "FROM scratch\n");
        let ctx = ToolContext::new(dir.path());

        let error = Deploy
            .run(
                serde_json::json!({ "action": "run", "provider": "render", "dry_run": true }),
                &ctx,
            )
            .await
            .expect_err("render has no local command");
        assert!(error.to_string().contains("Render"), "error: {error}");

        let plan = Deploy
            .run(serde_json::json!({ "action": "plan", "provider": "render" }), &ctx)
            .await
            .expect("render can still be planned");
        assert!(plan.contains("Selected provider: render"), "plan: {plan}");

        let output = Deploy
            .run(
                serde_json::json!({ "action": "run", "provider": "docker", "dry_run": true }),
                &ctx,
            )
            .await
            .expect("docker dry run works");
        assert!(output.contains("docker build -t"), "output: {output}");
        assert!(output.contains("local image"), "output: {output}");
    }

    #[tokio::test]
    async fn detect_and_plan_actions_return_rendered_plans() {
        let dir = temp_project();
        write(dir.path(), "netlify.toml", "");
        let ctx = ToolContext::new(dir.path());

        let rendered = Deploy
            .run(serde_json::json!({ "action": "detect" }), &ctx)
            .await
            .expect("detect works");
        assert!(rendered.contains("netlify"), "rendered: {rendered}");
        assert!(rendered.contains("netlify deploy --prod"), "rendered: {rendered}");

        let focused = Deploy
            .run(serde_json::json!({ "action": "plan", "provider": "netlify" }), &ctx)
            .await
            .expect("focused plan works");
        assert!(focused.contains("Selected provider: netlify"), "focused: {focused}");

        let error = Deploy
            .run(serde_json::json!({ "action": "plan", "provider": "fly" }), &ctx)
            .await
            .expect_err("undetected focused provider is rejected");
        assert!(error.to_string().contains("not detected"), "error: {error}");
    }

    #[test]
    fn fixed_commands_never_accept_arbitrary_input() {
        let root = Path::new("my-project");
        let (exe, args) = fixed_command("vercel", true, root).expect("vercel maps");
        assert_eq!(exe, "vercel");
        assert_eq!(args, ["deploy", "--prod"]);

        let (exe, args) = fixed_command("fly", false, root).expect("fly maps");
        assert_eq!(exe, "fly");
        assert_eq!(args, ["deploy"]);

        let (exe, args) = fixed_command("docker", false, root).expect("docker maps");
        assert_eq!(exe, "docker");
        assert_eq!(args, ["build", "-t", "my-project", "."]);

        assert!(fixed_command("vercel; rm -rf /", false, root).is_err());
        assert!(fixed_command("render", false, root).is_err());
    }

    #[test]
    fn docker_project_name_is_sanitised() {
        assert_eq!(docker_project_name(Path::new("My Project!")), "my-project");
        assert_eq!(docker_project_name(Path::new("")), "true-code-app");
        assert_eq!(docker_project_name(Path::new("...")), "true-code-app");
    }
}
