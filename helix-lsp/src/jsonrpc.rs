//! An implementation of the JSONRPC 2.0 spec types

use log::error;
use std::debug_assert;
use std::fmt::Write as _;
use std::ops::{Deref, DerefMut};
use types::MessageActionItem;
use types::request::{WorkspaceConfigurationResult, WorkspaceFoldersResult};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sonic_rs::{JsonNumberTrait, LazyValue, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt},
    sync::mpsc::UnboundedSender,
};
use types::{
    ApplyWorkspaceEditParams, ApplyWorkspaceEditResult, CallHierarchyIncomingCall,
    CallHierarchyIncomingCallsParams, CallHierarchyItem, CallHierarchyOutgoingCall,
    CallHierarchyOutgoingCallsParams, CallHierarchyPrepareParams, CancelParams, CodeAction,
    CodeActionParams, CodeActionResponse, CodeLens, ColorInformation, CompletionItem,
    CompletionParams, CompletionResponse, ConfigurationParams, CreateFilesParams,
    DeclarationParams, DeclarationResponse, DefinitionParams, DefinitionResponse,
    DeleteFilesParams, DidChangeConfigurationParams, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidChangeWorkspaceFoldersParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentColorParams,
    DocumentDiagnosticParams, DocumentDiagnosticReport, DocumentFormattingParams,
    DocumentHighlight, DocumentHighlightParams, DocumentLink, DocumentLinkParams,
    DocumentRangeFormattingParams, DocumentSymbolParams, DocumentSymbolResponse,
    ExecuteCommandParams, Hover, HoverParams, ImplementationParams, ImplementationResponse,
    InitializeParams, InitializeResult, InitializedParams, InlayHint, InlayHintParams, Location,
    LogMessageParams, LogTraceParams, MessageDirection, PrepareRenameResult, ProgressParams,
    ProgressToken, PublishDiagnosticsParams, ReferenceParams, RegistrationParams,
    RenameFilesParams, RenameParams, SetTraceParams, ShowDocumentParams, ShowDocumentResult,
    ShowMessageParams, ShowMessageRequestParams, SignatureHelp, SignatureHelpParams,
    TextDocumentPositionParams, TextEdit, TypeDefinitionParams, TypeDefinitionResponse,
    UnregistrationParams, WillSaveTextDocumentParams, WorkDoneProgressCancelParams,
    WorkDoneProgressCreateParams, WorkspaceDiagnosticReport,
    WorkspaceDiagnosticReportPartialResult, WorkspaceSymbolParams, WorkspaceSymbolPartialResponse,
    WorkspaceSymbolResponse,
    notification::{self, NotificationMethod},
    request::{
        self, RenameResult, RequestMethod, ShutdownResult, WillCreateFilesResult,
        WillDeleteFilesResult, WillRenameFilesResult,
    },
};

pub struct Channel<T> {
    stream: T,
}

impl<T> Channel<T> {
    #[inline]
    #[must_use]
    pub const fn new(stream: T) -> Self {
        Self { stream }
    }
}

impl<T: AsyncBufReadExt + AsyncReadExt + Unpin> Channel<T> {
    /// # Errors
    #[inline]
    pub async fn next_frame<'frame, 'line, 'buffer>(
        &mut self,
        frame: &'frame mut Frame<'buffer>,
        line: &'line mut String,
    ) -> Option<&'frame Frame<'buffer>> {
        frame.clear();
        line.clear();

        let stream = &mut self.stream;

        let mut content_length = None;

        // Parse headers until blank line.
        loop {
            if stream.read_line(line).await.ok()? == 0 {
                std::hint::cold_path();
                return None;
            }

            if line == "\r\n" {
                break;
            }

            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("content-length") {
                    match value.trim().parse::<usize>() {
                        Ok(n) => content_length = Some(n),
                        Err(_) => {
                            std::hint::cold_path();
                            return None;
                        }
                    };
                }
                // Other headers (e.g. Content-Type) are ignored.
            }

            line.clear();
        }

        let Some(amount) = content_length else {
            std::hint::cold_path();
            return None;
        };

        if let Err(err) = stream.take(amount as u64).read_to_end(frame).await {
            std::hint::cold_path();
            error!("error when reading stream from language server: {err}");
            return None;
        }

        debug_assert!(frame.len() == amount);
        debug_assert!(
            matches!(frame.as_slice(), [first, .., last] if *first == b'{' && *last == b'}'),
            "JSON-RPC messages should always be sent as objects"
        );

        Some(frame)
    }

    #[inline]
    pub async fn next_line<'line>(&mut self, line: &'line mut String) -> Option<&'line str> {
        line.clear();

        let stream = &mut self.stream;

        if stream.read_line(line).await.ok()? == 0 {
            std::hint::cold_path();
            return None;
        };

        Some(line)
    }
}

impl<T: AsyncWriteExt + Unpin> Channel<T> {
    #[inline]
    pub async fn write(&mut self, buffer: &mut String, message: &Message) -> std::io::Result<()> {
        buffer.clear();

        let stream = &mut self.stream;

        let Ok(body) = sonic_rs::to_string(message) else {
            std::hint::cold_path();
            unreachable!("JSON-RPC `Message` should always have an infallible serialization");
        };

        write!(
            buffer,
            "Content-Length: {length}\r\n\r\n{body}",
            length = body.len(),
        );

        // WARN:
        // We need to write_all once as `frame` is reused, and between awaits
        // there could be partial writes between two await calls.
        if let Err(err) = stream.write_all(buffer.as_bytes()).await {
            std::hint::cold_path();
            return Err(err);
        };

        if let Err(err) = stream.flush().await {
            std::hint::cold_path();
            return Err(err);
        }

        Ok(())
    }
}

