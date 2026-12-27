use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

/// A resource value accepted from YAML as either a string or a number.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum ResourceValue {
    String(String),
    Number(f64),
}

impl ResourceValue {
    pub fn as_str(&self) -> String {
        match self {
            Self::String(value) => value.clone(),
            Self::Number(value) => value.to_string(),
        }
    }
}

/// Hard CPU and memory limits for a step.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Default)]
pub struct ResourceLimits {
    /// Number of CPUs, including fractional values such as 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<ResourceValue>,

    /// Memory limit, for example `512MiB` or `1GiB`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<ResourceValue>,
}

/// Network isolation policy for a step.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NetworkMode {
    #[default]
    Bridge,
    None,
    Host,
    Allowlist,
}

/// Security controls applied when creating a step container.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct SecurityConfig {
    #[serde(default)]
    pub network: NetworkMode,

    /// Hostnames/IPs permitted by the allowlist policy.
    #[serde(default)]
    pub network_allowlist: Vec<String>,

    #[serde(default)]
    pub read_only_rootfs: bool,

    /// Keep the workspace mount read-only even when the rootfs is writable.
    #[serde(default)]
    pub read_only_workspace: bool,

    /// Keep the cache mount read-only even when the rootfs is writable.
    #[serde(default)]
    pub read_only_cache: bool,

    /// Capability names to remove from the container.
    #[serde(default)]
    pub drop_capabilities: Vec<String>,

    /// Capability names to add to the container.
    #[serde(default)]
    pub add_capabilities: Vec<String>,

    /// Require every image reference to include an immutable sha256 digest.
    #[serde(default)]
    pub require_image_digest: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            network: NetworkMode::Bridge,
            network_allowlist: Vec::new(),
            read_only_rootfs: false,
            read_only_workspace: false,
            read_only_cache: false,
            drop_capabilities: Vec::new(),
            add_capabilities: Vec::new(),
            require_image_digest: false,
        }
    }
}

/// Configuration for artifacts upload and download in a step or stage.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Default)]
pub struct ArtifactConfig {
    #[serde(default)]
    pub upload: Vec<ArtifactUpload>,

    #[serde(default)]
    pub download: Vec<ArtifactDownload>,
}

/// Artifact upload specification.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum ArtifactUpload {
    /// Direct path string (artifact name will default to file/dir basename)
    Simple(String),
    /// Explicit path and custom artifact name
    Detailed {
        path: String,
        #[serde(default)]
        name: Option<String>,
    },
}

impl ArtifactUpload {
    pub fn path(&self) -> &str {
        match self {
            Self::Simple(p) => p.as_str(),
            Self::Detailed { path, .. } => path.as_str(),
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Simple(_) => None,
            Self::Detailed { name, .. } => name.as_deref(),
        }
    }
}

/// Artifact download specification.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum ArtifactDownload {
    /// Download by name (restored to original relative path or workspace root)
    Simple(String),
    /// Download by name to an explicit destination path
    Detailed {
        name: String,
        #[serde(default)]
        path: Option<String>,
    },
}

impl ArtifactDownload {
    pub fn name(&self) -> &str {
        match self {
            Self::Simple(n) => n.as_str(),
            Self::Detailed { name, .. } => name.as_str(),
        }
    }

    pub fn destination(&self) -> Option<&str> {
        match self {
            Self::Simple(_) => None,
            Self::Detailed { path, .. } => path.as_deref(),
        }
    }
}

/// Parses a duration string (e.g., "30s", "2m", "1h", "500ms", "45").
/// Plain numbers without units default to seconds.
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("Duration string cannot be empty".to_string());
    }

    // Direct numeric string -> seconds
    if let Ok(secs) = s.parse::<u64>() {
        return Ok(Duration::from_secs(secs));
    }

    let mut total_millis: u64 = 0;
    let mut num_buf = String::new();
    let mut unit_buf = String::new();

    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            if !unit_buf.is_empty() {
                let delta = parse_unit_val(&num_buf, &unit_buf)?;
                total_millis = total_millis
                    .checked_add(delta)
                    .ok_or_else(|| "Duration overflow".to_string())?;
                num_buf.clear();
                unit_buf.clear();
            }
            num_buf.push(c);
            chars.next();
        } else if c.is_ascii_alphabetic() {
            if num_buf.is_empty() {
                return Err(format!(
                    "Invalid duration format '{s}': missing number before unit"
                ));
            }
            unit_buf.push(c.to_ascii_lowercase());
            chars.next();
        } else if c.is_whitespace() {
            chars.next();
        } else {
            return Err(format!("Invalid character '{c}' in duration '{s}'"));
        }
    }

    if !num_buf.is_empty() && !unit_buf.is_empty() {
        let delta = parse_unit_val(&num_buf, &unit_buf)?;
        total_millis = total_millis
            .checked_add(delta)
            .ok_or_else(|| "Duration overflow".to_string())?;
    } else if !num_buf.is_empty() && unit_buf.is_empty() {
        let secs = num_buf
            .parse::<u64>()
            .map_err(|e| format!("Invalid number in duration '{s}': {e}"))?;
        let delta = secs
            .checked_mul(1000)
            .ok_or_else(|| "Duration overflow".to_string())?;
        total_millis = total_millis
            .checked_add(delta)
            .ok_or_else(|| "Duration overflow".to_string())?;
    } else {
        return Err(format!("Incomplete duration string '{s}'"));
    }

    Ok(Duration::from_millis(total_millis))
}

