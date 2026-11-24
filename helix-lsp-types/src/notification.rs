use std::{
    convert::TryFrom,
    fmt::{self, Display, Formatter},
};

use super::*;

use serde::{Serialize, de::DeserializeOwned};

pub trait Notification {
    type Params: DeserializeOwned + Serialize + Send + Sync + 'static;
    const METHOD: NotificationMethod;
    const MESSAGE_DIRECTION: MessageDirection;
}

#[derive(PartialEq, Eq, Hash, Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(into = "String", try_from = "&str")]
pub enum NotificationMethod {
    WorkspaceDidChangeWorkspaceFolders,
    WindowWorkDoneProgressCancel,
    WorkspaceDidCreateFiles,
    WorkspaceDidRenameFiles,
    WorkspaceDidDeleteFiles,
    NotebookDocumentDidOpen,
    NotebookDocumentDidChange,
    NotebookDocumentDidSave,
    NotebookDocumentDidClose,
    Initialized,
    Exit,
    WorkspaceDidChangeConfiguration,
    WindowShowMessage,
    WindowLogMessage,
    TelemetryEvent,
    TextDocumentDidOpen,
    TextDocumentDidChange,
    TextDocumentDidClose,
    TextDocumentDidSave,
    TextDocumentWillSave,
    WorkspaceDidChangeWatchedFiles,
    TextDocumentPublishDiagnostics,
    SetTrace,
    LogTrace,
    CancelRequest,
    /// `$/progress`
    Progress,
}

impl NotificationMethod {
    #[inline]
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::WorkspaceDidChangeWorkspaceFolders => "workspace/didChangeWorkspaceFolders",
            Self::WindowWorkDoneProgressCancel => "window/workDoneProgress/cancel",
            Self::WorkspaceDidCreateFiles => "workspace/didCreateFiles",
            Self::WorkspaceDidRenameFiles => "workspace/didRenameFiles",
            Self::WorkspaceDidDeleteFiles => "workspace/didDeleteFiles",
            Self::NotebookDocumentDidOpen => "notebookDocument/didOpen",
            Self::NotebookDocumentDidChange => "notebookDocument/didChange",
            Self::NotebookDocumentDidSave => "notebookDocument/didSave",
            Self::NotebookDocumentDidClose => "notebookDocument/didClose",
            Self::Initialized => "initialized",
            Self::Exit => "exit",
            Self::WorkspaceDidChangeConfiguration => "workspace/didChangeConfiguration",
            Self::WindowShowMessage => "window/showMessage",
            Self::WindowLogMessage => "window/logMessage",
            Self::TelemetryEvent => "telemetry/event",
            Self::TextDocumentDidOpen => "textDocument/didOpen",
            Self::TextDocumentDidChange => "textDocument/didChange",
            Self::TextDocumentDidClose => "textDocument/didClose",
            Self::TextDocumentDidSave => "textDocument/didSave",
            Self::TextDocumentWillSave => "textDocument/willSave",
            Self::WorkspaceDidChangeWatchedFiles => "workspace/didChangeWatchedFiles",
            Self::TextDocumentPublishDiagnostics => "textDocument/publishDiagnostics",
            Self::SetTrace => "$/setTrace",
            Self::LogTrace => "$/logTrace",
            Self::CancelRequest => "$/cancelRequest",
            Self::Progress => "$/progress",
        }
    }
}

impl<'method> TryFrom<&'method str> for NotificationMethod {
    type Error = NonStandardMethod<'method>;