pub struct Frame<'buffer>(&'buffer mut Vec<u8>);

impl<'buffer> Frame<'buffer> {
    #[inline]
    pub fn new(buffer: &'buffer mut Vec<u8>) -> Self {
        Self(buffer)
    }
}

impl Deref for Frame<'_> {
    type Target = Vec<u8>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl DerefMut for Frame<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
    }
}

/// # Errors
#[inline]
pub fn decode<'value, 'buffer: 'value>(
    frame: &'buffer Frame<'buffer>,
) -> Result<ServerMessage<'value>, sonic_rs::Error> {
    debug_assert!(!frame.is_empty());
    sonic_rs::from_slice(frame)
}

/// Represents a JSON-RPC message from the language server.
///
/// This is only used during deserialization and needs to be converted to a
/// [`Message`] before use elsewhere in the editor; this is only meant to be
/// an intermediate state.
#[derive(Debug, PartialEq, Deserialize)]
pub(crate) enum ServerMessage<'value> {
    // see: <https://www.jsonrpc.org/specification#request_object>
    Request {
        jsonrpc: TwoPointZero,
        id: Id,
        #[serde(borrow)]
        method: LazyValue<'value>,
        #[serde(borrow)]
        params: Option<LazyValue<'value>>,
    },
    // see: https://www.jsonrpc.org/specification#notification
    Notification {
        jsonrpc: TwoPointZero,
        #[serde(borrow)]
        method: LazyValue<'value>,
        #[serde(borrow)]
        params: Option<LazyValue<'value>>,
    },
    // see: <https://www.jsonrpc.org/specification#response_object>
    Response {
        jsonrpc: TwoPointZero,
        id: Option<Id>,
        #[serde(borrow)]
        kind: Kind<'value>,
    },
}

/// Represents a JSON-RPC 2.0 Message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Message {
    // see: <https://www.jsonrpc.org/specification#request_object>
    Request {
        jsonrpc: TwoPointZero,
        id: Id,
        method: RequestMethod,
        params: Option<Params>,
    },
    // see: https://www.jsonrpc.org/specification#notification
    Notification {
        jsonrpc: TwoPointZero,
        method: NotificationMethod,
        params: Option<Params>,
    },
    // see: <https://www.jsonrpc.org/specification#response_object>
    Response {
        jsonrpc: TwoPointZero,
        id: Option<Id>,
        #[serde(skip)]
        method: RequestMethod,
        #[serde(flatten)]
        result: ResultOrError,
    },
}

impl Message {
    #[inline]
    #[must_use]
    pub(crate) fn from_request(id: Id, Request { method, params }: Request) -> Self {
        Self::Request {
            jsonrpc: TwoPointZero,
            id,
            method,
            params,
        }
    }
}

impl From<Notification> for Message {
    #[inline]
    fn from(Notification { method, params }: Notification) -> Self {
        Self::Notification {
            jsonrpc: TwoPointZero,
            method,
            params,
        }
    }
}

pub enum EditorMessage {
    Notification(Notification),
    Response(Response),
    Request {
        id: Id,
        request: Request,
        sender: Option<UnboundedSender<Results>>,
        token: Option<ProgressToken>,
    },
}

impl From<Notification> for EditorMessage {
    #[inline]
    fn from(notification: Notification) -> Self {
        Self::Notification(notification)
    }
}

impl From<Response> for EditorMessage {
    #[inline]
    fn from(response: Response) -> Self {
        Self::Response(response)
    }
}

macro_rules! params {
    ($( $variant:ident($ty:ty) ),+ $(,)?) => {
        #[derive(Debug, Clone, PartialEq, Serialize)]
        #[serde(untagged)]
        pub enum Params {
            $( $variant($ty), )+
        }

        $(
            impl From<$ty> for Params {
                #[inline]
                fn from(result: $ty) -> Self {
                    Self::$variant(result)
                }
            }
        )+
    };
}

macro_rules! results {
    ($( $variant:ident($ty:ty) ),+ $(,)?) => {
        #[derive(Debug, Clone, PartialEq, Serialize)]
        #[serde(untagged)]
        pub enum Results {
            $( $variant($ty), )+
        }

        $(
            impl From<$ty> for Results {
                #[inline]
                fn from(result: $ty) -> Self {
                    Self::$variant(result)
                }
            }
        )+
    };
}

