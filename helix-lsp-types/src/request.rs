use std::{
    convert::TryFrom,
    fmt::{self, Display, Formatter},
};

use super::*;

use serde::{Serialize, de::DeserializeOwned};

pub trait Request {
    type Params: DeserializeOwned + Serialize + Send + Sync + 'static;
    type Result: DeserializeOwned + Serialize + Send + Sync + 'static;
    const METHOD: RequestMethod;
    const MESSAGE_DIRECTION: MessageDirection;
}

pub trait RequestWithPartialResults: Request {
    type PartialResult: DeserializeOwned + Serialize + Send + Sync + 'static;
}

#[derive(PartialEq, Eq, Hash, Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(into = "String", try_from = "&str")]
pub enum RequestMethod {
    TextDocumentImplementation,
    TextDocumentTypeDefinition,
    WorkspaceWorkspaceFolders,
    WorkspaceConfiguration,
    TextDocumentDocumentColor,
    TextDocumentColorPresentation,
    TextDocumentFoldingRange,
    WorkspaceFoldingRangeRefresh,
    TextDocumentDeclaration,
    TextDocumentSelectionRange,
    WindowWorkDoneProgressCreate,
    TextDocumentPrepareCallHierarchy,
    CallHierarchyIncomingCalls,
    CallHierarchyOutgoingCalls,
    TextDocumentSemanticTokensFull,
    TextDocumentSemanticTokensFullDelta,
    TextDocumentSemanticTokensRange,
    WorkspaceSemanticTokensRefresh,
    WindowShowDocument,
    TextDocumentLinkedEditingRange,
    WorkspaceWillCreateFiles,
    WorkspaceWillRenameFiles,
    WorkspaceWillDeleteFiles,
    TextDocumentMoniker,
    TextDocumentPrepareTypeHierarchy,
    TypeHierarchySupertypes,
    TypeHierarchySubtypes,
    TextDocumentInlineValue,
    WorkspaceInlineValueRefresh,
    TextDocumentInlayHint,
    InlayHintResolve,
    WorkspaceInlayHintRefresh,
    TextDocumentDiagnostic,
    WorkspaceDiagnostic,
    WorkspaceDiagnosticRefresh,
    TextDocumentInlineCompletion,
    WorkspaceTextDocumentContent,
    WorkspaceTextDocumentContentRefresh,
    ClientRegisterCapability,
    ClientUnregisterCapability,
    Initialize,
    Shutdown,
    WindowShowMessageRequest,
    TextDocumentWillSaveWaitUntil,
    TextDocumentCompletion,
    CompletionItemResolve,
    TextDocumentHover,
    TextDocumentSignatureHelp,
    TextDocumentDefinition,
    TextDocumentReferences,
    TextDocumentDocumentHighlight,
    TextDocumentDocumentSymbol,
    TextDocumentCodeAction,
    CodeActionResolve,
    WorkspaceSymbol,
    WorkspaceSymbolResolve,
    TextDocumentCodeLens,
    CodeLensResolve,
    WorkspaceCodeLensRefresh,
    TextDocumentDocumentLink,
    DocumentLinkResolve,
    TextDocumentFormatting,
    TextDocumentRangeFormatting,
    TextDocumentRangesFormatting,
    TextDocumentOnTypeFormatting,
    TextDocumentRename,
    TextDocumentPrepareRename,
    WorkspaceExecuteCommand,
    WorkspaceApplyEdit,
}

