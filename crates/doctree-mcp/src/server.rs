//! `DoctreeMcpServer` state, auto-sync/reload logic, and `rmcp` `ServerHandler` wiring.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use doctree_core::{
    CONFIG_FILE_NAME, DOC_CONFIG_FILE_NAME, DoctreeError, ITEMS_DIR_NAME, WorkspaceConfig,
};
use doctree_git::{GitError, head_commit_sha, working_tree_digest};
use doctree_render::RenderError;
use doctree_store::{StorageBackend, StoreError};
use doctree_store_sqlite::{SqliteBackend, SyncMode, open_or_sync, sync_db};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{
    CallToolResult, GetPromptRequestParams, GetPromptResponse, Implementation, ListPromptsResult,
    ListResourcesResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
    ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool_handler};
use serde_json::Value;

use crate::envelope::{DEFAULT_MAX_RESPONSE_BYTES, UNTRUSTED_DATA_NOTICE, wrap_envelope};
use crate::tools::guard::ForbiddenFieldViolation;

/// Errors raised during `doctree-mcp` startup, sync, or tool execution.
#[derive(Debug)]
pub enum McpServerError {
    /// Workspace root path was missing, relative, or does not exist.
    InvalidRoot {
        /// Supplied workspace root path.
        path: String,
        /// Human-readable reason for rejection.
        reason: String,
    },
    /// Error from `doctree-core` config, parsing, or workspace loading.
    Core(DoctreeError),
    /// Error from `doctree-git` repository or ref operations.
    Git(GitError),
    /// Error from `doctree-render` template compilation or rendering.
    Render(RenderError),
    /// Error from `doctree-store` / `doctree-store-sqlite` read model.
    Store(StoreError),
    /// JSON serialization error.
    Json {
        /// Underlying JSON error.
        source: serde_json::Error,
    },
    /// Filesystem I/O error.
    Io {
        /// Filesystem path involved.
        path: PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// Requested item or document was not found.
    NotFound(String),
    /// Write operation attempted while server is in read-only mode.
    ReadOnlyMode,
    /// Write patch targeted a protected ratification or configured forbidden field.
    ForbiddenField(ForbiddenFieldViolation),
    /// Caller supplied invalid input parameters for a tool.
    InvalidInput(String),
    /// Internal synchronization error (e.g., poisoned lock or join failure).
    Internal(String),
}

impl std::fmt::Display for McpServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRoot { path, reason } => {
                write!(f, "invalid workspace root '{path}': {reason}")
            }
            Self::Core(err) => write!(f, "{err}"),
            Self::Git(err) => write!(f, "{err}"),
            Self::Render(err) => write!(f, "{err}"),
            Self::Store(err) => write!(f, "{err}"),
            Self::Json { source } => write!(f, "JSON serialization error: {source}"),
            Self::Io { path, source } => {
                write!(f, "I/O error at '{}': {source}", path.display())
            }
            Self::NotFound(msg) | Self::InvalidInput(msg) => write!(f, "{msg}"),
            Self::ReadOnlyMode => {
                write!(
                    f,
                    "write operation rejected: server is running in read-only mode"
                )
            }
            Self::ForbiddenField(violation) => write!(f, "{violation}"),
            Self::Internal(msg) => write!(f, "internal server error: {msg}"),
        }
    }
}

impl std::error::Error for McpServerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Core(err) => Some(err),
            Self::Git(err) => Some(err),
            Self::Render(err) => Some(err),
            Self::Store(err) => Some(err),
            Self::Json { source } => Some(source),
            Self::Io { source, .. } => Some(source),
            Self::ForbiddenField(violation) => Some(violation),
            Self::InvalidRoot { .. }
            | Self::NotFound(_)
            | Self::ReadOnlyMode
            | Self::InvalidInput(_)
            | Self::Internal(_) => None,
        }
    }
}

impl From<DoctreeError> for McpServerError {
    fn from(value: DoctreeError) -> Self {
        Self::Core(value)
    }
}