params! {
    ApplyWorkspaceEdit(ApplyWorkspaceEditParams),
    Cancel(CancelParams),
    Completion(CompletionParams),
    Configuration(ConfigurationParams),
    CreateFiles(CreateFilesParams),
    DeleteFiles(DeleteFilesParams),
    DidChangeConfiguration(DidChangeConfigurationParams),
    DidChangeTextDocument(DidChangeTextDocumentParams),
    DidChangeWorkspaceFolders(DidChangeWorkspaceFoldersParams),
    DidCloseTextDocument(DidCloseTextDocumentParams),
    DidOpenTextDocument(DidOpenTextDocumentParams),
    DidSaveTextDocument(DidSaveTextDocumentParams),
    DocumentDiagnostic(DocumentDiagnosticParams),
    // TODO: This is 1320 bytes large; box.
    Initialize(InitializeParams),
    Initialized(InitializedParams),
    LogMessage(LogMessageParams),
    LogTrace(LogTraceParams),
    // TODO: Might not need to store this as a variant.
    Progress(ProgressParams),
    PublishDiagnostics(PublishDiagnosticsParams),
    Registration(RegistrationParams),
    RenameFiles(RenameFilesParams),
    SetTrace(SetTraceParams),
    ShowDocument(ShowDocumentParams),
    ShowMessage(ShowMessageParams),
    ShowMessageRequest(ShowMessageRequestParams),
    TextDocumentPosition(TextDocumentPositionParams),
    Unregistration(UnregistrationParams),
    WillSaveTextDocument(WillSaveTextDocumentParams),
    WorkDoneProgressCancel(WorkDoneProgressCancelParams),
    WorkDoneProgressCreate(WorkDoneProgressCreateParams),
    WorkspaceDidChangeWatchedFiles(DidChangeWatchedFilesParams),
    SignatureHelp(SignatureHelpParams),
    CompletionItem(CompletionItem),
    CodeAction(CodeAction),
    InlayHint(InlayHintParams),
    DocumentColor(DocumentColorParams),
    DocumentLink(DocumentLinkParams),
    DocumentLinkResolve(DocumentLink),
    Hover(HoverParams),
    DocumentFormatting(DocumentFormattingParams),
    DocumentRangeFormatting(DocumentRangeFormattingParams),
    DocumentHighlight(DocumentHighlightParams),
    References(ReferenceParams),
    DocumentSymbol(DocumentSymbolParams),
    CallHierarchyPrepare(CallHierarchyPrepareParams),
    CallHierarchyIncomingCalls(CallHierarchyIncomingCallsParams),
    CallHierarchyOutgoingCalls(CallHierarchyOutgoingCallsParams),
    GotoDefintion(DefinitionParams),
    WorkspaceSymbol(WorkspaceSymbolParams),
    Rename(RenameParams),
    // TODO: This and `CodeAction` make naming nonuniform.
    CodeActionParams(CodeActionParams),
    ExecuteCommand(ExecuteCommandParams),
    Declaration(DeclarationParams),
    TypeDefinition(TypeDefinitionParams),
    Implementation(ImplementationParams),
}

// QUESTION: We might not need a concrete type here, which means we can just use Option::<Results>::None
results! {
    CallHierarchyIncomingCalls(Option<Vec<CallHierarchyIncomingCall>>),
    CallHierarchyOutgoingCalls(Option<Vec<CallHierarchyOutgoingCall>>),
    CallHierarchyPrepare(Option<Vec<CallHierarchyItem>>),
    CodeAction(CodeAction),
    CodeActionResponse(Option<Vec<CodeActionResponse>>),
    CodeLens(Option<Vec<CodeLens>>),
    Completion(Option<CompletionResponse>),
    CompletionItem(CompletionItem),
    Declaration(Option<DeclarationResponse>),
    DocumentColor(Vec<ColorInformation>),
    DocumentDiagnosticReport(DocumentDiagnosticReport),
    DocumentFormatting(Option<Vec<TextEdit>>),
    DocumentHighlight(Option<Vec<DocumentHighlight>>),
    DocumentLink(Option<Vec<DocumentLink>>),
    DocumentLinkResolve(DocumentLink),
    DocumentSymbol(Option<DocumentSymbolResponse>),
    ExecuteCommand(Option<sonic_rs::Value>),
    GotoDefinition(Option<DefinitionResponse>),
    Hover(Option<Hover>),
    Implementation(Option<ImplementationResponse>),
    Initialize(Box<InitializeResult>),
    InlayHint(Option<Vec<InlayHint>>),
    PrepareRename(Option<PrepareRenameResult>),
    References(Option<Vec<Location>>),
    Rename(RenameResult),
    ShowDocument(ShowDocumentResult),
    Shutdown(ShutdownResult),
    SignatureHelp(Option<SignatureHelp>),
    TypeDefinition(Option<TypeDefinitionResponse>),
    WillCreateFiles(WillCreateFilesResult),
    WillDeleteFiles(WillDeleteFilesResult),
    WillRenameFiles(WillRenameFilesResult),
    WorkspaceDiagnostic(WorkspaceDiagnosticReport),
    WorkspaceFolders(WorkspaceFoldersResult),
    WorkspaceSymbol(Option<WorkspaceSymbolResponse>),
    WorkspaceConfiguration(WorkspaceConfigurationResult),
    MessageActionItem(Option<MessageActionItem>),


    ApplyWorkspaceEdit(ApplyWorkspaceEditResult),

    // Partial
    InlayHintPartial(Vec<InlayHint>),
    DocumentLinkPartial(Vec<DocumentLink>),
    CodeLensPartial(Vec<CodeLens>),
    WorkspaceSymbolPartial(WorkspaceSymbolPartialResponse),
    WorkspaceDiagnosticPartial(WorkspaceDiagnosticReportPartialResult),
}