impl RequestMethod {
    #[inline]
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TextDocumentImplementation => "textDocument/implementation",
            Self::TextDocumentTypeDefinition => "textDocument/typeDefinition",
            Self::WorkspaceWorkspaceFolders => "workspace/workspaceFolders",
            Self::WorkspaceConfiguration => "workspace/configuration",
            Self::TextDocumentDocumentColor => "textDocument/documentColor",
            Self::TextDocumentColorPresentation => "textDocument/colorPresentation",
            Self::TextDocumentFoldingRange => "textDocument/foldingRange",
            Self::WorkspaceFoldingRangeRefresh => "workspace/foldingRange/refresh",
            Self::TextDocumentDeclaration => "textDocument/declaration",
            Self::TextDocumentSelectionRange => "textDocument/selectionRange",
            Self::WindowWorkDoneProgressCreate => "window/workDoneProgress/create",
            Self::TextDocumentPrepareCallHierarchy => "textDocument/prepareCallHierarchy",
            Self::CallHierarchyIncomingCalls => "callHierarchy/incomingCalls",
            Self::CallHierarchyOutgoingCalls => "callHierarchy/outgoingCalls",
            Self::TextDocumentSemanticTokensFull => "textDocument/semanticTokens/full",
            Self::TextDocumentSemanticTokensFullDelta => "textDocument/semanticTokens/full/delta",
            Self::TextDocumentSemanticTokensRange => "textDocument/semanticTokens/range",
            Self::WorkspaceSemanticTokensRefresh => "workspace/semanticTokens/refresh",
            Self::WindowShowDocument => "window/showDocument",
            Self::TextDocumentLinkedEditingRange => "textDocument/linkedEditingRange",
            Self::WorkspaceWillCreateFiles => "workspace/willCreateFiles",
            Self::WorkspaceWillRenameFiles => "workspace/willRenameFiles",
            Self::WorkspaceWillDeleteFiles => "workspace/willDeleteFiles",
            Self::TextDocumentMoniker => "textDocument/moniker",
            Self::TextDocumentPrepareTypeHierarchy => "textDocument/prepareTypeHierarchy",
            Self::TypeHierarchySupertypes => "typeHierarchy/supertypes",
            Self::TypeHierarchySubtypes => "typeHierarchy/subtypes",
            Self::TextDocumentInlineValue => "textDocument/inlineValue",
            Self::WorkspaceInlineValueRefresh => "workspace/inlineValue/refresh",
            Self::TextDocumentInlayHint => "textDocument/inlayHint",
            Self::InlayHintResolve => "inlayHint/resolve",
            Self::WorkspaceInlayHintRefresh => "workspace/inlayHint/refresh",
            Self::TextDocumentDiagnostic => "textDocument/diagnostic",
            Self::WorkspaceDiagnostic => "workspace/diagnostic",
            Self::WorkspaceDiagnosticRefresh => "workspace/diagnostic/refresh",
            Self::TextDocumentInlineCompletion => "textDocument/inlineCompletion",
            Self::WorkspaceTextDocumentContent => "workspace/textDocumentContent",
            Self::WorkspaceTextDocumentContentRefresh => "workspace/textDocumentContent/refresh",
            Self::ClientRegisterCapability => "client/registerCapability",
            Self::ClientUnregisterCapability => "client/unregisterCapability",
            Self::Initialize => "initialize",
            Self::Shutdown => "shutdown",
            Self::WindowShowMessageRequest => "window/showMessageRequest",
            Self::TextDocumentWillSaveWaitUntil => "textDocument/willSaveWaitUntil",
            Self::TextDocumentCompletion => "textDocument/completion",
            Self::CompletionItemResolve => "completionItem/resolve",
            Self::TextDocumentHover => "textDocument/hover",
            Self::TextDocumentSignatureHelp => "textDocument/signatureHelp",
            Self::TextDocumentDefinition => "textDocument/definition",
            Self::TextDocumentReferences => "textDocument/references",
            Self::TextDocumentDocumentHighlight => "textDocument/documentHighlight",
            Self::TextDocumentDocumentSymbol => "textDocument/documentSymbol",
            Self::TextDocumentCodeAction => "textDocument/codeAction",
            Self::CodeActionResolve => "codeAction/resolve",
            Self::WorkspaceSymbol => "workspace/symbol",
            Self::WorkspaceSymbolResolve => "workspaceSymbol/resolve",
            Self::TextDocumentCodeLens => "textDocument/codeLens",
            Self::CodeLensResolve => "codeLens/resolve",
            Self::WorkspaceCodeLensRefresh => "workspace/codeLens/refresh",
            Self::TextDocumentDocumentLink => "textDocument/documentLink",
            Self::DocumentLinkResolve => "documentLink/resolve",
            Self::TextDocumentFormatting => "textDocument/formatting",
            Self::TextDocumentRangeFormatting => "textDocument/rangeFormatting",
            Self::TextDocumentRangesFormatting => "textDocument/rangesFormatting",
            Self::TextDocumentOnTypeFormatting => "textDocument/onTypeFormatting",
            Self::TextDocumentRename => "textDocument/rename",
            Self::TextDocumentPrepareRename => "textDocument/prepareRename",
            Self::WorkspaceExecuteCommand => "workspace/executeCommand",
            Self::WorkspaceApplyEdit => "workspace/applyEdit",
        }
    }

    #[inline]
    #[must_use]
    pub const fn supports_partial_results(&self) -> bool {
        let method = self;
        matches!(
            method,
            Self::TextDocumentInlayHint
                | Self::TextDocumentDocumentLink
                | Self::TextDocumentCodeLens
                | Self::WorkspaceSymbol
                | Self::WorkspaceDiagnostic
                | Self::TextDocumentCodeAction
                | Self::TextDocumentDocumentSymbol
                | Self::TextDocumentDocumentHighlight
                | Self::TextDocumentReferences
                | Self::TextDocumentDefinition
                | Self::TextDocumentCompletion
                | Self::TextDocumentInlineCompletion
                | Self::TextDocumentDiagnostic
                | Self::TextDocumentInlineValue
                | Self::TypeHierarchySubtypes
                | Self::TypeHierarchySupertypes
                | Self::TextDocumentMoniker
                | Self::TextDocumentSemanticTokensRange
                | Self::TextDocumentSemanticTokensFullDelta
                | Self::TextDocumentSemanticTokensFull
                | Self::CallHierarchyOutgoingCalls
                | Self::CallHierarchyIncomingCalls
                | Self::TextDocumentSelectionRange
                | Self::TextDocumentDeclaration
                | Self::TextDocumentFoldingRange
                | Self::TextDocumentColorPresentation
                | Self::TextDocumentDocumentColor
                | Self::TextDocumentTypeDefinition
                | Self::TextDocumentImplementation
        )
    }
}

impl<'method> TryFrom<&'method str> for RequestMethod {
    type Error = NonStandardMethod<'method>;