    /// Creates a new [`NotificationMethod`] from a `&str`.
    ///
    /// # Errors
    ///
    /// If a method is not part of the standard specification, it will return
    /// [`NonStandardMethod`].
    #[inline]
    fn try_from(method: &'method str) -> Result<Self, Self::Error> {
        let method = match method {
            "workspace/didChangeWorkspaceFolders" => Self::WorkspaceDidChangeWorkspaceFolders,
            "window/workDoneProgress/cancel" => Self::WindowWorkDoneProgressCancel,
            "workspace/didCreateFiles" => Self::WorkspaceDidCreateFiles,
            "workspace/didRenameFiles" => Self::WorkspaceDidRenameFiles,
            "workspace/didDeleteFiles" => Self::WorkspaceDidDeleteFiles,
            "notebookDocument/didOpen" => Self::NotebookDocumentDidOpen,
            "notebookDocument/didChange" => Self::NotebookDocumentDidChange,
            "notebookDocument/didSave" => Self::NotebookDocumentDidSave,
            "notebookDocument/didClose" => Self::NotebookDocumentDidClose,
            "initialized" => Self::Initialized,
            "exit" => Self::Exit,
            "workspace/didChangeConfiguration" => Self::WorkspaceDidChangeConfiguration,
            "window/showMessage" => Self::WindowShowMessage,
            "window/logMessage" => Self::WindowLogMessage,
            "telemetry/event" => Self::TelemetryEvent,
            "textDocument/didOpen" => Self::TextDocumentDidOpen,
            "textDocument/didChange" => Self::TextDocumentDidChange,
            "textDocument/didClose" => Self::TextDocumentDidClose,
            "textDocument/didSave" => Self::TextDocumentDidSave,
            "textDocument/willSave" => Self::TextDocumentWillSave,
            "workspace/didChangeWatchedFiles" => Self::WorkspaceDidChangeWatchedFiles,
            "textDocument/publishDiagnostics" => Self::TextDocumentPublishDiagnostics,
            "$/setTrace" => Self::SetTrace,
            "$/logTrace" => Self::LogTrace,
            "$/cancelRequest" => Self::CancelRequest,
            "$/progress" => Self::Progress,
            _ => {
                std::hint::cold_path();
                return Err(NonStandardMethod(method));
            }
        };

        Ok(method)
    }
}

impl From<NotificationMethod> for String {
    #[inline]
    fn from(method: NotificationMethod) -> Self {
        method.as_str().to_owned()
    }
}

impl Display for NotificationMethod {
    #[inline]
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let method = self.as_str();
        write!(f, "{method}")
    }
}

/// The base protocol now offers support for request cancellation. To cancel a request,
/// a notification message with the following properties is sent:
///
/// A request that got canceled still needs to return from the server and send a response back.
/// It can not be left open / hanging. This is in line with the JSON RPC protocol that requires
/// that every request sends a response back. In addition it allows for returning partial results on cancel.
#[derive(Debug)]
pub enum Cancel {}

impl Notification for Cancel {
    const METHOD: NotificationMethod = NotificationMethod::CancelRequest;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::Both;
    type Params = CancelParams;
}

/// A notification that should be used by the client to modify the trace
/// setting of the server.
#[derive(Debug)]
pub enum SetTraceNotification {}

impl Notification for SetTraceNotification {
    const METHOD: NotificationMethod = NotificationMethod::SetTrace;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = SetTraceParams;
}

/// A notification to log the trace of the server’s execution.
/// The amount and content of these notifications depends on the current trace configuration.
///
/// `LogTrace` should be used for systematic trace reporting. For single debugging messages,
/// the server should send `LogMessage` notifications.
#[derive(Debug)]
pub enum LogTraceNotification {}

impl Notification for LogTraceNotification {
    const METHOD: NotificationMethod = NotificationMethod::LogTrace;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = LogTraceParams;
}

/// The initialized notification is sent from the client to the server after the client received
/// the result of the initialize request but before the client is sending any other request or
/// notification to the server. The server can use the initialized notification for example to
/// dynamically register capabilities.
#[derive(Debug)]
pub enum InitializedNotification {}

impl Notification for InitializedNotification {
    const METHOD: NotificationMethod = NotificationMethod::Initialized;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = InitializedParams;
}

/// A notification to ask the server to exit its process.
/// The server should exit with success code 0 if the shutdown request has been received before;
/// otherwise with error code 1.
#[derive(Debug)]
pub enum ExitNotification {}