impl Results {
    #[inline]
    pub fn from_request_method(method: RequestMethod, value: LazyValue<'_>) -> Self {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();

        let result = match method {
            RequestMethod::WindowShowDocument => Self::ShowDocument(from(value)),

            RequestMethod::Shutdown => Self::Shutdown(ShutdownResult(())),
            RequestMethod::Initialize => Self::Initialize(from(value)),

            RequestMethod::TextDocumentImplementation => todo!(),
            RequestMethod::TextDocumentTypeDefinition => todo!(),
            RequestMethod::WorkspaceWorkspaceFolders => todo!(),
            RequestMethod::WorkspaceConfiguration => todo!(),
            RequestMethod::TextDocumentDocumentColor => todo!(),
            RequestMethod::TextDocumentColorPresentation => todo!(),
            RequestMethod::TextDocumentFoldingRange => todo!(),
            RequestMethod::WorkspaceFoldingRangeRefresh => todo!(),
            RequestMethod::TextDocumentDeclaration => todo!(),
            RequestMethod::TextDocumentSelectionRange => todo!(),
            RequestMethod::WindowWorkDoneProgressCreate => todo!(),
            RequestMethod::TextDocumentPrepareCallHierarchy => todo!(),
            RequestMethod::CallHierarchyIncomingCalls => todo!(),
            RequestMethod::CallHierarchyOutgoingCalls => todo!(),
            RequestMethod::TextDocumentSemanticTokensFull => todo!(),
            RequestMethod::TextDocumentSemanticTokensFullDelta => todo!(),
            RequestMethod::TextDocumentSemanticTokensRange => todo!(),
            RequestMethod::WorkspaceSemanticTokensRefresh => todo!(),
            RequestMethod::TextDocumentLinkedEditingRange => todo!(),
            RequestMethod::WorkspaceWillCreateFiles => todo!(),
            RequestMethod::WorkspaceWillRenameFiles => todo!(),
            RequestMethod::WorkspaceWillDeleteFiles => todo!(),
            RequestMethod::TextDocumentMoniker => todo!(),
            RequestMethod::TextDocumentPrepareTypeHierarchy => todo!(),
            RequestMethod::TypeHierarchySupertypes => todo!(),
            RequestMethod::TypeHierarchySubtypes => todo!(),
            RequestMethod::TextDocumentInlineValue => todo!(),
            RequestMethod::WorkspaceInlineValueRefresh => todo!(),
            RequestMethod::TextDocumentInlayHint => todo!(),
            RequestMethod::InlayHintResolve => todo!(),
            RequestMethod::WorkspaceInlayHintRefresh => todo!(),
            RequestMethod::TextDocumentDiagnostic => todo!(),
            RequestMethod::WorkspaceDiagnostic => todo!(),
            RequestMethod::WorkspaceDiagnosticRefresh => todo!(),
            RequestMethod::TextDocumentInlineCompletion => todo!(),
            RequestMethod::WorkspaceTextDocumentContent => todo!(),
            RequestMethod::WorkspaceTextDocumentContentRefresh => todo!(),
            RequestMethod::ClientRegisterCapability => todo!(),
            RequestMethod::ClientUnregisterCapability => todo!(),
            RequestMethod::WindowShowMessageRequest => todo!(),
            RequestMethod::TextDocumentWillSaveWaitUntil => todo!(),
            RequestMethod::TextDocumentCompletion => todo!(),
            RequestMethod::CompletionItemResolve => todo!(),
            RequestMethod::TextDocumentHover => todo!(),
            RequestMethod::TextDocumentSignatureHelp => todo!(),
            RequestMethod::TextDocumentDefinition => todo!(),
            RequestMethod::TextDocumentReferences => todo!(),
            RequestMethod::TextDocumentDocumentHighlight => todo!(),
            RequestMethod::TextDocumentDocumentSymbol => todo!(),
            RequestMethod::TextDocumentCodeAction => todo!(),
            RequestMethod::CodeActionResolve => todo!(),
            RequestMethod::WorkspaceSymbol => todo!(),
            RequestMethod::WorkspaceSymbolResolve => todo!(),
            RequestMethod::TextDocumentCodeLens => todo!(),
            RequestMethod::CodeLensResolve => todo!(),
            RequestMethod::WorkspaceCodeLensRefresh => todo!(),
            RequestMethod::TextDocumentDocumentLink => todo!(),
            RequestMethod::DocumentLinkResolve => todo!(),
            RequestMethod::TextDocumentFormatting => todo!(),
            RequestMethod::TextDocumentRangeFormatting => todo!(),
            RequestMethod::TextDocumentRangesFormatting => todo!(),
            RequestMethod::TextDocumentOnTypeFormatting => todo!(),
            RequestMethod::TextDocumentRename => todo!(),
            RequestMethod::TextDocumentPrepareRename => todo!(),
            RequestMethod::WorkspaceExecuteCommand => todo!(),
            RequestMethod::WorkspaceApplyEdit => todo!(),
        };

        result
    }

