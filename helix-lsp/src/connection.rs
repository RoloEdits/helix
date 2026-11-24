use crate::{
    LanguageServerId,
    jsonrpc::{
        self, Channel, EditorMessage, Frame, Id, Kind, Message, Notification, Params, Response,
        ResultOrError, Results, ServerMessage,
    },
};
use dashmap::DashMap;
use futures_util::{Stream, StreamExt};
use log::{debug, error, info, warn};
use serde::Deserialize;
use sonic_rs::LazyValue;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, atomic::AtomicI32};
use tokio::{
    io::{BufReader, BufWriter},
    process::{ChildStderr, ChildStdin, ChildStdout},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use tokio_stream::wrappers::UnboundedReceiverStream;
use types::{
    CancelParams, ProgressToken,
    notification::{Cancel, ExitNotification, NotificationMethod},
    request::RequestMethod,
};

pub struct PartialResultStream(UnboundedReceiverStream<Results>);

impl PartialResultStream {
    #[inline]
    #[must_use]
    fn new(recv: UnboundedReceiver<Results>) -> Self {
        Self(UnboundedReceiverStream::new(recv))
    }
}

impl Stream for PartialResultStream {
    type Item = Results;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_next_unpin(cx)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

// QUESTION: Should set connection to shutdown and exited of the channels close unexpectedly?

pub struct LanguageServerToEditor(UnboundedSender<Message>);

impl LanguageServerToEditor {
    pub fn send(&self, message: Message) {
        self.0.send(message).unwrap();
    }
}

pub struct FromLanguageServerToEditor(UnboundedReceiver<Message>);

impl FromLanguageServerToEditor {
    pub async fn recv(&mut self) -> Option<Message> {
        self.0.recv().await
    }
}

// pub struct EditorMessage(UnboundedSender<Message>);

// impl EditorMessage {
//     pub fn send(&self, message: Message) {
//         self.0.send(message).unwrap();
//     }
// }

pub struct FromEditorToLanguageServer(UnboundedReceiver<Message>);

impl FromEditorToLanguageServer {
    pub async fn recv(&mut self) -> Option<Message> {
        self.0.recv().await
    }
}

pub type RequestMetadata = (
    RequestMethod,
    Option<UnboundedSender<Results>>,
    Option<ProgressToken>,
);

/// Represents a connection to the language server.
///
/// All state about a connection is kept here.
#[derive(Debug)]
pub struct Connection {
    id: LanguageServerId,
    name: String,
    is_initialized: AtomicBool,
    is_shutdown: AtomicBool,
    has_exited: AtomicBool,
    // TODO: Might need to make this a mpsc channel, as to support partial results
    // means that there is a need to send to the same channel as the normal response
    // route, in addition to the progress route.
    pub(crate) pending_requests: DashMap<Id, RequestMetadata>,
    pub(crate) pending_partial_requests:
        DashMap<ProgressToken, (RequestMethod, UnboundedSender<Results>)>,
    to_language_server_from_language_server: UnboundedSender<Message>,
    next_id: AtomicI32,
}

impl Connection {
    async fn send(
        &self,
        channel: &mut Channel<BufWriter<ChildStdin>>,
        buffer: &mut String,
        message: Message,
        sender: Option<UnboundedSender<Results>>,
        token: Option<ProgressToken>,
    ) {
        let connection = self;

        if let Err(err) = channel.write(buffer, &message).await {
            std::hint::cold_path();
            error!(
                "{language_server} err: <- {err:?}",
                language_server = connection.name
            );
            return;
        }

        info!(
            "{language_server} -> {message:?}",
            language_server = connection.name
        );

        // TODO: This might be able to race, where we write and flush in `write`
        // and we could get back a response/notification before we insert into
        // the DashMap; might need to move this to before the `write`.
        // WARN: Only track request after sending to server.
        if let Message::Request { id, method, .. } = message {
            connection
                .pending_requests
                .insert(id, (method, sender, token));

            // TODO: If `params` drop is hot, can look into dropping
            // on a different thread: `std::thread::spawn(move || drop(params))`.
            // Maybe only `if let Some(params)`.
        }
    }

    /// Returns the next request id.
    ///
    /// # Invariant
    ///
    /// Should only be called in [`request`] and [`request_with_sender`].
    pub fn next_id(&self) -> Id {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        Id::Number(id)
    }

    /// Indicates whether the language server went through initialization.
    #[inline]
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.is_initialized.load(Ordering::Acquire)
    }

    /// Indicates whether the language server has shutdown (but not necessarily exited; see: [`Self::has_exited`]).
    #[inline]
    #[must_use]
    pub fn is_shutdown(&self) -> bool {
        self.is_shutdown.load(Ordering::Acquire)
    }

    #[inline]
    pub fn shutdown(&self) {
        self.is_shutdown.store(true, Ordering::Release);
    }

    /// Indicates whether the language server has exited.
    #[inline]
    #[must_use]
    pub fn has_exited(&self) -> bool {
        self.has_exited.load(Ordering::Acquire)
    }

    #[inline]
    pub fn exit(&self) {
        self.has_exited.store(true, Ordering::Release);
    }
}

pub fn open(
    id: LanguageServerId,
    name: String,
    recv: Channel<BufReader<ChildStdout>>,
    send: Channel<BufWriter<ChildStdin>>,
    err: Channel<BufReader<ChildStderr>>,
) -> (
    Arc<Connection>,
    UnboundedReceiver<(LanguageServerId, Message)>,
    UnboundedSender<EditorMessage>,
) {
    let (to_editor_from_language_server, from_language_server_to_editor) = unbounded_channel();
    let (to_language_server_from_editor, from_editor_to_language_server) = unbounded_channel();
    let (to_language_server_from_language_server, from_language_server_to_language_server) =
        unbounded_channel();

    let connection = Arc::new(Connection {
        id,
        name,
        next_id: AtomicI32::new(0),
        has_exited: AtomicBool::new(false),
        is_shutdown: AtomicBool::new(false),
        is_initialized: AtomicBool::new(false),
        pending_requests: DashMap::new(),
        pending_partial_requests: DashMap::new(),
        to_language_server_from_language_server,
    });

    let send = self::send(
        connection.clone(),
        send,
        from_editor_to_language_server,
        from_language_server_to_language_server,
    );
    tokio::spawn(send);

    let recv = self::recv(connection.clone(), recv, to_editor_from_language_server);
    tokio::spawn(recv);

    let err = self::err(connection.clone(), err);
    tokio::spawn(err);

    (
        connection,
        from_language_server_to_editor,
        to_language_server_from_editor,
    )
}

#[inline]
async fn send(
    connection: Arc<Connection>,
    mut channel: Channel<BufWriter<ChildStdin>>,
    mut from_editor: UnboundedReceiver<EditorMessage>,
    mut from_server: UnboundedReceiver<Message>,
) {
    let mut buffer = String::new();

    loop {
        if stdx::hint::unlikely(connection.has_exited()) {
            break;
        }

        tokio::select! {
            biased; // QUESTION: Is this needed anymore?
            message = from_editor.recv() => {
                match message {
                    // TODO: Order for better perf (even if small gains).
                    Some(EditorMessage::Notification(notification)) => {
                        let message = Message::from(notification);
                        connection.send(&mut channel,&mut buffer, message, None, None).await;
                    }
                    Some(EditorMessage::Response(response)) => {
                        let message = Message::from(response);
                        connection.send(&mut channel,&mut buffer, message, None, None).await;
                    }
                    Some(EditorMessage::Request{ id, request, sender, token }) => {
                        let message = Message::from_request(id, request);
                        connection.send(&mut channel,&mut buffer, message, sender, token).await;
                    }
                    None => {
                        // Channel closed.
                        std::hint::cold_path();
                        break;
                    },
                }
            }
            message = from_server.recv() => {
                match message {
                    Some(message @ (Message::Response { .. } | Message::Notification { .. })) => connection.send(&mut channel,&mut buffer, message, None, None).await,

                    // WHY: `Connection::recv` should never directly send a Request to the server; only the editor can send a Request.
                    Some(Message::Request { .. }) => stdx::unreachable!(),
                    None => {
                        // Channel closed.
                        std::hint::cold_path();
                        break;
                    },
                }
            }
        }
    }
}

#[inline]
#[allow(clippy::too_many_lines)]
async fn recv(
    connection: Arc<Connection>,
    mut channel: Channel<BufReader<ChildStdout>>,
    to_editor: UnboundedSender<(LanguageServerId, Message)>,
) {
    // TODO:
    // Might only use these in one place, in which case we can handle there directly.
    macro_rules! request_method {
        ($id:expr, $method:expr) => {{
            let value = $method.as_raw_str();
            match RequestMethod::try_from(value) {
                Ok(method) => method,
                Err(_) => {
                    std::hint::cold_path();

                    error!("`{}` invalid request method <- {value}", connection.name);

                    let error = jsonrpc::Error {
                        code: jsonrpc::ErrorCode::MethodNotFound,
                        message: format!(""),
                        data: todo!(),
                    };
                    let response = Response::error($id, error);
                    let message = Message::from(response);

                    if let Err(err) = connection
                        .to_language_server_from_language_server
                        .send(message)
                    {
                        std::hint::cold_path();
                        error!("failed to send null responses to shutdown server {err}");
                    };

                    continue;
                }
            }
        }};
    }

    macro_rules! notification_method {
        ($method:expr) => {{
            let value = $method.as_raw_str();
            match NotificationMethod::try_from(value) {
                Ok(method) => method,
                Err(_) => {
                    std::hint::cold_path();
                    error!(
                        "`{}` invalid notification method <- {value}",
                        connection.name
                    );
                    continue;
                }
            }
        }};
    }

    let mut line = String::new();
    let mut buffer = Vec::new();
    let mut frame = Frame::new(&mut buffer);

    while let Some(frame) = channel.next_frame(&mut frame, &mut line).await
        && stdx::hint::likely(!connection.has_exited())
    {
        let message = match jsonrpc::decode(frame) {
            Ok(message) => message,
            Err(err) => {
                std::hint::cold_path();
                error!(
                    "{language_server} <- skipping malformed message: {err}",
                    language_server = connection.name
                );
                continue;
            }
        };

        #[derive(Deserialize, Debug)]
        struct ProgressParamsLazy<'a> {
            /// The progress token provided by the client or server.
            pub token: ProgressToken,
            /// The progress data.
            #[serde(borrow)]
            pub value: LazyValue<'a>,
        }

        // TODO: Order by most frequent; I think notifications should be first?
        // WARN: Order can be important here; be careful if altering.
        match message {
            ServerMessage::Notification {
                jsonrpc,
                method,
                params,
            } => match notification_method!(method) {
                // Handle partial results.
                NotificationMethod::Progress
                    if let Some(params) = &params
                        && let Ok(progress_params) =
                            sonic_rs::from_str::<ProgressParamsLazy>(params.as_raw_str())
                        && let Some(pending) = connection
                            .pending_partial_requests
                            .get(&progress_params.token)
                        && let (method, sender) = &*pending =>
                {
                    let results =
                        Results::from_partial_request_method(*method, progress_params.value);
                    if let Err(err) = sender.send(results) {
                        std::hint::cold_path();
                        error!("failed to send partial result for {method:?} to editor: {err}");
                    }
                }
                method => {
                    let message = Message::Notification {
                        jsonrpc,
                        method,
                        params: params.and_then(|v| Params::from_notification_method(method, v)),
                    };

                    if let Err(err) = to_editor.send((connection.id, message)) {
                        std::hint::cold_path();
                        error!("failed to send notification to editor: {err}");
                    }
                }
            },

            ServerMessage::Response {
                jsonrpc,
                id: Some(id),
                kind: Kind::Result { result },
            } => match connection.pending_requests.remove(&id) {
                Some((_, (method, None, token))) if let Some(value) = result => {
                    // NOTE:
                    // This would be the final response after a partial result
                    // so remove the progress token data.
                    if let Some(token) = token {
                        _ = connection.pending_partial_requests.remove(&token);
                    }

                    let message = Message::Response {
                        jsonrpc,
                        id: Some(id),
                        method,
                        result: ResultOrError::Result {
                            result: Some(Box::new(Results::from_request_method(method, value))),
                        },
                    };

                    if let Err(err) = to_editor.send((connection.id, message)) {
                        std::hint::cold_path();
                        debug!(
                            "Tried sending response into a closed channel, likely a fire-and-forget shutdown: {err}"
                        );
                    }
                }
                Some((_, (method, Some(sender), token))) if let Some(value) = result => {
                    if let Some(token) = token {
                        _ = connection.pending_partial_requests.remove(&token);
                    }

                    // TODO:
                    // Make newtype wrappers for all response results so that even if the result is `()` there
                    // is a nice wrapper for Results; we can always return a result then, and get rid of the
                    // `Option`.
                    let result = Results::from_request_method(method, value);

                    if sender.send(result).is_err() {
                        std::hint::cold_path();
                        warn!("failed to send results response through channel");
                    }
                }
                Some(_ /*`"result": null` response*/) => {}
                None => {
                    std::hint::cold_path();
                    error!(
                        "Discarding Language Server response without a request (id={id:?}) {result:?}"
                    );
                }
            },
            ServerMessage::Request {
                jsonrpc: _,
                id,
                method: _,
                params: _,
            } if stdx::hint::unlikely(connection.is_shutdown()) => {
                // NOTE:
                // If language server is shutdown/shutting down, then we no
                // longer need to respond to its requests; respond with null
                // success so the server is not left waiting for a reply before
                // it sends the shutdown response.
                //
                // WARN: Sending an error is intentionally avoided:
                //
                // Servers based on `vscode-languageserver-node` (including `gopls`)
                // treat an error response to `client/registerCapability` as fatal
                // and abort, rather than completing the handshake; we want to
                // make sure there is a clean exit.

                let response = Response::null(id);
                let message = Message::from(response);

                if let Err(err) = connection
                    .to_language_server_from_language_server
                    .send(message)
                {
                    std::hint::cold_path();
                    error!("failed to send null responses to shutdown server {err}");
                }
            }
            ServerMessage::Request {
                jsonrpc,
                id,
                method,
                params: Some(params),
            } => {
                let method = request_method!(id, method);
                let message = Message::Request {
                    jsonrpc,
                    id,
                    params: Params::from_request_method(method, params),
                    method,
                };

                if let Err(err) = to_editor.send((connection.id, message)) {
                    std::hint::cold_path();
                    error!("failed to send request to editor: {err}");
                }
            }

            // TODO: Unsure if needed.
            ServerMessage::Request {
                jsonrpc: _,
                id,
                method: _,
                // QUESTION: Is this true?
                // If there are no parameters, we can respond immediately;
                // no need to send to editor as there is nothing for the
                // editor to do, and would only wake up the runtime
                // unnecessarily.
                params: None,
            } => {
                let response = Response::null(id);
                let message = Message::from(response);

                if let Err(err) = connection
                    .to_language_server_from_language_server
                    .send(message)
                {
                    std::hint::cold_path();
                    error!("failed to send request to editor: {err}");
                }
            }

            ServerMessage::Response {
                jsonrpc: _,
                id,
                kind: Kind::Error { error },
            } => {
                std::hint::cold_path();
                error!(
                    "{language_server} {id:?} <- {error}",
                    language_server = connection.name
                );
            }
            ServerMessage::Response {
                jsonrpc: _,
                id: None,
                kind,
            } => {
                std::hint::cold_path();
                error!(
                    "{language_server} response with null id <- {kind:?}",
                    language_server = connection.name
                );
            }
        }
    }

    error!(
        "Exiting {language_server} after unexpected error",
        language_server = &connection.name
    );

    // Cancel any outstanding requests.
    for request in &connection.pending_requests {
        let id = request.key();

        let params = {
            CancelParams {
                id: id.clone().into(),
            }
        };

        let notification = Notification::with_params::<Cancel>(params);
        let message = Message::from(notification);

        if let Err(err) = connection
            .to_language_server_from_language_server
            .send(message)
        {
            std::hint::cold_path();
            error!("Could not cancel request on a closed channel (id={id:?}): {err:?}");
        }
    }

    // TODO: There must be a better way to handle cleanup.
    // HACK: Send an exit notification so we trigger code that needs to happen after exit.
    let notification = Notification::new::<ExitNotification>();
    let message = Message::from(notification);

    if let Err(err) = connection
        .to_language_server_from_language_server
        .send(message)
    {
        std::hint::cold_path();
        error!("err: <- {err:?}");
    }
}

#[inline]
async fn err(connection: Arc<Connection>, mut channel: Channel<BufReader<ChildStderr>>) {
    let mut line = String::new();

    while let Some(line) = channel.next_line(&mut line).await
        && stdx::hint::likely(!connection.is_shutdown())
        && stdx::hint::likely(!connection.has_exited())
    {
        error!(
            "{language_server} err <- {line:?}",
            language_server = connection.name
        );
    }
}
