use futures_util::{stream::FuturesUnordered, FutureExt};
use log::{error, warn};
use lsp::{
    block_on,
    types::{
        BaseSymbolInformation, Code, CodeAction, CodeActionContext, CodeActionKind,
        CodeActionResponse, CodeActionTriggerKind, Declaration, DeclarationResponse, Definition,
        DefinitionResponse, DiagnosticSeverity, DocumentHighlight, DocumentSymbol,
        DocumentSymbolResponse, ImplementationResponse, InlayHint, InlayHintKind, LocationUriOnly,
        PrepareRenamePlaceholder, PrepareRenameResult, RenameOptions, RenameProvider,
        SymbolInformation, TextDocumentIdentifier, TextEdit, TypeDefinitionResponse, WorkspaceEdit,
        WorkspaceSymbolResponse,
    },
    util::{diagnostic_to_lsp_diagnostic, lsp_range_to_range, range_to_lsp_range},
    LanguageServer, LanguageServerId, OffsetEncoding,
};
use tokio_stream::StreamExt;
use tui::{text::Span, widgets::Row};

use super::{align_view, push_jump, Align, Context, Editor};

use helix_core::{
    diagnostic::DiagnosticProvider, syntax::config::LanguageServerFeature,
    text_annotations::InlineAnnotation, Selection, Uri,
};
use helix_view::{
    action::Action as CodeActionItem,
    document::{DocumentInlayHints, DocumentInlayHintsId},
    editor::Action,
    handlers::lsp::SignatureHelpInvoked,
    theme::Style,
    Document, DocumentId, View,
};

use crate::{
    compositor::{self, Compositor},
    job::{Callback, Job},
    ui::{self, overlay::overlaid, FileLocation, Picker, Popup, PromptEvent},
};

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt::Display,
    future::Future,
    path::Path,
    sync::Arc,
};

/// Gets the first language server that is attached to a document which supports a specific feature.
/// If there is no configured language server that supports the feature, this displays a status message.
/// Using this macro in a context where the editor automatically queries the LSP
/// (instead of when the user explicitly does so via a keybind like `gd`)
/// will spam the "No configured language server supports \<feature>" status message confusingly.
#[macro_export]
macro_rules! language_server_with_feature {
    ($editor:expr, $doc:expr, $feature:expr) => {{
        let language_server = $doc.language_servers_with_feature($feature).next();
        match language_server {
            Some(language_server) => language_server,
            None => {
                $editor.set_error(format!(
                    "No configured language server supports {}",
                    $feature
                ));
                return;
            }
        }
    }};
}

/// A wrapper around `lsp::Location` that swaps out the LSP URI for `helix_core::Uri` and adds
/// the server's  offset encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Location {
    uri: Uri,
    range: lsp::types::Range,
    offset_encoding: OffsetEncoding,
}

fn lsp_location_to_location(
    location: lsp::types::Location,
    offset_encoding: OffsetEncoding,
) -> Option<Location> {
    let uri = match location.uri.try_into() {
        Ok(uri) => uri,
        Err(err) => {
            warn!("discarding invalid or unsupported URI: {err}");
            return None;
        }
    };
    Some(Location {
        uri,
        range: location.range,
        offset_encoding,
    })
}

struct SymbolInformationItem {
    location: Location,
    symbol: SymbolInformation,
}

struct DiagnosticStyles {
    hint: Style,
    info: Style,
    warning: Style,
    error: Style,
}

struct PickerDiagnostic {
    location: Location,
    diag: lsp::types::Diagnostic,
}

fn location_to_file_location(location: &Location) -> Option<FileLocation<'_>> {
    let path = location.uri.as_path()?;
    let line = Some((
        location.range.start.line as usize,
        location.range.end.line as usize,
    ));
    Some((path.into(), line))
}

fn jump_to_location(editor: &mut Editor, location: &Location, action: Action) {
    let (view, doc) = current!(editor);
    push_jump(view, doc);

    let Some(path) = location.uri.as_path() else {
        let err = format!("unable to convert URI to filepath: {:?}", location.uri);
        editor.set_error(err);
        return;
    };
    jump_to_position(
        editor,
        path,
        location.range,
        location.offset_encoding,
        action,
    );
}

fn jump_to_position(
    editor: &mut Editor,
    path: &Path,
    range: lsp::types::Range,
    offset_encoding: OffsetEncoding,
    action: Action,
) {
    let doc = match editor.open(path, action) {
        Ok(id) => doc_mut!(editor, &id),
        Err(err) => {
            let err = format!("failed to open path: {:?}: {:?}", path, err);
            editor.set_error(err);
            return;
        }
    };
    let view = view_mut!(editor);
    // TODO: convert inside server
    let new_range = if let Some(new_range) = lsp_range_to_range(doc.text(), range, offset_encoding)
    {
        new_range
    } else {
        warn!("lsp position out of bounds - {:?}", range);
        return;
    };
    // we flip the range so that the cursor sits on the start of the symbol
    // (for example start of the function).
    doc.set_selection(view.id, Selection::single(new_range.head, new_range.anchor));
    if action.align_view(view, doc.id()) {
        align_view(doc, view, Align::Center);
    }
}

#[derive(Copy, Clone, PartialEq)]
enum DiagnosticsFormat {
    ShowSourcePath,
    HideSourcePath,
}

type DiagnosticsPicker = Picker<PickerDiagnostic, DiagnosticStyles>;