    #[inline]
    pub fn from_partial_request_method(method: RequestMethod, value: LazyValue<'_>) -> Self {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();

        match method {
            RequestMethod::TextDocumentInlayHint => Self::InlayHintPartial(from(value)),
            RequestMethod::TextDocumentDocumentLink => Self::DocumentLinkPartial(from(value)),
            RequestMethod::TextDocumentCodeLens => Self::CodeLensPartial(from(value)),
            RequestMethod::WorkspaceSymbol => Self::WorkspaceSymbolPartial(from(value)),
            RequestMethod::WorkspaceDiagnostic => Self::WorkspaceDiagnosticPartial(from(value)),
            RequestMethod::TextDocumentCodeAction => todo!(),
            RequestMethod::TextDocumentDocumentSymbol => todo!(),
            RequestMethod::TextDocumentDocumentHighlight => todo!(),
            RequestMethod::TextDocumentReferences => todo!(),
            RequestMethod::TextDocumentDefinition => todo!(),
            RequestMethod::TextDocumentCompletion => todo!(),
            RequestMethod::TextDocumentInlineCompletion => todo!(),
            RequestMethod::TextDocumentDiagnostic => todo!(),
            RequestMethod::TextDocumentInlineValue => todo!(),
            RequestMethod::TypeHierarchySubtypes => todo!(),
            RequestMethod::TypeHierarchySupertypes => todo!(),
            RequestMethod::TextDocumentMoniker => todo!(),
            RequestMethod::TextDocumentSemanticTokensRange => todo!(),
            RequestMethod::TextDocumentSemanticTokensFullDelta => todo!(),
            RequestMethod::TextDocumentSemanticTokensFull => todo!(),
            RequestMethod::CallHierarchyOutgoingCalls => todo!(),
            RequestMethod::CallHierarchyIncomingCalls => todo!(),
            RequestMethod::TextDocumentSelectionRange => todo!(),
            RequestMethod::TextDocumentDeclaration => todo!(),
            RequestMethod::TextDocumentFoldingRange => todo!(),
            RequestMethod::TextDocumentColorPresentation => todo!(),
            RequestMethod::TextDocumentDocumentColor => todo!(),
            RequestMethod::TextDocumentTypeDefinition => todo!(),
            RequestMethod::TextDocumentImplementation => todo!(),

            // As of 3.18.0: only these methods can have partial results.
            _ => stdx::unreachable!(),
        }
    }
}

impl Params {
    #[inline]
    pub fn from_notification_method(
        method: NotificationMethod,
        value: LazyValue<'_>,
    ) -> Option<Self> {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();

        // TODO: Order by most frequent.
        let params = match method {
            NotificationMethod::Progress => Self::Progress(from(value)),
            NotificationMethod::WindowLogMessage => Self::LogMessage(from(value)),
            NotificationMethod::CancelRequest => Self::Cancel(from(value)),
            NotificationMethod::LogTrace => Self::LogTrace(from(value)),
            NotificationMethod::SetTrace => Self::SetTrace(from(value)),
            NotificationMethod::TextDocumentPublishDiagnostics => {
                Self::PublishDiagnostics(from(value))
            }
            NotificationMethod::WorkspaceDidChangeWatchedFiles => {
                Self::WorkspaceDidChangeWatchedFiles(from(value))
            }
            NotificationMethod::TextDocumentWillSave => Self::WillSaveTextDocument(from(value)),
            NotificationMethod::TextDocumentDidSave => Self::DidSaveTextDocument(from(value)),
            NotificationMethod::TextDocumentDidClose => Self::DidCloseTextDocument(from(value)),
            NotificationMethod::TextDocumentDidChange => Self::DidChangeTextDocument(from(value)),
            NotificationMethod::TextDocumentDidOpen => Self::DidOpenTextDocument(from(value)),
            NotificationMethod::WindowShowMessage => Self::ShowMessage(from(value)),
            NotificationMethod::WorkspaceDidChangeConfiguration => {
                Self::DidChangeConfiguration(from(value))
            }
            NotificationMethod::WorkspaceDidDeleteFiles => Self::DeleteFiles(from(value)),
            NotificationMethod::WorkspaceDidRenameFiles => Self::RenameFiles(from(value)),
            NotificationMethod::WorkspaceDidCreateFiles => Self::CreateFiles(from(value)),
            NotificationMethod::WindowWorkDoneProgressCancel => {
                Self::WorkDoneProgressCancel(from(value))
            }
            NotificationMethod::WorkspaceDidChangeWorkspaceFolders => {
                Self::DidChangeWorkspaceFolders(from(value))
            }

            //------------------------One Time Event----------------------------
            NotificationMethod::Initialized => Self::Initialized(from(value)),
            NotificationMethod::Exit => return None,

            NotificationMethod::NotebookDocumentDidOpen
            | NotificationMethod::NotebookDocumentDidChange
            | NotificationMethod::NotebookDocumentDidSave
            | NotificationMethod::NotebookDocumentDidClose => {
                unimplemented!("helix is not a notebook")
            }

            NotificationMethod::TelemetryEvent => {
                todo!("params is `LSPAny`; change to `TelemetryEventParams(LSPAny)`")
            }
        };

        Some(params)
    }