fn parse_unit_val(num_str: &str, unit: &str) -> Result<u64, String> {
    let num: u64 = num_str
        .parse()
        .map_err(|e: std::num::ParseIntError| e.to_string())?;
    match unit {
        "ms" | "millis" | "milliseconds" => Ok(num),
        "s" | "sec" | "secs" | "second" | "seconds" => num
            .checked_mul(1000)
            .ok_or_else(|| "Duration overflow".to_string()),
        "m" | "min" | "mins" | "minute" | "minutes" => num
            .checked_mul(60 * 1000)
            .ok_or_else(|| "Duration overflow".to_string()),
        "h" | "hr" | "hrs" | "hour" | "hours" => num
            .checked_mul(3600 * 1000)
            .ok_or_else(|| "Duration overflow".to_string()),
        _ => Err(format!("Unknown duration unit '{unit}'")),
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Default)]
pub struct Step {
    #[serde(default)]
    pub name: String,

    /// Command to run inside the container
    #[serde(default)]
    pub command: String,

    /// GitHub Actions action reference (`uses:`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uses: Option<String>,

    /// GitHub Actions action inputs (`with:`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<HashMap<String, String>>,

    /// GitHub Actions condition for this step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_condition: Option<String>,

    #[serde(default)]
    pub image: String,

    #[serde(default)]
    pub working_dir: String,

    #[serde(default)]
    pub env: HashMap<String, String>,

    #[serde(default)]
    pub depends_on: Vec<String>,

    /// Optional timeout for this step (e.g. "30s", "5m", 30)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,

    /// Number of retries on step failure
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,

    /// Delay between retry attempts (e.g. "5s", "10s", 5)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_delay: Option<String>,

    /// Whether pipeline execution should proceed even if this step fails
    #[serde(default)]
    pub continue_on_error: bool,

    /// Artifacts uploaded or downloaded by this step
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<ArtifactConfig>,

    /// Optional hard CPU and memory limits.
    #[serde(default)]
    pub resources: ResourceLimits,

    /// Optional container security policy.
    #[serde(default)]
    pub security: SecurityConfig,

    /// Secret names to expose. `None` preserves legacy behavior and exposes all configured secrets;
    /// an explicit empty list exposes none.
    #[serde(default)]
    pub secrets: Option<Vec<String>>,
}

impl Step {
    /// Returns the parsed timeout Duration, if configured.
    pub fn timeout_duration(&self) -> Result<Option<Duration>, String> {
        self.timeout.as_deref().map(parse_duration).transpose()
    }

    /// Returns the configured retry count, defaulting to 0.
    pub fn retries_count(&self) -> u32 {
        self.retries.unwrap_or(0)
    }

    /// Returns the parsed retry delay Duration, defaulting to 0s.
    pub fn retry_delay_duration(&self) -> Result<Duration, String> {
        match &self.retry_delay {
            Some(d) => parse_duration(d),
            None => Ok(Duration::from_secs(0)),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Default)]
pub struct Stage {
    /// Stage name
    pub name: String,

    /// Steps in this stage
    pub steps: Vec<Step>,

    /// GitHub Actions condition for this job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_condition: Option<String>,

    #[serde(default)]
    pub parallel: bool,

    #[serde(default)]
    pub depends_on: Vec<String>,

    /// Whether pipeline execution should proceed even if this stage fails
    #[serde(default)]
    pub continue_on_error: bool,

    /// Artifacts uploaded or downloaded by this stage
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<ArtifactConfig>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct CacheConfig {
    #[serde(default)]
    pub directories: Vec<String>,

    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Secret {
    /// Secret name
    pub name: String,

    /// Name of the environment variable on the host containing the secret value
    pub env_var: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ForgeConfig {
    #[serde(default = "default_version")]
    pub version: String,

    #[serde(default = "default_fail_fast")]
    pub fail_fast: bool,

    #[serde(default)]
    pub stages: Vec<Stage>,

    #[serde(default)]
    pub steps: Vec<Step>,

    #[serde(default)]
    pub cache: CacheConfig,

    #[serde(default)]
    pub secrets: Vec<Secret>,
}

pub fn default_fail_fast() -> bool {
    true
}

pub fn default_version() -> String {
    "1.0".to_string()
}

impl Default for ForgeConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
            fail_fast: default_fail_fast(),
            stages: Vec::new(),
            steps: Vec::new(),
            cache: CacheConfig::default(),
            secrets: Vec::new(),
        }
    }
}

fn github_scalar(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::String(v) => Some(v.clone()),
        serde_yaml::Value::Bool(v) => Some(v.to_string()),
        serde_yaml::Value::Number(v) => Some(v.to_string()),
        _ => None,
    }
}

fn github_string_list(value: Option<&serde_yaml::Value>) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    match value {
        serde_yaml::Value::String(v) => Ok(vec![v.clone()]),
        serde_yaml::Value::Sequence(values) => values
            .iter()
            .map(|v| {
                github_scalar(v)
                    .ok_or_else(|| "expected a string in needs/runs-on list".to_string())
            })
            .collect(),
        _ => Err("expected a string or list".to_string()),
    }
}