fn diag_picker(
    cx: &Context,
    diagnostics: impl IntoIterator<Item = (Uri, Vec<(lsp::types::Diagnostic, DiagnosticProvider)>)>,
    format: DiagnosticsFormat,
) -> DiagnosticsPicker {
    // TODO: drop current_path comparison and instead use workspace: bool flag?

    // flatten the map to a vec of (url, diag) pairs
    let mut flat_diag = Vec::new();
    for (uri, diags) in diagnostics {
        flat_diag.reserve(diags.len());

        for (diag, provider) in diags {
            if let Some(ls) = provider
                .language_server_id()
                .and_then(|id| cx.editor.language_server_by_id(id))
            {
                flat_diag.push(PickerDiagnostic {
                    location: Location {
                        uri: uri.clone(),
                        range: diag.range,
                        offset_encoding: ls.offset_encoding(),
                    },
                    diag,
                });
            }
        }
    }

    flat_diag.sort_by(|a, b| {
        a.diag
            .severity
            .unwrap_or(DiagnosticSeverity::Hint)
            .cmp(&b.diag.severity.unwrap_or(DiagnosticSeverity::Hint))
    });

    let styles = DiagnosticStyles {
        hint: cx.editor.theme.get("hint"),
        info: cx.editor.theme.get("info"),
        warning: cx.editor.theme.get("warning"),
        error: cx.editor.theme.get("error"),
    };

    let mut columns = vec![
        ui::PickerColumn::new(
            "severity",
            |item: &PickerDiagnostic, styles: &DiagnosticStyles| {
                match item.diag.severity {
                    Some(DiagnosticSeverity::Hint) => Span::styled("HINT", styles.hint),
                    Some(DiagnosticSeverity::Information) => Span::styled("INFO", styles.info),
                    Some(DiagnosticSeverity::Warning) => Span::styled("WARN", styles.warning),
                    Some(DiagnosticSeverity::Error) => Span::styled("ERROR", styles.error),
                    _ => Span::raw(""),
                }
                .into()
            },
        ),
        ui::PickerColumn::new("source", |item: &PickerDiagnostic, _| {
            item.diag.source.as_deref().unwrap_or("").into()
        }),
        ui::PickerColumn::new("code", |item: &PickerDiagnostic, _| {
            match item.diag.code.as_ref() {
                Some(Code::Int(n)) => n.to_string().into(),
                Some(Code::String(s)) => s.as_str().into(),
                None => "".into(),
            }
        }),
        ui::PickerColumn::new("message", |item: &PickerDiagnostic, _| {
            match &item.diag.message {
                lsp::types::Message::String(message) => message.as_str().into(),
                lsp::types::Message::MarkupContent(markup_content) => todo!(),
            }
        }),
    ];

    let mut primary_column = 3; // message

    if format == DiagnosticsFormat::ShowSourcePath {
        columns.insert(
            // between message code and message
            3,
            ui::PickerColumn::new("path", |item: &PickerDiagnostic, _| {
                if let Some(path) = item.location.uri.as_path() {
                    stdx::path::get_truncated_path(path)
                        .to_string_lossy()
                        .to_string()
                        .into()
                } else {
                    Default::default()
                }
            }),
        );
        primary_column += 1;
    }

    Picker::new(
        columns,
        primary_column,
        flat_diag,
        styles,
        move |cx, diag, action| {
            jump_to_location(cx.editor, &diag.location, action);
            let (view, doc) = current!(cx.editor);
            view.diagnostics_handler
                .immediately_show_diagnostic(doc, view.id);
        },
    )
    .with_preview(move |_editor, diag| location_to_file_location(&diag.location))
    .truncate_start(false)
}

pub fn symbol_picker(cx: &mut Context) {
    fn nested_to_flat(
        list: &mut Vec<SymbolInformationItem>,
        file: &TextDocumentIdentifier,
        uri: &Uri,
        symbol: DocumentSymbol,
        offset_encoding: OffsetEncoding,
    ) {
        #[allow(deprecated)]
        list.push(SymbolInformationItem {
            symbol: SymbolInformation {
                location: lsp::types::Location::new(file.uri.clone(), symbol.selection_range),
                deprecated: symbol.deprecated,
                base_symbol_information: BaseSymbolInformation {
                    name: symbol.name,
                    kind: symbol.kind,
                    tags: symbol.tags,
                    container_name: None,
                },
            },
            location: Location {
                uri: uri.clone(),
                range: symbol.selection_range,
                offset_encoding,
            },
        });

        for child in symbol.children.into_iter().flatten() {
            nested_to_flat(list, file, uri, child, offset_encoding);
        }
    }

    let doc = doc!(cx.editor);

    let mut seen_language_servers = HashSet::new();

    let mut futures: FuturesUnordered<_> = doc
        .language_servers_with_feature(LanguageServerFeature::DocumentSymbols)
        .filter(|ls| seen_language_servers.insert(ls.id()))
        .map(|language_server| {
            let request = language_server.document_symbols(doc.identifier()).unwrap();
            let offset_encoding = language_server.offset_encoding();

            let doc_id = doc.identifier();
            let doc_uri = doc
                .uri()
                .expect("docs with active language servers must be backed by paths");

            async move {
                let symbols = match request.await? {
                    Some(symbols) => symbols,
                    None => return anyhow::Ok(vec![]),
                };

                // TODO: Check claim.
                // LSP has two ways to represent symbols (flat/nested)
                // convert the nested variant to flat, so that we have a
                // homogeneous list
                let symbols = match symbols {
                    DocumentSymbolResponse::SymbolInformationList(symbols) => symbols
                        .into_iter()
                        .map(|symbol| SymbolInformationItem {
                            location: Location {
                                uri: doc_uri.clone(),
                                range: symbol.location.range,
                                offset_encoding,
                            },
                            symbol,
                        })
                        .collect(),
                    DocumentSymbolResponse::DocumentSymbolList(symbols) => {
                        let mut flat_symbols = Vec::new();

                        for symbol in symbols {
                            nested_to_flat(
                                &mut flat_symbols,
                                &doc_id,
                                &doc_uri,
                                symbol,
                                offset_encoding,
                            )
                        }

                        flat_symbols
                    }
                };

                Ok(symbols)
            }
        })
        .collect();

    if futures.is_empty() {
        cx.editor
            .set_error("No configured language server supports document symbols");
        return;
    }

    cx.jobs.callback(async move {
        let mut symbols = Vec::new();

        while let Some(response) = futures.next().await {
            match response {
                Ok(mut items) => symbols.append(&mut items),
                Err(err) => error!("Error requesting document symbols: {err}"),
            }
        }

        let call = move |_editor: &mut Editor, compositor: &mut Compositor| {
            let columns = [
                ui::PickerColumn::new("kind", |item: &SymbolInformationItem, _| {
                    item.symbol.base_symbol_information.kind.as_str().into()
                }),
                // Some symbols in the document symbol picker may have a URI that isn't
                // the current file. It should be rare though, so we concatenate that
                // URI in with the symbol name in this picker.
                ui::PickerColumn::new("name", |item: &SymbolInformationItem, _| {
                    item.symbol.base_symbol_information.name.as_str().into()
                }),
                ui::PickerColumn::new("container", |item: &SymbolInformationItem, _| {
                    item.symbol
                        .base_symbol_information
                        .container_name
                        .as_deref()
                        .unwrap_or_default()
                        .into()
                }),
            ];

            let picker = Picker::new(
                columns,
                1, // name column
                symbols,
                (),
                move |cx, item, action| {
                    jump_to_location(cx.editor, &item.location, action);
                },
            )
            .with_preview(move |_editor, item| location_to_file_location(&item.location))
            .truncate_start(false);

            compositor.push(Box::new(overlaid(picker)))
        };

        Ok(Callback::EditorCompositor(Box::new(call)))
    });
}

fn flatten_workspace_symbols(resp: WorkspaceSymbolResponse) -> Vec<SymbolInformation> {
    match resp {
        WorkspaceSymbolResponse::SymbolInformationList(symbols) => symbols,
        WorkspaceSymbolResponse::WorkspaceSymbolList(symbols) => symbols
            .into_iter()
            .map(|symbol| {
                // A location without a range points at the start of
                // the file, since we can't resolve it (no `resolveSupport`).
                let location = match symbol.location {
                    lsp::types::WorkspaceSymbolLocation::Location(location) => location,
                    lsp::types::WorkspaceSymbolLocation::LocationUriOnly(LocationUriOnly {
                        uri,
                    }) => lsp::types::Location::new(uri, lsp::types::Range::default()),
                };

                #[expect(deprecated)]
                SymbolInformation {
                    deprecated: None,
                    location,
                    base_symbol_information: symbol.base_symbol_information,
                }
            })
            .collect(),
    }
}

