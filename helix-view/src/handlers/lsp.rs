use std::collections::btree_map::Entry;
use std::collections::HashSet;
use std::fmt::Display;

use crate::editor::Action;
use crate::events::{
    DiagnosticsDidChange, DocumentDidChange, DocumentDidClose, LanguageServerInitialized,
};
use crate::{DocumentId, Editor, ViewId};
use helix_core::diagnostic::DiagnosticProvider;
use helix_core::Uri;
use helix_event::register_hook;
use log::error;
use lsp::types::{Command, Diagnostic, DocumentChange, Edit, TextEdit, WorkspaceEdit};
use lsp::util::generate_transaction_from_edits;
use lsp::{types, LanguageServerId, OffsetEncoding};

use super::Handlers;

pub struct DocumentColorsEvent(pub DocumentId);
pub struct DocumentLinksEvent(pub DocumentId);

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SignatureHelpInvoked {
    Automatic,
    Manual,
}

pub enum SignatureHelpEvent {
    Invoked,
    Trigger,
    ReTrigger,
    Cancel,
    RequestComplete { open: bool },
}

pub struct PullDiagnosticsEvent {
    pub document_id: DocumentId,
}

pub struct PullAllDocumentsDiagnosticsEvent {
    pub language_servers: HashSet<LanguageServerId>,
}

pub struct CodeActionHintEvent {
    pub document_id: DocumentId,
    pub view_id: ViewId,
}

#[derive(Debug)]
pub struct ApplyEditError {
    pub kind: ApplyEditErrorKind,
    pub failed_change_idx: usize,
}

#[derive(Debug)]
pub enum ApplyEditErrorKind {
    DocumentChanged,
    FileNotFound,
    InvalidUrl(helix_core::uri::UrlConversionError),
    IoError(std::io::Error),
    // TODO: check edits before applying and propagate failure
    // InvalidEdit,
}

/// Whether a create/rename may replace its existing target. Without `overwrite` or
/// `ignore_if_exists` it throws an error and aborts the edit.
fn may_replace(
    path: &std::path::Path,
    overwrite: Option<bool>,
    ignore_if_exists: Option<bool>,
) -> Result<bool, ApplyEditErrorKind> {
    match (overwrite, ignore_if_exists) {
        (Some(true), _) => Ok(true),
        (_, Some(true)) => Ok(false),
        _ => {
            let msg = format!("{} already exists", path.display());
            Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, msg).into())
        }
    }
}

impl From<std::io::Error> for ApplyEditErrorKind {
    fn from(err: std::io::Error) -> Self {
        ApplyEditErrorKind::IoError(err)
    }
}

impl From<helix_core::uri::UrlConversionError> for ApplyEditErrorKind {
    fn from(err: helix_core::uri::UrlConversionError) -> Self {
        ApplyEditErrorKind::InvalidUrl(err)
    }
}

impl Display for ApplyEditErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyEditErrorKind::DocumentChanged => f.write_str("document has changed"),
            ApplyEditErrorKind::FileNotFound => f.write_str("file not found"),
            ApplyEditErrorKind::InvalidUrl(err) => f.write_str(&format!("{err}")),
            ApplyEditErrorKind::IoError(err) => f.write_str(&format!("{err}")),
        }
    }
}

impl Editor {
    fn apply_text_edits(
        &mut self,
        url: &lsp::types::Uri,
        version: Option<i32>,
        text_edits: Vec<TextEdit>,
        offset_encoding: OffsetEncoding,
    ) -> Result<(), ApplyEditErrorKind> {
        let uri = match Uri::try_from(url) {
            Ok(uri) => uri,
            Err(err) => {
                error!("{err}");
                return Err(err.into());
            }
        };
        let path = uri.as_path().expect("URIs are valid paths");

        let doc_id = match self.open(path, Action::Load) {
            Ok(doc_id) => doc_id,
            Err(err) => {
                let err = format!(
                    "failed to open document: {}: {}",
                    path.to_string_lossy(),
                    err
                );
                error!("{}", err);
                self.set_error(err);
                return Err(ApplyEditErrorKind::FileNotFound);
            }
        };

        let doc = doc_mut!(self, &doc_id);
        if let Some(version) = version {
            if version != doc.version() {
                let err = format!("outdated workspace edit for {path:?}");
                error!("{err}, expected {} but got {version}", doc.version());
                self.set_error(err);
                return Err(ApplyEditErrorKind::DocumentChanged);
            }
        }

        // Need to determine a view for apply/append_changes_to_history
        let view_id = self.get_synced_view_id(doc_id);
        let doc = doc_mut!(self, &doc_id);

        let transaction = generate_transaction_from_edits(doc.text(), text_edits, offset_encoding);
        let view = view_mut!(self, view_id);
        doc.apply(&transaction, view.id);
        doc.append_changes_to_history(view);
        Ok(())
    }

