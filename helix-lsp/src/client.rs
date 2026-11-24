use crate::{
    Error, LanguageServerId, OffsetEncoding, Result, StartupError,
    connection::{self, Connection},
    file_operations::FileOperationsInterest,
    jsonrpc::{
        EditorMessage, Id, Message, Notification, Request, Response, Results, channel::Channel,
    },
    workspace,
};
use dashmap::DashSet;
use log::{error, info, warn};
use sonic_rs::{JsonValueTrait, Value};
use stdx::maybe;
use tokio_stream::wrappers::UnboundedReceiverStream;
#[allow(clippy::wildcard_imports)]
use types::{notification::*, request::*, *};

use helix_core::{
    ChangeSet, Rope, RopeSlice,
    syntax::config::{
        LanguageConfiguration, LanguageServerConfiguration, LanguageServerFeature, RootMarkers,
    },
};
use helix_loader::VERSION_AND_GIT_HASH;
use parking_lot::Mutex;
use serde::Deserialize;
use std::sync::{Arc, atomic::Ordering};
use std::{collections::HashMap, convert::From, path::PathBuf, time::Duration};
use std::{future::Future, sync::OnceLock};
use std::{path::Path, process::Stdio};
use tokio::{
    io::{BufReader, BufWriter},
    process::{Child, Command},
    sync::mpsc::{UnboundedReceiver, UnboundedSender},
};

fn workspace_for_uri(uri: Uri) -> WorkspaceFolder {
    WorkspaceFolder {
        name: uri
            .path()
            .rsplit('/')
            .find(|segment| !segment.is_empty())
            .map(|basename| basename.to_string())
            .unwrap_or_default(),
        uri,
    }
}

#[derive(Debug)]
pub struct LanguageServer {
    _process: Child,
    id: LanguageServerId,
    name: String,
    connection: Arc<Connection>,
    to_language_server: UnboundedSender<EditorMessage>,
    pub(crate) has_feature: DashSet<LanguageServerFeature>,
    pub(crate) capabilities: OnceLock<ServerCapabilities>,
    offset_encoding: OnceLock<OffsetEncoding>,
    pub(crate) file_operation_interest: OnceLock<FileOperationsInterest>,
    config: Option<Value>, // TODO: use concrete type?
    root_path: PathBuf,
    root_uri: Option<Uri>,
    // TODO:Find away to remove the need to track this state.
    /// Workspace folders added while the server is still initializing
    workspace_folders: Mutex<Vec<WorkspaceFolder>>,
    /// Default timeout for requests; the longest the server can go without responding.
    timeout: Duration,
}

impl LanguageServer {
    /// Takes both a `LanguageConfiguration` and `LanguageServerConfiguration` on to ensure that it is only called when it makes sense.
    #[expect(clippy::type_complexity)]
    pub fn start(
        id: LanguageServerId,
        name: String,
        language_config: &LanguageConfiguration,
        language_server_config: &LanguageServerConfiguration,
        doc_path: Option<&std::path::Path>,
        root_dirs: &[PathBuf],
    ) -> Result<(Arc<Self>, UnboundedReceiver<(LanguageServerId, Message)>), StartupError> {
        let (workspace, workspace_is_cwd) = helix_loader::find_workspace();
        let workspace = stdx::path::normalize(workspace);

        let root = crate::workspace::find(
            doc_path
                .and_then(|x| x.parent().and_then(|x| x.to_str()))
                .unwrap_or("."),
            &language_config.roots,
            language_config
                .workspace_lsp_roots
                .as_deref()
                .unwrap_or(root_dirs),
            &workspace,
            workspace_is_cwd,
        );

        // `root_uri` and `workspace_folder` can be empty in case there is no
        // workspace; `root_url` can not: use `workspace` as a fallback.
        let root_path = root.clone().unwrap_or_else(|| workspace.clone());
        let root_uri = root.and_then(|root| Uri::from_file_path(root).ok());

        info!("Starting lsp {name:?} in root {}", root_path.display());

        if let Some(globset) = &language_server_config.required_root_patterns
            && !root_path
                .read_dir()?
                .flatten()
                .map(|entry| entry.file_name())
                .any(|entry| globset.is_match(entry))
        {
            // TODO: Also show the globset that should be matched: https://github.com/BurntSushi/ripgrep/issues/3274
            warn!(
                "The lsp {name:?} tried to start at `{}` but failed to match it's 'required_root_patterns'",
                root_path.display()
            );
            return Err(StartupError::NoRequiredRootFound);
        }

        // Resolves the path to the binary
        let program = stdx::env::which(&language_server_config.command)?;

        let mut process = Command::new(program)
            .envs(&language_server_config.environment)
            .args(&language_server_config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(&root_path)
            // WARN: Process must be reaped on drop.
            .kill_on_drop(true)
            .spawn()?;

        // TODO: Do we need BufReader/Writer here? Or do we use async wrappers on unblock?
        let send = BufWriter::new(process.stdin.take().expect("Failed to open stdin"));
        let recv = BufReader::new(process.stdout.take().expect("Failed to open stdout"));
        let err = BufReader::new(process.stderr.take().expect("Failed to open stderr"));

        let (connection, from_language_server, to_language_server) = connection::open(
            id,
            name.clone(),
            Channel::new(recv),
            Channel::new(send),
            Channel::new(err),
        );

        let workspace_folders = root_uri
            .clone()
            .map(|root| vec![workspace_for_uri(root)])
            .unwrap_or_default();

        let language_server = Self {
            id,
            _process: process,
            name,
            connection,
            root_path,
            root_uri,
            to_language_server,
            has_feature: DashSet::new(),
            capabilities: OnceLock::new(),
            offset_encoding: OnceLock::new(),
            file_operation_interest: OnceLock::new(),
            config: language_server_config.config.clone(),
            timeout: Duration::from_secs(language_server_config.timeout),

            // TODO: Get rid of.
            workspace_folders: Mutex::new(workspace_folders),
        };

        Ok((Arc::new(language_server), from_language_server))
    }

    #[inline]
    pub const fn id(&self) -> LanguageServerId {
        let language_server = self;
        language_server.id
    }

    #[inline]
    pub fn name(&self) -> &str {
        let language_server = self;
        &language_server.name
    }

    #[inline]
    pub const fn config(&self) -> Option<&Value> {
        let language_server = self;
        language_server.config.as_ref()
    }

    #[inline]
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        let language_server = self;
        language_server.connection.is_initialized()
    }

    #[inline]
    pub fn set_as_initialized(&self) {
        let language_server = self;

        debug_assert!(!language_server.has_exited());
        debug_assert!(!language_server.is_shutdown());
        debug_assert!(!language_server.is_initialized());

        language_server
            .connection
            .is_initialized
            .store(true, Ordering::Release);
    }

    #[inline]
    #[must_use]
    pub fn is_shutdown(&self) -> bool {
        let language_server = self;
        language_server.connection.is_shutdown()
    }

    #[inline]
    #[must_use]
    pub fn has_exited(&self) -> bool {
        let language_server = self;
        language_server.connection.has_exited()
    }

    #[inline]
    #[must_use]
    pub fn supports_feature(&self, feature: LanguageServerFeature) -> bool {
        let language_server = self;
        language_server.has_feature.contains(&feature)
    }