pub fn workspace_symbol_picker(cx: &mut Context) {
    use crate::ui::picker::Injector;

    let doc = doc!(cx.editor);
    if doc
        .language_servers_with_feature(LanguageServerFeature::WorkspaceSymbols)
        .count()
        == 0
    {
        cx.editor
            .set_error("No configured language server supports workspace symbols");
        return;
    }

    let get_symbols = |pattern: &str, editor: &mut Editor, _data, injector: &Injector<_, _>| {
        let doc = doc!(editor);
        let mut seen_language_servers = HashSet::new();
        let mut futures: FuturesUnordered<_> = doc
            .language_servers_with_feature(LanguageServerFeature::WorkspaceSymbols)
            .filter(|ls| seen_language_servers.insert(ls.id()))
            .map(|language_server| {
                let request = language_server
                    .workspace_symbols(pattern.to_string())
                    .unwrap();

                let offset_encoding = language_server.offset_encoding();

                async move {
                    let symbols = request
                        .await?
                        .map(flatten_workspace_symbols)
                        .unwrap_or_default();

                    let response: Vec<_> = symbols
                        .into_iter()
                        .filter_map(|symbol| {
                            let uri = match Uri::try_from(&symbol.location.uri) {
                                Ok(uri) => uri,
                                Err(err) => {
                                    warn!("discarding symbol with invalid URI: {err}");
                                    return None;
                                }
                            };
                            Some(SymbolInformationItem {
                                location: Location {
                                    uri,
                                    range: symbol.location.range,
                                    offset_encoding,
                                },
                                symbol,
                            })
                        })
                        .collect();

                    anyhow::Ok(response)
                }
            })
            .collect();

        if futures.is_empty() {
            editor.set_error("No configured language server supports workspace symbols");
        }

        let injector = injector.clone();
        async move {
            while let Some(response) = futures.next().await {
                match response {
                    Ok(items) => {
                        for item in items {
                            injector.push(item)?;
                        }
                    }
                    Err(err) => error!("Error requesting workspace symbols: {err}"),
                }
            }
            Ok(())
        }
        .boxed()
    };
    let columns = [
        ui::PickerColumn::new("kind", |item: &SymbolInformationItem, _| {
            item.symbol.base_symbol_information.kind.as_str().into()
        }),
        ui::PickerColumn::new("name", |item: &SymbolInformationItem, _| {
            item.symbol.base_symbol_information.name.as_str().into()
        })
        .without_filtering(),
        ui::PickerColumn::new("container", |item: &SymbolInformationItem, _| {
            item.symbol
                .base_symbol_information
                .container_name
                .as_deref()
                .unwrap_or_default()
                .into()
        }),
        ui::PickerColumn::new("path", |item: &SymbolInformationItem, _| {
            if let Some(path) = item.location.uri.as_path() {
                stdx::path::get_relative_path(path)
                    .to_string_lossy()
                    .to_string()
                    .into()
            } else {
                item.symbol.location.uri.to_string().into()
            }
        }),
    ];

    let picker = Picker::new(
        columns,
        1, // name column
        [],
        (),
        move |cx, item, action| {
            jump_to_location(cx.editor, &item.location, action);
        },
    )
    .with_preview(|_editor, item| location_to_file_location(&item.location))
    .with_dynamic_query(get_symbols, None)
    .truncate_start(false);

    cx.push_layer(Box::new(overlaid(picker)));
}

pub fn diagnostics_picker(cx: &mut Context) {
    let doc = doc!(cx.editor);
    if let Some(uri) = doc.uri() {
        let diagnostics = cx.editor.diagnostics.get(&uri).cloned().unwrap_or_default();
        let picker = diag_picker(cx, [(uri, diagnostics)], DiagnosticsFormat::HideSourcePath);
        cx.push_layer(Box::new(overlaid(picker)));
    }
}

pub fn workspace_diagnostics_picker(cx: &mut Context) {
    // TODO not yet filtered by LanguageServerFeature, need to do something similar as Document::shown_diagnostics here for all open documents
    let diagnostics = cx.editor.diagnostics.clone();
    let picker = diag_picker(cx, diagnostics, DiagnosticsFormat::ShowSourcePath);
    cx.push_layer(Box::new(overlaid(picker)));
}

impl ui::menu::Item for CodeActionItem {
    type Data = ();
    fn format(&self, _data: &Self::Data) -> Row<'_> {
        self.title().into()
    }
}

pub fn code_action(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);

    let selection_range = doc.selection(view.id).primary();
    let (doc_id, version) = (doc.id(), doc.version());

    let mut futures: FuturesUnordered<_> =
        code_actions_for_range(doc, selection_range, None, CodeActionTriggerKind::Invoked)
            .into_iter()
            .map(|(request, ls_id)| async move {
                let Some(mut actions) = request.await? else {
                    return anyhow::Ok(Vec::new());
                };

                // Remove disabled code actions
                actions.retain(|action| {
                    matches!(
                        action,
                        CodeActionResponse::Command(_)
                            | CodeActionResponse::CodeAction(CodeAction { disabled: None, .. })
                    )
                });

                Ok(actions
                    .into_iter()
                    .map(|lsp_item| CodeActionItem::lsp(ls_id, lsp_item, doc_id, version))
                    .collect())
            })
            .collect();

    if futures.is_empty() {
        cx.editor
            .set_error("No configured language server supports code actions");
        return;
    }

    cx.jobs.callback(async move {
        let mut actions = Vec::new();

        while let Some(output) = futures.next().await {
            match output {
                Ok(mut items) => actions.append(&mut items),
                Err(err) => error!("while gathering code actions: {err}"),
            }
        }

        // Sort the gathered actions into a useful order, highest priority first. See
        // `lsp_code_action_priority` for how LSP actions are ranked.
        actions.sort_by_key(|action| std::cmp::Reverse(action.priority));

        let call = move |editor: &mut Editor, compositor: &mut Compositor| {
            if actions.is_empty() {
                editor.set_error("No code actions available");
                return;
            }
            let mut picker = ui::Menu::new(actions, (), move |editor, action, event| {
                if event != PromptEvent::Validate {
                    return;
                }
                // Always present on validate.
                action.unwrap().execute(editor);
            });
            picker.move_down(); // pre-select the first item

            let popup = Popup::new("code-action", picker)
                .with_scrollbar(false)
                .auto_close(true);

            compositor.replace_or_push("code-action", popup);
        };

        Ok(Callback::EditorCompositor(Box::new(call)))
    });
}