    // TODO make this transactional (and set failureMode to transactional)
    pub fn apply_workspace_edit(
        &mut self,
        offset_encoding: OffsetEncoding,
        workspace_edit: &WorkspaceEdit,
    ) -> Result<(), ApplyEditError> {
        let editor = self;

        // ASSUMPTION:
        // If `Uri` gets another variant than `Path`, the below `expect`'s
        // may no longer be valid.

        if let Some(document_changes) = workspace_edit
            .document_changes
            .as_ref()
            .map(|document_changes| document_changes.as_slice())
        {
            for (idx, document_change) in document_changes.iter().enumerate() {
                match document_change {
                    DocumentChange::TextDocumentEdit(text_document_edit) => {
                        let edits = text_document_edit
                            .edits
                            .iter()
                            .map(|edit| match edit {
                                Edit::TextEdit(text_edit) => text_edit,
                                Edit::AnnotatedTextEdit(annotated_text_edit) => {
                                    &annotated_text_edit.text_edit
                                }
                                Edit::SnippetTextEdit(snippet_text_edit) => todo!(),
                            })
                            .cloned()
                            .collect();

                        editor
                            .apply_text_edits(
                                &text_document_edit
                                    .text_document
                                    .text_document_identifier
                                    .uri,
                                text_document_edit.text_document.version,
                                edits,
                                offset_encoding,
                            )
                            .map_err(|kind| ApplyEditError {
                                kind,
                                failed_change_idx: idx,
                            })?;
                    }
                    DocumentChange::CreateFile(create_file) => {
                        let uri =
                            Uri::try_from(&create_file.uri).map_err(|err| ApplyEditError {
                                kind: ApplyEditErrorKind::InvalidUrl(err),
                                failed_change_idx: idx,
                            })?;
                        let path = uri.as_path().expect("URIs are valid paths");
                        let options = create_file.options.as_ref();

                        if !path.exists()
                            || may_replace(
                                path,
                                options.and_then(|o| o.overwrite),
                                options.and_then(|o| o.ignore_if_exists),
                            )
                            .map_err(|kind| ApplyEditError {
                                kind,
                                failed_change_idx: idx,
                            })?
                        {
                            editor
                                .create_path(path, false)
                                .map_err(|err| ApplyEditError {
                                    kind: ApplyEditErrorKind::IoError(err),
                                    failed_change_idx: idx,
                                })?
                        }
                    }
                    DocumentChange::RenameFile(rename_file) => {
                        let from_uri =
                            Uri::try_from(&rename_file.old_uri).map_err(|err| ApplyEditError {
                                kind: ApplyEditErrorKind::InvalidUrl(err),
                                failed_change_idx: idx,
                            })?;
                        let from = from_uri.as_path().expect("URIs are valid paths");

                        let to_uri =
                            Uri::try_from(&rename_file.new_uri).map_err(|err| ApplyEditError {
                                kind: ApplyEditErrorKind::InvalidUrl(err),
                                failed_change_idx: idx,
                            })?;
                        let to = to_uri.as_path().expect("URIs are valid paths");

                        let options = rename_file.options.as_ref();

                        // A case-only rename on a case-insensitive filesystem
                        if !to.exists()
                            || same_file::is_same_file(from, to).unwrap_or(false)
                            || may_replace(
                                to,
                                options.and_then(|o| o.overwrite),
                                options.and_then(|o| o.ignore_if_exists),
                            )
                            .map_err(|err| ApplyEditError {
                                kind: err,
                                failed_change_idx: idx,
                            })?
                        {
                            editor.move_path(from, to).map_err(|err| ApplyEditError {
                                kind: ApplyEditErrorKind::IoError(err),
                                failed_change_idx: idx,
                            })?;
                        }
                    }
                    DocumentChange::DeleteFile(delete_file) => {
                        let uri =
                            Uri::try_from(&delete_file.uri).map_err(|err| ApplyEditError {
                                kind: ApplyEditErrorKind::InvalidUrl(err),
                                failed_change_idx: idx,
                            })?;
                        let path = uri.as_path().expect("URIs are valid paths");

                        let ignore_if_not_exists = delete_file
                            .options
                            .as_ref()
                            .is_some_and(|options| options.ignore_if_not_exists.unwrap_or(false));

                        if ignore_if_not_exists && !path.exists() {
                            return Ok(());
                        }

                        let recursive = delete_file
                            .options
                            .as_ref()
                            .and_then(|options| options.recursive)
                            .unwrap_or(false);

                        editor
                            .delete_path(path, recursive)
                            .map_err(|err| ApplyEditError {
                                kind: ApplyEditErrorKind::IoError(err),
                                failed_change_idx: idx,
                            })?;
                    }
                }
            }

            return Ok(());
        }

        if let Some(ref changes) = workspace_edit.changes {
            log::debug!("workspace changes: {:?}", changes);
            for (idx, (uri, text_edits)) in changes.iter().enumerate() {
                let text_edits = text_edits.to_vec();
                editor
                    .apply_text_edits(uri, None, text_edits, offset_encoding)
                    .map_err(|kind| ApplyEditError {
                        kind,
                        failed_change_idx: idx,
                    })?;
            }
        }

        Ok(())
    }