    #[inline]
    pub fn from_request_method(method: RequestMethod, value: LazyValue<'_>) -> Option<Self> {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();

        let params = match method {
            RequestMethod::WorkspaceApplyEdit => Self::ApplyWorkspaceEdit(from(value)),

            RequestMethod::TextDocumentImplementation => todo!(),
            RequestMethod::TextDocumentTypeDefinition => todo!(),
            RequestMethod::WorkspaceWorkspaceFolders => todo!(),
            RequestMethod::WorkspaceConfiguration => todo!(),
            RequestMethod::TextDocumentDocumentColor => todo!(),
            RequestMethod::TextDocumentColorPresentation => todo!(),
            RequestMethod::TextDocumentFoldingRange => todo!(),
            RequestMethod::WorkspaceFoldingRangeRefresh => todo!(),
            RequestMethod::TextDocumentDeclaration => todo!(),
            RequestMethod::TextDocumentSelectionRange => todo!(),
            RequestMethod::WindowWorkDoneProgressCreate => todo!(),
            RequestMethod::TextDocumentPrepareCallHierarchy => todo!(),
            RequestMethod::CallHierarchyIncomingCalls => todo!(),
            RequestMethod::CallHierarchyOutgoingCalls => todo!(),
            RequestMethod::TextDocumentSemanticTokensFull => todo!(),
            RequestMethod::TextDocumentSemanticTokensFullDelta => todo!(),
            RequestMethod::TextDocumentSemanticTokensRange => todo!(),
            RequestMethod::WorkspaceSemanticTokensRefresh => todo!(),
            RequestMethod::WindowShowDocument => todo!(),
            RequestMethod::TextDocumentLinkedEditingRange => todo!(),
            RequestMethod::WorkspaceWillCreateFiles => todo!(),
            RequestMethod::WorkspaceWillRenameFiles => todo!(),
            RequestMethod::WorkspaceWillDeleteFiles => todo!(),
            RequestMethod::TextDocumentMoniker => todo!(),
            RequestMethod::TextDocumentPrepareTypeHierarchy => todo!(),
            RequestMethod::TypeHierarchySupertypes => todo!(),
            RequestMethod::TypeHierarchySubtypes => todo!(),
            RequestMethod::TextDocumentInlineValue => todo!(),
            RequestMethod::WorkspaceInlineValueRefresh => todo!(),
            RequestMethod::TextDocumentInlayHint => todo!(),
            RequestMethod::InlayHintResolve => todo!(),
            RequestMethod::WorkspaceInlayHintRefresh => todo!(),
            RequestMethod::TextDocumentDiagnostic => todo!(),
            RequestMethod::WorkspaceDiagnostic => todo!(),
            RequestMethod::WorkspaceDiagnosticRefresh => todo!(),
            RequestMethod::TextDocumentInlineCompletion => todo!(),
            RequestMethod::WorkspaceTextDocumentContent => todo!(),
            RequestMethod::WorkspaceTextDocumentContentRefresh => todo!(),
            RequestMethod::ClientRegisterCapability => todo!(),
            RequestMethod::ClientUnregisterCapability => todo!(),
            RequestMethod::WindowShowMessageRequest => todo!(),
            RequestMethod::TextDocumentWillSaveWaitUntil => todo!(),
            RequestMethod::TextDocumentCompletion => todo!(),
            RequestMethod::CompletionItemResolve => todo!(),
            RequestMethod::TextDocumentHover => todo!(),
            RequestMethod::TextDocumentSignatureHelp => todo!(),
            RequestMethod::TextDocumentDefinition => todo!(),
            RequestMethod::TextDocumentReferences => todo!(),
            RequestMethod::TextDocumentDocumentHighlight => todo!(),
            RequestMethod::TextDocumentDocumentSymbol => todo!(),
            RequestMethod::TextDocumentCodeAction => todo!(),
            RequestMethod::CodeActionResolve => todo!(),
            RequestMethod::WorkspaceSymbol => todo!(),
            RequestMethod::WorkspaceSymbolResolve => todo!(),
            RequestMethod::TextDocumentCodeLens => todo!(),
            RequestMethod::CodeLensResolve => todo!(),
            RequestMethod::WorkspaceCodeLensRefresh => todo!(),
            RequestMethod::TextDocumentDocumentLink => todo!(),
            RequestMethod::DocumentLinkResolve => todo!(),
            RequestMethod::TextDocumentFormatting => todo!(),
            RequestMethod::TextDocumentRangeFormatting => todo!(),
            RequestMethod::TextDocumentRangesFormatting => todo!(),
            RequestMethod::TextDocumentOnTypeFormatting => todo!(),
            RequestMethod::TextDocumentRename => todo!(),
            RequestMethod::TextDocumentPrepareRename => todo!(),
            RequestMethod::WorkspaceExecuteCommand => todo!(),

            RequestMethod::Shutdown => return None,
            RequestMethod::Initialize => return None,
        };

        Some(params)
    }
}

pub struct Request {
    pub(crate) method: RequestMethod,
    pub(crate) params: Option<Params>,
}

impl Request {
    #[inline]
    #[must_use]
    pub const fn new<R>() -> Self
    where
        R: request::Request,
    {
        assert!(
            matches!(
                R::MESSAGE_DIRECTION,
                MessageDirection::ClientToServer | MessageDirection::Both
            ),
            "tried to send server-to-client request from client"
        );

        Self {
            method: R::METHOD,
            params: None,
        }
    }

    #[inline]
    #[must_use]
    pub fn with_params<R>(params: R::Params) -> Self
    where
        R: request::Request,
        R::Params: Into<Params>,
    {
        assert!(
            matches!(
                R::MESSAGE_DIRECTION,
                MessageDirection::ClientToServer | MessageDirection::Both
            ),
            "tried to send server-to-client request from client"
        );

        Self {
            method: R::METHOD,
            params: Some(params.into()),
        }
    }
}