// Extracting this to a type alias would require boxing this future
#[allow(clippy::type_complexity)]
pub(crate) fn code_actions_for_range(
    doc: &Document,
    range: helix_core::Range,
    only: Option<Vec<CodeActionKind>>,
    trigger_kind: CodeActionTriggerKind,
) -> Vec<(
    impl Future<Output = Result<Option<Vec<CodeActionResponse>>, lsp::Error>>,
    LanguageServerId,
)> {
    let mut seen_language_servers = HashSet::new();

    doc.language_servers_with_feature(LanguageServerFeature::CodeAction)
        .filter(|language_server| seen_language_servers.insert(language_server.id()))
        // TODO this should probably already been filtered in something like "language_servers_with_feature"
        .filter_map(|language_server| {
            let offset_encoding = language_server.offset_encoding();
            let language_server_id = language_server.id();
            let lsp_range = range_to_lsp_range(doc.text(), range, offset_encoding);

            // Filter and convert overlapping diagnostics
            let code_action_context = CodeActionContext {
                diagnostics: doc
                    .diagnostics()
                    .iter()
                    .filter(|&diag| {
                        range.overlaps(&helix_core::Range::new(diag.range.start, diag.range.end))
                    })
                    .map(|diag| diagnostic_to_lsp_diagnostic(doc.text(), diag, offset_encoding))
                    .collect(),
                only: only.clone(),
                trigger_kind: Some(trigger_kind),
            };

            let code_action_request =
                language_server.code_actions(doc.identifier(), lsp_range, code_action_context)?;

            Some((code_action_request, language_server_id))
        })
        .collect::<Vec<_>>()
}

/// Build the job chain that runs a document's configured `code-actions-on-save`
/// kinds, in order, each against the latest document state, before running
/// `tail` (the auto-format / save job). Returns `tail` unchanged when nothing is
/// configured.
pub fn code_actions_on_save(
    cx: &compositor::Context,
    doc_id: DocumentId,
    tail: Option<Job>,
) -> Option<Job> {
    let kinds = doc!(cx.editor, &doc_id)
        .language_config()
        .and_then(|config| config.code_actions_on_save.clone());
    let Some(kinds) = kinds else {
        return tail;
    };
    let kinds: VecDeque<CodeActionKind> = kinds.into_iter().map(CodeActionKind::from).collect();
    code_action_on_save_step(doc_id, kinds, tail)
}

/// One link of the on-save chain: request the next kind's actions on the current
/// document, apply them, then recurse for the rest. Each link is built lazily (as
/// a `Followup`) so it reads the document after the previous link's edits, and
/// runs the configured kinds strictly in order.
fn code_action_on_save_step(
    doc_id: DocumentId,
    mut kinds: VecDeque<CodeActionKind>,
    tail: Option<Job>,
) -> Option<Job> {
    let Some(kind) = kinds.pop_front() else {
        // All kinds applied. Fall through to auto-format / save.
        return tail;
    };

    let build_request = move |editor: &mut Editor| -> Option<Job> {
        let doc = editor.documents.get(&doc_id)?;
        let version = doc.version();
        let full_range = helix_core::Range::new(0, doc.text().len_chars());
        let Some((request, ls_id)) = code_actions_for_range(
            doc,
            full_range,
            Some(vec![kind.clone()]),
            CodeActionTriggerKind::Invoked,
        )
        .into_iter()
        .next() else {
            // No server offers this kind for the document: skip to the next.
            return code_action_on_save_step(doc_id, kinds, tail);
        };
        let language_server = editor.language_servers.get_by_id(ls_id)?.clone();

        let future = async move {
            let actions = request.await?.unwrap_or_default();
            let mut edits = Vec::new();
            for action in actions {
                let CodeActionResponse::CodeAction(action) = action else {
                    continue;
                };
                if action.disabled.is_some() || !code_action_kind_matches(&action, &kind) {
                    continue;
                }
                // Commands are not run on save, so only actions without an edit need resolving.
                if let Some(edit) = action.edit.clone() {
                    edits.push(edit);
                } else if let Some(resolve) = language_server.resolve_code_action(action) {
                    match resolve.await {
                        Ok(resolved) => edits.extend(resolved.edit),
                        Err(err) => error!("code-actions-on-save: resolve failed: {err}"),
                    }
                }
            }

            let apply = move |editor: &mut Editor| -> Option<Job> {
                if editor.documents.get(&doc_id)?.version() != version {
                    log::debug!("code-actions-on-save: document changed, skipping {kind:?}");
                } else if !edits.is_empty() {
                    let edit = merge_workspace_edits(edits);
                    let offset_encoding = language_server.offset_encoding();
                    if let Err(err) = editor.apply_workspace_edit(offset_encoding, &edit) {
                        error!("code-actions-on-save: failed to apply edit: {err:?}");
                    }
                }
                code_action_on_save_step(doc_id, kinds, tail)
            };
            Ok(Callback::Followup(Box::new(apply)))
        };
        Some(Job::with_callback(future).wait_before_exiting())
    };

    Some(
        Job::with_callback(async move { Ok(Callback::Followup(Box::new(build_request))) })
            .wait_before_exiting(),
    )
}

/// An action matches a requested kind when its kind equals the request or is a
/// sub-kind (`source.fixAll.eslint` matches `source.fixAll`, per the LSP kind
/// hierarchy). Actions without a kind are skipped, so a server that ignores the
/// `only` filter can't slip an unrelated action into a save.
fn code_action_kind_matches(action: &CodeAction, requested: &CodeActionKind) -> bool {
    action.kind.as_ref().is_some_and(|kind| {
        let (kind, requested) = (kind.as_str(), requested.as_str());
        kind == requested
            || (kind.starts_with(requested) && kind[requested.len()..].starts_with('.'))
    })
}

/// Merges the text edits of several workspace edits per document. The edits were all computed
/// for the same version of the document, so applying them one after another would apply the
/// later ones at stale positions. Resource operations are not supported.
fn merge_workspace_edits(edits: Vec<WorkspaceEdit>) -> WorkspaceEdit {
    let mut changes: HashMap<lsp::types::Uri, Vec<TextEdit>> = HashMap::new();

    for edit in edits {
        let Some(document_changes) = edit.document_changes else {
            for (uri, text_edits) in edit.changes.into_iter().flatten() {
                changes.entry(uri).or_default().extend(text_edits);
            }
            continue;
        };

        for document_change in document_changes {
            // `changes` and `documentChanges` are alternative encodings of the same edit, and
            // `documentChanges` is preferred when present (as in `apply_workspace_edit`).
            let text_document_edit = match document_change {
                lsp::types::DocumentChange::TextDocumentEdit(text_document_edit) => {
                    text_document_edit
                }
                operation => {
                    warn!("code-actions-on-save: ignoring resource operation: {operation:?}");
                    // lsp::types::DocumentChange(operations) => operations
                    //     .into_iter()
                    //     .filter_map(|operation| match operation {
                    //         lsp::types::DocumentChangeOperation::Edit(edit) => Some(edit),
                    //         lsp::types::DocumentChangeOperation::Op(op) => None,
                    //     })
                    //     .collect(),
                    continue;
                }
            };

            changes
                .entry(
                    text_document_edit
                        .text_document
                        .text_document_identifier
                        .uri,
                )
                .or_default()
                .extend(text_document_edit.edits.into_iter().map(|edit| match edit {
                    lsp::types::Edit::TextEdit(text_edit) => text_edit,
                    lsp::types::Edit::AnnotatedTextEdit(annotated_text_edit) => {
                        annotated_text_edit.text_edit
                    }
                    lsp::types::Edit::SnippetTextEdit(snippet_text_edit) => todo!(),
                }));
        }
    }

    WorkspaceEdit {
        changes: Some(changes),
        ..Default::default()
    }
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
    UnknownURISchema,
    IoError(std::io::Error),
    // TODO: check edits before applying and propagate failure
    // InvalidEdit,
}