fn github_map(value: Option<&serde_yaml::Value>) -> Result<HashMap<String, String>, String> {
    let mut result = HashMap::new();
    let Some(value) = value else {
        return Ok(result);
    };
    let mapping = value
        .as_mapping()
        .ok_or_else(|| "expected a YAML mapping".to_string())?;
    for (key, value) in mapping {
        let key = key
            .as_str()
            .ok_or_else(|| "environment/action key must be a string".to_string())?;
        let value = github_scalar(value)
            .ok_or_else(|| format!("invalid value for environment/action key '{key}'"))?;
        result.insert(key.to_string(), value);
    }
    Ok(result)
}

fn github_runs_on(value: Option<&serde_yaml::Value>) -> Result<String, String> {
    let labels = github_string_list(value)?;
    let label = labels
        .first()
        .ok_or_else(|| "runs-on must not be empty".to_string())?;
    match label.as_str() {
        "ubuntu-latest" => Ok("ubuntu:24.04".to_string()),
        "ubuntu-24.04" => Ok("ubuntu:24.04".to_string()),
        "ubuntu-22.04" => Ok("ubuntu:22.04".to_string()),
        "ubuntu-20.04" => Ok("ubuntu:20.04".to_string()),
        "ubuntu" => Ok("ubuntu:24.04".to_string()),
        other if other.starts_with("docker://") => Ok(other["docker://".len()..].to_string()),
        other => Err(format!("unsupported runs-on label '{other}'")),
    }
}

pub fn evaluate_github_if(condition: &str, env: &HashMap<String, String>) -> bool {
    let expression = condition
        .trim()
        .strip_prefix("${{")
        .and_then(|v| v.strip_suffix("}}"))
        .unwrap_or(condition.trim())
        .trim();

    if let Some(expression) = expression.strip_prefix('!') {
        return !evaluate_github_if(expression, env);
    }
    if expression.eq_ignore_ascii_case("always()") || expression.eq_ignore_ascii_case("success()") {
        return true;
    }
    if expression.eq_ignore_ascii_case("failure()")
        || expression.eq_ignore_ascii_case("cancelled()")
    {
        return false;
    }
    if let Some((left, right)) = expression.split_once("==") {
        let resolve = |value: &str| {
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
            if let Some(name) = value.strip_prefix("env.") {
                env.get(name).cloned().unwrap_or_default()
            } else if value == "github.workspace" {
                "/workspace".to_string()
            } else {
                value.to_string()
            }
        };
        return resolve(left).eq_ignore_ascii_case(&resolve(right));
    }
    if let Some((left, right)) = expression.split_once("!=") {
        let resolve = |value: &str| {
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
            if let Some(name) = value.strip_prefix("env.") {
                env.get(name).cloned().unwrap_or_default()
            } else if value == "github.workspace" {
                "/workspace".to_string()
            } else {
                value.to_string()
            }
        };
        return !resolve(left).eq_ignore_ascii_case(&resolve(right));
    }
    if let Some(name) = expression.strip_prefix("env.") {
        return env
            .get(name)
            .is_some_and(|value| value.eq_ignore_ascii_case("true"));
    }
    match expression.to_ascii_lowercase().as_str() {
        "true" => true,
        "false" => false,
        _ => false,
    }
}

pub fn substitute_github_expressions(input: &str, env: &HashMap<String, String>) -> String {
    let mut output = input.to_string();
    let mut search_from = 0;
    while let Some(relative_start) = output[search_from..].find("${{") {
        let start = search_from + relative_start;
        let Some(relative_end) = output[start..].find("}}") else {
            break;
        };
        let end = start + relative_end + 2;
        let expression = output[start + 3..end - 2].trim();
        let replacement = if let Some(name) = expression.strip_prefix("env.") {
            env.get(name).cloned().unwrap_or_default()
        } else if expression == "github.workspace" || expression == "github.action_path" {
            "/workspace".to_string()
        } else {
            String::new()
        };
        output.replace_range(start..end, &replacement);
        search_from = start + replacement.len();
    }
    output
}