    /// Creates a new [`RequestMethod`] from a `&str`.
    ///
    /// # Errors
    ///
    /// If a method is not part of the standard specification, it will return
    /// [`NonStandardMethod`].
    #[inline]
    fn try_from(method: &'method str) -> Result<Self, Self::Error> {
        let method = match method {
            "textDocument/implementation" => Self::TextDocumentImplementation,
            "textDocument/typeDefinition" => Self::TextDocumentTypeDefinition,
            "workspace/workspaceFolders" => Self::WorkspaceWorkspaceFolders,
            "workspace/configuration" => Self::WorkspaceConfiguration,
            "textDocument/documentColor" => Self::TextDocumentDocumentColor,
            "textDocument/colorPresentation" => Self::TextDocumentColorPresentation,
            "textDocument/foldingRange" => Self::TextDocumentFoldingRange,
            "workspace/foldingRange/refresh" => Self::WorkspaceFoldingRangeRefresh,
            "textDocument/declaration" => Self::TextDocumentDeclaration,
            "textDocument/selectionRange" => Self::TextDocumentSelectionRange,
            "window/workDoneProgress/create" => Self::WindowWorkDoneProgressCreate,
            "textDocument/prepareCallHierarchy" => Self::TextDocumentPrepareCallHierarchy,
            "callHierarchy/incomingCalls" => Self::CallHierarchyIncomingCalls,
            "callHierarchy/outgoingCalls" => Self::CallHierarchyOutgoingCalls,
            "textDocument/semanticTokens/full" => Self::TextDocumentSemanticTokensFull,
            "textDocument/semanticTokens/full/delta" => Self::TextDocumentSemanticTokensFullDelta,
            "textDocument/semanticTokens/range" => Self::TextDocumentSemanticTokensRange,
            "workspace/semanticTokens/refresh" => Self::WorkspaceSemanticTokensRefresh,
            "window/showDocument" => Self::WindowShowDocument,
            "textDocument/linkedEditingRange" => Self::TextDocumentLinkedEditingRange,
            "workspace/willCreateFiles" => Self::WorkspaceWillCreateFiles,
            "workspace/willRenameFiles" => Self::WorkspaceWillRenameFiles,
            "workspace/willDeleteFiles" => Self::WorkspaceWillDeleteFiles,
            "textDocument/moniker" => Self::TextDocumentMoniker,
            "textDocument/prepareTypeHierarchy" => Self::TextDocumentPrepareTypeHierarchy,
            "typeHierarchy/supertypes" => Self::TypeHierarchySupertypes,
            "typeHierarchy/subtypes" => Self::TypeHierarchySubtypes,
            "textDocument/inlineValue" => Self::TextDocumentInlineValue,
            "workspace/inlineValue/refresh" => Self::WorkspaceInlineValueRefresh,
            "textDocument/inlayHint" => Self::TextDocumentInlayHint,
            "inlayHint/resolve" => Self::InlayHintResolve,
            "workspace/inlayHint/refresh" => Self::WorkspaceInlayHintRefresh,
            "textDocument/diagnostic" => Self::TextDocumentDiagnostic,
            "workspace/diagnostic" => Self::WorkspaceDiagnostic,
            "workspace/diagnostic/refresh" => Self::WorkspaceDiagnosticRefresh,
            "textDocument/inlineCompletion" => Self::TextDocumentInlineCompletion,
            "workspace/textDocumentContent" => Self::WorkspaceTextDocumentContent,
            "workspace/textDocumentContent/refresh" => Self::WorkspaceTextDocumentContentRefresh,
            "client/registerCapability" => Self::ClientRegisterCapability,
            "client/unregisterCapability" => Self::ClientUnregisterCapability,
            "initialize" => Self::Initialize,
            "shutdown" => Self::Shutdown,
            "window/showMessageRequest" => Self::WindowShowMessageRequest,
            "textDocument/willSaveWaitUntil" => Self::TextDocumentWillSaveWaitUntil,
            "textDocument/completion" => Self::TextDocumentCompletion,
            "completionItem/resolve" => Self::CompletionItemResolve,
            "textDocument/hover" => Self::TextDocumentHover,
            "textDocument/signatureHelp" => Self::TextDocumentSignatureHelp,
            "textDocument/definition" => Self::TextDocumentDefinition,
            "textDocument/references" => Self::TextDocumentReferences,
            "textDocument/documentHighlight" => Self::TextDocumentDocumentHighlight,
            "textDocument/documentSymbol" => Self::TextDocumentDocumentSymbol,
            "textDocument/codeAction" => Self::TextDocumentCodeAction,
            "codeAction/resolve" => Self::CodeActionResolve,
            "workspace/symbol" => Self::WorkspaceSymbol,
            "workspaceSymbol/resolve" => Self::WorkspaceSymbolResolve,
            "textDocument/codeLens" => Self::TextDocumentCodeLens,
            "codeLens/resolve" => Self::CodeLensResolve,
            "workspace/codeLens/refresh" => Self::WorkspaceCodeLensRefresh,
            "textDocument/documentLink" => Self::TextDocumentDocumentLink,
            "documentLink/resolve" => Self::DocumentLinkResolve,
            "textDocument/formatting" => Self::TextDocumentFormatting,
            "textDocument/rangeFormatting" => Self::TextDocumentRangeFormatting,
            "textDocument/rangesFormatting" => Self::TextDocumentRangesFormatting,
            "textDocument/onTypeFormatting" => Self::TextDocumentOnTypeFormatting,
            "textDocument/rename" => Self::TextDocumentRename,
            "textDocument/prepareRename" => Self::TextDocumentPrepareRename,
            "workspace/executeCommand" => Self::WorkspaceExecuteCommand,
            "workspace/applyEdit" => Self::WorkspaceApplyEdit,
            _ => {
                std::hint::cold_path();
                return Err(NonStandardMethod(method));
            }
        };

        Ok(method)
    }
}

impl From<RequestMethod> for String {
    #[inline]
    fn from(method: RequestMethod) -> Self {
        method.as_str().to_owned()
    }
}

impl Display for RequestMethod {
    #[inline]
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let method = self.as_str();
        write!(f, "{method}")
    }
}

/// The initialize request is sent as the first request from the client to the server.
/// If the server receives request or notification before the `initialize` request it should act as follows:
/// - for a request the respond should be errored with `code: -32001`. The message can be picked by the server.
/// - notifications should be dropped.
#[derive(Debug)]
pub enum InitializeRequest {}

impl Request for InitializeRequest {
    const METHOD: RequestMethod = RequestMethod::Initialize;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = InitializeParams;
    type Result = InitializeResult;
}

/// The shutdown request is sent from the client to the server.
///
/// It asks the server to shut down, but to not exit (otherwise the response
/// might not be delivered correctly to the client).
///
/// There is a separate exit notification that asks the server to exit.
#[derive(Debug)]
pub enum ShutdownRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct ShutdownParams(pub ());
#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct ShutdownResult(pub ());

impl Request for ShutdownRequest {
    const METHOD: RequestMethod = RequestMethod::Shutdown;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = ShutdownParams;
    type Result = ShutdownResult;
}

/// The show message request is sent from a server to a client to ask the client to display a particular message
/// in the user interface.
///
/// In addition to the show message notification the request allows to pass actions and to
/// wait for an answer from the client.
#[derive(Debug)]
pub enum ShowMessageRequest {}

impl Request for ShowMessageRequest {
    const METHOD: RequestMethod = RequestMethod::WindowShowMessageRequest;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = ShowMessageRequestParams;
    type Result = Option<MessageActionItem>;
}

/// The client/registerCapability request is sent from the server to the client to register for a new capability
/// on the client side.
///
/// Not all clients need to support dynamic capability registration. A client opts in via the
/// `ClientCapabilities`.
///
/// `GenericCapability` property.
#[derive(Debug)]
pub enum RegisterCapabilityRequest {}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RegisterCapabilityResult(pub ());

impl Request for RegisterCapabilityRequest {
    const METHOD: RequestMethod = RequestMethod::ClientRegisterCapability;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = RegistrationParams;
    type Result = RegisterCapabilityResult;
}

/// The client/unregisterCapability request is sent from the server to the client to unregister a
/// previously register capability.
#[derive(Debug)]
pub enum UnregisterCapabilityRequest {}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct UnregisterCapabilityResult(pub ());

impl Request for UnregisterCapabilityRequest {
    const METHOD: RequestMethod = RequestMethod::ClientUnregisterCapability;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = UnregistrationParams;
    type Result = UnregisterCapabilityResult;
}

/// The Completion request is sent from the client to the server to compute completion items at a given cursor position.
/// Completion items are presented in the IntelliSense user interface. If computing full completion items is expensive,
/// servers can additionally provide a handler for the completion item resolve request ('completionItem/resolve').
/// This request is sent when a completion item is selected in the user interface. A typical use case is for example:
/// the 'textDocument/completion' request doesn’t fill in the documentation property for returned completion items
/// since it is expensive to compute. When the item is selected in the user interface then a ‘completionItem/resolve’
/// request is sent with the selected completion item as a param. The returned completion item should have the
/// documentation property filled in. The request can delay the computation of the detail and documentation properties.
/// However, properties that are needed for the initial sorting and filtering, like sortText, filterText, insertText,
/// and textEdit must be provided in the textDocument/completion request and must not be changed during resolve.
#[derive(Debug)]
pub enum CompletionRequest {}