impl Display for ApplyEditErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyEditErrorKind::DocumentChanged => f.write_str("document has changed"),
            ApplyEditErrorKind::FileNotFound => f.write_str("file not found"),
            ApplyEditErrorKind::UnknownURISchema => f.write_str("URI schema not supported"),
            ApplyEditErrorKind::IoError(err) => f.write_str(&format!("{err}")),
        }
    }
}

/// Precondition: `locations` should be non-empty.
fn goto_impl(editor: &mut Editor, compositor: &mut Compositor, locations: Vec<Location>) {
    let cwd = stdx::env::current_working_dir();

    match locations.as_slice() {
        [location] => {
            jump_to_location(editor, location, Action::Replace);
        }
        [] => unreachable!("`locations` should be non-empty for `goto_impl`"),
        _locations => {
            let columns = [ui::PickerColumn::new(
                "location",
                |item: &Location, cwdir: &std::path::PathBuf| {
                    let path = if let Some(path) = item.uri.as_path() {
                        path.strip_prefix(cwdir).unwrap_or(path).to_string_lossy()
                    } else {
                        item.uri.to_string().into()
                    };

                    format!("{path}:{}", item.range.start.line + 1).into()
                },
            )];

            let picker = Picker::new(columns, 0, locations, cwd, |cx, location, action| {
                jump_to_location(cx.editor, location, action)
            })
            .with_preview(|_editor, location| location_to_file_location(location));

            compositor.push(Box::new(overlaid(picker)));
        }
    }
}

pub fn goto_declaration(ctx: &mut Context) {
    let (view, document) = current_ref!(ctx.editor);

    let mut futures: FuturesUnordered<_> = document
        .language_servers_with_feature(LanguageServerFeature::GotoDeclaration)
        .map(|language_server| {
            let offset_encoding = language_server.offset_encoding();
            let position = document.position(view.id, offset_encoding);
            let future = language_server
                .goto_declaration(document.identifier(), position, None)
                .unwrap();
            async move { anyhow::Ok((future.await?, offset_encoding)) }
        })
        .collect();

    ctx.jobs.callback(async move {
        let mut locations = Vec::new();

        while let Some(response) = futures.next().await {
            match response {
                Ok((response, offset_encoding)) => match response {
                    Some(DeclarationResponse::Declaration(Declaration::Location(location))) => {
                        locations.extend(lsp_location_to_location(location, offset_encoding));
                    }
                    Some(DeclarationResponse::Declaration(Declaration::LocationList(
                        lsp_locations,
                    ))) => {
                        locations.extend(lsp_locations.into_iter().flat_map(|location| {
                            lsp_location_to_location(location, offset_encoding)
                        }));
                    }
                    Some(DeclarationResponse::DeclarationLinkList(locations_links)) => {
                        locations.extend(
                            locations_links
                                .into_iter()
                                .map(|location_link| {
                                    lsp::types::Location::new(
                                        location_link.target_uri,
                                        location_link.target_selection_range,
                                    )
                                })
                                .flat_map(|location| {
                                    lsp_location_to_location(location, offset_encoding)
                                }),
                        );
                    }
                    None => (),
                },
                Err(err) => error!("Error requesting locations: {err}"),
            }
        }

        let callback = move |editor: &mut Editor, compositor: &mut Compositor| {
            if locations.is_empty() {
                editor.set_error("No declaration found.");
            } else {
                goto_impl(editor, compositor, locations);
            }
        };

        Ok(Callback::EditorCompositor(Box::new(callback)))
    });
}

pub fn goto_definition(ctx: &mut Context) {
    let (view, document) = current_ref!(ctx.editor);

    let mut futures: FuturesUnordered<_> = document
        .language_servers_with_feature(LanguageServerFeature::GotoDefinition)
        .map(|language_server| {
            let offset_encoding = language_server.offset_encoding();
            let position = document.position(view.id, offset_encoding);
            let future = language_server
                .goto_definition(document.identifier(), position, None)
                .unwrap();
            async move { anyhow::Ok((future.await?, offset_encoding)) }
        })
        .collect();

    ctx.jobs.callback(async move {
        let mut locations = Vec::new();

        while let Some(response) = futures.next().await {
            match response {
                Ok((response, offset_encoding)) => match response {
                    Some(DefinitionResponse::Definition(Definition::Location(location))) => {
                        locations.extend(lsp_location_to_location(location, offset_encoding));
                    }
                    Some(DefinitionResponse::Definition(Definition::LocationList(
                        lsp_locations,
                    ))) => {
                        locations.extend(lsp_locations.into_iter().flat_map(|location| {
                            lsp_location_to_location(location, offset_encoding)
                        }));
                    }
                    Some(DefinitionResponse::DefinitionLinkList(locations_links)) => {
                        locations.extend(
                            locations_links
                                .into_iter()
                                .map(|location_link| {
                                    lsp::types::Location::new(
                                        location_link.target_uri,
                                        location_link.target_selection_range,
                                    )
                                })
                                .flat_map(|location| {
                                    lsp_location_to_location(location, offset_encoding)
                                }),
                        );
                    }
                    None => (),
                },
                Err(err) => error!("Error requesting locations: {err}"),
            }
        }

        let callback = move |editor: &mut Editor, compositor: &mut Compositor| {
            if locations.is_empty() {
                editor.set_error("No definition found.");
            } else {
                goto_impl(editor, compositor, locations);
            }
        };

        Ok(Callback::EditorCompositor(Box::new(callback)))
    });
}

pub fn goto_type_definition(ctx: &mut Context) {
    let (view, document) = current_ref!(ctx.editor);

    let mut futures: FuturesUnordered<_> = document
        .language_servers_with_feature(LanguageServerFeature::GotoTypeDefinition)
        .map(|language_server| {
            let offset_encoding = language_server.offset_encoding();
            let position = document.position(view.id, offset_encoding);
            let future = language_server
                .goto_type_definition(document.identifier(), position, None)
                .unwrap();
            async move { anyhow::Ok((future.await?, offset_encoding)) }
        })
        .collect();

    ctx.jobs.callback(async move {
        let mut locations = Vec::new();

        while let Some(response) = futures.next().await {
            match response {
                Ok((response, offset_encoding)) => match response {
                    Some(TypeDefinitionResponse::Definition(Definition::Location(location))) => {
                        locations.extend(lsp_location_to_location(location, offset_encoding));
                    }
                    Some(TypeDefinitionResponse::Definition(Definition::LocationList(
                        lsp_locations,
                    ))) => {
                        locations.extend(lsp_locations.into_iter().flat_map(|location| {
                            lsp_location_to_location(location, offset_encoding)
                        }));
                    }
                    Some(TypeDefinitionResponse::DefinitionLinkList(locations_links)) => {
                        locations.extend(
                            locations_links
                                .into_iter()
                                .map(|location_link| {
                                    lsp::types::Location::new(
                                        location_link.target_uri,
                                        location_link.target_selection_range,
                                    )
                                })
                                .flat_map(|location| {
                                    lsp_location_to_location(location, offset_encoding)
                                }),
                        );
                    }
                    None => (),
                },
                Err(err) => error!("Error requesting locations: {err}"),
            }
        }

        let callback = move |editor: &mut Editor, compositor: &mut Compositor| {
            if locations.is_empty() {
                editor.set_error("No type definition found.");
            } else {
                goto_impl(editor, compositor, locations);
            }
        };

        Ok(Callback::EditorCompositor(Box::new(callback)))
    });
}