pub fn parse_github_workflow(value: &serde_yaml::Value) -> Result<ForgeConfig, String> {
    let root = value
        .as_mapping()
        .ok_or_else(|| "workflow root must be a YAML mapping".to_string())?;
    let jobs_key = serde_yaml::Value::String("jobs".to_string());
    let jobs = root
        .get(&jobs_key)
        .and_then(serde_yaml::Value::as_mapping)
        .ok_or_else(|| "workflow must contain a 'jobs' mapping".to_string())?;
    let workflow_env = github_map(root.get(serde_yaml::Value::String("env".to_string())))?;

    let mut stages = Vec::new();
    for (job_key, job_value) in jobs {
        let job_id = job_key
            .as_str()
            .ok_or_else(|| "job id must be a string".to_string())?;
        let job = job_value
            .as_mapping()
            .ok_or_else(|| format!("job '{job_id}' must be a YAML mapping"))?;
        let get = |key: &str| job.get(serde_yaml::Value::String(key.to_string()));

        let runs_on = github_runs_on(get("runs-on"))?;
        let needs = github_string_list(get("needs"))?;
        let job_env = github_map(get("env"))?;
        let mut job_condition_env = workflow_env.clone();
        job_condition_env.extend(job_env.clone());
        let if_condition = get("if")
            .and_then(github_scalar)
            .map(|condition| evaluate_github_if(&condition, &job_condition_env).to_string());
        let steps = get("steps")
            .and_then(serde_yaml::Value::as_sequence)
            .ok_or_else(|| format!("job '{job_id}' must contain a 'steps' sequence"))?;

        let mut converted_steps = Vec::new();
        for (index, step_value) in steps.iter().enumerate() {
            let step = step_value.as_mapping().ok_or_else(|| {
                format!("step #{} in job '{job_id}' must be a mapping", index + 1)
            })?;
            let step_get = |key: &str| step.get(serde_yaml::Value::String(key.to_string()));
            let name = step_get("name").and_then(github_scalar).unwrap_or_default();
            let run = step_get("run").and_then(github_scalar);
            let uses = step_get("uses").and_then(github_scalar);
            let with = github_map(step_get("with"))?;
            let step_env = github_map(step_get("env"))?;
            let if_condition = step_get("if").and_then(github_scalar);
            let continue_on_error = step_get("continue-on-error")
                .and_then(github_scalar)
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));

            let mut env = workflow_env.clone();
            env.extend(job_env.clone());
            env.extend(step_env);

            let (command, image, working_dir) = if let Some(run) = run {
                let run = substitute_github_expressions(&run, &env);
                (run, runs_on.clone(), String::new())
            } else if let Some(uses) = uses.as_deref() {
                if !uses.starts_with("actions/checkout@") {
                    return Err(format!(
                        "unsupported action '{uses}' in job '{job_id}' (only actions/checkout is currently supported)"
                    ));
                }
                let working_dir = with
                    .get("path")
                    .filter(|path| !path.starts_with('/') && !path.contains(".."))
                    .map(|path| format!("/workspace/{path}"))
                    .unwrap_or_default();
                for (key, value) in &with {
                    let input_key = format!(
                        "INPUT_{}",
                        key.chars()
                            .map(|c| if c.is_ascii_alphanumeric() {
                                c.to_ascii_uppercase()
                            } else {
                                '_'
                            })
                            .collect::<String>()
                    );
                    env.insert(input_key, value.clone());
                }
                (":".to_string(), runs_on.clone(), working_dir)
            } else {
                return Err(format!(
                    "step #{} in job '{job_id}' must contain 'run' or 'uses'",
                    index + 1
                ));
            };

            converted_steps.push(Step {
                name,
                command,
                uses,
                with: (!with.is_empty()).then_some(with),
                if_condition,
                image,
                working_dir,
                env,
                depends_on: Vec::new(),
                timeout: None,
                retries: None,
                retry_delay: None,
                continue_on_error,
                artifacts: None,
                resources: ResourceLimits::default(),
                security: SecurityConfig::default(),
                secrets: None,
            });
        }

        stages.push(Stage {
            name: job_id.to_string(),
            steps: converted_steps,
            if_condition,
            parallel: false,
            depends_on: needs,
            continue_on_error: false,
            artifacts: None,
        });
    }

    Ok(ForgeConfig {
        version: "1.6-github-actions".to_string(),
        fail_fast: true,
        stages,
        steps: Vec::new(),
        cache: CacheConfig::default(),
        secrets: Vec::new(),
    })
}

pub fn read_forge_config(
    path: &Path,
) -> Result<ForgeConfig, Box<dyn std::error::Error + Send + Sync>> {
    let mut file = File::open(path).map_err(|e| {
        Box::new(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!(
                "Failed to open configuration file '{}': {}\n\
                 Hint: Run 'forge init' to create an example config, or check if the file path is correct",
                path.display(), e
            ),
        ))
    })?;

    let mut contents = String::new();
    file.read_to_string(&mut contents).map_err(|e| {
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "Failed to read configuration file '{}': {}\n\
                 Hint: Check file permissions and ensure the file is not corrupted",
                path.display(),
                e
            ),
        ))
    })?;

    let value: serde_yaml::Value = serde_yaml::from_str(&contents).map_err(|e| {
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "Invalid YAML configuration in '{}': {}\n\
                 Hint: Check your YAML syntax - common issues include incorrect indentation, \n\
                 missing colons, or invalid field names. Run 'forge validate' for detailed validation",
                path.display(), e
            ),
        ))
    })?;

    let is_github_workflow = value
        .as_mapping()
        .is_some_and(|mapping| mapping.contains_key(serde_yaml::Value::String("jobs".to_string())));

    let config: ForgeConfig = if is_github_workflow {
        parse_github_workflow(&value).map_err(|e| {
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Invalid GitHub Actions workflow in '{}': {e}",
                    path.display()
                ),
            )) as Box<dyn std::error::Error + Send + Sync>
        })?
    } else {
        serde_yaml::from_value(value).map_err(|e| {
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Invalid YAML configuration in '{}': {}", path.display(), e),
            )) as Box<dyn std::error::Error + Send + Sync>
        })?
    };
    Ok(config)
}