impl Request for CompletionRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentCompletion;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CompletionParams;
    type Result = Option<CompletionResponse>;
}

impl RequestWithPartialResults for CompletionRequest {
    type PartialResult = Vec<CompletionItem>;
}

/// The request is sent from the client to the server to resolve additional information for a given completion item.
#[derive(Debug)]
pub enum ResolveCompletionItemRequest {}

impl Request for ResolveCompletionItemRequest {
    const METHOD: RequestMethod = RequestMethod::CompletionItemResolve;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CompletionItem;
    type Result = CompletionItem;
}

/// The hover request is sent from the client to the server to request hover information at a given text
/// document position.
#[derive(Debug)]
pub enum HoverRequest {}

impl Request for HoverRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentHover;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = HoverParams;
    type Result = Option<Hover>;
}

/// The signature help request is sent from the client to the server to request signature information at
/// a given cursor position.
#[derive(Debug)]
pub enum SignatureHelpRequest {}

impl Request for SignatureHelpRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentSignatureHelp;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = SignatureHelpParams;
    type Result = Option<SignatureHelp>;
}

/// The goto declaration request is sent from the client to the server to resolve the declaration location of
/// a symbol at a given text document position.
#[derive(Debug)]
pub enum DeclarationRequest {}

impl Request for DeclarationRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentDeclaration;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DeclarationParams;
    type Result = Option<DeclarationResponse>;
}

impl RequestWithPartialResults for DeclarationRequest {
    type PartialResult = DeclarationPartialResponse;
}

/// The goto definition request is sent from the client to the server to resolve the definition location of
/// a symbol at a given text document position.
#[derive(Debug)]
pub enum DefinitionRequest {}

impl Request for DefinitionRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentDefinition;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DefinitionParams;
    type Result = Option<DefinitionResponse>;
}

impl RequestWithPartialResults for DefinitionRequest {
    type PartialResult = DefinitionPartialResponse;
}

/// The references request is sent from the client to the server to resolve project-wide references for the
/// symbol denoted by the given text document position.
#[derive(Debug)]
pub enum ReferencesRequest {}

impl Request for ReferencesRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentReferences;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = ReferenceParams;
    type Result = Option<Vec<Location>>;
}

impl RequestWithPartialResults for ReferencesRequest {
    type PartialResult = Vec<Location>;
}

/// The goto type definition request is sent from the client to the
/// server to resolve the type definition location of a symbol at a
/// given text document position.
#[derive(Debug)]
pub enum TypeDefinitionRequest {}

impl Request for TypeDefinitionRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentTypeDefinition;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = TypeDefinitionParams;
    type Result = Option<TypeDefinitionResponse>;
}

impl RequestWithPartialResults for TypeDefinitionRequest {
    type PartialResult = TypeDefinitionPartialResponse;
}

/// The goto implementation request is sent from the client to the
/// server to resolve the implementation location of a symbol at a
/// given text document position.
#[derive(Debug)]
pub enum ImplementationRequest {}

impl Request for ImplementationRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentImplementation;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = ImplementationParams;
    type Result = Option<ImplementationResponse>;
}

impl RequestWithPartialResults for ImplementationRequest {
    type PartialResult = ImplementationPartialResponse;
}

/// The document highlight request is sent from the client to the server to resolve a document highlights
/// for a given text document position.
/// For programming languages this usually highlights all references to the symbol scoped to this file.
/// However we kept 'textDocument/documentHighlight' and 'textDocument/references' separate requests since
/// the first one is allowed to be more fuzzy.
/// Symbol matches usually have a DocumentHighlightKind of Read or Write whereas fuzzy or textual matches
/// use Text as the kind.
#[derive(Debug)]
pub enum DocumentHighlightRequest {}

impl Request for DocumentHighlightRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentDocumentHighlight;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentHighlightParams;
    type Result = Option<Vec<DocumentHighlight>>;
}

impl RequestWithPartialResults for DocumentHighlightRequest {
    type PartialResult = Vec<DocumentHighlight>;
}

/// The document symbol request is sent from the client to the server to list all symbols found in a given
/// text document.
#[derive(Debug)]
pub enum DocumentSymbolRequest {}

impl Request for DocumentSymbolRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentDocumentSymbol;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentSymbolParams;
    type Result = Option<DocumentSymbolResponse>;
}

impl RequestWithPartialResults for DocumentSymbolRequest {
    type PartialResult = DocumentSymbolPartialResponse;
}

/// The workspace symbol request is sent from the client to the server to list project-wide symbols
/// matching the query string.
#[derive(Debug)]
pub enum WorkspaceSymbolRequest {}

impl Request for WorkspaceSymbolRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceSymbol;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = WorkspaceSymbolParams;
    type Result = Option<WorkspaceSymbolResponse>;
}

impl RequestWithPartialResults for WorkspaceSymbolRequest {
    type PartialResult = WorkspaceSymbolPartialResponse;
}

/// The `workspaceSymbol/resolve` request is sent from the client to the server to resolve
/// additional information for a given workspace symbol.
#[derive(Debug)]
pub enum WorkspaceSymbolResolveRequest {}

impl Request for WorkspaceSymbolResolveRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceSymbolResolve;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = WorkspaceSymbol;
    type Result = WorkspaceSymbol;
}

/// The workspace/executeCommand request is sent from the client to the server to trigger command execution on the server.
/// In most cases the server creates a WorkspaceEdit structure and applies the changes to the workspace using the request
/// workspace/applyEdit which is sent from the server to the client.
#[derive(Debug)]
pub enum ExecuteCommandRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct ExecuteCommandResult(pub Option<LSPAny>);

impl Request for ExecuteCommandRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceExecuteCommand;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = ExecuteCommandParams;
    type Result = ExecuteCommandResult;
}

/// The document will save request is sent from the client to the server before the document is
/// actually saved. The request can return an array of TextEdits which will be applied to the text
/// document before it is saved. Please note that clients might drop results if computing the text
/// edits took too long or if a server constantly fails on this request. This is done to keep the
/// save fast and reliable.
#[derive(Debug)]
pub enum WillSaveWaitUntilRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct WillSaveWaitUntilResult(pub Option<Vec<TextEdit>>);

impl Request for WillSaveWaitUntilRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentWillSaveWaitUntil;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = WillSaveTextDocumentParams;
    type Result = WillSaveWaitUntilResult;
}