pub fn goto_implementation(ctx: &mut Context) {
    let (view, document) = current_ref!(ctx.editor);

    let mut futures: FuturesUnordered<_> = document
        .language_servers_with_feature(LanguageServerFeature::GotoImplementation)
        .map(|language_server| {
            let offset_encoding = language_server.offset_encoding();
            let position = document.position(view.id, offset_encoding);
            let future = language_server
                .goto_implementation(document.identifier(), position, None)
                .unwrap();
            async move { anyhow::Ok((future.await?, offset_encoding)) }
        })
        .collect();

    ctx.jobs.callback(async move {
        let mut locations = Vec::new();

        while let Some(response) = futures.next().await {
            match response {
                Ok((response, offset_encoding)) => match response {
                    Some(ImplementationResponse::Definition(Definition::Location(location))) => {
                        locations.extend(lsp_location_to_location(location, offset_encoding));
                    }
                    Some(ImplementationResponse::Definition(Definition::LocationList(
                        lsp_locations,
                    ))) => {
                        locations.extend(lsp_locations.into_iter().flat_map(|location| {
                            lsp_location_to_location(location, offset_encoding)
                        }));
                    }
                    Some(ImplementationResponse::DefinitionLinkList(locations_links)) => {
                        locations.extend(
                            locations_links
                                .into_iter()
                                .map(|location_link| {
                                    lsp::types::Location::new(
                                        location_link.target_uri,
                                        location_link.target_selection_range,
                                    )
                                })
                                .flat_map(|location| {
                                    lsp_location_to_location(location, offset_encoding)
                                }),
                        );
                    }
                    None => (),
                },
                Err(err) => error!("Error requesting locations: {err}"),
            }
        }

        let callback = move |editor: &mut Editor, compositor: &mut Compositor| {
            if locations.is_empty() {
                editor.set_error("No implementation found.");
            } else {
                goto_impl(editor, compositor, locations);
            }
        };

        Ok(Callback::EditorCompositor(Box::new(callback)))
    });
}

pub fn goto_reference(cx: &mut Context) {
    let config = cx.editor.config();
    let (view, doc) = current_ref!(cx.editor);

    let mut futures: FuturesUnordered<_> = doc
        .language_servers_with_feature(LanguageServerFeature::GotoReference)
        .map(|language_server| {
            let offset_encoding = language_server.offset_encoding();
            let pos = doc.position(view.id, offset_encoding);

            let future = language_server
                .goto_reference(
                    doc.identifier(),
                    pos,
                    config.lsp.goto_reference_include_declaration,
                    None,
                )
                .unwrap();
            async move { anyhow::Ok((future.await?, offset_encoding)) }
        })
        .collect();

    cx.jobs.callback(async move {
        let mut locations = Vec::new();
        while let Some(response) = futures.next().await {
            match response {
                Ok((lsp_locations, offset_encoding)) => locations.extend(
                    lsp_locations
                        .into_iter()
                        .flatten()
                        .flat_map(|location| lsp_location_to_location(location, offset_encoding)),
                ),
                Err(err) => error!("Error requesting references: {err}"),
            }
        }

        let call = move |editor: &mut Editor, compositor: &mut Compositor| {
            if locations.is_empty() {
                editor.set_error("No references found.");
            } else {
                goto_impl(editor, compositor, locations);
            }
        };

        Ok(Callback::EditorCompositor(Box::new(call)))
    });
}

pub fn signature_help(cx: &mut Context) {
    cx.editor
        .handlers
        .trigger_signature_help(SignatureHelpInvoked::Manual, cx.editor)
}

pub fn hover(cx: &mut Context) {
    use ui::lsp::hover::Hover;

    let (view, doc) = current!(cx.editor);
    if doc
        .language_servers_with_feature(LanguageServerFeature::Hover)
        .count()
        == 0
    {
        cx.editor
            .set_error("No configured language server supports hover");
        return;
    }

    let mut seen_language_servers = HashSet::new();

    let mut futures: FuturesUnordered<_> = doc
        .language_servers_with_feature(LanguageServerFeature::Hover)
        .filter(|ls| seen_language_servers.insert(ls.id()))
        .map(|language_server| {
            let name = language_server.name().to_string();

            // TODO: factor out a doc.position_identifier() that returns lsp::TextDocumentPositionIdentifier
            let position = doc.position(view.id, language_server.offset_encoding());

            let request = language_server
                .text_document_hover(doc.identifier(), position, None)
                .unwrap();

            async move { anyhow::Ok((name, request.await?)) }
        })
        .collect();

    cx.jobs.callback(async move {
        let mut hovers: Vec<(String, lsp::types::Hover)> = Vec::new();

        while let Some(response) = futures.next().await {
            match response {
                Ok((server_name, Some(hover))) => hovers.push((server_name, hover)),
                Ok(_) => (),
                Err(err) => error!("Error requesting hover: {err}"),
            }
        }

        let call = move |editor: &mut Editor, compositor: &mut Compositor| {
            if hovers.is_empty() {
                editor.set_status("No hover results available.");
                return;
            }

            // create new popup
            let contents = Hover::new(hovers, editor.syn_loader.clone());
            let popup = Popup::new(Hover::ID, contents).auto_close(true);
            compositor.replace_or_push(Hover::ID, popup);
        };
        Ok(Callback::EditorCompositor(Box::new(call)))
    });
}