pub fn validate_parallel_stages(
    config: &ForgeConfig,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    for stage in &config.stages {
        if !stage.parallel {
            continue; // Only validate parallel stages
        }

        // Validation 1: Parallel stages should have at least 2 steps
        if stage.steps.len() < 2 {
            return Err(Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Parallel stage '{}' has only {} step. Parallel execution requires at least 2 steps.",
                    stage.name,
                    stage.steps.len()
                ),
            )));
        }

        // Validation 2 & 3: Check each step
        let mut step_names = HashSet::new();
        for (idx, step) in stage.steps.iter().enumerate() {
            // Check for empty command
            if step.command.trim().is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "Step #{} in parallel stage '{}' has an empty command",
                        idx + 1,
                        stage.name
                    ),
                )));
            }

            // Check for step name (required for logging)
            if step.name.trim().is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "Step #{} in parallel stage '{}' must have a name for log identification",
                        idx + 1,
                        stage.name
                    ),
                )));
            }

            // Check for duplicate step names
            if !step_names.insert(step.name.clone()) {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "Duplicate step name '{}' in parallel stage '{}'. Each step must have a unique name.",
                        step.name, stage.name
                    ),
                )));
            }

            // Check for step-level dependencies (conflicts with parallel execution)
            if !step.depends_on.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "Step '{}' in parallel stage '{}' has dependencies. Steps in parallel stages cannot have 'depends_on' - they all run simultaneously.",
                        step.name, stage.name
                    ),
                )));
            }
        }
    }

    Ok(())
}

pub fn validate_execution_control(
    config: &ForgeConfig,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let check_artifacts = |art: &ArtifactConfig,
                           context: &str|
     -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        for upload in &art.upload {
            let path = upload.path().trim();
            if path.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Artifact upload in {context} has an empty path"),
                )));
            }
            if path.contains("..") {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Artifact upload path '{path}' in {context} cannot contain '..'"),
                )));
            }
        }
        for download in &art.download {
            let name = download.name().trim();
            if name.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Artifact download in {context} has an empty name"),
                )));
            }
            if let Some(dest) = download.destination()
                && dest.contains("..")
            {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "Artifact download destination '{dest}' in {context} cannot contain '..'"
                    ),
                )));
            }
        }
        Ok(())
    };

    let check_step =
        |step: &Step, stage_name: &str| -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
            if let Some(ref t) = step.timeout {
                step.timeout_duration().map_err(|e| {
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!(
                            "Invalid timeout '{t}' in step '{}' (stage '{}'): {e}",
                            step.name, stage_name
                        ),
                    ))
                })?;
            }
            if let Some(ref d) = step.retry_delay {
                step.retry_delay_duration().map_err(|e| {
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!(
                            "Invalid retry_delay '{d}' in step '{}' (stage '{}'): {e}",
                            step.name, stage_name
                        ),
                    ))
                })?;
            }
            if let Some(ref art) = step.artifacts {
                check_artifacts(
                    art,
                    &format!("step '{}' in stage '{}'", step.name, stage_name),
                )?;
            }
            Ok(())
        };

    for stage in &config.stages {
        if let Some(ref art) = stage.artifacts {
            check_artifacts(art, &format!("stage '{}'", stage.name))?;
        }
        for step in &stage.steps {
            check_step(step, &stage.name)?;
        }
    }

    for step in &config.steps {
        check_step(step, "root")?;
    }

    Ok(())
}

fn parse_memory_limit(value: &ResourceValue) -> Result<i64, String> {
    let raw = value.as_str();
    let trimmed = raw.trim();
    let (number, multiplier) = if let Some(number) = trimmed.strip_suffix("KiB") {
        (number, 1024_f64)
    } else if let Some(number) = trimmed.strip_suffix("MiB") {
        (number, 1024_f64.powi(2))
    } else if let Some(number) = trimmed.strip_suffix("GiB") {
        (number, 1024_f64.powi(3))
    } else if let Some(number) = trimmed.strip_suffix("KB") {
        (number, 1000_f64)
    } else if let Some(number) = trimmed.strip_suffix("MB") {
        (number, 1000_f64.powi(2))
    } else if let Some(number) = trimmed.strip_suffix("GB") {
        (number, 1000_f64.powi(3))
    } else {
        (trimmed, 1_f64)
    };
    let bytes = number
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("invalid memory limit '{raw}'"))?
        * multiplier;
    if !bytes.is_finite() || bytes < 1.0 || bytes > i64::MAX as f64 {
        return Err(format!(
            "memory limit '{raw}' must be between 1 byte and {} bytes",
            i64::MAX
        ));
    }
    Ok(bytes.round() as i64)
}

fn parse_cpu_limit(value: &ResourceValue) -> Result<i64, String> {
    let raw = value.as_str();
    let cpus = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("invalid CPU limit '{raw}'"))?;
    if !cpus.is_finite() || cpus <= 0.0 || cpus > 1_000_000_000.0 {
        return Err(format!("CPU limit '{raw}' must be greater than zero"));
    }
    Ok((cpus * 1_000_000_000.0).round() as i64)
}

fn is_valid_capability(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_pinned_digest(image: &str) -> bool {
    let Some((_, digest)) = image.rsplit_once("@sha256:") else {
        return false;
    };
    digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit())
}