    #[inline]
    #[must_use]
    pub fn capabilities(&self) -> &ServerCapabilities {
        let language_server = self;

        debug_assert!(language_server.is_initialized());

        language_server
            .capabilities
            .get()
            .expect("Only initialized language servers should be called")
    }

    #[inline]
    pub fn set_capabilities(&self, capabilities: ServerCapabilities) {
        let language_server = self;

        // NOTE: We do not support dynamic registration.
        let capabilities = language_server.capabilities.get_or_init(|| capabilities);

        if capabilities.completion_provider.is_some() {
            language_server
                .has_feature
                .insert(LanguageServerFeature::Completion);
        }

        if matches!(
            capabilities.hover_provider,
            Some(HoverProvider::Bool(true) | HoverProvider::HoverOptions(_))
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::Hover);
        }

        if capabilities.signature_help_provider.is_some() {
            language_server
                .has_feature
                .insert(LanguageServerFeature::SignatureHelp);
        }

        if matches!(
            capabilities.declaration_provider,
            Some(
                DeclarationProvider::Bool(true)
                    | DeclarationProvider::DeclarationOptions(_)
                    | DeclarationProvider::DeclarationRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::GotoDeclaration);
        }

        if matches!(
            capabilities.definition_provider,
            Some(DefinitionProvider::Bool(true) | DefinitionProvider::DefinitionOptions(_))
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::GotoDefinition);
        }

        if matches!(
            capabilities.type_definition_provider,
            Some(
                TypeDefinitionProvider::Bool(true)
                    | TypeDefinitionProvider::TypeDefinitionOptions(_)
                    | TypeDefinitionProvider::TypeDefinitionRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::GotoTypeDefinition);
        }

        if matches!(
            capabilities.implementation_provider,
            Some(
                ImplementationProvider::Bool(true)
                    | ImplementationProvider::ImplementationOptions(_)
                    | ImplementationProvider::ImplementationRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::GotoImplementation);
        }

        if matches!(
            capabilities.references_provider,
            Some(ReferencesProvider::Bool(true) | ReferencesProvider::ReferenceOptions(_))
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::GotoReference);
        }

        if matches!(
            capabilities.document_highlight_provider,
            Some(
                DocumentHighlightProvider::Bool(true)
                    | DocumentHighlightProvider::DocumentHighlightOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::DocumentHighlight);
        }

        if matches!(
            capabilities.document_symbol_provider,
            Some(
                DocumentSymbolProvider::Bool(true)
                    | DocumentSymbolProvider::DocumentSymbolOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::DocumentSymbol);
        }

        if matches!(
            capabilities.code_action_provider,
            Some(CodeActionProvider::Bool(true) | CodeActionProvider::CodeActionOptions(_))
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::CodeAction);
        }

        if matches!(
            capabilities.code_action_provider,
            Some(CodeActionProvider::Bool(true) | CodeActionProvider::CodeActionOptions(_))
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::CodeAction);
        }

        if matches!(
            capabilities.code_lens_provider,
            Some(CodeLensOptions {
                resolve_provider: Some(true),
                ..
            })
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::CodeLens);
        }

        if capabilities.document_link_provider.is_some() {
            language_server
                .has_feature
                .insert(LanguageServerFeature::DocumentLink);
        }

        if matches!(
            capabilities.color_provider,
            Some(
                ColorProvider::Bool(true)
                    | ColorProvider::DocumentColorOptions(_)
                    | ColorProvider::DocumentColorRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::Color);
        }

        if matches!(
            capabilities.document_formatting_provider,
            Some(
                DocumentFormattingProvider::Bool(true)
                    | DocumentFormattingProvider::DocumentFormattingOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::DocumentFormatting);
        }

        if matches!(
            capabilities.document_range_formatting_provider,
            Some(
                DocumentRangeFormattingProvider::Bool(true)
                    | DocumentRangeFormattingProvider::DocumentRangeFormattingOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::DocumentRangeFormatting);
        }

        if capabilities.document_on_type_formatting_provider.is_some() {
            language_server
                .has_feature
                .insert(LanguageServerFeature::DocumentOnTypeFormatting);
        }

        if matches!(
            capabilities.rename_provider,
            Some(RenameProvider::Bool(true) | RenameProvider::RenameOptions(_))
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::Rename);
        }

        if matches!(
            capabilities.folding_range_provider,
            Some(
                FoldingRangeProvider::Bool(true)
                    | FoldingRangeProvider::FoldingRangeOptions(_)
                    | FoldingRangeProvider::FoldingRangeRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::FoldingRange);
        }

        if capabilities.execute_command_provider.is_some() {
            language_server
                .has_feature
                .insert(LanguageServerFeature::ExecuteCommand);
        }

        if matches!(
            capabilities.selection_range_provider,
            Some(
                SelectionRangeProvider::Bool(true)
                    | SelectionRangeProvider::SelectionRangeOptions(_)
                    | SelectionRangeProvider::SelectionRangeRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::SelectionRange);
        }

        if matches!(
            capabilities.linked_editing_range_provider,
            Some(
                LinkedEditingRangeProvider::Bool(true)
                    | LinkedEditingRangeProvider::LinkedEditingRangeOptions(_)
                    | LinkedEditingRangeProvider::LinkedEditingRangeRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::LinkedEditingRange);
        }

        if matches!(
            capabilities.linked_editing_range_provider,
            Some(
                LinkedEditingRangeProvider::Bool(true)
                    | LinkedEditingRangeProvider::LinkedEditingRangeOptions(_)
                    | LinkedEditingRangeProvider::LinkedEditingRangeRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::LinkedEditingRange);
        }

        if matches!(
            capabilities.call_hierarchy_provider,
            Some(
                CallHierarchyProvider::Bool(true)
                    | CallHierarchyProvider::CallHierarchyOptions(_)
                    | CallHierarchyProvider::CallHierarchyRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::CallHierarchy);
        }

        if capabilities.semantic_tokens_provider.is_some() {
            language_server
                .has_feature
                .insert(LanguageServerFeature::SemanticTokens);
        }

        if matches!(
            capabilities.moniker_provider,
            Some(
                MonikerProvider::Bool(true)
                    | MonikerProvider::MonikerOptions(_)
                    | MonikerProvider::MonikerRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::Moniker);
        }

        if matches!(
            capabilities.type_hierarchy_provider,
            Some(
                TypeHierarchyProvider::Bool(true)
                    | TypeHierarchyProvider::TypeHierarchyOptions(_)
                    | TypeHierarchyProvider::TypeHierarchyRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::TypeHierarchy);
        }

        if matches!(
            capabilities.inline_value_provider,
            Some(
                InlineValueProvider::Bool(true)
                    | InlineValueProvider::InlineValueOptions(_)
                    | InlineValueProvider::InlineValueRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::InlineValue);
        }

        if matches!(
            capabilities.inlay_hint_provider,
            Some(
                InlayHintProvider::Bool(true)
                    | InlayHintProvider::InlayHintOptions(_)
                    | InlayHintProvider::InlayHintRegistrationOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::TypeHierarchy);
        }

        if capabilities.diagnostic_provider.is_some() {
            language_server
                .has_feature
                .insert(LanguageServerFeature::Diagnostic);
        }

        if matches!(
            capabilities.workspace_symbol_provider,
            Some(
                WorkspaceSymbolProvider::Bool(true)
                    | WorkspaceSymbolProvider::WorkspaceSymbolOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::Diagnostic);
        }

        if matches!(
            capabilities.inline_completion_provider,
            Some(
                InlineCompletionProvider::Bool(true)
                    | InlineCompletionProvider::InlineCompletionOptions(_)
            )
        ) {
            language_server
                .has_feature
                .insert(LanguageServerFeature::InlineCompletion);
        }

        language_server
            .file_operation_interest
            .get_or_init(|| FileOperationsInterest::new(&capabilities));

        // TODO: Workspace capabilities (workspaceFolders, fileOperations, textDocumentContent, etc.)
    }

    #[inline]
    #[must_use]
    pub fn offset_encoding(&self) -> OffsetEncoding {
        let language_server = self;

        debug_assert!(language_server.is_initialized());

        *language_server
            .offset_encoding
            .get()
            .expect("only initialized language servers should be called")
    }

    #[inline]
    pub fn set_offset_encoding(&self, kind: PositionEncodingKind) {
        let language_server = self;

        let offset_encoding = match kind {
            PositionEncodingKind::UTF8 => OffsetEncoding::Utf8,
            PositionEncodingKind::UTF16 => OffsetEncoding::Utf16,
            PositionEncodingKind::UTF32 => OffsetEncoding::Utf32,
        };

        language_server
            .offset_encoding
            .get_or_init(|| offset_encoding);
    }

    #[inline]
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        let language_server = self;
        language_server.timeout
    }

    #[inline]
    pub(crate) fn file_operations_interest(&self) -> &FileOperationsInterest {
        let language_server = self;

        debug_assert!(language_server.is_initialized());

        language_server
            .file_operation_interest
            .get()
            .expect("only initialized language servers should be called")
    }

    #[inline]
    pub(crate) fn remove_pending_request(&self, id: &Id) {
        let language_server = self;
        language_server.connection.pending_requests.remove(id);
    }

    #[inline]
    pub fn workspace_folders(&self) -> Vec<WorkspaceFolder> {
        let language_server = self;
        language_server.workspace_folders.lock().clone()
    }

    #[inline]
    fn add_workspace_folder(
        &self,
        root_uri: Option<Uri>,
        change_notifications: Option<&ChangeNotifications>,
    ) {
        let language_sever = self;

        // If `root_uri` is `None` it just means that there isn't really any
        // LSP workspace associated with this file.
        //
        // For servers that support multiple workspaces, there is just one server,
        // so we can always just use that shared instance; no need to add a new
        // workspace root here as there is no logical root for this file let the
        // server deal with this.
        let Some(root_uri) = root_uri else {
            return;
        };

        // Server supports workspace folders, let's add the new root to the list.
        language_sever
            .workspace_folders
            .lock()
            .push(workspace_for_uri(root_uri.clone()));

        if Some(&ChangeNotifications::Bool(false)) == change_notifications {
            // Server specifically opted out of `DidWorkspaceChange` notifications;
            // assume the server will request the workspace folders itself
            // and that we can therefore reuse the client (but are done now).
            return;
        }

        language_sever.did_change_workspace(vec![workspace_for_uri(root_uri)], Vec::new())
    }

    /// Merge `FormattingOptions` with `config.format` and return it.
    fn get_merged_formatting_options(&self, options: FormattingOptions) -> FormattingOptions {
        let config_format = self
            .config
            .as_ref()
            .and_then(|cfg| cfg.get("format"))
            .and_then(|fmt| HashMap::<String, FormattingProperty>::deserialize(fmt).ok());

        if let Some(mut properties) = config_format {
            // Passed in options take precedence over `config.format`.
            properties.extend(options.properties);
            FormattingOptions {
                properties,
                ..options
            }
        } else {
            options
        }
    }

    pub fn try_add_doc(
        self: &Arc<Self>,
        root_markers: &RootMarkers,
        manual_roots: &[PathBuf],
        doc_path: Option<&std::path::Path>,
        supports_workspaces: bool,
    ) -> bool {
        maybe!(supports_workspaces);

        let language_server = self;

        let (workspace, workspace_is_cwd) = {
            let (workspace, workspace_is_cwd) = helix_loader::find_workspace();
            (stdx::path::normalize(workspace), workspace_is_cwd)
        };

        let root = workspace::find(
            doc_path
                .and_then(|x| x.parent().and_then(|x| x.to_str()))
                .unwrap_or("."),
            root_markers,
            manual_roots,
            &workspace,
            workspace_is_cwd,
        );

        let root_uri = root
            .as_ref()
            .and_then(|root| Uri::from_file_path(root).ok());

        if language_server.root_path == root.unwrap_or(workspace)
            || root_uri.as_ref().is_some_and(|root_uri| {
                language_server
                    .workspace_folders
                    .lock()
                    .iter()
                    .any(|workspace| &workspace.uri == root_uri)
            })
        {
            // Workspace URI is already registered so we can use this client
            return true;
        }

        // TODO: Can move to top? Or even handle at callsite instead?
        // This server definitely doesn't support multiple workspace; no need to check capabilities
        if !supports_workspaces {
            return false;
        }

        // TODO: Move to main loop?
        let Some(capabilities) = Some(&language_server.has_feature) else {
            let language_server = Arc::clone(language_server);
            // Initialization hasn't finished yet; deal with this new root later.
            //
            // TODO:
            // In the edge-case that a **new root** is added for an LSP that **doesn't
            // support workspace_folders** before initaliation is finished the new roots are
            // ignored.
            //
            // That particular edge-case would require retroactively spawning new LSP
            // clients and therefore also require us to retroactively update the corresponding
            // documents LSP client handle. It's doable but a pretty weird edge-case so let's
            // wait and see if anyone ever runs into it.
            tokio::spawn(async move {
                // language_server.initialize_notify.notified().await;

                if let Some(workspace_folders_caps) = language_server
                    .capabilities()
                    .workspace
                    .as_ref()
                    .and_then(|cap| cap.workspace_folders.as_ref())
                    .filter(|cap| cap.supported.unwrap_or(false))
                {
                    language_server.add_workspace_folder(
                        root_uri,
                        workspace_folders_caps.change_notifications.as_ref(),
                    );
                }
            });

            return true;
        };

        if let Some(workspace_folders_caps) = language_server
            .capabilities()
            .workspace
            .as_ref()
            .and_then(|cap| cap.workspace_folders.as_ref())
            .filter(|cap| cap.supported.unwrap_or(false))
        {
            language_server.add_workspace_folder(
                root_uri,
                workspace_folders_caps.change_notifications.as_ref(),
            );
            true
        } else {
            // The server doesn't support multi workspaces; we need a new client.
            false
        }
    }

    /// Send a request to the language server.
    #[inline]
    fn request(&self, Request { method, params }: Request) -> Id {
        let language_server = self;

        let id = language_server.connection.next_id();

        let message = EditorMessage::Request {
            id: id.clone(),
            method,
            params,

            sender: None,
            token: None,
        };

        // TODO: Return error? Only errors when the channel is closed
        // or dropped.
        _ = language_server.to_language_server.send(message);

        id
    }

    /// Send a request to the language server and send the result back via `sender`.
    #[inline]
    #[must_use]
    fn request_with_result(
        &self,
        Request { method, params }: Request,
    ) -> (Id, UnboundedReceiver<Results>) {
        let language_server = self;

        let id = language_server.connection.next_id();

        let (sender, results) = tokio::sync::mpsc::unbounded_channel();

        let message = EditorMessage::Request {
            id: id.clone(),
            method,
            params,

            sender: Some(sender),
            token: None,
        };

        _ = language_server.to_language_server.send(message);

        (id, results)
    }

    // TODO: Need to add some more defensive checks to make sure that the token being
    // sent is the same one passed in.
    //
    /// Send a request to the language server and get the results back via a stream.
    #[inline]
    #[must_use]
    #[expect(unused)]
    fn request_with_partial_results(
        &self,
        Request { method, params }: Request,
        token: ProgressToken,
    ) -> (Id, UnboundedReceiverStream<Results>) {
        let language_server = self;

        let id = language_server.connection.next_id();

        let (sender, results) = tokio::sync::mpsc::unbounded_channel();

        let message = EditorMessage::Request {
            id: id.clone(),
            method,
            params,

            sender: Some(sender),
            token: Some(token),
        };

        _ = language_server.to_language_server.send(message);

        (id, UnboundedReceiverStream::new(results))
    }

    #[inline]
    pub fn cancel(&self, id: Id) {
        let language_server = self;

        language_server.remove_pending_request(&id);

        let params = CancelParams { id: id.into() };
        let notification = Notification::with_params::<Cancel>(params);

        language_server.notify(notification);
    }

    /// Send a RPC notification to the language server.
    #[inline]
    pub fn notify(&self, Notification { method, params }: Notification) {
        let to_language_server = &self.to_language_server;

        let message = EditorMessage::Notification { method, params };

        if let Err(err) = to_language_server.send(message) {
            std::hint::cold_path();
            error!(
                "Failed to send notification to server '{}': {err}",
                self.name
            );
        }
    }

    /// Reply to a language server RPC call.
    #[inline]
    pub fn respond(&self, Response { id, result }: Response) -> Result<()> {
        let to_language_server = self.to_language_server.clone();

        let message = EditorMessage::Response { id, result };

        to_language_server
            .send(message)
            .map_err(|err| Error::Other(err.into()))?;

        Ok(())
    }

    // -------------------------------------------------------------------------------------------
    // General messages
    // -------------------------------------------------------------------------------------------

    #[cold]
    #[inline(never)]
    #[expect(clippy::too_many_lines)]
    pub(crate) fn initialize(&self, enable_snippets: bool) {
        let language_server = self;

        if let Some(config) = &language_server.config {
            info!("Using custom LSP config: {config}");
        }

        let params = InitializeParams {
            // TODO: Look to see if this is correct.
            #[expect(clippy::cast_possible_wrap)]
            process_id: Some(std::process::id() as i32),
            // NOTE:
            // `root_path` is deprecated; some clients like
            // `pyright` still use it, so we specify both.
            #[expect(deprecated)]
            root_path: language_server
                .root_path
                .to_str()
                .map(|path| RootPath::String(path.to_owned())),
            #[expect(deprecated)]
            root_uri: language_server.root_uri.clone(),
            workspace_folders_initialize_params: WorkspaceFoldersInitializeParams {
                workspace_folders: Some(WorkspaceFolders::WorkspaceFolderList(
                    language_server.workspace_folders.lock().clone(),
                )),
            },
            initialization_options: language_server.config.clone(),
            capabilities: ClientCapabilities {
                workspace: Some(WorkspaceClientCapabilities {
                    configuration: Some(true),
                    did_change_configuration: Some(DidChangeConfigurationClientCapabilities {
                        dynamic_registration: Some(false),
                    }),
                    workspace_folders: Some(true),
                    apply_edit: Some(true),
                    symbol: Some(WorkspaceSymbolClientCapabilities {
                        dynamic_registration: Some(false),
                        symbol_kind: Some(ClientSymbolKindOptions {
                            value_set: Some(SymbolKind::all()),
                        }),
                        ..Default::default()
                    }),
                    execute_command: Some(ExecuteCommandClientCapabilities {
                        dynamic_registration: Some(false),
                    }),
                    inlay_hint: Some(InlayHintWorkspaceClientCapabilities {
                        refresh_support: Some(false),
                    }),
                    workspace_edit: Some(WorkspaceEditClientCapabilities {
                        document_changes: Some(true),
                        resource_operations: Some(vec![
                            ResourceOperationKind::Create,
                            ResourceOperationKind::Rename,
                            ResourceOperationKind::Delete,
                        ]),
                        failure_handling: Some(FailureHandlingKind::Abort),
                        normalizes_line_endings: Some(false),
                        change_annotation_support: None,
                        metadata_support: None,
                        snippet_edit_support: None,
                    }),
                    did_change_watched_files: Some(DidChangeWatchedFilesClientCapabilities {
                        dynamic_registration: Some(true),
                        relative_pattern_support: Some(true),
                    }),
                    file_operations: Some(FileOperationClientCapabilities {
                        will_create: Some(true),
                        did_create: Some(true),
                        will_rename: Some(true),
                        did_rename: Some(true),
                        will_delete: Some(true),
                        did_delete: Some(true),
                        ..Default::default()
                    }),
                    diagnostics: Some(DiagnosticWorkspaceClientCapabilities {
                        refresh_support: Some(true),
                    }),
                    ..Default::default()
                }),
                text_document: Some(TextDocumentClientCapabilities {
                    completion: Some(CompletionClientCapabilities {
                        completion_item: Some(ClientCompletionItemOptions {
                            snippet_support: Some(enable_snippets),
                            resolve_support: Some(ClientCompletionItemResolveOptions {
                                properties: vec![
                                    String::from("documentation"),
                                    String::from("detail"),
                                    String::from("additionalTextEdits"),
                                ],
                            }),
                            insert_replace_support: Some(true),
                            deprecated_support: Some(true),
                            tag_support: Some(CompletionItemTagOptions {
                                value_set: vec![CompletionItemTag::Deprecated],
                            }),
                            ..Default::default()
                        }),
                        completion_item_kind: Some(ClientCompletionItemOptionsKind {
                            value_set: Some(CompletionItemKind::all()),
                        }),
                        context_support: Some(true),
                        ..Default::default()
                    }),
                    synchronization: Some(TextDocumentSyncClientCapabilities {
                        did_save: Some(true),
                        ..Default::default()
                    }),
                    declaration: Some(DeclarationClientCapabilities {
                        dynamic_registration: Some(false),
                        link_support: Some(true),
                    }),
                    definition: Some(DefinitionClientCapabilities {
                        dynamic_registration: Some(false),
                        link_support: Some(true),
                    }),
                    type_definition: Some(TypeDefinitionClientCapabilities {
                        dynamic_registration: Some(false),
                        link_support: Some(true),
                    }),
                    implementation: Some(ImplementationClientCapabilities {
                        dynamic_registration: Some(false),
                        link_support: Some(true),
                    }),
                    color_provider: Some(DocumentColorClientCapabilities {
                        dynamic_registration: Some(false),
                    }),
                    hover: Some(HoverClientCapabilities {
                        // If not specified, `rust-analyzer` returns plaintext
                        // marked as Markdown, but badly formatted.
                        content_format: Some(vec![MarkupKind::Markdown]),
                        ..Default::default()
                    }),
                    signature_help: Some(SignatureHelpClientCapabilities {
                        signature_information: Some(ClientSignatureInformationOptions {
                            documentation_format: Some(vec![MarkupKind::Markdown]),
                            parameter_information: Some(
                                ClientSignatureParameterInformationOptions {
                                    label_offset_support: Some(true),
                                },
                            ),
                            active_parameter_support: Some(true),
                            no_active_parameter_support: None,
                        }),
                        ..Default::default()
                    }),
                    rename: Some(RenameClientCapabilities {
                        dynamic_registration: Some(false),
                        prepare_support: Some(true),
                        prepare_support_default_behavior: None,
                        honors_change_annotations: Some(false),
                    }),
                    formatting: Some(DocumentFormattingClientCapabilities {
                        dynamic_registration: Some(false),
                    }),
                    code_action: Some(CodeActionClientCapabilities {
                        code_action_literal_support: Some(ClientCodeActionLiteralOptions {
                            code_action_kind: ClientCodeActionKindOptions {
                                value_set: vec![
                                    CodeActionKind::Empty,
                                    CodeActionKind::QuickFix,
                                    CodeActionKind::Refactor,
                                    CodeActionKind::RefactorExtract,
                                    CodeActionKind::RefactorInline,
                                    CodeActionKind::RefactorRewrite,
                                    CodeActionKind::Source,
                                    CodeActionKind::SourceOrganizeImports,
                                    CodeActionKind::SourceFixAll,
                                ],
                            },
                        }),
                        is_preferred_support: Some(true),
                        disabled_support: Some(true),
                        data_support: Some(true),
                        resolve_support: Some(ClientCodeActionResolveOptions {
                            properties: vec!["edit".to_owned(), "command".to_owned()],
                        }),
                        ..Default::default()
                    }),
                    diagnostic: Some(DiagnosticClientCapabilities {
                        dynamic_registration: Some(false),
                        related_document_support: Some(true),
                        ..Default::default()
                    }),
                    publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                        version_support: Some(true),
                        diagnostics_capabilities: DiagnosticsCapabilities {
                            tag_support: Some(ClientDiagnosticsTagOptions {
                                value_set: vec![
                                    DiagnosticTag::Unnecessary,
                                    DiagnosticTag::Deprecated,
                                ],
                            }),
                            ..Default::default()
                        },
                    }),
                    inlay_hint: Some(InlayHintClientCapabilities {
                        dynamic_registration: Some(false),
                        resolve_support: None,
                    }),
                    document_link: Some(DocumentLinkClientCapabilities {
                        dynamic_registration: Some(false),
                        tooltip_support: Some(false),
                    }),
                    call_hierarchy: Some(CallHierarchyClientCapabilities {
                        dynamic_registration: Some(false),
                    }),
                    document_symbol: Some(DocumentSymbolClientCapabilities {
                        dynamic_registration: Some(false),
                        symbol_kind: Some(ClientSymbolKindOptions {
                            value_set: Some(SymbolKind::all()),
                        }),
                        hierarchical_document_symbol_support: Some(false),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                window: Some(WindowClientCapabilities {
                    show_message: Some(ShowMessageRequestClientCapabilities {
                        message_action_item: Some(ClientShowMessageActionItemOptions {
                            additional_properties_support: Some(true),
                        }),
                    }),
                    work_done_progress: Some(true),
                    show_document: Some(ShowDocumentClientCapabilities { support: true }),
                }),
                general: Some(GeneralClientCapabilities {
                    // NOTE:
                    // Order matters here; server looks at each element in
                    // order until it finds one it supports; support `utf-8`
                    // first.
                    position_encodings: Some(vec![
                        PositionEncodingKind::UTF8,
                        PositionEncodingKind::UTF16,
                        PositionEncodingKind::UTF32,
                    ]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            trace: None,
            client_info: Some(ClientInfo {
                name: String::from("helix"),
                version: Some(String::from(VERSION_AND_GIT_HASH)),
            }),
            locale: None, // TODO
            work_done_progress_params: WorkDoneProgressParams::default(),
        };

        let request = Request::with_params::<InitializeRequest>(params);

        language_server.request(request);
    }

    #[cold]
    pub fn shutdown(&self) {
        let language_server = self;
        let request = Request::new::<ShutdownRequest>();
        language_server.request(request);
    }

    #[cold]
    pub fn exit(&self) {
        let language_server = self;
        let notification = Notification::new::<ExitNotification>();
        language_server.notify(notification);
    }

    // TODO: This is not spec compliant (spec says to wait to receive shutdown
    // response); need to see why this exists.
    //
    // Sends the LSP shutdown request followed immediately by the exit
    // notification, without waiting for the shutdown response (fire-and-forget):
    //
    // The server receives both in order and exits on its own; any late shutdown
    // response is discarded. Quitting therefore never blocks on a slow server
    // (e.g. gopls flushing ~1k log messages before it would answer `shutdown`).
    //
    // The child process is not waited on here: it is killed by `kill_on_drop`
    // when this `Client` is dropped. `close_language_servers` first gives a short
    // grace window so the `exit` reaches stdin and well-behaved servers can begin
    // exiting before the kill.
    #[cold]
    pub fn force_shutdown(&self) {
        let langauage_server = self;
        langauage_server.shutdown();
        langauage_server.exit();
    }

    // TODO: Don't this we need this any more?
    // Resolves once the `exit` notification has been written to the server's stdin
    // (i.e. helix's *outbound* write completed — independent of how slow the server
    // is, since it doesn't wait for any server response).
    pub async fn wait_shutdown_flushed(&self) {
        // self.shutdown_flushed.notified().await;
        todo!()
    }

    #[inline]
    pub fn did_change_configuration(&self, settings: Value) {
        let language_server = self;
        let params = DidChangeConfigurationParams { settings };
        let notification = Notification::with_params::<DidChangeConfigurationNotification>(params);
        language_server.notify(notification);
    }

    #[inline]
    pub fn did_change_workspace(&self, added: Vec<WorkspaceFolder>, removed: Vec<WorkspaceFolder>) {
        debug_assert!(!added.is_empty() && !removed.is_empty());
        maybe!(added.is_empty());
        maybe!(removed.is_empty());

        let language_server = self;

        let params = DidChangeWorkspaceFoldersParams {
            event: WorkspaceFoldersChangeEvent { added, removed },
        };
        let notification =
            Notification::with_params::<DidChangeWorkspaceFoldersNotification>(params);

        language_server.notify(notification);
    }

    #[inline]
    fn file_operation_uri(path: &Path, is_dir: bool) -> Option<Uri> {
        let url = if is_dir {
            Uri::from_directory_path(path).ok()?
        } else {
            Uri::from_file_path(path).ok()?
        };

        Some(url)
    }

    pub fn will_create(
        &self,
        path: &Path,
        is_dir: bool,
    ) -> Option<impl Future<Output = Result<Option<Box<WorkspaceEdit>>>>> {
        debug_assert!(!path.exists());

        let language_server = self;
        let capabilities = language_server.file_operations_interest();

        if !capabilities.will_create.has_interest(path, is_dir) {
            return None;
        }

        let files = vec![FileCreate {
            uri: Self::file_operation_uri(path, is_dir)?,
        }];
        let params = CreateFilesParams { files };
        let request = Request::with_params::<WillCreateFilesRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::WillCreateFiles(WillCreateFilesResult(result)))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn did_create(&self, path: &Path, is_dir: bool) -> Option<()> {
        debug_assert!(path.exists());

        let language_server = self;
        let capabilities = language_server.file_operations_interest();

        if !capabilities.did_create.has_interest(path, is_dir) {
            return None;
        }

        let files = vec![FileCreate {
            uri: Self::file_operation_uri(path, is_dir)?,
        }];
        let params = CreateFilesParams { files };
        let notification = Notification::with_params::<DidCreateFilesNotification>(params);

        language_server.notify(notification);

        Some(())
    }

    pub fn will_rename(
        &self,
        old_path: &Path,
        new_path: &Path,
        is_dir: bool,
    ) -> Option<impl Future<Output = Result<Option<Box<WorkspaceEdit>>>>> {
        debug_assert_ne!(new_path, old_path);

        let language_server = self;
        let capabilities = language_server.file_operations_interest();

        if !capabilities.will_rename.has_interest(old_path, is_dir) {
            return None;
        }

        let files = vec![FileRename {
            old_uri: Self::file_operation_uri(old_path, is_dir)?,
            new_uri: Self::file_operation_uri(new_path, is_dir)?,
        }];

        let params = RenameFilesParams { files };
        let request = Request::with_params::<WillRenameFilesRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::WillRenameFiles(WillRenameFilesResult(result)))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn did_rename(&self, old: &Path, new: &Path, is_dir: bool) -> Option<()> {
        debug_assert_ne!(new, old);

        let language_server = self;
        let capabilities = language_server.file_operations_interest();

        if !capabilities.did_rename.has_interest(new, is_dir) {
            return None;
        }

        let files = vec![FileRename {
            old_uri: Self::file_operation_uri(old, is_dir)?,
            new_uri: Self::file_operation_uri(new, is_dir)?,
        }];
        let params = RenameFilesParams { files };
        let notification = Notification::with_params::<DidRenameFilesNotification>(params);

        language_server.notify(notification);

        Some(())
    }

    pub fn will_delete(
        &self,
        path: &Path,
        is_dir: bool,
    ) -> Option<impl Future<Output = Result<Option<Box<WorkspaceEdit>>>>> {
        debug_assert!(path.exists());

        let language_server = self;
        let capabilities = language_server.file_operations_interest();

        if !capabilities.will_delete.has_interest(path, is_dir) {
            return None;
        }

        let files = vec![FileDelete {
            uri: Self::file_operation_uri(path, is_dir)?,
        }];
        let params = DeleteFilesParams { files };
        let request = Request::with_params::<WillDeleteFilesRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::WillDeleteFiles(WillDeleteFilesResult(result)))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn did_delete(&self, path: &Path, is_dir: bool) -> Option<()> {
        debug_assert!(!path.exists());

        let language_server = self;
        let capabilities = language_server.file_operations_interest();

        if !capabilities.did_delete.has_interest(path, is_dir) {
            return None;
        }

        let files = vec![FileDelete {
            uri: Self::file_operation_uri(path, is_dir)?,
        }];
        let params = DeleteFilesParams { files };
        let notification = Notification::with_params::<DidDeleteFilesNotification>(params);

        language_server.notify(notification);

        Some(())
    }

    pub fn text_document_did_open(&self, uri: Uri, version: i32, doc: &Rope, language_id: String) {
        maybe!(doc.len_bytes() == 0);

        let language_server = self;

        let params = DidOpenTextDocumentParams {
            text_document: TextDocumentItem {
                uri,
                language_id: LanguageKind::from(language_id),
                version,
                text: String::from(doc),
            },
        };
        let notification = Notification::with_params::<DidOpenTextDocumentNotification>(params);

        language_server.notify(notification)
    }

    #[inline]
    pub fn changeset_to_changes(
        old_text: &Rope,
        new_text: &Rope,
        changeset: &ChangeSet,
        offset_encoding: OffsetEncoding,
    ) -> Vec<TextDocumentContentChangeEvent> {
        use crate::util::pos_to_lsp_pos;
        use helix_core::Operation::*;

        // TRICKY: This is dumb.
        //
        // TextEdit describes changes to the initial doc (concurrent), but
        // TextDocumentContentChangeEvent describes a series of changes (sequential).
        // So S -> S1 -> S2, meaning positioning depends on the previous edits.
        //
        // Calculation is therefore a bunch trickier.
        #[inline]
        fn traverse(pos: Position, text: RopeSlice, offset_encoding: OffsetEncoding) -> Position {
            let Position {
                mut line,
                mut character,
            } = pos;

            let mut chars = text.chars().peekable();

            while let Some(ch) = chars.next() {
                // LSP only considers \n, \r or \r\n as line endings
                if ch == '\n' || ch == '\r' {
                    // consume a \r\n
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }

                    line += 1;
                    character = 0;
                } else {
                    character += match offset_encoding {
                        OffsetEncoding::Utf8 => ch.len_utf8() as u32,
                        OffsetEncoding::Utf16 => ch.len_utf16() as u32,
                        OffsetEncoding::Utf32 => 1,
                    };
                }
            }

            Position { line, character }
        }

        let old_text = old_text.slice(..);

        let mut operations = changeset.changes().iter().peekable();
        let mut changes = Vec::new();

        let mut old_pos = 0;
        let mut new_pos = 0;

        while let Some(change) = operations.next() {
            let len = match change {
                Delete(i) | Retain(i) => *i,
                Insert(_) => 0,
            };

            let mut old_end = old_pos + len;

            match change {
                Retain(i) => {
                    new_pos += i;
                }
                Delete(_) => {
                    let start = pos_to_lsp_pos(new_text, new_pos, offset_encoding);
                    let end = traverse(start, old_text.slice(old_pos..old_end), offset_encoding);

                    // deletion
                    changes.push(
                        TextDocumentContentChangeEvent::TextDocumentContentChangePartial(
                            TextDocumentContentChangePartial {
                                range: Range::new(start, end),
                                #[expect(deprecated)]
                                range_length: None,
                                text: "".to_string(),
                            },
                        ),
                    );
                }
                Insert(text) => {
                    let start = pos_to_lsp_pos(new_text, new_pos, offset_encoding);

                    new_pos += text.chars().count();

                    // A subsequent delete means a replace, consume it
                    let end = match operations.peek() {
                        Some(Delete(len)) => {
                            old_end = old_pos + len;
                            let end =
                                traverse(start, old_text.slice(old_pos..old_end), offset_encoding);

                            operations.next();

                            // replacement
                            end
                        }
                        // insert
                        _ => start,
                    };

                    changes.push(
                        TextDocumentContentChangeEvent::TextDocumentContentChangePartial(
                            TextDocumentContentChangePartial {
                                range: Range::new(start, end),
                                #[expect(deprecated)]
                                range_length: None,
                                text: text.to_string(),
                            },
                        ),
                    );
                }
            }

            old_pos = old_end;
        }

        changes
    }

    // TODO: Really should be checking if server supports the capability before
    // calling.
    //
    // `language_server.has_capability::<C: Capability>() -> bool { C::supports(&self.capabilities) }`?
    // `language_server.has_capability(capability: LanguageServerCapability) -> bool { self.capabilities.contains(&capability) }`?
    #[inline(always)]
    pub fn text_document_did_change(
        &self,
        text_document: VersionedTextDocumentIdentifier,
        old_text: &Rope,
        new_text: &Rope,
        changes: &ChangeSet,
    ) -> Option<()> {
        let language_server = self;
        let capabilities = &language_server.capabilities();

        // TODO: Still need capabilities?
        // Return early if the server does not support document sync.
        let sync_capabilities = match capabilities.text_document_sync {
            Some(
                TextDocumentSync::Kind(kind)
                | TextDocumentSync::Options(TextDocumentSyncOptions {
                    change: Some(kind), ..
                }),
            ) => kind,
            // None | SyncOptions { changes: None }
            _ => return None,
        };

        let changes = match sync_capabilities {
            TextDocumentSyncKind::Full => {
                vec![
                    TextDocumentContentChangeEvent::TextDocumentContentChangeWholeDocument(
                        TextDocumentContentChangeWholeDocument {
                            text: new_text.to_string(),
                        },
                    ),
                ]
            }
            TextDocumentSyncKind::Incremental => Self::changeset_to_changes(
                old_text,
                new_text,
                changes,
                language_server.offset_encoding(),
            ),
            TextDocumentSyncKind::None => return None,
            TextDocumentSyncKind::Custom(kind) => unimplemented!("{:?}", kind),
        };

        let params = DidChangeTextDocumentParams {
            text_document,
            content_changes: changes,
        };

        let notification = Notification::with_params::<DidChangeTextDocumentNotification>(params);

        language_server.notify(notification);

        Some(())
    }

    pub fn text_document_did_close(&self, text_document: TextDocumentIdentifier) {
        let language_server = self;
        let params = DidCloseTextDocumentParams { text_document };
        let notification = Notification::with_params::<DidCloseTextDocumentNotification>(params);
        language_server.notify(notification);
    }

    // will_save / will_save_wait_until

    pub fn text_document_did_save(
        &self,
        text_document: TextDocumentIdentifier,
        text: &Rope,
    ) -> Option<()> {
        let language_server = self;
        let capabilities = &language_server.capabilities();

        let include_text = match &capabilities.text_document_sync.as_ref()? {
            TextDocumentSync::Options(TextDocumentSyncOptions { save: options, .. }) => {
                match options.as_ref()? {
                    Save::Bool(true) => false,
                    Save::SaveOptions(SaveOptions { include_text }) => {
                        include_text.unwrap_or(false)
                    }
                    Save::Bool(false) => return None,
                }
            }
            // see: https://github.com/microsoft/language-server-protocol/issues/288
            TextDocumentSync::Kind(_) => false,
        };

        let params = DidSaveTextDocumentParams {
            text_document,
            text: include_text.then_some(text.into()),
        };
        let notification = Notification::with_params::<DidSaveTextDocumentNotification>(params);

        language_server.notify(notification);

        Some(())
    }

    pub fn completion(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
        context: CompletionContext,
    ) -> Option<impl Future<Output = Result<Option<CompletionResponse>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::Completion) {
            return None;
        }

        let params = CompletionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            context: Some(context),
            // TODO: support these tokens by async receiving and updating the choice list
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };
        let request = Request::with_params::<CompletionRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::Completion(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn resolve_completion_item(
        &self,
        completion_item: Box<CompletionItem>,
    ) -> impl Future<Output = Result<Box<CompletionItem>>> {
        let language_server = self;

        let request = Request::with_params::<ResolveCompletionItemRequest>(*completion_item);

        let (id, mut results) = language_server.request_with_result(request);

        async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::CompletionItem(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        }
    }

    pub fn resolve_code_action(
        &self,
        code_action: Box<CodeAction>,
    ) -> Option<impl Future<Output = Result<Box<CodeAction>>>> {
        let language_server = self;

        if !language_server.supports_feature(LanguageServerFeature::CodeAction) {
            return None;
        }

        let request = Request::with_params::<CodeActionResolveRequest>(*code_action);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::CodeAction(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_signature_help(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<SignatureHelp>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::SignatureHelp) {
            return None;
        }

        let params = SignatureHelpParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            context: None,
        };
        let request = Request::with_params::<SignatureHelpRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::SignatureHelp(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_range_inlay_hints(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        range: Range,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<Vec<InlayHint>>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::InlayHint) {
            return None;
        }

        let params = InlayHintParams {
            text_document,
            range,
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };

        let request = Request::with_params::<InlayHintRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::InlayHint(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_document_color(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Vec<ColorInformation>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::Color) {
            return None;
        }

        let params = DocumentColorParams {
            text_document,
            work_done_progress_params: WorkDoneProgressParams {
                work_done_token: work_done_token.clone(),
            },
            partial_result_params: PartialResultParams {
                partial_result_token: work_done_token,
            },
        };

        let request = Request::with_params::<DocumentColorRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        // When dealing with partial results, it might be better to return an
        // `impl Stream<Item = Results>`. `UnboundedReceiverStream::new(results)`
        // (where `results` would be an `UnboundedReceiver`) would be how to create
        // one. Can also use the `async_stream` crate and its `stream!` macro.
        //
        // This would move the below logic of checking for results to the caller.
        // `Results` would also carry some `Partial` variants, or perhaps a type
        // that wraps all possible return types, where those are then matched on.
        //
        // If we had `async gen`, this would be extremely simple to implement.
        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::DocumentColor(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_document_link(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<Vec<DocumentLink>>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::DocumentLink) {
            return None;
        }

        let params = DocumentLinkParams {
            text_document,
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams::default(),
        };

        let request = Request::with_params::<DocumentLinkRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::DocumentLink(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn resolve_document_link(
        self: &Arc<Self>,
        params: DocumentLink,
    ) -> Option<impl Future<Output = Result<DocumentLink>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::DocumentLink) {
            return None;
        }

        let request = Request::with_params::<DocumentLinkResolveRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::DocumentLinkResolve(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_hover(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<Hover>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::Hover) {
            return None;
        }

        let params = HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
        };

        let request = Request::with_params::<HoverRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::Hover(result))) => Ok(result),
                Err(_) => Err(Error::Timeout(id)),
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    // formatting

    pub fn text_document_formatting(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        options: FormattingOptions,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<Vec<TextEdit>>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::DocumentFormatting) {
            return None;
        }

        let options = language_server.get_merged_formatting_options(options);

        let params = DocumentFormattingParams {
            text_document,
            options,
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
        };

        let request = Request::with_params::<DocumentFormattingRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::DocumentFormatting(result))) => Ok(result),
                Err(_) => {
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_range_formatting(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        range: Range,
        options: FormattingOptions,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<Vec<TextEdit>>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::DocumentRangeFormatting) {
            return None;
        }

        let options = self.get_merged_formatting_options(options);

        let params = DocumentRangeFormattingParams {
            text_document,
            range,
            options,
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
        };

        let request = Request::with_params::<DocumentRangeFormattingRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                // TODO: Need to make this a newtype (among others) as this has
                // a conflicting `From` impl with `DocumentFormatting`.
                Ok(Some(Results::DocumentFormatting(result))) => Ok(result),
                // TODO: Need to actually cancel the requests.
                Err(_) => Err(Error::Timeout(id)),
                // TODO: This is a variant that needs handling.
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_diagnostic(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        previous_result_id: Option<String>,
    ) -> Option<impl Future<Output = Result<DocumentDiagnosticReport>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::Diagnostic) {
            return None;
        }

        // Return early if the server does not support pull diagnostic.
        // TODO: Still need capabilities?
        let identifier = todo!()

        // match capabilities.diagnostic_provider.as_ref()? {
        //     DiagnosticProvider::DiagnosticOptions(cap) => cap.identifier.clone(),
        //     DiagnosticProvider::DiagnosticRegistrationOptions(cap) => {
        //         cap.diagnostic_options.identifier.clone()
        //     }
        // }

        ;

        let params = DocumentDiagnosticParams {
            text_document,
            identifier,
            previous_result_id,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let request = Request::with_params::<DocumentDiagnosticRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::DocumentDiagnosticReport(result))) => Ok(result),
                Err(_) => {
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn text_document_document_highlight(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<Vec<DocumentHighlight>>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::DocumentHighlight) {
            return None;
        }

        let params = DocumentHighlightParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };

        let request = Request::with_params::<DocumentHighlightRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::DocumentHighlight(result))) => Ok(result),
                Err(_) => {
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn goto_definition(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<DefinitionResponse>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::GotoDefinition) {
            return None;
        }

        let params = DefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };

        let request = Request::with_params::<DefinitionRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::GotoDefinition(result))) => Ok(result),
                Err(_) => {
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn goto_declaration(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<DeclarationResponse>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::GotoDeclaration) {
            return None;
        }

        let params = DeclarationParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };

        let request = Request::with_params::<DeclarationRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::Declaration(result))) => Ok(result),
                Err(_) => {
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn goto_type_definition(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<TypeDefinitionResponse>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::GotoTypeDefinition) {
            return None;
        }

        let params = TypeDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };

        let request = Request::with_params::<TypeDefinitionRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::TypeDefinition(result))) => Ok(result),
                Err(_) => {
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn goto_implementation(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<ImplementationResponse>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::GotoImplementation) {
            return None;
        }

        let params = ImplementationParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };

        let request = Request::with_params::<ImplementationRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::Implementation(result))) => Ok(result),
                Err(_) => {
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn goto_reference(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
        include_declaration: bool,
        work_done_token: Option<ProgressToken>,
    ) -> Option<impl Future<Output = Result<Option<Vec<Location>>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::GotoReference) {
            return None;
        }

        let params = ReferenceParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            context: ReferenceContext {
                include_declaration,
            },
            work_done_progress_params: WorkDoneProgressParams { work_done_token },
            partial_result_params: PartialResultParams {
                partial_result_token: None,
            },
        };

        let request = Request::with_params::<ReferencesRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(Duration::from_secs(5), results.recv()).await {
                Ok(Some(Results::References(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn document_symbols(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
    ) -> Option<impl Future<Output = Result<Option<DocumentSymbolResponse>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::DocumentSymbol) {
            return None;
        }

        let params = DocumentSymbolParams {
            text_document,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let request = Request::with_params::<DocumentSymbolRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::DocumentSymbol(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn prepare_call_hierarchy(
        &self,
        text_document: TextDocumentIdentifier,
        position: Position,
    ) -> Option<impl Future<Output = Result<Option<Vec<CallHierarchyItem>>>>> {
        let language_server = self;

        if !language_server.supports_feature(LanguageServerFeature::CallHierarchy) {
            return None;
        }

        let params = CallHierarchyPrepareParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        };

        let request = Request::with_params::<CallHierarchyPrepareRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::CallHierarchyPrepare(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn call_hierarchy_incoming(
        &self,
        item: CallHierarchyItem,
    ) -> Option<impl Future<Output = Result<Option<Vec<CallHierarchyIncomingCall>>>>> {
        let language_server = self;

        if !language_server.supports_feature(LanguageServerFeature::CallHierarchy) {
            return None;
        }

        let params = CallHierarchyIncomingCallsParams {
            item,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let request = Request::with_params::<CallHierarchyIncomingCallsRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::CallHierarchyIncomingCalls(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn call_hierarchy_outgoing(
        &self,
        item: CallHierarchyItem,
    ) -> Option<impl Future<Output = Result<Option<Vec<CallHierarchyOutgoingCall>>>>> {
        let language_server = self;

        if !language_server.supports_feature(LanguageServerFeature::CallHierarchy) {
            return None;
        }

        let params = CallHierarchyOutgoingCallsParams {
            item,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let request = Request::with_params::<CallHierarchyOutgoingCallsRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::CallHierarchyOutgoingCalls(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn prepare_rename(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        position: Position,
    ) -> Option<impl Future<Output = Result<Option<PrepareRenameResult>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::Rename) {
            return None;
        }

        let params = TextDocumentPositionParams {
            text_document,
            position,
        };

        let request = Request::with_params::<PrepareRenameRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::PrepareRename(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn workspace_symbols(
        self: &Arc<Self>,
        // NOTE: Use an empty string to get all symbols.
        query: String,
    ) -> Option<impl Future<Output = Result<Option<WorkspaceSymbolResponse>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::WorkspaceSymbol) {
            return None;
        }

        let params = WorkspaceSymbolParams {
            query,
            ..Default::default()
        };

        let request = Request::with_params::<WorkspaceSymbolRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::WorkspaceSymbol(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn code_actions(
        self: &Arc<Self>,
        text_document: TextDocumentIdentifier,
        range: Range,
        context: CodeActionContext,
        // FIX:
        // Return type appears to be wrong; based on the requests definition
        // it should be `Option<Vec<Vec<CodeActionOrCommand>>>`, but is
        // `Option<Vec<CodeActionOrCommand>>`
    ) -> Option<impl Future<Output = Result<Option<Vec<CodeActionResponse>>>> + use<>> {
        let language_server = Arc::clone(self);

        // Return early if the server does not support code actions.
        if !language_server.supports_feature(LanguageServerFeature::CodeAction) {
            return None;
        }

        let params = CodeActionParams {
            text_document,
            range,
            context,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let request = Request::with_params::<CodeActionRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::CodeActionResponse(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    #[inline]
    pub fn rename_symbol(
        &self,
        text_document: TextDocumentIdentifier,
        position: Position,
        new_name: String,
    ) -> Option<impl Future<Output = Result<Option<Box<WorkspaceEdit>>>>> {
        let language_server = self;

        if !language_server.supports_feature(LanguageServerFeature::Rename) {
            return None;
        }

        let params = RenameParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document,
                position,
            },
            new_name,
            work_done_progress_params: WorkDoneProgressParams {
                work_done_token: None,
            },
        };

        let request = Request::with_params::<RenameRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::Rename(RenameResult(result)))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    pub fn command(
        self: &Arc<Self>,
        command: types::Command,
    ) -> Option<impl Future<Output = Result<Option<Value>>> + use<>> {
        let language_server = Arc::clone(self);

        if !language_server.supports_feature(LanguageServerFeature::ExecuteCommand) {
            return None;
        }

        let params = ExecuteCommandParams {
            command: command.command,
            arguments: command.arguments,
            work_done_progress_params: WorkDoneProgressParams {
                work_done_token: None,
            },
        };

        let request = Request::with_params::<ExecuteCommandRequest>(params);

        let (id, mut results) = language_server.request_with_result(request);

        let result = async move {
            // TODO: This did not have a timeout before; check if this change is fine.
            match tokio::time::timeout(language_server.timeout(), results.recv()).await {
                Ok(Some(Results::ExecuteCommand(result))) => Ok(result),
                Err(_) => {
                    std::hint::cold_path();
                    language_server.cancel(id.clone());
                    Err(Error::Timeout(id))
                }
                Ok(None) => todo!(),
                Ok(Some(_)) => unreachable!(),
            }
        };

        Some(result)
    }

    #[inline]
    pub fn did_change_watched_files(&self, changes: Vec<FileEvent>) {
        let language_server = self;
        let params = DidChangeWatchedFilesParams { changes };
        let notification = Notification::with_params::<DidChangeWatchedFilesNotification>(params);
        language_server.notify(notification)
    }
}