pub fn rename_symbol(cx: &mut Context) {
    fn get_prefill_from_word_boundary(editor: &Editor) -> String {
        let (view, doc) = current_ref!(editor);
        let text = doc.text().slice(..);
        let primary_selection = doc.selection(view.id).primary();
        if primary_selection.len() > 1 {
            primary_selection
        } else {
            use helix_core::textobject::{textobject_word, TextObject};
            textobject_word(text, primary_selection, TextObject::Inside, 1, false)
        }
        .fragment(text)
        .into()
    }

    fn get_prefill_from_lsp_response(
        editor: &Editor,
        offset_encoding: OffsetEncoding,
        response: Option<PrepareRenameResult>,
    ) -> Result<String, &'static str> {
        match response {
            Some(PrepareRenameResult::Range(range)) => {
                let text = doc!(editor).text();

                Ok(lsp_range_to_range(text, range, offset_encoding)
                    .ok_or("lsp sent invalid selection range for rename")?
                    .fragment(text.slice(..))
                    .into())
            }
            Some(PrepareRenameResult::Placeholder(PrepareRenamePlaceholder {
                placeholder,
                ..
            })) => Ok(placeholder),
            Some(PrepareRenameResult::DefaultBehavior { .. }) => {
                Ok(get_prefill_from_word_boundary(editor))
            }
            None => Err("lsp did not respond to prepare rename request"),
        }
    }

    fn create_rename_prompt(
        editor: &Editor,
        prefill: String,
        history_register: Option<char>,
        language_server_id: Option<LanguageServerId>,
    ) -> Box<ui::Prompt> {
        let prompt = ui::Prompt::new(
            "rename-to:".into(),
            history_register,
            ui::completers::none,
            move |cx: &mut compositor::Context, input: &str, event: PromptEvent| {
                if event != PromptEvent::Validate {
                    return;
                }
                let (view, doc) = current!(cx.editor);

                let Some(language_server) = doc
                    .language_servers_with_feature(LanguageServerFeature::RenameSymbol)
                    .find(|ls| language_server_id.is_none_or(|id| id == ls.id()))
                else {
                    cx.editor
                        .set_error("No configured language server supports symbol renaming");
                    return;
                };

                let offset_encoding = language_server.offset_encoding();
                let pos = doc.position(view.id, offset_encoding);
                let future = language_server
                    .rename_symbol(doc.identifier(), pos, input.to_string())
                    .unwrap();

                match block_on(future) {
                    Ok(edits) => {
                        let _ = cx
                            .editor
                            .apply_workspace_edit(offset_encoding, &edits.unwrap_or_default());
                    }
                    Err(err) => cx.editor.set_error(err.to_string()),
                }
            },
        )
        .with_line(prefill, editor);

        Box::new(prompt)
    }

    let (view, doc) = current_ref!(cx.editor);
    let history_register = cx.register;

    if doc
        .language_servers_with_feature(LanguageServerFeature::RenameSymbol)
        .next()
        .is_none()
    {
        cx.editor
            .set_error("No configured language server supports symbol renaming");
        return;
    }

    let language_server_with_prepare_rename_support = doc
        .language_servers_with_feature(LanguageServerFeature::RenameSymbol)
        .find(|language_server| {
            matches!(
                language_server.capabilities().rename_provider,
                Some(
                    RenameProvider::Bool(true)
                        | RenameProvider::RenameOptions(RenameOptions {
                            prepare_provider: Some(true),
                            ..
                        })
                ),
            )
        });

    if let Some(language_server) = language_server_with_prepare_rename_support {
        let language_server_id = language_server.id();
        let offset_encoding = language_server.offset_encoding();
        let pos = doc.position(view.id, offset_encoding);

        let future = language_server
            .prepare_rename(doc.identifier(), pos)
            .unwrap();

        cx.callback(
            future,
            move |editor, compositor, response: Option<PrepareRenameResult>| {
                let prefill = match get_prefill_from_lsp_response(editor, offset_encoding, response)
                {
                    Ok(p) => p,
                    Err(e) => {
                        editor.set_error(e);
                        return;
                    }
                };

                let prompt = create_rename_prompt(
                    editor,
                    prefill,
                    history_register,
                    Some(language_server_id),
                );

                compositor.push(prompt);
            },
        );
    } else {
        let prefill = get_prefill_from_word_boundary(cx.editor);
        let prompt = create_rename_prompt(cx.editor, prefill, history_register, None);
        cx.push_layer(prompt);
    }
}

pub fn select_references_to_symbol_under_cursor(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);
    let language_server =
        language_server_with_feature!(cx.editor, doc, LanguageServerFeature::DocumentHighlight);
    let offset_encoding = language_server.offset_encoding();
    let pos = doc.position(view.id, offset_encoding);
    let future = language_server
        .text_document_document_highlight(doc.identifier(), pos, None)
        .unwrap();
    let (doc_id, view_id, version) = (doc.id(), view.id, doc.version());

    cx.callback(
        future,
        move |editor, _compositor, response: Option<Vec<DocumentHighlight>>| {
            let document_highlights = match response {
                Some(highlights) if !highlights.is_empty() => highlights,
                _ => return,
            };
            // Only apply the response to the document and view it was requested for.
            if !editor.tree.contains(view_id)
                || view!(editor, view_id).doc != doc_id
                || doc!(editor, &doc_id).version() != version
            {
                return;
            }
            let (view, doc) = (view!(editor, view_id), doc_mut!(editor, &doc_id));
            let text = doc.text();
            let pos = doc.selection(view.id).primary().cursor(text.slice(..));

            // We must find the range that contains our primary cursor to prevent our primary cursor to move
            let mut primary_index = 0;
            let ranges = document_highlights
                .iter()
                .filter_map(|highlight| lsp_range_to_range(text, highlight.range, offset_encoding))
                .enumerate()
                .map(|(i, range)| {
                    if range.contains(pos) {
                        primary_index = i;
                    }
                    range
                })
                .collect::<helix_core::SmallVec<_>>();
            if ranges.is_empty() {
                return;
            }
            let selection = Selection::new(ranges, primary_index);
            doc.set_selection(view.id, selection);
        },
    );
}

pub fn compute_inlay_hints_for_all_views(editor: &mut Editor, jobs: &mut crate::job::Jobs) {
    if !editor.config().lsp.display_inlay_hints {
        return;
    }

    for (view, _) in editor.tree.views() {
        let doc = match editor.documents.get(&view.doc) {
            Some(doc) => doc,
            None => continue,
        };
        if let Some(callback) = compute_inlay_hints_for_view(view, doc) {
            jobs.callback(callback);
        }
    }
}