impl From<GitError> for McpServerError {
    fn from(value: GitError) -> Self {
        Self::Git(value)
    }
}

impl From<RenderError> for McpServerError {
    fn from(value: RenderError) -> Self {
        Self::Render(value)
    }
}

impl From<StoreError> for McpServerError {
    fn from(value: StoreError) -> Self {
        Self::Store(value)
    }
}

impl From<serde_json::Error> for McpServerError {
    fn from(source: serde_json::Error) -> Self {
        Self::Json { source }
    }
}

impl From<ForbiddenFieldViolation> for McpServerError {
    fn from(value: ForbiddenFieldViolation) -> Self {
        Self::ForbiddenField(value)
    }
}

impl McpServerError {
    /// Converts this error into a caller-visible MCP tool error result.
    #[must_use]
    pub fn into_call_tool_error(self) -> CallToolResult {
        let payload = serde_json::json!({
            "untrusted_data_notice": UNTRUSTED_DATA_NOTICE,
            "error": self.to_string(),
        });
        CallToolResult::structured_error(payload)
    }
}

/// Platform file identity `(dev, ino)` used to detect external atomic DB swaps.
#[cfg(unix)]
type DbFileId = (u64, u64);
#[cfg(not(unix))]
type DbFileId = (u64, Option<std::time::SystemTime>);

#[cfg(unix)]
fn db_file_id(path: &Path) -> Option<DbFileId> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn db_file_id(path: &Path) -> Option<DbFileId> {
    fs::metadata(path)
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

/// Internal snapshot of mutable sync-tracking metadata guarded by [`DoctreeMcpServer::sync_lock`].
struct SyncState {
    db_file_id: Option<DbFileId>,
    tracked_paths: Vec<String>,
}

/// Read/write-asymmetric `doctree` MCP server.
///
/// Registers the 14 read-only tools (12 query/graph/render + 2 source extraction)
/// unconditionally and merges the 9 worktree-isolated write tools
/// (`Self::write_tool_router()`) only when `!effective_read_only`.
#[derive(Clone)]
pub struct DoctreeMcpServer {
    root: PathBuf,
    config_path: PathBuf,
    read_only: bool,
    config: Arc<RwLock<WorkspaceConfig>>,
    store: Arc<SqliteBackend>,
    sqlite_path: PathBuf,
    sync_lock: Arc<Mutex<SyncState>>,
    tool_router: ToolRouter<Self>,
}

impl std::fmt::Debug for DoctreeMcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DoctreeMcpServer")
            .field("root", &self.root)
            .field("config_path", &self.config_path)
            .field("read_only", &self.read_only)
            .field("sqlite_path", &self.sqlite_path)
            .field("tool_count", &self.tool_router.list_all().len())
            .finish_non_exhaustive()
    }
}

impl DoctreeMcpServer {
    /// Creates a new [`DoctreeMcpServer`] for the absolute workspace `root`,
    /// opening or synchronizing `.cache/doctree.db` immediately.
    ///
    /// # Errors
    ///
    /// Returns [`McpServerError`] if `root` is relative, missing, lacks `doctree.toml`,
    /// or if config loading or initial SQLite sync fails.
    pub fn new(root: &Path, cli_read_only: bool) -> Result<Self, McpServerError> {
        let root = validate_workspace_root(root)?;
        let config_path = root.join(CONFIG_FILE_NAME);
        if !config_path.is_file() {
            return Err(McpServerError::InvalidRoot {
                path: root.display().to_string(),
                reason: format!("missing '{CONFIG_FILE_NAME}'"),
            });
        }

        let config = WorkspaceConfig::load(&config_path)?;
        let effective_read_only = cli_read_only || config.mcp.read_only;
        let sqlite_path = root.join(&config.database.sqlite_path);

        let (backend, _summary) = open_or_sync(&root, &sqlite_path)?;
        let file_id = db_file_id(&sqlite_path);
        let tracked_paths = collect_tracked_paths(&root, &config);

        let tool_router = Self::build_tool_router(effective_read_only);

        Ok(Self {
            root,
            config_path,
            read_only: effective_read_only,
            config: Arc::new(RwLock::new(config)),
            store: Arc::new(backend),
            sqlite_path,
            sync_lock: Arc::new(Mutex::new(SyncState {
                db_file_id: file_id,
                tracked_paths,
            })),
            tool_router,
        })
    }