/// Validates resource and security settings before contacting Docker.
pub fn validate_security(
    config: &ForgeConfig,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let check_step = |step: &Step, context: &str| -> Result<(), String> {
        if let Some(cpus) = &step.resources.cpus {
            parse_cpu_limit(cpus)?;
        }
        if let Some(memory) = &step.resources.memory {
            parse_memory_limit(memory)?;
        }
        if matches!(step.security.network, NetworkMode::Allowlist)
            && step.security.network_allowlist.is_empty()
        {
            return Err(format!(
                "{context}: network_allowlist is required for allowlist mode"
            ));
        }
        if step
            .security
            .network_allowlist
            .iter()
            .any(|host| host.trim().is_empty() || host.chars().any(|c| c.is_whitespace()))
        {
            return Err(format!(
                "{context}: network_allowlist contains an invalid host"
            ));
        }
        for capability in step
            .security
            .drop_capabilities
            .iter()
            .chain(step.security.add_capabilities.iter())
        {
            if !is_valid_capability(capability) {
                return Err(format!("{context}: invalid capability '{capability}'"));
            }
        }
        if step
            .security
            .drop_capabilities
            .iter()
            .any(|cap| step.security.add_capabilities.contains(cap))
        {
            return Err(format!(
                "{context}: a capability cannot be both dropped and added"
            ));
        }
        if step.security.require_image_digest && !is_pinned_digest(&step.image) {
            return Err(format!(
                "{context}: image '{}' must include a 64-character sha256 digest",
                if step.image.is_empty() {
                    "alpine:latest"
                } else {
                    &step.image
                }
            ));
        }
        if let Some(secrets) = &step.secrets {
            for secret in secrets {
                if !config
                    .secrets
                    .iter()
                    .any(|configured| configured.name == *secret)
                {
                    return Err(format!("{context}: secret '{secret}' is not configured"));
                }
            }
        }
        Ok(())
    };

    for stage in &config.stages {
        for step in &stage.steps {
            check_step(
                step,
                &format!("step '{}' in stage '{}'", step.name, stage.name),
            )
            .map_err(|e| Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
        }
    }
    for step in &config.steps {
        check_step(step, &format!("step '{}'", step.name))
            .map_err(|e| Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
    }
    Ok(())
}

/// Target filter specification for selective pipeline execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterTarget {
    /// Filter to run a specific stage (and its transitive dependencies).
    Stage(String),
    /// Filter to run a specific step within a specific stage.
    Step { stage: String, step: String },
}

impl FilterTarget {
    /// Parses a filter string such as "stage" or "stage.step".
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("Filter string cannot be empty".to_string());
        }

        if let Some((stage, step)) = trimmed.split_once('.') {
            let stage = stage.trim();
            let step = step.trim();
            if stage.is_empty() {
                return Err("Stage name before '.' cannot be empty".to_string());
            }
            if step.is_empty() {
                return Err(format!(
                    "Step name after '.' cannot be empty in filter '{}'",
                    trimmed
                ));
            }
            Ok(Self::Step {
                stage: stage.to_string(),
                step: step.to_string(),
            })
        } else {
            Ok(Self::Stage(trimmed.to_string()))
        }
    }
}