fn compute_inlay_hints_for_view(
    view: &View,
    doc: &Document,
) -> Option<std::pin::Pin<Box<impl Future<Output = Result<crate::job::Callback, anyhow::Error>>>>> {
    let view_id = view.id;
    let doc_id = view.doc;

    let language_server = doc
        .language_servers_with_feature(LanguageServerFeature::InlayHints)
        .next()?;

    let doc_text = doc.text();
    let len_lines = doc_text.len_lines();

    // Compute ~3 times the current view height of inlay hints, that way some scrolling
    // will not show half the view with hints and half without while still being faster
    // than computing all the hints for the full file (which could be dozens of time
    // longer than the view is).
    let view_height = view.inner_height();
    let first_visible_line =
        doc_text.char_to_line(doc.view_offset(view_id).anchor.min(doc_text.len_chars()));
    let first_line = first_visible_line.saturating_sub(view_height);
    let last_line = first_visible_line
        .saturating_add(view_height.saturating_mul(2))
        .min(len_lines);

    let new_doc_inlay_hints_id = DocumentInlayHintsId {
        first_line,
        last_line,
    };
    // Don't recompute the annotations in case nothing has changed about the view
    if !doc.inlay_hints_oudated
        && doc
            .inlay_hints(view_id)
            .is_some_and(|dih| dih.id == new_doc_inlay_hints_id)
    {
        return None;
    }

    let doc_slice = doc_text.slice(..);
    let first_char_in_range = doc_slice.line_to_char(first_line);
    let last_char_in_range = doc_slice.line_to_char(last_line);

    let range = lsp::util::range_to_lsp_range(
        doc_text,
        helix_core::Range::new(first_char_in_range, last_char_in_range),
        language_server.offset_encoding(),
    );

    let offset_encoding = language_server.offset_encoding();

    let callback = super::make_job_callback(
        language_server.text_document_range_inlay_hints(doc.identifier(), range, None)?,
        move |editor, _compositor, response: Option<Vec<InlayHint>>| {
            // The config was modified or the window was closed while the request was in flight
            if !editor.config().lsp.display_inlay_hints || editor.tree.try_get(view_id).is_none() {
                return;
            }

            // Add annotations to relevant document, not the current one (it may have changed in between)
            let doc = match editor.documents.get_mut(&doc_id) {
                Some(doc) => doc,
                None => return,
            };

            // If we have neither hints nor an LSP, empty the inlay hints since they're now oudated
            let mut hints = match response {
                Some(hints) if !hints.is_empty() => hints,
                _ => {
                    doc.set_inlay_hints(
                        view_id,
                        DocumentInlayHints::empty_with_id(new_doc_inlay_hints_id),
                    );
                    doc.inlay_hints_oudated = false;
                    return;
                }
            };

            // Most language servers will already send them sorted but ensure this is the case to
            // avoid errors on our end.
            hints.sort_by_key(|inlay_hint| inlay_hint.position);

            let mut padding_before_inlay_hints = Vec::new();
            let mut type_inlay_hints = Vec::new();
            let mut parameter_inlay_hints = Vec::new();
            let mut other_inlay_hints = Vec::new();
            let mut padding_after_inlay_hints = Vec::new();

            let doc_text = doc.text();
            let inlay_hints_length_limit = doc.config.load().lsp.inlay_hints_length_limit;

            for hint in hints {
                let char_idx =
                    match lsp::util::lsp_pos_to_pos(doc_text, hint.position, offset_encoding) {
                        Some(pos) => pos,
                        // Skip inlay hints that have no "real" position
                        None => continue,
                    };

                let mut label = match hint.label {
                    lsp::types::InlayHintLabel::String(s) => s,
                    lsp::types::InlayHintLabel::InlayHintLabelPartList(parts) => parts
                        .into_iter()
                        .map(|p| p.value)
                        .collect::<Vec<_>>()
                        .join(""),
                };

                // Truncate the hint if too long
                if let Some(limit) = inlay_hints_length_limit {
                    // Limit on displayed width
                    use helix_core::unicode::{
                        segmentation::UnicodeSegmentation, width::UnicodeWidthStr,
                    };

                    let width = label.width();
                    let limit = limit.get().into();

                    if width > limit {
                        let mut floor_boundary = 0;
                        let mut acc = 0;
                        for (i, grapheme_cluster) in label.grapheme_indices(true) {
                            acc += grapheme_cluster.width();

                            if acc > limit {
                                floor_boundary = i;
                                break;
                            }
                        }

                        label.truncate(floor_boundary);
                        label.push('…');
                    }
                }

                let inlay_hints_vec = match hint.kind {
                    Some(InlayHintKind::Type) => &mut type_inlay_hints,
                    Some(InlayHintKind::Parameter) => &mut parameter_inlay_hints,
                    // We can't warn on unknown kind here since LSPs are free to set it or not, for
                    // example Rust Analyzer does not: every kind will be `None`.
                    _ => &mut other_inlay_hints,
                };

                if let Some(true) = hint.padding_left {
                    padding_before_inlay_hints.push(InlineAnnotation::new(char_idx, " "));
                }

                inlay_hints_vec.push(InlineAnnotation::new(char_idx, label));

                if let Some(true) = hint.padding_right {
                    padding_after_inlay_hints.push(InlineAnnotation::new(char_idx, " "));
                }
            }

            doc.set_inlay_hints(
                view_id,
                DocumentInlayHints {
                    id: new_doc_inlay_hints_id,
                    type_inlay_hints,
                    parameter_inlay_hints,
                    other_inlay_hints,
                    padding_before_inlay_hints,
                    padding_after_inlay_hints,
                },
            );

            doc.inlay_hints_oudated = false;
        },
    );

    Some(callback)
}

#[cfg(test)]
mod test {
    use super::*;
    use lsp::{util::generate_transaction_from_edits, OffsetEncoding};

    #[test]
    fn merged_workspace_edits_apply_together() {
        let uri: lsp::types::Uri = "file:///test.rs".parse().unwrap();

        let edit = |start, end, text: &str| TextEdit {
            range: lsp::types::Range::new(
                lsp::types::Position::new(0, start),
                lsp::types::Position::new(0, end),
            ),
            new_text: text.to_string(),
        };

        let edits = vec![
            WorkspaceEdit {
                changes: Some(HashMap::from([(uri.clone(), vec![edit(0, 3, "alpha")])])),
                ..Default::default()
            },
            WorkspaceEdit {
                document_changes: Some(vec![lsp::types::DocumentChange::TextDocumentEdit(
                    lsp::types::TextDocumentEdit {
                        text_document: lsp::types::OptionalVersionedTextDocumentIdentifier {
                            text_document_identifier: lsp::types::TextDocumentIdentifier {
                                uri: uri.clone(),
                            },
                            version: None,
                        },
                        edits: todo!(), /* vec![edit(8, 13, "gamma")], */
                    },
                )]),
                ..Default::default()
            },
        ];

        let merged = merge_workspace_edits(edits);
        let text_edits = merged.changes.unwrap().remove(&uri).unwrap();
        let mut text = helix_core::Rope::from("one two three");
        let transaction = generate_transaction_from_edits(&text, text_edits, OffsetEncoding::Utf8);
        assert!(transaction.apply(&mut text));
        assert_eq!(text, "alpha two gamma");
    }

    #[test]
    fn nested_workspace_symbols_are_kept() {
        // A single range-less location makes the whole response deserialize as `Nested`.
        let resp: lsp::types::WorkspaceSymbolResponse = sonic_rs::from_str(
            r#"[
                {"name": "a", "kind": 12, "location": {"uri": "file:///a"}},
                {"name": "b", "kind": 12, "location": {"uri": "file:///b",
                    "range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 3}}}}
            ]"#,
        )
        .unwrap();
        assert!(matches!(
            resp,
            lsp::types::WorkspaceSymbolResponse::WorkspaceSymbolList(_)
        ));
        let symbols = flatten_workspace_symbols(resp);
        assert_eq!(symbols[0].location.range, lsp::types::Range::default());
        assert_eq!(
            symbols[1].location.range.start,
            lsp::types::Position::new(1, 2)
        );
    }
}