#[derive(Deserialize, Serialize, Default, Clone, Copy, PartialEq, Eq)]
pub struct ExitParams(pub ());

impl Notification for ExitNotification {
    const METHOD: NotificationMethod = NotificationMethod::Exit;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = ExitParams;
}

/// The show message notification is sent from a server to a client to ask the client to display a particular message
/// in the user interface.
#[derive(Debug)]
pub enum ShowMessageNotification {}

impl Notification for ShowMessageNotification {
    const METHOD: NotificationMethod = NotificationMethod::WindowShowMessage;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = ShowMessageParams;
}

/// The log message notification is sent from the server to the client to ask the client to log a particular message.
#[derive(Debug)]
pub enum LogMessageNotification {}

impl Notification for LogMessageNotification {
    const METHOD: NotificationMethod = NotificationMethod::WindowLogMessage;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = LogMessageParams;
}

/// The telemetry notification is sent from the server to the client to ask the client to log a telemetry event.
/// The protocol doesn't specify the payload since no interpretation of the data happens in the protocol. Most clients even don't handle
/// the event directly but forward them to the extensions owning the corresponding server issuing the event.
#[derive(Debug)]
pub enum TelemetryEventNotification {}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize, Clone)]
pub struct TelemetryEventParams(pub LSPAny);

impl Notification for TelemetryEventNotification {
    const METHOD: NotificationMethod = NotificationMethod::TelemetryEvent;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = TelemetryEventParams;
}

/// A notification sent from the client to the server to signal the change of configuration settings.
#[derive(Debug)]
pub enum DidChangeConfigurationNotification {}

impl Notification for DidChangeConfigurationNotification {
    const METHOD: NotificationMethod = NotificationMethod::WorkspaceDidChangeConfiguration;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidChangeConfigurationParams;
}

/// The document open notification is sent from the client to the server to signal newly opened text documents.
/// The document's truth is now managed by the client and the server must not try to read the document's truth
/// using the document's uri.
#[derive(Debug)]
pub enum DidOpenTextDocumentNotification {}

impl Notification for DidOpenTextDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::TextDocumentDidOpen;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidOpenTextDocumentParams;
}

/// The document change notification is sent from the client to the server to signal changes to a text document.
/// In 2.0 the shape of the params has changed to include proper version numbers and language ids.
#[derive(Debug)]
pub enum DidChangeTextDocumentNotification {}

impl Notification for DidChangeTextDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::TextDocumentDidChange;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidChangeTextDocumentParams;
}

/// The document will save notification is sent from the client to the server before the document
/// is actually saved.
#[derive(Debug)]
pub enum WillSaveTextDocumentNotification {}

impl Notification for WillSaveTextDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::TextDocumentWillSave;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = WillSaveTextDocumentParams;
}

/// The document close notification is sent from the client to the server when the document got closed in the client.
/// The document's truth now exists where the document's uri points to (e.g. if the document's uri is a file uri
/// the truth now exists on disk).
#[derive(Debug)]
pub enum DidCloseTextDocumentNotification {}

impl Notification for DidCloseTextDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::TextDocumentDidClose;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidCloseTextDocumentParams;
}

/// The document save notification is sent from the client to the server when the document was saved in the client.
#[derive(Debug)]
pub enum DidSaveTextDocumentNotification {}

impl Notification for DidSaveTextDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::TextDocumentDidSave;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidSaveTextDocumentParams;
}

/// The watched files notification is sent from the client to the server when the client detects changes to files and folders
/// watched by the language client (note although the name suggest that only file events are sent it is about file system events which include folders as well).
/// It is recommended that servers register for these file system events using the registration mechanism.
/// In former implementations clients pushed file events without the server actively asking for it.
#[derive(Debug)]
pub enum DidChangeWatchedFilesNotification {}