/// The workspace/applyEdit request is sent from the server to the client to modify resource on the
/// client side.
#[derive(Debug)]
pub enum ApplyWorkspaceEditRequest {}

impl Request for ApplyWorkspaceEditRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceApplyEdit;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = ApplyWorkspaceEditParams;
    type Result = ApplyWorkspaceEditResult;
}

/// The workspace/configuration request is sent from the server to the client to fetch configuration settings
/// from the client. The request can fetch several configuration settings in one roundtrip.
/// The order of the returned configuration settings correspond to the order of the passed ConfigurationItems
/// (e.g. the first item in the response is the result for the first configuration item in the params).
///
/// A ConfigurationItem consists of the configuration section to ask for and an additional scope URI.
/// The configuration section ask for is defined by the server and doesn’t necessarily need to correspond to
/// the configuration store used be the client. So a server might ask for a configuration cpp.formatterOptions
/// but the client stores the configuration in a XML store layout differently.
/// It is up to the client to do the necessary conversion. If a scope URI is provided the client should return
/// the setting scoped to the provided resource. If the client for example uses EditorConfig to manage its
/// settings the configuration should be returned for the passed resource URI. If the client can’t provide a
/// configuration setting for a given scope then null need to be present in the returned array.
#[derive(Debug)]
pub enum WorkspaceConfigurationRequest {}

#[derive(Debug, Serialize, Deserialize, Default, PartialEq, Eq, Clone)]
pub struct WorkspaceConfigurationResult(pub Vec<LSPAny>);

impl Request for WorkspaceConfigurationRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceConfiguration;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = ConfigurationParams;
    type Result = WorkspaceConfigurationResult;
}

/// The code action request is sent from the client to the server to compute commands for a given text document
/// and range. The request is triggered when the user moves the cursor into a problem marker in the editor or
/// presses the lightbulb associated with a marker.
#[derive(Debug)]
pub enum CodeActionRequest {}

impl Request for CodeActionRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentCodeAction;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CodeActionParams;
    type Result = Option<Vec<CodeActionResponse>>;
}

impl RequestWithPartialResults for CodeActionRequest {
    type PartialResult = Vec<CodeActionPartialResponse>;
}

/// The request is sent from the client to the server to resolve additional information for a given code action.
/// This is usually used to compute the `edit` property of a code action to avoid its unnecessary computation
/// during the `textDocument/codeAction` request.
///
/// @since 3.16.0
#[derive(Debug)]
pub enum CodeActionResolveRequest {}

impl Request for CodeActionResolveRequest {
    const METHOD: RequestMethod = RequestMethod::CodeActionResolve;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CodeAction;
    type Result = CodeAction;
}

/// The code lens request is sent from the client to the server to compute code lenses for a given text document.
#[derive(Debug)]
pub enum CodeLensRequest {}

impl Request for CodeLensRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentCodeLens;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CodeLensParams;
    type Result = Option<Vec<CodeLens>>;
}

impl RequestWithPartialResults for CodeLensRequest {
    type PartialResult = Vec<CodeLens>;
}

/// The code lens resolve request is sent from the client to the server to resolve the command for a
/// given code lens item.
#[derive(Debug)]
pub enum CodeLensResolveRequest {}

impl Request for CodeLensResolveRequest {
    const METHOD: RequestMethod = RequestMethod::CodeLensResolve;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CodeLens;
    type Result = CodeLens;
}

/// The document links request is sent from the client to the server to request the location of links in a document.
#[derive(Debug)]
pub enum DocumentLinkRequest {}

impl Request for DocumentLinkRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentDocumentLink;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentLinkParams;
    type Result = Option<Vec<DocumentLink>>;
}

impl RequestWithPartialResults for DocumentLinkRequest {
    type PartialResult = Vec<DocumentLink>;
}

/// The document link resolve request is sent from the client to the server to resolve the target of
/// a given document link.
#[derive(Debug)]
pub enum DocumentLinkResolveRequest {}

impl Request for DocumentLinkResolveRequest {
    const METHOD: RequestMethod = RequestMethod::DocumentLinkResolve;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentLink;
    type Result = DocumentLink;
}

/// The document formatting request is sent from the server to the client to format a whole document.
#[derive(Debug)]
pub enum DocumentFormattingRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct DocumentFormattingResult(pub Option<Vec<TextEdit>>);

impl Request for DocumentFormattingRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentFormatting;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentFormattingParams;
    type Result = DocumentFormattingResult;
}

/// The document range formatting request is sent from the client to the server to format a given range in a document.
#[derive(Debug)]
pub enum DocumentRangeFormattingRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct DocumentRangeFormattingResult(pub Option<Vec<TextEdit>>);

impl Request for DocumentRangeFormattingRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentRangeFormatting;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentRangeFormattingParams;
    type Result = DocumentRangeFormattingResult;
}

/// The document on type formatting request is sent from the client to the server to format parts of
/// the document during typing.
#[derive(Debug)]
pub enum DocumentOnTypeFormattingRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct DocumentOnTypeFormattingResult(pub Option<Vec<TextEdit>>);

impl Request for DocumentOnTypeFormattingRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentOnTypeFormatting;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentOnTypeFormattingParams;
    type Result = DocumentOnTypeFormattingResult;
}

/// The linked editing request is sent from the client to the server to return for a given position in a document
/// the range of the symbol at the position and all ranges that have the same content.
/// Optionally a word pattern can be returned to describe valid contents. A rename to one of the ranges can be applied
/// to all other ranges if the new content is valid. If no result-specific word pattern is provided, the word pattern from
/// the client’s language configuration is used.
#[derive(Debug)]
pub enum LinkedEditingRangeRequest {}

impl Request for LinkedEditingRangeRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentLinkedEditingRange;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = LinkedEditingRangeParams;
    type Result = Option<LinkedEditingRanges>;
}

/// The rename request is sent from the client to the server to perform a workspace-wide rename of a symbol.
#[derive(Debug)]
pub enum RenameRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct RenameResult(pub Option<Box<WorkspaceEdit>>);

impl Request for RenameRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentRename;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = RenameParams;
    type Result = RenameResult;
}

/// The document color request is sent from the client to the server to list all color references found in a given text document.
/// Along with the range, a color value in RGB is returned.
#[derive(Debug)]
pub enum DocumentColorRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct DocumentColorResult(pub Vec<ColorInformation>);
#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct DocumentColorPartialResult(pub Vec<ColorInformation>);

impl Request for DocumentColorRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentDocumentColor;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentColorParams;
    type Result = DocumentColorResult;
}