    /// Assembles the active [`ToolRouter`] for this server instance.
    ///
    /// Registers only the 14 read-only tools (12 query/graph/render + 2 source
    /// extraction) when `read_only` is `true`; merges the 9 worktree-isolated write
    /// tools when `read_only` is `false`.
    #[must_use]
    pub fn build_tool_router(read_only: bool) -> ToolRouter<Self> {
        let read_surface = Self::read_tool_router() + Self::ingest_tool_router();
        if read_only {
            read_surface
        } else {
            read_surface + Self::write_tool_router()
        }
    }

    /// Defense-in-depth guard rejecting write calls on a read-only server instance.
    ///
    /// # Errors
    ///
    /// Returns [`McpServerError::ReadOnlyMode`] when `self.read_only` is `true`.
    pub(crate) fn ensure_writable(&self) -> Result<(), McpServerError> {
        if self.read_only {
            Err(McpServerError::ReadOnlyMode)
        } else {
            Ok(())
        }
    }

    /// Returns the canonical workspace root path.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the resolved `doctree.toml` path.
    #[must_use]
    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    /// Returns the configured SQLite read-model file path.
    #[must_use]
    pub fn sqlite_path(&self) -> &Path {
        &self.sqlite_path
    }

    /// Returns whether this server is running in read-only mode.
    #[must_use]
    pub fn read_only(&self) -> bool {
        self.read_only
    }

    /// Returns a shared handle to the underlying [`SqliteBackend`].
    #[must_use]
    pub fn store(&self) -> &Arc<SqliteBackend> {
        &self.store
    }

    /// Returns the active [`ToolRouter`].
    #[must_use]
    pub fn tool_router(&self) -> &ToolRouter<Self> {
        &self.tool_router
    }

