# Architecture

FORGE consists of several logical components currently implemented in a small set of modules:

## Components

### 1. YAML Parser
Reads and validates configuration files. Supports both basic and advanced formats with schema validation.

**Responsibilities:**
- Parse YAML configuration
- Validate structure and required fields
- Convert to internal data structures

The parser also accepts an initial GitHub Actions workflow subset: jobs become
stages, `needs` becomes stage dependencies, and `run` steps use the mapped
`runs-on` Docker image. The initial action support is limited to
`actions/checkout@v4`, which uses the already-mounted local workspace;
workflow/job/step `env`, action `with` inputs, and basic `if` expressions are
converted into FORGE step configuration. Conditions are limited to boolean
literals and simple environment-variable predicates/comparisons.

### 2. Orchestrator
Manages pipeline execution, including dependencies and parallelism.

**Responsibilities:**
- Build execution graph from stages/steps
- Resolve dependencies
- Schedule parallel execution
- Handle stage ordering

### 3. Docker Client
Interacts with Docker API to run containers.

**Responsibilities:**
- Create and manage containers
- Pull Docker images
- Mount volumes and set environment variables
- Stream logs from containers

### 4. Logger
Handles log streaming from containers to the terminal.

**Responsibilities:**
- Stream container output in real-time
- Apply color coding for readability
- Show progress indicators
- Format error messages

### 5. Cache Manager
Manages directory caching to speed up builds.

**Responsibilities:**
- Identify cacheable directories
- Copy files to/from cache location
- Manage cached directory restore/save during step execution

### 6. Artifact Manager
Transfers configured files and directories between steps and stages, and stores uploaded artifacts with each run.

**Responsibilities:**
- Upload files and directories from the workspace
- Download artifacts before a step or stage executes
- Record artifact checksums and paths in the run manifest

### 7. Secret Manager
Securely manages secrets.

**Responsibilities:**
- Read secrets from environment variables
- Inject secrets into containers
- Ensure secrets are not logged
- Validate secret availability

### 8. Interactive Terminal UI Dashboard (TUI)
Provides a rich, interactive real-time dashboard displaying execution duration, stage/step status trees, and step log buffers.

**Responsibilities:**
- Manage TUI rendering loop (via `ratatui` and `crossterm`)
- Handle keyboard input (step selection, log scrolling, auto-scroll toggling, abort execution)
- Update visual status indicators for running, successful, failed, and pending items
- Suppress stdout logging during active TUI dashboard execution


## Current Structure

```
src/
├── main.rs          # CLI entry point (parses arguments and runs the runner)
├── lib.rs           # Public library module declarations
├── config/          # Configuration parsing and validation
│   └── mod.rs
├── artifacts/       # Artifact upload, download, and run manifest support
│   └── mod.rs
├── docker/          # Docker client integration (Bollard wrapper)
│   └── mod.rs
├── runner/          # Graph-based stage execution & orchestrator
│   ├── mod.rs
│   └── monitor.rs   # Pipeline Monitor event interface & StdoutMonitor
├── result.rs        # Structured execution result types (PipelineResult, StageResult, StepResult, ExitCode)
├── output.rs        # Output formatters: human summary, JSON, JUnit XML
├── persist.rs       # Run persistence to .forge/runs/<run-id>/
├── cache/           # Caching manager
│   └── mod.rs
├── secrets/         # Secrets environment collector
│   └── mod.rs
├── logger/          # Timer, LogBuffer & log streaming
│   └── mod.rs
└── tui.rs           # Interactive Terminal UI dashboard & drawing logic
```

Cache details:

- Containers see the cache at `/forge-cache`.
- On the host, cache is stored repo-locally under `./.forge/cache/<cache_key>/`.
- The cache key is derived from common lockfiles so different dependency states use different cache folders.

## Design Principles

1. **Modularity**: Each component should be independently testable
2. **Separation of Concerns**: Clear boundaries between components
3. **Error Handling**: Comprehensive error types with context
4. **Async by Default**: Use Tokio for async operations
5. **Type Safety**: Leverage Rust's type system for correctness

## Data Flow

```
YAML Config
    ↓
Parser & Validator
    ↓
Orchestrator (builds execution graph)
    ↓
Artifact Manager (restore downloads)
    ↓
Cache Manager (restore cached dirs)
    ↓
Docker Client (create containers)
    ↓
Executor (run steps/stages)
    ↓
Logger (stream output)
    ↓
Cache Manager (save to cache)
    ↓
Artifact Manager (upload configured artifacts)
    ↓
Result Collector (PipelineResult / StageResult / StepResult)
    ↓
Persist (.forge/runs/<run-id>/)
    ↓
Output Formatter (human / json / junit) + process::exit(ExitCode)
```

## Technology Stack

- **Language**: Rust (Edition 2024)
- **CLI**: Clap 4.x
- **Async Runtime**: Tokio
- **Docker API**: Bollard
- **Serialization**: Serde + serde_yaml + serde_json
- **Terminal UI**: colored, indicatif, ratatui, crossterm
- **Time**: chrono

## Performance Considerations

- **Parallel Execution**: Steps within a stage can run concurrently
- **Streaming**: Logs are streamed in real-time to a `PipelineMonitor` event handler. The standard `StdoutMonitor` handles sequential real-time printing and parallel definitions buffering, while the `TuiMonitor` updates a thread-safe dashboard state for real-time visualization.
- **Caching**: Reduces redundant work across runs
- **Lazy Pulling**: Docker images only pulled when needed

## Security Considerations

- **Secrets**: Secret values are not printed by FORGE in verbose environment listings (they are masked), but they can still be exposed if user commands echo them
- **Container Isolation**: Each step runs in isolated container
- **Resource Limits**: Per-step CPU and memory cgroup limits, network policies, read-only mounts, and capability controls
- **Volume Mounting**: The host project directory is mounted into containers at `/workspace`