impl RequestWithPartialResults for DocumentColorRequest {
    type PartialResult = DocumentColorPartialResult;
}

/// The color presentation request is sent from the client to the server to obtain a list of presentations for a color value
/// at a given location.
#[derive(Debug)]
pub enum ColorPresentationRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct ColorPresentationResult(pub Vec<ColorPresentation>);
#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct ColorPresentationPartialResult(pub Vec<ColorPresentation>);

impl Request for ColorPresentationRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentColorPresentation;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = ColorPresentationParams;
    type Result = ColorPresentationResult;
}

impl RequestWithPartialResults for ColorPresentationRequest {
    type PartialResult = ColorPresentationPartialResult;
}

/// The folding range request is sent from the client to the server to return all folding ranges found in a given text document.
#[derive(Debug)]
pub enum FoldingRangeRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct FoldingRangeResult(pub Option<Vec<FoldingRange>>);
#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct FoldingRangePartialResult(pub Vec<FoldingRange>);

impl Request for FoldingRangeRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentFoldingRange;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = FoldingRangeParams;
    type Result = FoldingRangeResult;
}

impl RequestWithPartialResults for FoldingRangeRequest {
    type PartialResult = FoldingRangePartialResult;
}

/// The prepare rename request is sent from the client to the server to setup and test the validity of a rename operation
/// at a given location.
#[derive(Debug)]
pub enum PrepareRenameRequest {}

impl Request for PrepareRenameRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentPrepareRename;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = TextDocumentPositionParams;
    type Result = Option<PrepareRenameResult>;
}

/// A request to provide inline completions in a document. The request's parameter is of
/// type [`InlineCompletionParams`], the response is of type
/// [InlineCompletion[]][InlineCompletion] or a Thenable that resolves to such.
///
/// @since 3.18.0
#[derive(Debug)]
pub enum InlineCompletionRequest {}

impl Request for InlineCompletionRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentInlineCompletion;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = InlineCompletionParams;
    type Result = Option<InlineCompletionResponse>;
}

impl RequestWithPartialResults for InlineCompletionRequest {
    type PartialResult = Vec<InlineCompletionItem>;
}

/// The workspace/workspaceFolders request is sent from the server to the client to fetch the current open list of
/// workspace folders. Returns null in the response if only a single file is open in the tool.
/// Returns an empty array if a workspace is open but no folders are configured.
#[derive(Debug)]
pub enum WorkspaceFoldersRequest {}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq, Clone)]
pub struct WorkspaceFoldersResult(pub Option<Vec<WorkspaceFolder>>);
#[derive(Default, Debug, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
pub struct WorkspaceFoldersParams(pub ());

impl Request for WorkspaceFoldersRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceWorkspaceFolders;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = WorkspaceFoldersParams;
    type Result = WorkspaceFoldersResult;
}

/// The `window/workDoneProgress/create` request is sent from the server
/// to the client to ask the client to create a work done progress.
#[derive(Debug)]
pub enum WorkDoneProgressCreateRequest {}

#[derive(Default, Debug, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
pub struct WorkDoneProgressCreateResult(pub ());

impl Request for WorkDoneProgressCreateRequest {
    const METHOD: RequestMethod = RequestMethod::WindowWorkDoneProgressCreate;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = WorkDoneProgressCreateParams;
    type Result = WorkDoneProgressCreateResult;
}

/// The selection range request is sent from the client to the server to return
/// suggested selection ranges at given positions. A selection range is a range
/// around the cursor position which the user might be interested in selecting.
///
/// A selection range in the return array is for the position in the provided parameters at the same index.
/// Therefore `positions[i]` must be contained in `result[i].range`.
///
/// Typically, but not necessary, selection ranges correspond to the nodes of the
/// syntax tree.
pub enum SelectionRangeRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct SelectionRangeResult(pub Option<Vec<SelectionRange>>);
#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct SelectionRangePartialResult(pub Vec<SelectionRange>);

impl Request for SelectionRangeRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentSelectionRange;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = SelectionRangeParams;
    type Result = SelectionRangeResult;
}

impl RequestWithPartialResults for SelectionRangeRequest {
    type PartialResult = SelectionRangePartialResult;
}

pub enum CallHierarchyPrepareRequest {}

impl Request for CallHierarchyPrepareRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentPrepareCallHierarchy;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CallHierarchyPrepareParams;
    type Result = Option<Vec<CallHierarchyItem>>;
}

pub enum CallHierarchyIncomingCallsRequest {}

impl Request for CallHierarchyIncomingCallsRequest {
    const METHOD: RequestMethod = RequestMethod::CallHierarchyIncomingCalls;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CallHierarchyIncomingCallsParams;
    type Result = Option<Vec<CallHierarchyIncomingCall>>;
}

impl RequestWithPartialResults for CallHierarchyIncomingCallsRequest {
    type PartialResult = Vec<CallHierarchyIncomingCall>;
}

pub enum CallHierarchyOutgoingCallsRequest {}

impl Request for CallHierarchyOutgoingCallsRequest {
    const METHOD: RequestMethod = RequestMethod::CallHierarchyOutgoingCalls;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CallHierarchyOutgoingCallsParams;
    type Result = Option<Vec<CallHierarchyOutgoingCall>>;
}

impl RequestWithPartialResults for CallHierarchyOutgoingCallsRequest {
    type PartialResult = Vec<CallHierarchyOutgoingCall>;
}

pub enum SemanticTokensRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct SemanticTokensResult(pub Option<SemanticTokens>);

impl Request for SemanticTokensRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentSemanticTokensFull;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = SemanticTokensParams;
    type Result = SemanticTokensResult;
}

impl RequestWithPartialResults for SemanticTokensRequest {
    type PartialResult = SemanticTokensPartialResult;
}

pub enum SemanticTokensDeltaRequest {}

impl Request for SemanticTokensDeltaRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentSemanticTokensFullDelta;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = SemanticTokensDeltaParams;
    type Result = Option<SemanticTokensDeltaResponse>;
}

impl RequestWithPartialResults for SemanticTokensDeltaRequest {
    type PartialResult = SemanticTokensDeltaPartialResponse;
}

pub enum SemanticTokensRangeRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct SemanticTokensRangeResult(pub Option<SemanticTokens>);

impl Request for SemanticTokensRangeRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentSemanticTokensRange;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = SemanticTokensRangeParams;
    type Result = SemanticTokensRangeResult;
}

impl RequestWithPartialResults for SemanticTokensRangeRequest {
    type PartialResult = SemanticTokensPartialResult;
}