pub struct Notification {
    pub(crate) method: NotificationMethod,
    pub(crate) params: Option<Params>,
}

impl Notification {
    #[inline]
    #[must_use]
    pub const fn new<N>() -> Self
    where
        N: notification::Notification,
    {
        assert!(
            matches!(
                N::MESSAGE_DIRECTION,
                MessageDirection::ClientToServer | MessageDirection::Both
            ),
            "tried to send server-to-client notification from client"
        );
        // assert!(N::Params == ());

        Self {
            method: N::METHOD,
            params: None,
        }
    }

    #[inline]
    #[must_use]
    pub fn with_params<N>(params: N::Params) -> Self
    where
        N: notification::Notification,
        N::Params: Into<Params>,
    {
        assert!(
            matches!(
                N::MESSAGE_DIRECTION,
                MessageDirection::ClientToServer | MessageDirection::Both
            ),
            "tried to send server-to-client notification from client"
        );

        Self {
            method: N::METHOD,
            params: Some(params.into()),
        }
    }
}

pub struct Response {
    pub(crate) id: Id,
    pub(crate) result: ResultOrError,
}

impl Response {
    #[inline]
    #[must_use]
    pub fn result<P: Into<Results>>(id: Id, result: P) -> Self {
        Self {
            id,
            result: ResultOrError::Result {
                result: Some(Box::new(result.into())),
            },
        }
    }

    #[inline]
    #[must_use]
    pub const fn null(id: Id) -> Self {
        Self {
            id,
            result: ResultOrError::Result { result: None },
        }
    }

    #[inline]
    #[must_use]
    pub const fn error(id: Id, error: Error) -> Self {
        Self {
            id,
            result: ResultOrError::Error { error },
        }
    }
}

impl From<Response> for Message {
    #[inline]
    fn from(Response { id, result }: Response) -> Self {
        Self::Response {
            jsonrpc: TwoPointZero,
            id: Some(id),
            // TODO: It should be possible to pair every response with a request method.
            method: todo!(),
            result,
        }
    }
}

/// A response carries exactly one of `result` or `error`.
///
/// The initial response from the server will be one of `Result` or `Error`.
///
/// After parsing `result`, we put the parsed params inside of `Params`, and
/// send that to the editor event loop; the editor will only ever get `Params`.
///
/// When we send a response back, we want to send the Params as `result`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Kind<'value> {
    Result {
        #[serde(borrow)]
        result: Option<LazyValue<'value>>,
    },
    Error {
        error: Error,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ResultOrError {
    // TODO: Box Results
    Result { result: Option<Box<Results>> },
    Error { error: Error },
}

/// An identifier established by the Client.
///
/// As [`Message::Request`] must always have an `id` (integer | string), we do
/// not want to include a `Null` variant, as this is not always correct; other
/// messages can have a `null` id ([`Message::Response`]), which we represent
/// with `Option<Id>`
#[derive(Debug, PartialEq, Eq, Clone, Hash, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Id {
    // TODO: JSON-RPC spec allows negative numbers.
    Number(#[serde(deserialize_with = "deserialize_jsonrpc_id_num")] i32),
    String(String),
}

impl From<types::Id> for Id {
    #[inline]
    fn from(id: types::Id) -> Self {
        match id {
            types::Id::Int(number) => Self::Number(number),
            types::Id::String(string) => Self::String(string),
        }
    }
}

impl From<Id> for types::Id {
    #[inline]
    fn from(id: Id) -> Self {
        match id {
            Id::Number(number) => Self::Int(number),
            Id::String(string) => Self::String(string),
        }
    }
}

fn deserialize_jsonrpc_id_num<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: Deserializer<'de>,
{
    match sonic_rs::Number::deserialize(deserializer) {
        Ok(number) if let Some(value) = number.as_i64() => Ok(value as i32),
        // Accept floats as long as they represent positive whole numbers.
        //
        // The JSONRPC spec says "Numbers SHOULD NOT contain fractional parts"
        // so we should try to accept them if possible.
        //
        // The JavaScript type system lumps integers and floats together, so some
        // languages may serialize integer IDs as floats with a zeroed fractional
        // part (see: <https://github.com/helix-editor/helix/issues/12367>).
        Ok(number)
            if let Some(float) = number.as_f64()
                && float.is_sign_positive()
                && float.fract() == 0.0 =>
        {
            #[expect(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
            Ok(float as i32)
        }
        _ => {
            std::hint::cold_path();
            Err(de::Error::custom(
                "number must be integer or float representing a whole number in valid u64 range",
            ))
        }
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(number) => write!(f, "{number}"),
            Self::String(string) => f.write_str(string),
        }
    }
}

/// JSON-RPC Protocol Version.
///
/// Marker that always serializes as "2.0" and rejects anything else on input.
///
/// # Invariants
///
/// - Must be exactly `"2.0"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename = "2.0")]
pub struct TwoPointZero;