impl Notification for DidChangeWatchedFilesNotification {
    const METHOD: NotificationMethod = NotificationMethod::WorkspaceDidChangeWatchedFiles;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidChangeWatchedFilesParams;
}

/// The `workspace/didChangeWorkspaceFolders` notification is sent from the client to the server to inform the server
/// about workspace folder configuration changes
#[derive(Debug)]
pub enum DidChangeWorkspaceFoldersNotification {}

impl Notification for DidChangeWorkspaceFoldersNotification {
    const METHOD: NotificationMethod = NotificationMethod::WorkspaceDidChangeWorkspaceFolders;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidChangeWorkspaceFoldersParams;
}

/// Diagnostics notification are sent from the server to the client to signal results of validation runs.
#[derive(Debug)]
pub enum PublishDiagnosticsNotification {}

impl Notification for PublishDiagnosticsNotification {
    const METHOD: NotificationMethod = NotificationMethod::TextDocumentPublishDiagnostics;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ServerToClient;
    type Params = PublishDiagnosticsParams;
}

/// The progress notification is sent from the server to the client to ask
/// the client to indicate progress.
#[derive(Debug)]
pub enum ProgressNotification {}

impl Notification for ProgressNotification {
    const METHOD: NotificationMethod = NotificationMethod::Progress;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::Both;
    type Params = ProgressParams;
}

/// The `window/workDoneProgress/cancel` notification is sent from the client
/// to the server to cancel a progress initiated on the server side using the `window/workDoneProgress/create`.
#[derive(Debug)]
pub enum WorkDoneProgressCancelNotification {}

impl Notification for WorkDoneProgressCancelNotification {
    const METHOD: NotificationMethod = NotificationMethod::WindowWorkDoneProgressCancel;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = WorkDoneProgressCancelParams;
}

/// The did create files notification is sent from the client to the server when files were created from within the client.
#[derive(Debug)]
pub enum DidCreateFilesNotification {}

impl Notification for DidCreateFilesNotification {
    const METHOD: NotificationMethod = NotificationMethod::WorkspaceDidCreateFiles;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = CreateFilesParams;
}

/// The did rename files notification is sent from the client to the server when files were renamed from within the client.
#[derive(Debug)]
pub enum DidRenameFilesNotification {}

impl Notification for DidRenameFilesNotification {
    const METHOD: NotificationMethod = NotificationMethod::WorkspaceDidRenameFiles;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = RenameFilesParams;
}

/// The did delete files notification is sent from the client to the server when files were deleted from within the client.
#[derive(Debug)]
pub enum DidDeleteFilesNotification {}

impl Notification for DidDeleteFilesNotification {
    const METHOD: NotificationMethod = NotificationMethod::WorkspaceDidDeleteFiles;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DeleteFilesParams;
}

/// A notification sent when a notebook opens.
///
/// @since 3.17.0
#[derive(Debug)]
pub enum DidOpenNotebookDocumentNotification {}
impl Notification for DidOpenNotebookDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::NotebookDocumentDidOpen;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidOpenNotebookDocumentParams;
}

#[derive(Debug)]
pub enum DidChangeNotebookDocumentNotification {}
impl Notification for DidChangeNotebookDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::NotebookDocumentDidChange;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidChangeNotebookDocumentParams;
}

/// A notification sent when a notebook document is saved.
///
/// @since 3.17.0
#[derive(Debug)]
pub enum DidSaveNotebookDocumentNotification {}
impl Notification for DidSaveNotebookDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::NotebookDocumentDidSave;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidSaveNotebookDocumentParams;
}

/// A notification sent when a notebook closes.
///
/// @since 3.17.0
#[derive(Debug)]
pub enum DidCloseNotebookDocumentNotification {}
impl Notification for DidCloseNotebookDocumentNotification {
    const METHOD: NotificationMethod = NotificationMethod::NotebookDocumentDidClose;
    const MESSAGE_DIRECTION: MessageDirection = MessageDirection::ClientToServer;
    type Params = DidCloseNotebookDocumentParams;
}