/// The `workspace/semanticTokens/refresh` request is sent from the server to the client.
/// Servers can use it to ask clients to refresh the editors for which this server provides semantic tokens.
/// As a result the client should ask the server to recompute the semantic tokens for these editors.
/// This is useful if a server detects a project wide configuration change which requires a re-calculation of all semantic tokens.
/// Note that the client still has the freedom to delay the re-calculation of the semantic tokens if for example an editor is currently not visible.
pub enum SemanticTokensRefreshRequest {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct SemanticTokensRefreshParams(pub ());
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct SemanticTokensRefreshResult(pub ());

impl Request for SemanticTokensRefreshRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceSemanticTokensRefresh;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = SemanticTokensRefreshParams;
    type Result = SemanticTokensRefreshResult;
}

/// The workspace/codeLens/refresh request is sent from the server to the client.
/// Servers can use it to ask clients to refresh the code lenses currently shown in editors.
/// As a result the client should ask the server to recompute the code lenses for these editors.
/// This is useful if a server detects a configuration change which requires a re-calculation of all code lenses.
/// Note that the client still has the freedom to delay the re-calculation of the code lenses if for example an editor is currently not visible.
pub enum CodeLensRefreshRequest {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct CodeLensRefreshParams(pub ());
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct CodeLensRefreshResult(pub ());

impl Request for CodeLensRefreshRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceCodeLensRefresh;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = CodeLensRefreshParams;
    type Result = CodeLensRefreshResult;
}

/// The will create files request is sent from the client to the server before files are actually created as long as the creation is triggered from within the client. The request can return a WorkspaceEdit which will be applied to workspace before the files are created. Please note that clients might drop results if computing the edit took too long or if a server constantly fails on this request. This is done to keep creates fast and reliable.
pub enum WillCreateFilesRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct WillCreateFilesResult(pub Option<Box<WorkspaceEdit>>);

impl Request for WillCreateFilesRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceWillCreateFiles;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CreateFilesParams;
    type Result = WillCreateFilesResult;
}

/// The will rename files request is sent from the client to the server before files are actually renamed as long as the rename is triggered from within the client. The request can return a WorkspaceEdit which will be applied to workspace before the files are renamed. Please note that clients might drop results if computing the edit took too long or if a server constantly fails on this request. This is done to keep renames fast and reliable.
pub enum WillRenameFilesRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct WillRenameFilesResult(pub Option<Box<WorkspaceEdit>>);

impl Request for WillRenameFilesRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceWillRenameFiles;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = RenameFilesParams;
    type Result = WillRenameFilesResult;
}

/// The will delete files request is sent from the client to the server before files are actually deleted as long as the deletion is triggered from within the client. The request can return a WorkspaceEdit which will be applied to workspace before the files are deleted. Please note that clients might drop results if computing the edit took too long or if a server constantly fails on this request. This is done to keep deletes fast and reliable.
pub enum WillDeleteFilesRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct WillDeleteFilesResult(pub Option<Box<WorkspaceEdit>>);

impl Request for WillDeleteFilesRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceWillDeleteFiles;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DeleteFilesParams;
    type Result = WillDeleteFilesResult;
}

/// The show document request is sent from a server to a client to ask the client to display a particular document in the user interface.
pub enum ShowDocumentRequest {}

impl Request for ShowDocumentRequest {
    const METHOD: RequestMethod = RequestMethod::WindowShowDocument;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = ShowDocumentParams;
    type Result = ShowDocumentResult;
}

pub enum MonikerRequest {}

impl Request for MonikerRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentMoniker;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = MonikerParams;
    type Result = Option<Vec<Moniker>>;
}

impl RequestWithPartialResults for MonikerRequest {
    type PartialResult = Vec<Moniker>;
}

/// The inlay hints request is sent from the client to the server to compute inlay hints for a given
/// [text document, range] tuple that may be rendered in the editor in place with other text.
pub enum InlayHintRequest {}

impl Request for InlayHintRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentInlayHint;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = InlayHintParams;
    type Result = Option<Vec<InlayHint>>;
}

impl RequestWithPartialResults for InlayHintRequest {
    type PartialResult = Vec<InlayHint>;
}

/// The `inlayHint/resolve` request is sent from the client to the server to resolve additional
/// information for a given inlay hint. This is usually used to compute the tooltip, location or
/// command properties of a inlay hint’s label part to avoid its unnecessary computation during the
/// `textDocument/inlayHint` request.
pub enum InlayHintResolveRequest {}

impl Request for InlayHintResolveRequest {
    const METHOD: RequestMethod = RequestMethod::InlayHintResolve;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = InlayHint;
    type Result = InlayHint;
}

/// The `workspace/inlayHint/refresh` request is sent from the server to the client. Servers can use
/// it to ask clients to refresh the inlay hints currently shown in editors. As a result the client
/// should ask the server to recompute the inlay hints for these editors. This is useful if a server
/// detects a configuration change which requires a re-calculation of all inlay hints. Note that the
/// client still has the freedom to delay the re-calculation of the inlay hints if for example an
/// editor is currently not visible.
pub enum InlayHintRefreshRequest {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct InlayHintRefreshParams(pub ());
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct InlayHintRefreshResult(pub ());

impl Request for InlayHintRefreshRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceInlayHintRefresh;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = InlayHintRefreshParams;
    type Result = InlayHintRefreshResult;
}

/// The inline value request is sent from the client to the server to compute inline values for a
/// given text document that may be rendered in the editor at the end of lines.
pub enum InlineValueRequest {}

impl Request for InlineValueRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentInlineValue;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = InlineValueParams;
    type Result = Option<Vec<InlineValue>>;
}

impl RequestWithPartialResults for InlineValueRequest {
    type PartialResult = Vec<InlineValue>;
}

/// The `workspace/inlineValue/refresh` request is sent from the server to the client. Servers can
/// use it to ask clients to refresh the inline values currently shown in editors. As a result the
/// client should ask the server to recompute the inline values for these editors. This is useful if
/// a server detects a configuration change which requires a re-calculation of all inline values.
/// Note that the client still has the freedom to delay the re-calculation of the inline values if
/// for example an editor is currently not visible.
pub enum InlineValueRefreshRequest {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct InlineValueRefreshParams(pub ());
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct InlineValueRefreshResult(pub ());

impl Request for InlineValueRefreshRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceInlineValueRefresh;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = InlineValueRefreshParams;
    type Result = InlineValueRefreshResult;
}