/// Filters the pipeline to the specified stage or step, preserving dependencies.
pub fn apply_filter(
    config: &mut ForgeConfig,
    filter: &FilterTarget,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let available_stages: Vec<String> = config.stages.iter().map(|s| s.name.clone()).collect();
    let stage_map: HashMap<String, &Stage> =
        config.stages.iter().map(|s| (s.name.clone(), s)).collect();

    let full_filter = match filter {
        FilterTarget::Stage(name) => name.clone(),
        FilterTarget::Step { stage, step } => format!("{stage}.{step}"),
    };
    let resolved_filter = if stage_map.contains_key(&full_filter) {
        FilterTarget::Stage(full_filter)
    } else {
        filter.clone()
    };

    let target_stage_name = match &resolved_filter {
        FilterTarget::Stage(name) => name,
        FilterTarget::Step { stage, .. } => stage,
    };

    if !stage_map.contains_key(target_stage_name) {
        let available_str = if available_stages.is_empty() {
            "none".to_string()
        } else {
            available_stages.join(", ")
        };
        return Err(Box::new(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!(
                "stage '{}' not found. Available stages: {}",
                target_stage_name, available_str
            ),
        )));
    }

    if let FilterTarget::Step { stage, step } = &resolved_filter {
        let target_stage = stage_map.get(stage).unwrap();
        let available_steps: Vec<String> = target_stage
            .steps
            .iter()
            .map(|st| st.name.clone())
            .filter(|n| !n.is_empty())
            .collect();

        let step_exists = target_stage.steps.iter().any(|st| st.name == *step);
        if !step_exists {
            let available_str = if available_steps.is_empty() {
                "none".to_string()
            } else {
                available_steps.join(", ")
            };
            return Err(Box::new(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "step '{}' not found in stage '{}'. Available steps: {}",
                    step, stage, available_str
                ),
            )));
        }
    }

    // Resolve dependencies for target stage
    let mut required = HashSet::new();
    let mut stack = vec![target_stage_name.clone()];

    while let Some(current) = stack.pop() {
        if !required.insert(current.clone()) {
            continue;
        }
        let s = stage_map.get(&current).ok_or_else(|| {
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Stage '{}' depends on '{}', but '{}' is not defined.\nAvailable stages: {}",
                    target_stage_name,
                    current,
                    current,
                    available_stages.join(", ")
                ),
            ))
        })?;
        for dep in &s.depends_on {
            stack.push(dep.clone());
        }
    }

    // Retain only required stages
    config.stages.retain(|s| required.contains(&s.name));

    // If filtering to a specific step, filter that stage's steps
    if let FilterTarget::Step { stage, step } = &resolved_filter {
        for s in &mut config.stages {
            if s.name == *stage {
                s.steps.retain(|st| st.name == *step);
                // When running a single step, disable parallel flag if it was set
                s.parallel = false;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_filter_target_parse() {
        assert_eq!(
            FilterTarget::parse("test").unwrap(),
            FilterTarget::Stage("test".to_string())
        );
        assert_eq!(
            FilterTarget::parse("test.unit-test").unwrap(),
            FilterTarget::Step {
                stage: "test".to_string(),
                step: "unit-test".to_string()
            }
        );
        assert!(FilterTarget::parse("").is_err());
        assert!(FilterTarget::parse("   ").is_err());
        assert!(FilterTarget::parse(".unit").is_err());
        assert!(FilterTarget::parse("test.").is_err());
    }

    #[test]
    fn test_apply_filter_stage_with_dependencies() {
        let mut config = ForgeConfig {
            stages: vec![
                Stage {
                    name: "setup".to_string(),
                    steps: vec![Step {
                        name: "init".to_string(),
                        command: "echo init".to_string(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Stage {
                    name: "build".to_string(),
                    steps: vec![Step {
                        name: "compile".to_string(),
                        command: "echo compile".to_string(),
                        ..Default::default()
                    }],
                    depends_on: vec!["setup".to_string()],
                    ..Default::default()
                },
                Stage {
                    name: "deploy".to_string(),
                    steps: vec![Step {
                        name: "push".to_string(),
                        command: "echo push".to_string(),
                        ..Default::default()
                    }],
                    depends_on: vec!["build".to_string()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let filter = FilterTarget::Stage("build".to_string());
        apply_filter(&mut config, &filter).unwrap();

        let stage_names: Vec<String> = config.stages.iter().map(|s| s.name.clone()).collect();
        assert_eq!(stage_names, vec!["setup", "build"]);
    }

    #[test]
    fn test_apply_filter_step() {
        let mut config = ForgeConfig {
            stages: vec![Stage {
                name: "test".to_string(),
                steps: vec![
                    Step {
                        name: "unit".to_string(),
                        command: "cargo test --lib".to_string(),
                        ..Default::default()
                    },
                    Step {
                        name: "integration".to_string(),
                        command: "cargo test --test it".to_string(),
                        ..Default::default()
                    },
                ],
                parallel: true,
                ..Default::default()
            }],
            ..Default::default()
        };

        let filter = FilterTarget::Step {
            stage: "test".to_string(),
            step: "unit".to_string(),
        };
        apply_filter(&mut config, &filter).unwrap();

        assert_eq!(config.stages.len(), 1);
        assert_eq!(config.stages[0].steps.len(), 1);
        assert_eq!(config.stages[0].steps[0].name, "unit");
        assert!(!config.stages[0].parallel);
    }

    #[test]
    fn test_apply_filter_prefers_full_dotted_stage_name() {
        let mut config = ForgeConfig {
            stages: vec![Stage {
                name: "test.unit".to_string(),
                steps: vec![
                    Step {
                        name: "first".to_string(),
                        command: "echo first".to_string(),
                        ..Default::default()
                    },
                    Step {
                        name: "second".to_string(),
                        command: "echo second".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };

        let filter = FilterTarget::parse("test.unit").unwrap();
        apply_filter(&mut config, &filter).unwrap();

        assert_eq!(config.stages.len(), 1);
        assert_eq!(config.stages[0].name, "test.unit");
        assert_eq!(config.stages[0].steps.len(), 2);
    }

    #[test]
    fn test_apply_filter_nonexistent_stage() {
        let mut config = ForgeConfig {
            stages: vec![Stage {
                name: "build".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let filter = FilterTarget::Stage("unknown".to_string());
        let err = apply_filter(&mut config, &filter).unwrap_err();
        assert!(err.to_string().contains("stage 'unknown' not found"));
        assert!(err.to_string().contains("Available stages: build"));
    }

    #[test]
    fn test_apply_filter_nonexistent_step() {
        let mut config = ForgeConfig {
            stages: vec![Stage {
                name: "test".to_string(),
                steps: vec![Step {
                    name: "unit".to_string(),
                    command: "echo test".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };

        let filter = FilterTarget::Step {
            stage: "test".to_string(),
            step: "integration".to_string(),
        };
        let err = apply_filter(&mut config, &filter).unwrap_err();
        assert!(
            err.to_string()
                .contains("step 'integration' not found in stage 'test'")
        );
        assert!(err.to_string().contains("Available steps: unit"));
    }

    #[test]
    fn test_parse_duration() {
        assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse_duration("500ms").unwrap(), Duration::from_millis(500));
        assert_eq!(parse_duration("2m").unwrap(), Duration::from_secs(120));
        assert_eq!(parse_duration("1h").unwrap(), Duration::from_secs(3600));
        assert_eq!(parse_duration("1m30s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_duration("45").unwrap(), Duration::from_secs(45));
        assert!(parse_duration("").is_err());
        assert!(parse_duration("invalid").is_err());
        assert!(parse_duration("30x").is_err());
    }

    #[test]
    fn test_execution_control_yaml_deserialization() {
        let yaml = r#"
version: "1.0"
fail_fast: false
stages:
  - name: build
    continue_on_error: true
    artifacts:
      upload:
        - name: dist
          path: target/release/app
        - "docs/"
      download:
        - name: vendor
          path: vendor/
    steps:
      - name: compile
        command: cargo build
        timeout: 45s
        retries: 2
        retry_delay: 3s
        continue_on_error: true
"#;
        let config: ForgeConfig = serde_yaml::from_str(yaml).unwrap();
        assert!(!config.fail_fast);
        assert_eq!(config.stages.len(), 1);
        let stage = &config.stages[0];
        assert!(stage.continue_on_error);
        assert!(stage.artifacts.is_some());
        let art = stage.artifacts.as_ref().unwrap();
        assert_eq!(art.upload.len(), 2);
        assert_eq!(art.download.len(), 1);

        let step = &stage.steps[0];
        assert_eq!(step.timeout.as_deref(), Some("45s"));
        assert_eq!(
            step.timeout_duration().unwrap(),
            Some(Duration::from_secs(45))
        );
        assert_eq!(step.retries_count(), 2);
        assert_eq!(step.retry_delay_duration().unwrap(), Duration::from_secs(3));
        assert!(step.continue_on_error);

        assert!(validate_execution_control(&config).is_ok());
    }

    #[test]
    fn test_validate_execution_control_catches_invalid_timeout() {
        let config = ForgeConfig {
            version: "1.0".to_string(),
            fail_fast: true,
            stages: vec![Stage {
                name: "test".to_string(),
                steps: vec![Step {
                    name: "unit".to_string(),
                    command: "cargo test".to_string(),
                    uses: None,
                    with: None,
                    if_condition: None,
                    image: "".to_string(),
                    working_dir: "".to_string(),
                    env: HashMap::new(),
                    depends_on: vec![],
                    timeout: Some("bad-timeout".to_string()),
                    retries: None,
                    retry_delay: None,
                    continue_on_error: false,
                    artifacts: None,
                    resources: ResourceLimits::default(),
                    security: SecurityConfig::default(),
                    secrets: None,
                }],
                if_condition: None,
                parallel: false,
                depends_on: vec![],
                continue_on_error: false,
                artifacts: None,
            }],
            steps: vec![],
            cache: CacheConfig::default(),
            secrets: vec![],
        };
        assert!(validate_execution_control(&config).is_err());
    }

    #[test]
    fn test_parse_github_actions_workflow() {
        let yaml = r#"
env:
  RUST_VERSION: "1.91"
jobs:
  build:
    runs-on: ubuntu-latest
    if: "${{ env.RUN_JOB }}"
    env:
      CARGO_TERM_COLOR: always
      RUN_JOB: "true"
    steps:
      - name: Checkout
        uses: actions/checkout@v4
        with:
          fetch-depth: 1
      - name: Test
        if: "${{ env.RUN_TESTS }}"
        env:
          RUN_TESTS: "true"
        run: cargo test
  publish:
    needs: build
    runs-on: ubuntu-22.04
    steps:
      - run: echo "published"
"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workflow.yml");
        std::fs::write(&path, yaml).unwrap();
        let config = read_forge_config(&path).unwrap();

        assert_eq!(config.version, "1.6-github-actions");
        assert_eq!(config.stages.len(), 2);
        assert_eq!(config.stages[0].name, "build");
        assert_eq!(config.stages[0].if_condition.as_deref(), Some("true"));
        assert_eq!(config.stages[0].steps[0].image, "ubuntu:24.04");
        assert_eq!(
            config.stages[0].steps[0].uses.as_deref(),
            Some("actions/checkout@v4")
        );
        assert_eq!(
            config.stages[0].steps[0].env.get("RUST_VERSION").unwrap(),
            "1.91"
        );
        assert_eq!(
            config.stages[0].steps[0]
                .with
                .as_ref()
                .unwrap()
                .get("fetch-depth")
                .unwrap(),
            "1"
        );
        assert_eq!(config.stages[1].name, "publish");
        assert_eq!(config.stages[1].depends_on, vec!["build"]);
        assert_eq!(config.stages[1].steps[0].image, "ubuntu:22.04");
    }

    #[test]
    fn test_github_if_conditions_and_expression_substitution() {
        let env = HashMap::from([
            ("RUN_TESTS".to_string(), "true".to_string()),
            ("RUST_VERSION".to_string(), "1.91".to_string()),
        ]);

        assert!(evaluate_github_if("${{ env.RUN_TESTS }}", &env));
        assert!(evaluate_github_if(
            "${{ env.RUST_VERSION == '1.91' }}",
            &env
        ));
        assert!(!evaluate_github_if(
            "${{ env.RUST_VERSION != '1.91' }}",
            &env
        ));
        assert_eq!(
            substitute_github_expressions("cargo +${{ env.RUST_VERSION }} test", &env),
            "cargo +1.91 test"
        );
    }

    #[test]
    fn test_github_workflow_rejects_self_hosted_runner() {
        let yaml = r#"
jobs:
  build:
    runs-on: self-hosted
    steps:
      - run: echo build
"#;
        let value: serde_yaml::Value = serde_yaml::from_str(yaml).unwrap();
        let error = parse_github_workflow(&value).unwrap_err();
        assert!(error.contains("unsupported runs-on label 'self-hosted'"));
    }
}