// https://www.jsonrpc.org/specification#error_object
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl Error {
    pub fn invalid_params<M>(message: M) -> Self
    where
        M: Into<String>,
    {
        Self {
            code: ErrorCode::InvalidParams,
            message: message.into(),
            data: None,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum ErrorCode {
    ParseError,
    InvalidRequest,
    MethodNotFound,
    InvalidParams,
    InternalError,
    ServerError(i32),
}

impl ErrorCode {
    #[inline]
    #[must_use]
    pub const fn code(&self) -> i64 {
        match *self {
            Self::ParseError => -32700,
            Self::InvalidRequest => -32600,
            Self::MethodNotFound => -32601,
            Self::InvalidParams => -32602,
            Self::InternalError => -32603,
            Self::ServerError(code) => code as i64,
        }
    }
}

impl From<i32> for ErrorCode {
    #[inline]
    fn from(code: i32) -> Self {
        match code {
            -32700 => Self::ParseError,
            -32600 => Self::InvalidRequest,
            -32601 => Self::MethodNotFound,
            -32602 => Self::InvalidParams,
            -32603 => Self::InternalError,
            code => Self::ServerError(code),
        }
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    #[inline]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let code: i32 = Deserialize::deserialize(deserializer)?;
        Ok(Self::from(code))
    }
}

impl Serialize for ErrorCode {
    #[inline]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i64(self.code())
    }
}

// #[cfg(test)]
// mod tests {
//     use super::*;
//     use sonic_rs::{json, Value};

//     #[test]
//     fn method_call_serialize() {
//         let m = Message::Request {
//             jsonrpc: TwoPointZero,
//             method: "update".to_owned(),
//             params: None, /* Params::Array(vec![Value::from(1), Value::from(2)]), */
//             id: Id::Number(1),
//         };

//         let serialized = sonic_rs::to_string(&m).unwrap();
//         assert_eq!(
//             serialized,
//             r#"{"jsonrpc":"2.0","method":"update","params":[1,2],"id":1}"#
//         );
//     }

//     #[test]
//     fn notification_serialize() {
//         let n = Message::Notification {
//             jsonrpc: TwoPointZero,
//             method: "update".to_owned(),
//             params: None, /* Params::Array(vec![Value::from(1), Value::from(2)]), */
//         };

//         let serialized = sonic_rs::to_string(&n).unwrap();
//         assert_eq!(
//             serialized,
//             r#"{"jsonrpc":"2.0","method":"update","params":[1,2]}"#
//         );
//     }

//     #[test]
//     fn serialize_skip_none_params() {
//         let m = Message::Request {
//             jsonrpc: TwoPointZero,
//             method: "shutdown".to_owned(),
//             params: None,
//             id: Id::Number(1),
//         };

//         let serialized = sonic_rs::to_string(&m).unwrap();
//         assert_eq!(
//             serialized,
//             r#"{"jsonrpc":"2.0","method":"shutdown","id":1}"#
//         );

//         let n = Message::Notification {
//             jsonrpc: TwoPointZero,
//             method: "exit".to_owned(),
//             params: None,
//         };

//         let serialized = sonic_rs::to_string(&n).unwrap();
//         assert_eq!(serialized, r#"{"jsonrpc":"2.0","method":"exit"}"#);
//     }

//     #[test]
//     fn id_deserialize() {
//         let id = "8";
//         let deserialized: Id = sonic_rs::from_str(id).unwrap();
//         assert_eq!(deserialized, Id::Number(8));

//         let id = "4.0";
//         let deserialized: Id = sonic_rs::from_str(id).unwrap();
//         assert_eq!(deserialized, Id::Number(4));

//         let id = "0.01";
//         assert!(sonic_rs::from_str::<Id>(id).is_err());
//     }

//     #[test]
//     fn success_output_deserialize() {
//         let dso = r#"{"jsonrpc":"2.0","result":1,"id":1}"#;

//         let deserialized = sonic_rs::from_str::<RawMessage>(dso).unwrap();

//         let is = Message::Response {
//             jsonrpc: TwoPointZero,
//             id: Some(Id::Number(1)),
//             result: Kind::Result {
//                 result: sonic_rs::from_str("1").unwrap(),
//             },
//         };

//         assert_eq!(deserialized, is);
//     }

//     #[test]
//     fn success_output_deserialize_with_extra_fields() {
//         // https://github.com/helix-editor/helix/issues/2786
//         let dso = r#"{"jsonrpc":"2.0","result":1,"id":1,"requestMethod":"initialize"}"#;

//         let deserialized = sonic_rs::from_str::<RawMessage>(dso).unwrap();

//         let is = Message::Response {
//             jsonrpc: TwoPointZero,
//             id: Some(Id::Number(1)),
//             result: Kind::Result {
//                 result: sonic_rs::from_str("1").unwrap(),
//             },
//         };

//         assert_eq!(deserialized, is);

//         // https://github.com/helix-editor/helix/issues/15078
//         let json = r#"{"traceparent":"00-84b1954eb787286f09bf07937689f8cb-5f78c8b6ed6bc71a-00","jsonrpc":"2.0","method":"window/logMessage","params":{"type":5,"message":"Initialized"}}"#;

//         let deserialized = sonic_rs::from_str::<RawMessage>(json).unwrap();

//         let is = Message::Notification {
//             jsonrpc: TwoPointZero,
//             method: "window/logMessage".to_owned(),
//             params: None,
//             // (
//             //     json!({"type":5,"message":"Initialized"})
//             //         .as_object()
//             //         .unwrap()
//             //         .clone(),
//             // ),
//         };

//         assert_eq!(deserialized, is);
//     }
// }