/// The text document diagnostic request is sent from the client to the server to ask the server to
/// compute the diagnostics for a given document. As with other pull requests the server is asked
/// to compute the diagnostics for the currently synced version of the document.
#[derive(Debug)]
pub enum DocumentDiagnosticRequest {}

impl Request for DocumentDiagnosticRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentDiagnostic;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentDiagnosticParams;
    type Result = DocumentDiagnosticReport;
}

impl RequestWithPartialResults for DocumentDiagnosticRequest {
    type PartialResult = DocumentDiagnosticReportProgress;
}

/// The workspace diagnostic request is sent from the client to the server to ask the server to
/// compute workspace wide diagnostics which previously where pushed from the server to the client.
/// In contrast to the document diagnostic request the workspace request can be long running and is
/// not bound to a specific workspace or document state. If the client supports streaming for the
/// workspace diagnostic pull it is legal to provide a document diagnostic report multiple times
/// for the same document URI. The last one reported will win over previous reports.
#[derive(Debug)]
pub enum WorkspaceDiagnosticRequest {}

impl Request for WorkspaceDiagnosticRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceDiagnostic;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = WorkspaceDiagnosticParams;
    type Result = WorkspaceDiagnosticReport;
}

impl RequestWithPartialResults for WorkspaceDiagnosticRequest {
    type PartialResult = WorkspaceDiagnosticReportPartialResult;
}

/// The `workspace/diagnostic/refresh` request is sent from the server to the client. Servers can
/// use it to ask clients to refresh all needed document and workspace diagnostics. This is useful
/// if a server detects a project wide configuration change which requires a re-calculation of all
/// diagnostics.
#[derive(Debug)]
pub enum WorkspaceDiagnosticRefresh {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct WorkspaceDiagnosticRefreshParams(pub ());
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct WorkspaceDiagnosticRefreshResult(pub ());

impl Request for WorkspaceDiagnosticRefresh {
    const METHOD: RequestMethod = RequestMethod::WorkspaceDiagnosticRefresh;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = WorkspaceDiagnosticRefreshParams;
    type Result = WorkspaceDiagnosticRefreshResult;
}

/// The type hierarchy request is sent from the client to the server to return a type hierarchy for
/// the language element of given text document positions. Will return null if the server couldn’t
/// infer a valid type from the position. The type hierarchy requests are executed in two steps:
///
/// 1. first a type hierarchy item is prepared for the given text document position.
/// 2. for a type hierarchy item the supertype or subtype type hierarchy items are resolved.
pub enum TypeHierarchyPrepareRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct TypeHierarchyPrepareResult(pub Option<Vec<TypeHierarchyItem>>);

impl Request for TypeHierarchyPrepareRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentPrepareTypeHierarchy;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = TypeHierarchyPrepareParams;
    type Result = TypeHierarchyPrepareResult;
}

/// The `typeHierarchy/supertypes` request is sent from the client to the server to resolve the
/// supertypes for a given type hierarchy item. Will return null if the server couldn’t infer a
/// valid type from item in the params. The request doesn’t define its own client and server
/// capabilities. It is only issued if a server registers for the
/// `textDocument/prepareTypeHierarchy` request.
pub enum TypeHierarchySupertypesRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct TypeHierarchySupertypesResult(pub Option<Vec<TypeHierarchyItem>>);
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct TypeHierarchySupertypesPartialResult(pub Vec<TypeHierarchyItem>);

impl Request for TypeHierarchySupertypesRequest {
    const METHOD: RequestMethod = RequestMethod::TypeHierarchySupertypes;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = TypeHierarchySupertypesParams;
    type Result = TypeHierarchySupertypesResult;
}

impl RequestWithPartialResults for TypeHierarchySupertypesRequest {
    type PartialResult = TypeHierarchySupertypesPartialResult;
}

/// The `typeHierarchy/subtypes` request is sent from the client to the server to resolve the
/// subtypes for a given type hierarchy item. Will return null if the server couldn’t infer a valid
/// type from item in the params. The request doesn’t define its own client and server capabilities.
/// It is only issued if a server registers for the textDocument/prepareTypeHierarchy request.
pub enum TypeHierarchySubtypesRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct TypeHierarchySubtypesResult(pub Option<Vec<TypeHierarchyItem>>);
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct TypeHierarchySubtypesPartialResult(pub Vec<TypeHierarchyItem>);

impl Request for TypeHierarchySubtypesRequest {
    const METHOD: RequestMethod = RequestMethod::TypeHierarchySubtypes;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = TypeHierarchySubtypesParams;
    type Result = TypeHierarchySubtypesResult;
}

impl RequestWithPartialResults for TypeHierarchySubtypesRequest {
    type PartialResult = TypeHierarchySubtypesPartialResult;
}

/// A request to refresh the folding ranges in a document.
///
/// @since 3.18.0
#[derive(Debug)]
pub enum FoldingRangeRefreshRequest {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct FoldingRangeRefreshParams(pub ());
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct FoldingRangeRefreshResult(pub ());

impl Request for FoldingRangeRefreshRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceFoldingRangeRefresh;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = FoldingRangeRefreshParams;
    type Result = FoldingRangeRefreshResult;
}

/// The `workspace/textDocumentContent` request is sent from the server to the client to refresh
/// the content of a specific text document.
///
/// @since 3.18.0
#[derive(Debug)]
pub enum TextDocumentContentRefreshRequest {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct TextDocumentContentRefreshResult(pub ());

impl Request for TextDocumentContentRefreshRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceTextDocumentContentRefresh;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = TextDocumentContentRefreshParams;
    type Result = TextDocumentContentRefreshResult;
}

/// A request to format ranges in a document.
///
/// @since 3.18.0
#[derive(Debug)]
pub enum DocumentRangesFormattingRequest {}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct DocumentRangesFormattingResult(pub Option<Vec<TextEdit>>);

impl Request for DocumentRangesFormattingRequest {
    const METHOD: RequestMethod = RequestMethod::TextDocumentRangesFormatting;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DocumentRangesFormattingParams;
    type Result = DocumentRangesFormattingResult;
}

/// The `workspace/textDocumentContent` request is sent from the client to the
/// server to request the content of a text document.
///
/// @since 3.18.0
#[derive(Debug)]
pub enum TextDocumentContentRequest {}
impl Request for TextDocumentContentRequest {
    const METHOD: RequestMethod = RequestMethod::WorkspaceTextDocumentContent;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = TextDocumentContentParams;
    type Result = TextDocumentContentResult;
}