    pub fn handle_lsp_diagnostics(
        &mut self,
        provider: &DiagnosticProvider,
        uri: Uri,
        version: Option<i32>,
        mut diagnostics: Vec<Diagnostic>,
    ) {
        let doc = self
            .documents
            .values_mut()
            .find(|doc| doc.uri().is_some_and(|u| u == uri));

        if let Some((version, doc)) = version.zip(doc.as_ref()) {
            if version != doc.version() {
                log::info!("Version ({version}) is out of date for {uri:?} (expected ({})), dropping PublishDiagnostic notification", doc.version());
                return;
            }
        }

        let mut unchanged_diag_sources = Vec::new();
        if let Some((lang_conf, old_diagnostics)) = doc
            .as_ref()
            .and_then(|doc| Some((doc.language_config()?, self.diagnostics.get(&uri)?)))
        {
            if !lang_conf.persistent_diagnostic_sources.is_empty() {
                // Sort diagnostics first by severity and then by line numbers.
                // NOTE: The `DiagnosticSeverity` enum is already defined in decreasing order
                diagnostics.sort_by_key(|d| (d.severity, d.range.start));
            }
            for source in &lang_conf.persistent_diagnostic_sources {
                let new_diagnostics = diagnostics
                    .iter()
                    .filter(|d| d.source.as_ref() == Some(source));
                let old_diagnostics = old_diagnostics
                    .iter()
                    .filter(|(d, d_provider)| {
                        d_provider == provider && d.source.as_ref() == Some(source)
                    })
                    .map(|(d, _)| d);
                if new_diagnostics.eq(old_diagnostics) {
                    unchanged_diag_sources.push(source.clone())
                }
            }
        }

        let diagnostics = diagnostics.into_iter().map(|d| (d, provider.clone()));

        // Insert the original lsp::Diagnostics here because we may have no open document
        // for diagnostic message and so we can't calculate the exact position.
        // When using them later in the diagnostics picker, we calculate them on-demand.
        let diagnostics = match self.diagnostics.entry(uri) {
            Entry::Occupied(o) => {
                let current_diagnostics = o.into_mut();
                // there may entries of other language servers, which is why we can't overwrite the whole entry
                current_diagnostics.retain(|(_, d_provider)| d_provider != provider);
                current_diagnostics.extend(diagnostics);
                current_diagnostics
                // Sort diagnostics first by severity and then by line numbers.
            }
            Entry::Vacant(v) => v.insert(diagnostics.collect()),
        };

        // Sort diagnostics first by severity and then by line numbers.
        // Note: The `lsp::DiagnosticSeverity` enum is already defined in decreasing order
        diagnostics.sort_by_key(|(d, provider)| (d.severity, d.range.start, provider.clone()));

        if let Some(doc) = doc {
            let diagnostic_of_language_server_and_not_in_unchanged_sources =
                |diagnostic: &Diagnostic, d_provider: &DiagnosticProvider| {
                    d_provider == provider
                        && diagnostic
                            .source
                            .as_ref()
                            .is_none_or(|source| !unchanged_diag_sources.contains(source))
                };
            let diagnostics = Self::doc_diagnostics_with_filter(
                &self.language_servers,
                &self.diagnostics,
                doc,
                diagnostic_of_language_server_and_not_in_unchanged_sources,
            );
            doc.replace_diagnostics(diagnostics, &unchanged_diag_sources, Some(provider));

            let doc = doc.id();
            helix_event::dispatch(DiagnosticsDidChange { editor: self, doc });
        }
    }

    pub fn execute_lsp_command(&mut self, server_id: LanguageServerId, command: Command) {
        let editor = self;

        // The command is executed on the server and communicated back
        // to the client asynchronously using workspace edits.
        let Some(future) = editor
            .language_server_by_id(server_id)
            .and_then(|language_server| language_server.command(command))
        else {
            editor.set_error("Language server does not support executing commands");
            return;
        };

        tokio::spawn(async move {
            if let Err(err) = future.await {
                error!("Error executing LSP command: {err}");
            }
        });
    }
}

pub fn register_hooks(_handlers: &Handlers) {
    register_hook!(move |event: &mut LanguageServerInitialized<'_>| {
        let language_server = event.editor.language_server_by_id(event.server_id).unwrap();

        for doc in event
            .editor
            .documents()
            .filter(|doc| doc.supports_language_server(event.server_id))
        {
            let Some(url) = doc.url() else {
                continue;
            };

            let language_id = doc.language_id().map(ToOwned::to_owned).unwrap_or_default();

            language_server.text_document_did_open(url, doc.version(), doc.text(), language_id);
        }

        Ok(())
    });

    register_hook!(move |event: &mut DocumentDidChange<'_>| {
        // Send `textDocument/didChange` notifications.
        if !event.ghost_transaction {
            for language_server in event.doc.language_servers() {
                language_server.text_document_did_change(
                    event.doc.versioned_identifier(),
                    event.old_text,
                    event.doc.text(),
                    event.changes,
                );
            }
        }

        Ok(())
    });

    register_hook!(move |event: &mut DocumentDidClose<'_>| {
        // Send textDocument/didClose notifications.
        for language_server in event.doc.language_servers() {
            language_server.text_document_did_close(event.doc.identifier());
        }

        Ok(())
    });
}