    /// Returns the sorted list of tool names currently registered on this server.
    #[must_use]
    pub fn list_tool_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .tool_router
            .list_all()
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect();
        names.sort();
        names
    }

    /// Returns a snapshot of the effective [`WorkspaceConfig`].
    ///
    /// # Errors
    ///
    /// Returns [`McpServerError::Internal`] if the config lock is poisoned.
    pub fn config_snapshot(&self) -> Result<WorkspaceConfig, McpServerError> {
        self.config
            .read()
            .map(|guard| guard.clone())
            .map_err(|_| McpServerError::Internal("config lock poisoned".to_owned()))
    }

    /// Returns the effective `max_response_bytes` limit from `[mcp]`.
    #[must_use]
    pub fn max_response_bytes(&self) -> usize {
        self.config
            .read()
            .map_or(DEFAULT_MAX_RESPONSE_BYTES, |cfg| cfg.mcp.max_response_bytes)
    }

    /// Checks whether the backing SQLite read model needs reloading or syncing due to:
    /// - missing database file (transparent rebuild),
    /// - external atomic `rename()` swap (inode change -> reload),
    /// - Git `HEAD` commit advance, or
    /// - working-tree content/file-set changes.
    ///
    /// # Errors
    ///
    /// Returns [`McpServerError`] if inspecting Git state, syncing SQLite, or
    /// reloading the connection fails.
    pub fn ensure_fresh(&self) -> Result<(), McpServerError> {
        let mut sync_state = self
            .sync_lock
            .lock()
            .map_err(|_| McpServerError::Internal("sync lock poisoned".to_owned()))?;

        let db_missing = !self.sqlite_path.exists();
        if db_missing {
            tracing::info!(
                path = %self.sqlite_path.display(),
                "SQLite read model missing; rebuilding transparently"
            );
            let _summary = sync_db(&self.root, &self.sqlite_path)?;
            self.store.reload()?;
            self.refresh_config_and_state(&mut sync_state)?;
            return Ok(());
        }

        let current_file_id = db_file_id(&self.sqlite_path);
        if current_file_id != sync_state.db_file_id {
            tracing::debug!("SQLite file identity changed; reloading connection");
            self.store.reload()?;
            sync_state.db_file_id = current_file_id;
        }

        let meta = match self.store.meta_info() {
            Ok(meta) => meta,
            Err(err) => {
                tracing::warn!(error = %err, "Failed to read index meta; triggering resync");
                let _summary = sync_db(&self.root, &self.sqlite_path)?;
                self.store.reload()?;
                self.refresh_config_and_state(&mut sync_state)?;
                return Ok(());
            }
        };

        let current_head = head_commit_sha(&self.root)?;
        let head_changed = current_head != meta.indexed_head_sha;

        let config_snapshot = self.config_snapshot()?;
        let current_paths = collect_tracked_paths(&self.root, &config_snapshot);
        let paths_changed = current_paths != sync_state.tracked_paths;

        let wt_changed = if head_changed || paths_changed {
            true
        } else {
            let current_digest = working_tree_digest(&self.root, &current_paths)?;
            meta.build_digest.as_deref() != Some(current_digest.as_str())
        };

        if head_changed || wt_changed {
            tracing::debug!(
                head_changed,
                paths_changed,
                wt_changed,
                "Workspace advanced; synchronizing SQLite read model"
            );
            let summary = sync_db(&self.root, &self.sqlite_path)?;
            if summary.mode != SyncMode::UpToDate {
                self.store.reload()?;
            }
            self.refresh_config_and_state(&mut sync_state)?;
        }

        Ok(())
    }

    fn refresh_config_and_state(&self, sync_state: &mut SyncState) -> Result<(), McpServerError> {
        let reloaded = WorkspaceConfig::load(&self.config_path)?;
        let tracked_paths = collect_tracked_paths(&self.root, &reloaded);
        {
            let mut cfg_guard = self
                .config
                .write()
                .map_err(|_| McpServerError::Internal("config lock poisoned".to_owned()))?;
            *cfg_guard = reloaded;
        }
        sync_state.db_file_id = db_file_id(&self.sqlite_path);
        sync_state.tracked_paths = tracked_paths;
        Ok(())
    }

    /// Runs a blocking closure on Tokio's blocking thread pool after syncing state.
    pub(crate) async fn run_blocking<T, F>(&self, op: F) -> Result<T, McpServerError>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Result<T, McpServerError> + Send + 'static,
    {
        let this = self.clone();
        tokio::task::spawn_blocking(move || op(this))
            .await
            .map_err(|err| McpServerError::Internal(format!("blocking task failed: {err}")))?
    }

    /// Wraps a JSON value inside the standard response envelope, enforcing
    /// `max_response_bytes`, and converts it into a structured [`CallToolResult`].
    ///
    /// # Errors
    ///
    /// Returns [`ErrorData::internal_error`] if JSON serialization fails.
    pub(crate) fn wrap_tool_json(
        &self,
        data: &Value,
        initial_offset: Option<usize>,
    ) -> Result<CallToolResult, ErrorData> {
        let max_bytes = self.max_response_bytes();
        let envelope = wrap_envelope(data, max_bytes, initial_offset).map_err(|err| {
            ErrorData::internal_error(format!("failed to serialize tool response: {err}"), None)
        })?;
        Ok(CallToolResult::structured(envelope))
    }
}

