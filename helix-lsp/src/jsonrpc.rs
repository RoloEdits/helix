//! An implementation of the JSONRPC 2.0 spec types

pub mod channel;

use std::debug_assert;
use types::notification::TelemetryEventParams;
use types::request::{
    CodeLensRefreshParams, FoldingRangeRefreshParams, InlayHintRefreshParams,
    InlineValueRefreshParams, SemanticTokensRefreshParams, ShutdownParams,
    WorkspaceConfigurationResult, WorkspaceDiagnosticRefreshParams, WorkspaceFoldersParams,
    WorkspaceFoldersResult,
};
use types::{MessageActionItem, TextDocumentContentRefreshParams};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sonic_rs::{JsonNumberTrait, LazyValue, Value};
use tokio::sync::mpsc::UnboundedSender;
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
    LogMessageParams, LogTraceParams, PrepareRenameResult, ProgressParams, ProgressToken,
    PublishDiagnosticsParams, ReferenceParams, RegistrationParams, RenameFilesParams, RenameParams,
    SetTraceParams, ShowDocumentParams, ShowDocumentResult, ShowMessageParams,
    ShowMessageRequestParams, SignatureHelp, SignatureHelpParams, TextDocumentPositionParams,
    TextEdit, TypeDefinitionParams, TypeDefinitionResponse, UnregistrationParams,
    WillSaveTextDocumentParams, WorkDoneProgressCancelParams, WorkDoneProgressCreateParams,
    WorkspaceDiagnosticReport, WorkspaceDiagnosticReportPartialResult, WorkspaceSymbolParams,
    WorkspaceSymbolPartialResponse, WorkspaceSymbolResponse,
    notification::{self, NotificationMethod},
    request::{
        self, RenameResult, RequestMethod, ShutdownResult, WillCreateFilesResult,
        WillDeleteFilesResult, WillRenameFilesResult,
    },
};

/// Decodes a raw JSON-RPC message.
///
/// This is the content part of the message; the header is not included.
///
/// # Errors
///
/// Errors if `content` deserialization fails.
#[inline(always)]
pub(crate) fn decode<'value, 'content: 'value>(
    content: &'content [u8],
) -> Result<ServerMessage<'value>, sonic_rs::Error> {
    debug_assert!(!content.is_empty());
    debug_assert!(content.len() < u32::MAX as _);
    debug_assert!(matches!(content, [first,..,last] if *first == b'{' && *last == b'}'));

    match sonic_rs::from_slice(content) {
        Ok(message) => Ok(message),
        Err(err) => {
            std::hint::cold_path();
            Err(err)
        }
    }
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
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request {
        id: Id,
        method: RequestMethod,
        params: Option<Params>,
    },
    Response {
        id: Option<Id>,
        method: RequestMethod,
        result: ResultOrError,
    },
    Notification {
        method: NotificationMethod,
        params: Option<Params>,
    },
}

impl Message {
    const fn __invariant() {
        // TODO: Get to 128 bytes?
        // const { assert!(size_of::<Self>() <= 128) }
    }
}