#[allow(clippy::unused_async_trait_impl)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for DoctreeMcpServer {
    fn get_info(&self) -> ServerConfig {
        let mode = if self.read_only {
            "read-only"
        } else {
            "read-write"
        };
        let write_note = if self.read_only {
            "Write tools are disabled in read-only mode; output proposed plans or CLI commands for human application."
        } else {
            "All writes execute inside isolated Git worktrees (doctree-agent/<session_id>); never modify ratification fields."
        };
        let instructions = format!(
            "doctree MCP server ({mode}) for workspace '{}'.\n\
             Operating contract:\n\
             1. Read `doctree://workspace/overview` before authoring or querying unfamiliar documents.\n\
             2. For source document ingestion, call `prepare_source_document` first to inspect the TOC and `source_hash`.\n\
             3. Present a decomposition plan (slug, prefix, profile, section map, diagrams/tables) and confirm with the human before writing.\n\
             4. Pull bounded chunks with `read_source_section`, scaffold new docs with `propose_document`, and commit sections via `propose_batch` using `$temp_id` aliases.\n\
             5. Record `[[provenance]]` (`source_type`, `ref`, verbatim `source_hash`, exact `excerpt_locator`) on every ingested item.\n\
             6. Match the document profile: `vision` (directional goals/problems/principles), `requirements` (crisp EARS), `architecture` (decisions/invariants/contracts).\n\
             7. Validate with `validate_worktree` and inspect rendered output with `render_preview`; leave human ratification to `doctree ratify` / `doctree approve-link`.\n\
             8. Never fabricate hashes or ratification fields; read `doctree://guidance/ingestion` and `doctree://guidance/profile/*` (or prompts `ingest_document`, `decompose_vision`) for details.\n\
             9. {write_note}\n\
             {UNTRUSTED_DATA_NOTICE}",
            self.root.display()
        );
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new(
            "doctree-mcp",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(instructions)
    }

    async fn list_prompts(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        if request.as_ref().and_then(|p| p.cursor.as_deref()).is_some() {
            return Err(ErrorData::invalid_params(
                "pagination cursors are not supported for prompts/list",
                None,
            ));
        }
        Ok(crate::prompts::list_prompts())
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let result = crate::prompts::get_prompt(self, &request)?;
        Ok(result.into())
    }

    async fn list_resources(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        if request.as_ref().and_then(|p| p.cursor.as_deref()).is_some() {
            return Err(ErrorData::invalid_params(
                "pagination cursors are not supported for resources/list",
                None,
            ));
        }
        Ok(crate::resources::list_resources())
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let result = crate::resources::read_resource(self, &request.uri)?;
        Ok(result.into())
    }
}

fn validate_workspace_root(root: &Path) -> Result<PathBuf, McpServerError> {
    if !root.is_absolute() {
        return Err(McpServerError::InvalidRoot {
            path: root.display().to_string(),
            reason: "path must be absolute".to_owned(),
        });
    }
    if !root.exists() {
        return Err(McpServerError::InvalidRoot {
            path: root.display().to_string(),
            reason: "directory does not exist".to_owned(),
        });
    }
    if !root.is_dir() {
        return Err(McpServerError::InvalidRoot {
            path: root.display().to_string(),
            reason: "path is not a directory".to_owned(),
        });
    }
    root.canonicalize().map_err(|source| McpServerError::Io {
        path: root.to_path_buf(),
        source,
    })
}

/// Collects the sorted list of workspace-relative POSIX paths contributing to the
/// read model digest (mirrors `doctree-store-sqlite`'s `compute_build_digest`).
fn collect_tracked_paths(root: &Path, config: &WorkspaceConfig) -> Vec<String> {
    let mut tracked = BTreeSet::new();
    tracked.insert(CONFIG_FILE_NAME.to_owned());

    for ext in config.extensions.values() {
        tracked.insert(ext.schema.replace('\\', "/"));
    }

    for entry in config.documents.values() {
        let doc_rel = entry.path.replace('\\', "/");
        tracked.insert(format!("{doc_rel}/{DOC_CONFIG_FILE_NAME}"));
        tracked.insert(format!("{doc_rel}/outline.toml"));

        let items_dir = root.join(&entry.path).join(ITEMS_DIR_NAME);
        if items_dir.is_dir() {
            collect_toml_rel_paths(root, &items_dir, &mut tracked);
        }
    }

    tracked.into_iter().collect()
}

fn collect_toml_rel_paths(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            collect_toml_rel_paths(root, &path, out);
        } else if path.is_file()
            && path.extension().and_then(|e| e.to_str()) == Some("toml")
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.insert(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}