pub enum EditorMessage {
    Request {
        id: Id,
        method: RequestMethod,
        params: Option<Params>,

        sender: Option<UnboundedSender<Results>>,
        token: Option<ProgressToken>,
    },
    Response {
        id: Id,
        result: ResultOrError,
    },
    Notification {
        method: NotificationMethod,
        params: Option<Params>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) enum JsonRpcMessage {
    Request {
        jsonrpc: TwoPointZero,
        id: Id,
        method: RequestMethod,
        params: Option<Params>,
    },
    Response {
        jsonrpc: TwoPointZero,
        id: Id,
        result: ResultOrError,
    },
    Notification {
        jsonrpc: TwoPointZero,
        method: NotificationMethod,
        params: Option<Params>,
    },
}

impl From<Response> for JsonRpcMessage {
    #[inline]
    fn from(Response { id, result }: Response) -> Self {
        Self::Response {
            jsonrpc: TwoPointZero,
            id,
            result,
        }
    }
}

impl From<Notification> for JsonRpcMessage {
    #[inline]
    fn from(Notification { method, params }: Notification) -> Self {
        Self::Notification {
            jsonrpc: TwoPointZero,
            method,
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Params {
    ApplyWorkspaceEdit(Box<ApplyWorkspaceEditParams>),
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
    Initialize(Box<InitializeParams>),
    Initialized(InitializedParams),
    LogMessage(LogMessageParams),
    LogTrace(LogTraceParams),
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
    SignatureHelp(Box<SignatureHelpParams>),
    CompletionItem(Box<CompletionItem>),
    CodeAction(Box<CodeAction>),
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
    CallHierarchyIncomingCalls(Box<CallHierarchyIncomingCallsParams>),
    CallHierarchyOutgoingCalls(Box<CallHierarchyOutgoingCallsParams>),
    GotoDefinition(DefinitionParams),
    WorkspaceSymbol(WorkspaceSymbolParams),
    Rename(RenameParams),
    CodeActionParams(Box<CodeActionParams>),
    ExecuteCommand(ExecuteCommandParams),
    Declaration(DeclarationParams),
    TypeDefinition(TypeDefinitionParams),
    Implementation(ImplementationParams),
    Shutdown(ShutdownParams),
    TelemetryEvent(TelemetryEventParams),
    TextDocumentContentRefresh(TextDocumentContentRefreshParams),
    WorkspaceFolders(WorkspaceFoldersParams),
    WorkspaceDiagnosticRefresh(WorkspaceDiagnosticRefreshParams),
    CodeLensRefresh(CodeLensRefreshParams),
    SemanticTokensRefresh(SemanticTokensRefreshParams),
    InlayHintRefresh(InlayHintRefreshParams),
    InlineValueRefresh(InlineValueRefreshParams),
    FoldingRangeRefresh(FoldingRangeRefreshParams),
}

impl Params {
    const fn __check() {
        const { assert!(size_of::<Self>() <= 128) }
    }
}

impl From<ApplyWorkspaceEditParams> for Params {
    #[inline]
    fn from(result: ApplyWorkspaceEditParams) -> Self {
        Self::ApplyWorkspaceEdit(Box::new(result))
    }
}

impl From<CancelParams> for Params {
    #[inline]
    fn from(result: CancelParams) -> Self {
        Self::Cancel(result)
    }
}

impl From<CompletionParams> for Params {
    #[inline]
    fn from(result: CompletionParams) -> Self {
        Self::Completion(result)
    }
}

impl From<ConfigurationParams> for Params {
    #[inline]
    fn from(result: ConfigurationParams) -> Self {
        Self::Configuration(result)
    }
}

impl From<CreateFilesParams> for Params {
    #[inline]
    fn from(result: CreateFilesParams) -> Self {
        Self::CreateFiles(result)
    }
}

impl From<DeleteFilesParams> for Params {
    #[inline]
    fn from(result: DeleteFilesParams) -> Self {
        Self::DeleteFiles(result)
    }
}

impl From<DidChangeConfigurationParams> for Params {
    #[inline]
    fn from(result: DidChangeConfigurationParams) -> Self {
        Self::DidChangeConfiguration(result)
    }
}

impl From<DidChangeTextDocumentParams> for Params {
    #[inline]
    fn from(result: DidChangeTextDocumentParams) -> Self {
        Self::DidChangeTextDocument(result)
    }
}

impl From<DidChangeWorkspaceFoldersParams> for Params {
    #[inline]
    fn from(result: DidChangeWorkspaceFoldersParams) -> Self {
        Self::DidChangeWorkspaceFolders(result)
    }
}

impl From<DidCloseTextDocumentParams> for Params {
    #[inline]
    fn from(result: DidCloseTextDocumentParams) -> Self {
        Self::DidCloseTextDocument(result)
    }
}

impl From<DidOpenTextDocumentParams> for Params {
    #[inline]
    fn from(result: DidOpenTextDocumentParams) -> Self {
        Self::DidOpenTextDocument(result)
    }
}

impl From<DidSaveTextDocumentParams> for Params {
    #[inline]
    fn from(result: DidSaveTextDocumentParams) -> Self {
        Self::DidSaveTextDocument(result)
    }
}

impl From<DocumentDiagnosticParams> for Params {
    #[inline]
    fn from(result: DocumentDiagnosticParams) -> Self {
        Self::DocumentDiagnostic(result)
    }
}

impl From<InitializeParams> for Params {
    #[inline]
    fn from(result: InitializeParams) -> Self {
        Self::Initialize(Box::new(result))
    }
}

impl From<InitializedParams> for Params {
    #[inline]
    fn from(result: InitializedParams) -> Self {
        Self::Initialized(result)
    }
}

impl From<LogMessageParams> for Params {
    #[inline]
    fn from(result: LogMessageParams) -> Self {
        Self::LogMessage(result)
    }
}

impl From<LogTraceParams> for Params {
    #[inline]
    fn from(result: LogTraceParams) -> Self {
        Self::LogTrace(result)
    }
}

impl From<ProgressParams> for Params {
    #[inline]
    fn from(result: ProgressParams) -> Self {
        Self::Progress(result)
    }
}

impl From<PublishDiagnosticsParams> for Params {
    #[inline]
    fn from(result: PublishDiagnosticsParams) -> Self {
        Self::PublishDiagnostics(result)
    }
}

impl From<RegistrationParams> for Params {
    #[inline]
    fn from(result: RegistrationParams) -> Self {
        Self::Registration(result)
    }
}

impl From<RenameFilesParams> for Params {
    #[inline]
    fn from(result: RenameFilesParams) -> Self {
        Self::RenameFiles(result)
    }
}

impl From<SetTraceParams> for Params {
    #[inline]
    fn from(result: SetTraceParams) -> Self {
        Self::SetTrace(result)
    }
}

impl From<ShowDocumentParams> for Params {
    #[inline]
    fn from(result: ShowDocumentParams) -> Self {
        Self::ShowDocument(result)
    }
}

impl From<ShowMessageParams> for Params {
    #[inline]
    fn from(result: ShowMessageParams) -> Self {
        Self::ShowMessage(result)
    }
}

impl From<ShowMessageRequestParams> for Params {
    #[inline]
    fn from(result: ShowMessageRequestParams) -> Self {
        Self::ShowMessageRequest(result)
    }
}

impl From<TextDocumentPositionParams> for Params {
    #[inline]
    fn from(result: TextDocumentPositionParams) -> Self {
        Self::TextDocumentPosition(result)
    }
}

impl From<UnregistrationParams> for Params {
    #[inline]
    fn from(result: UnregistrationParams) -> Self {
        Self::Unregistration(result)
    }
}

impl From<WillSaveTextDocumentParams> for Params {
    #[inline]
    fn from(result: WillSaveTextDocumentParams) -> Self {
        Self::WillSaveTextDocument(result)
    }
}

impl From<WorkDoneProgressCancelParams> for Params {
    #[inline]
    fn from(result: WorkDoneProgressCancelParams) -> Self {
        Self::WorkDoneProgressCancel(result)
    }
}

impl From<WorkDoneProgressCreateParams> for Params {
    #[inline]
    fn from(result: WorkDoneProgressCreateParams) -> Self {
        Self::WorkDoneProgressCreate(result)
    }
}

impl From<DidChangeWatchedFilesParams> for Params {
    #[inline]
    fn from(result: DidChangeWatchedFilesParams) -> Self {
        Self::WorkspaceDidChangeWatchedFiles(result)
    }
}

impl From<SignatureHelpParams> for Params {
    #[inline]
    fn from(result: SignatureHelpParams) -> Self {
        Self::SignatureHelp(Box::new(result))
    }
}

impl From<CompletionItem> for Params {
    #[inline]
    fn from(result: CompletionItem) -> Self {
        Self::CompletionItem(Box::new(result))
    }
}

impl From<CodeAction> for Params {
    #[inline]
    fn from(result: CodeAction) -> Self {
        Self::CodeAction(Box::new(result))
    }
}

impl From<InlayHintParams> for Params {
    #[inline]
    fn from(result: InlayHintParams) -> Self {
        Self::InlayHint(result)
    }
}

impl From<DocumentColorParams> for Params {
    #[inline]
    fn from(result: DocumentColorParams) -> Self {
        Self::DocumentColor(result)
    }
}

impl From<DocumentLinkParams> for Params {
    #[inline]
    fn from(result: DocumentLinkParams) -> Self {
        Self::DocumentLink(result)
    }
}

impl From<DocumentLink> for Params {
    #[inline]
    fn from(result: DocumentLink) -> Self {
        Self::DocumentLinkResolve(result)
    }
}

impl From<HoverParams> for Params {
    #[inline]
    fn from(result: HoverParams) -> Self {
        Self::Hover(result)
    }
}

impl From<DocumentFormattingParams> for Params {
    #[inline]
    fn from(result: DocumentFormattingParams) -> Self {
        Self::DocumentFormatting(result)
    }
}

impl From<DocumentRangeFormattingParams> for Params {
    #[inline]
    fn from(result: DocumentRangeFormattingParams) -> Self {
        Self::DocumentRangeFormatting(result)
    }
}

impl From<DocumentHighlightParams> for Params {
    #[inline]
    fn from(result: DocumentHighlightParams) -> Self {
        Self::DocumentHighlight(result)
    }
}

impl From<ReferenceParams> for Params {
    #[inline]
    fn from(result: ReferenceParams) -> Self {
        Self::References(result)
    }
}

impl From<DocumentSymbolParams> for Params {
    #[inline]
    fn from(result: DocumentSymbolParams) -> Self {
        Self::DocumentSymbol(result)
    }
}

impl From<CallHierarchyPrepareParams> for Params {
    #[inline]
    fn from(result: CallHierarchyPrepareParams) -> Self {
        Self::CallHierarchyPrepare(result)
    }
}

impl From<CallHierarchyIncomingCallsParams> for Params {
    #[inline]
    fn from(result: CallHierarchyIncomingCallsParams) -> Self {
        Self::CallHierarchyIncomingCalls(Box::new(result))
    }
}

impl From<CallHierarchyOutgoingCallsParams> for Params {
    #[inline]
    fn from(result: CallHierarchyOutgoingCallsParams) -> Self {
        Self::CallHierarchyOutgoingCalls(Box::new(result))
    }
}

impl From<DefinitionParams> for Params {
    #[inline]
    fn from(result: DefinitionParams) -> Self {
        Self::GotoDefinition(result)
    }
}

impl From<WorkspaceSymbolParams> for Params {
    #[inline]
    fn from(result: WorkspaceSymbolParams) -> Self {
        Self::WorkspaceSymbol(result)
    }
}

impl From<RenameParams> for Params {
    #[inline]
    fn from(result: RenameParams) -> Self {
        Self::Rename(result)
    }
}

impl From<CodeActionParams> for Params {
    #[inline]
    fn from(result: CodeActionParams) -> Self {
        Self::CodeActionParams(Box::new(result))
    }
}

impl From<ExecuteCommandParams> for Params {
    #[inline]
    fn from(result: ExecuteCommandParams) -> Self {
        Self::ExecuteCommand(result)
    }
}

impl From<DeclarationParams> for Params {
    #[inline]
    fn from(result: DeclarationParams) -> Self {
        Self::Declaration(result)
    }
}

impl From<TypeDefinitionParams> for Params {
    #[inline]
    fn from(result: TypeDefinitionParams) -> Self {
        Self::TypeDefinition(result)
    }
}

impl From<ImplementationParams> for Params {
    #[inline]
    fn from(result: ImplementationParams) -> Self {
        Self::Implementation(result)
    }
}

impl From<ShutdownParams> for Params {
    #[inline]
    fn from(result: ShutdownParams) -> Self {
        Self::Shutdown(result)
    }
}

impl From<TelemetryEventParams> for Params {
    #[inline]
    fn from(result: TelemetryEventParams) -> Self {
        Self::TelemetryEvent(result)
    }
}

impl From<TextDocumentContentRefreshParams> for Params {
    #[inline]
    fn from(result: TextDocumentContentRefreshParams) -> Self {
        Self::TextDocumentContentRefresh(result)
    }
}

impl From<WorkspaceFoldersParams> for Params {
    #[inline]
    fn from(result: WorkspaceFoldersParams) -> Self {
        Self::WorkspaceFolders(result)
    }
}

impl From<WorkspaceDiagnosticRefreshParams> for Params {
    #[inline]
    fn from(result: WorkspaceDiagnosticRefreshParams) -> Self {
        Self::WorkspaceDiagnosticRefresh(result)
    }
}

impl From<CodeLensRefreshParams> for Params {
    #[inline]
    fn from(result: CodeLensRefreshParams) -> Self {
        Self::CodeLensRefresh(result)
    }
}

impl From<SemanticTokensRefreshParams> for Params {
    #[inline]
    fn from(result: SemanticTokensRefreshParams) -> Self {
        Self::SemanticTokensRefresh(result)
    }
}

impl From<InlayHintRefreshParams> for Params {
    #[inline]
    fn from(result: InlayHintRefreshParams) -> Self {
        Self::InlayHintRefresh(result)
    }
}

impl From<InlineValueRefreshParams> for Params {
    #[inline]
    fn from(result: InlineValueRefreshParams) -> Self {
        Self::InlineValueRefresh(result)
    }
}

impl From<FoldingRangeRefreshParams> for Params {
    #[inline]
    fn from(result: FoldingRangeRefreshParams) -> Self {
        Self::FoldingRangeRefresh(result)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Results {
    CallHierarchyIncomingCalls(Option<Vec<CallHierarchyIncomingCall>>),
    CallHierarchyOutgoingCalls(Option<Vec<CallHierarchyOutgoingCall>>),
    CallHierarchyPrepare(Option<Vec<CallHierarchyItem>>),
    CodeAction(Box<CodeAction>),
    CodeActionResponse(Option<Vec<CodeActionResponse>>),
    CodeLens(Option<Vec<CodeLens>>),
    Completion(Option<CompletionResponse>),
    CompletionItem(Box<CompletionItem>),
    Declaration(Option<DeclarationResponse>),
    DocumentColor(Vec<ColorInformation>),
    DocumentDiagnosticReport(DocumentDiagnosticReport),
    DocumentFormatting(Option<Vec<TextEdit>>),
    DocumentHighlight(Option<Vec<DocumentHighlight>>),
    DocumentLink(Option<Vec<DocumentLink>>),
    DocumentLinkResolve(DocumentLink),
    DocumentSymbol(Option<DocumentSymbolResponse>),
    ExecuteCommand(Option<Value>),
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
    InlayHintPartial(Vec<InlayHint>),
    DocumentLinkPartial(Vec<DocumentLink>),
    CodeLensPartial(Vec<CodeLens>),
    WorkspaceSymbolPartial(WorkspaceSymbolPartialResponse),
    WorkspaceDiagnosticPartial(WorkspaceDiagnosticReportPartialResult),
}

impl Results {
    const fn __invariant() {
        const { assert!(size_of::<Self>() <= 128) }
    }
}

impl From<Option<Vec<CallHierarchyIncomingCall>>> for Results {
    #[inline]
    fn from(result: Option<Vec<CallHierarchyIncomingCall>>) -> Self {
        Self::CallHierarchyIncomingCalls(result)
    }
}
impl From<Option<Vec<CallHierarchyOutgoingCall>>> for Results {
    #[inline]
    fn from(result: Option<Vec<CallHierarchyOutgoingCall>>) -> Self {
        Self::CallHierarchyOutgoingCalls(result)
    }
}
impl From<Option<Vec<CallHierarchyItem>>> for Results {
    #[inline]
    fn from(result: Option<Vec<CallHierarchyItem>>) -> Self {
        Self::CallHierarchyPrepare(result)
    }
}
impl From<CodeAction> for Results {
    #[inline]
    fn from(result: CodeAction) -> Self {
        Self::CodeAction(Box::new(result))
    }
}
impl From<Option<Vec<CodeActionResponse>>> for Results {
    #[inline]
    fn from(result: Option<Vec<CodeActionResponse>>) -> Self {
        Self::CodeActionResponse(result)
    }
}
impl From<Option<Vec<CodeLens>>> for Results {
    #[inline]
    fn from(result: Option<Vec<CodeLens>>) -> Self {
        Self::CodeLens(result)
    }
}
impl From<Option<CompletionResponse>> for Results {
    #[inline]
    fn from(result: Option<CompletionResponse>) -> Self {
        Self::Completion(result)
    }
}
impl From<CompletionItem> for Results {
    #[inline]
    fn from(result: CompletionItem) -> Self {
        Self::CompletionItem(Box::new(result))
    }
}
impl From<Option<DeclarationResponse>> for Results {
    #[inline]
    fn from(result: Option<DeclarationResponse>) -> Self {
        Self::Declaration(result)
    }
}
impl From<Vec<ColorInformation>> for Results {
    #[inline]
    fn from(result: Vec<ColorInformation>) -> Self {
        Self::DocumentColor(result)
    }
}
impl From<DocumentDiagnosticReport> for Results {
    #[inline]
    fn from(result: DocumentDiagnosticReport) -> Self {
        Self::DocumentDiagnosticReport(result)
    }
}
impl From<Option<Vec<TextEdit>>> for Results {
    #[inline]
    fn from(result: Option<Vec<TextEdit>>) -> Self {
        Self::DocumentFormatting(result)
    }
}
impl From<Option<Vec<DocumentHighlight>>> for Results {
    #[inline]
    fn from(result: Option<Vec<DocumentHighlight>>) -> Self {
        Self::DocumentHighlight(result)
    }
}
impl From<Option<Vec<DocumentLink>>> for Results {
    #[inline]
    fn from(result: Option<Vec<DocumentLink>>) -> Self {
        Self::DocumentLink(result)
    }
}
impl From<DocumentLink> for Results {
    #[inline]
    fn from(result: DocumentLink) -> Self {
        Self::DocumentLinkResolve(result)
    }
}
impl From<Option<DocumentSymbolResponse>> for Results {
    #[inline]
    fn from(result: Option<DocumentSymbolResponse>) -> Self {
        Self::DocumentSymbol(result)
    }
}
impl From<Option<Value>> for Results {
    #[inline]
    fn from(result: Option<Value>) -> Self {
        Self::ExecuteCommand(result)
    }
}
impl From<Option<DefinitionResponse>> for Results {
    #[inline]
    fn from(result: Option<DefinitionResponse>) -> Self {
        Self::GotoDefinition(result)
    }
}
impl From<Option<Hover>> for Results {
    #[inline]
    fn from(result: Option<Hover>) -> Self {
        Self::Hover(result)
    }
}
impl From<Option<ImplementationResponse>> for Results {
    #[inline]
    fn from(result: Option<ImplementationResponse>) -> Self {
        Self::Implementation(result)
    }
}
impl From<Box<InitializeResult>> for Results {
    #[inline]
    fn from(result: Box<InitializeResult>) -> Self {
        Self::Initialize(result)
    }
}
impl From<Option<Vec<InlayHint>>> for Results {
    #[inline]
    fn from(result: Option<Vec<InlayHint>>) -> Self {
        Self::InlayHint(result)
    }
}
impl From<Option<PrepareRenameResult>> for Results {
    #[inline]
    fn from(result: Option<PrepareRenameResult>) -> Self {
        Self::PrepareRename(result)
    }
}
impl From<Option<Vec<Location>>> for Results {
    #[inline]
    fn from(result: Option<Vec<Location>>) -> Self {
        Self::References(result)
    }
}
impl From<RenameResult> for Results {
    #[inline]
    fn from(result: RenameResult) -> Self {
        Self::Rename(result)
    }
}
impl From<ShowDocumentResult> for Results {
    #[inline]
    fn from(result: ShowDocumentResult) -> Self {
        Self::ShowDocument(result)
    }
}
impl From<ShutdownResult> for Results {
    #[inline]
    fn from(result: ShutdownResult) -> Self {
        Self::Shutdown(result)
    }
}
impl From<Option<SignatureHelp>> for Results {
    #[inline]
    fn from(result: Option<SignatureHelp>) -> Self {
        Self::SignatureHelp(result)
    }
}
impl From<Option<TypeDefinitionResponse>> for Results {
    #[inline]
    fn from(result: Option<TypeDefinitionResponse>) -> Self {
        Self::TypeDefinition(result)
    }
}
impl From<WillCreateFilesResult> for Results {
    #[inline]
    fn from(result: WillCreateFilesResult) -> Self {
        Self::WillCreateFiles(result)
    }
}
impl From<WillDeleteFilesResult> for Results {
    #[inline]
    fn from(result: WillDeleteFilesResult) -> Self {
        Self::WillDeleteFiles(result)
    }
}
impl From<WillRenameFilesResult> for Results {
    #[inline]
    fn from(result: WillRenameFilesResult) -> Self {
        Self::WillRenameFiles(result)
    }
}
impl From<WorkspaceDiagnosticReport> for Results {
    #[inline]
    fn from(result: WorkspaceDiagnosticReport) -> Self {
        Self::WorkspaceDiagnostic(result)
    }
}
impl From<WorkspaceFoldersResult> for Results {
    #[inline]
    fn from(result: WorkspaceFoldersResult) -> Self {
        Self::WorkspaceFolders(result)
    }
}
impl From<Option<WorkspaceSymbolResponse>> for Results {
    #[inline]
    fn from(result: Option<WorkspaceSymbolResponse>) -> Self {
        Self::WorkspaceSymbol(result)
    }
}
impl From<WorkspaceConfigurationResult> for Results {
    #[inline]
    fn from(result: WorkspaceConfigurationResult) -> Self {
        Self::WorkspaceConfiguration(result)
    }
}
impl From<Option<MessageActionItem>> for Results {
    #[inline]
    fn from(result: Option<MessageActionItem>) -> Self {
        Self::MessageActionItem(result)
    }
}
impl From<ApplyWorkspaceEditResult> for Results {
    #[inline]
    fn from(result: ApplyWorkspaceEditResult) -> Self {
        Self::ApplyWorkspaceEdit(result)
    }
}
impl From<Vec<InlayHint>> for Results {
    #[inline]
    fn from(result: Vec<InlayHint>) -> Self {
        Self::InlayHintPartial(result)
    }
}
impl From<Vec<DocumentLink>> for Results {
    #[inline]
    fn from(result: Vec<DocumentLink>) -> Self {
        Self::DocumentLinkPartial(result)
    }
}
impl From<Vec<CodeLens>> for Results {
    #[inline]
    fn from(result: Vec<CodeLens>) -> Self {
        Self::CodeLensPartial(result)
    }
}
impl From<WorkspaceSymbolPartialResponse> for Results {
    #[inline]
    fn from(result: WorkspaceSymbolPartialResponse) -> Self {
        Self::WorkspaceSymbolPartial(result)
    }
}
impl From<WorkspaceDiagnosticReportPartialResult> for Results {
    #[inline]
    fn from(result: WorkspaceDiagnosticReportPartialResult) -> Self {
        Self::WorkspaceDiagnosticPartial(result)
    }
}

impl Results {
    #[inline]
    pub(crate) fn from_request(method: RequestMethod, value: LazyValue<'_>) -> Self {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();
        debug_assert!(!value.is_empty());

        match method {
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
        }
    }

    #[inline]
    pub(crate) fn from_partial_request(method: RequestMethod, value: LazyValue<'_>) -> Self {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();
        debug_assert!(!value.is_empty());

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

            _ => unreachable!("only these methods (as of LSP 3.18.0) can have partial results"),
        }
    }
}

impl Params {
    #[inline]
    pub(crate) fn from_notification(method: NotificationMethod, value: LazyValue<'_>) -> Self {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();
        debug_assert!(!value.is_empty());

        // TODO: Order by most frequent.
        match method {
            // PERF: `Progress` notifications carry partial results.
            NotificationMethod::Progress => Self::Progress(from(value)),
            NotificationMethod::CancelRequest => Self::Cancel(from(value)),
            NotificationMethod::LogTrace => Self::LogTrace(from(value)),
            NotificationMethod::TelemetryEvent => Self::TelemetryEvent(from(value)),
            NotificationMethod::WindowLogMessage => Self::LogMessage(from(value)),
            NotificationMethod::WindowShowMessage => Self::ShowMessage(from(value)),
            NotificationMethod::TextDocumentPublishDiagnostics => {
                Self::PublishDiagnostics(from(value))
            }

            _ => unreachable!("only the above (as of LSP 3.18.0) can be sent from the server"),
        }
    }

    #[inline]
    pub(crate) fn from_request(method: RequestMethod, value: LazyValue<'_>) -> Self {
        fn from<'de, T>(value: &'de str) -> T
        where
            T: Deserialize<'de>,
        {
            sonic_rs::from_str::<T>(value).unwrap()
        }

        let value = value.as_raw_str();
        debug_assert!(!value.is_empty());

        match method {
            RequestMethod::ClientRegisterCapability => Self::Registration(from(value)),
            RequestMethod::ClientUnregisterCapability => Self::Unregistration(from(value)),
            RequestMethod::WindowShowMessageRequest => Self::ShowMessageRequest(from(value)),
            RequestMethod::WindowShowDocument => Self::ShowDocument(from(value)),
            RequestMethod::WindowWorkDoneProgressCreate => {
                Self::WorkDoneProgressCreate(from(value))
            }
            RequestMethod::WorkspaceApplyEdit => Self::ApplyWorkspaceEdit(from(value)),
            RequestMethod::WorkspaceConfiguration => Self::Configuration(from(value)),
            RequestMethod::WorkspaceWorkspaceFolders => Self::WorkspaceFolders(from(value)),
            RequestMethod::WorkspaceDiagnosticRefresh => {
                Self::WorkspaceDiagnosticRefresh(from(value))
            }
            RequestMethod::WorkspaceCodeLensRefresh => Self::CodeLensRefresh(from(value)),
            RequestMethod::WorkspaceSemanticTokensRefresh => {
                Self::SemanticTokensRefresh(from(value))
            }
            RequestMethod::WorkspaceInlayHintRefresh => Self::InlayHintRefresh(from(value)),
            RequestMethod::WorkspaceInlineValueRefresh => Self::InlineValueRefresh(from(value)),
            RequestMethod::WorkspaceFoldingRangeRefresh => Self::FoldingRangeRefresh(from(value)),
            RequestMethod::WorkspaceTextDocumentContentRefresh => {
                Self::TextDocumentContentRefresh(from(value))
            }

            _ => unreachable!("only the above (as of LSP 3.18.0) can be requested from the server"),
        }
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
        const {
            assert!(R::MESSAGE_DIRECTION.is_client_to_server());
        }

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
        const {
            assert!(R::MESSAGE_DIRECTION.is_client_to_server());
        }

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
        const {
            assert!(!N::MESSAGE_DIRECTION.is_server_to_client());
        }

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
        const {
            assert!(!N::MESSAGE_DIRECTION.is_server_to_client());
        }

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
    const fn __check() {
        const { assert!(size_of::<Self>() <= 128) }
    }

    #[inline]
    #[must_use]
    pub fn result<P: Into<Results>>(id: Id, result: P) -> Self {
        Self {
            id,
            result: ResultOrError::Result {
                result: Some(result.into()),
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

/// A response carries exactly one of `result` or `error`.
///
/// The initial response from the server will be one of `Result` or `Error`.
///
/// After parsing `result`, we put the parsed params inside of `Params`, and
/// send that to the editor event loop; the editor will only ever get `Params`.
///
/// When we send a response back, we want to send the Params as `result`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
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
    Result { result: Option<Results> },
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
        #[expect(clippy::cast_possible_truncation)]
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
            #[expect(clippy::cast_possible_truncation)]
            Ok(float as i32)
        }
        _ => {
            std::hint::cold_path();
            Err(de::Error::custom(
                "number must be integer or float representing a whole number in valid i32 range",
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
