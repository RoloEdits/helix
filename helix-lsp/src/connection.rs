use crate::{
    LanguageServerId,
    jsonrpc::{
        self, EditorMessage, Id, JsonRpcMessage, Kind, Message, Notification, Params, Response,
        ResultOrError, Results, ServerMessage, TwoPointZero, channel::Channel,
    },
};
use dashmap::DashMap;
use log::{debug, error, info, warn};
use serde::Deserialize;
use sonic_rs::LazyValue;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, atomic::AtomicI32};
use stdx::{implies, maybe};
use tokio::{
    io::{BufReader, BufWriter},
    process::{ChildStderr, ChildStdin, ChildStdout},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use types::{
    CancelParams, ProgressToken,
    notification::{Cancel, ExitNotification, NotificationMethod},
    request::RequestMethod,
};

// QUESTION: Should set connection to shutdown and exited of the channels close unexpectedly?

type RequestMetadata = (
    RequestMethod,
    Option<UnboundedSender<Results>>,
    Option<ProgressToken>,
);
type PartialRequestMetadata = (RequestMethod, UnboundedSender<Results>);

/// Represents a connection to the language server.
///
/// All state about a connection is kept here.
#[derive(Debug)]
pub struct Connection {
    id: LanguageServerId,
    name: String,
    next_id: AtomicI32,
    pub(crate) is_initialized: AtomicBool,
    pub(crate) is_shutdown: AtomicBool,
    pub(crate) has_exited: AtomicBool,
    pub(crate) pending_requests: DashMap<Id, RequestMetadata>,
    pub(crate) pending_partial_requests: DashMap<ProgressToken, PartialRequestMetadata>,
    to_language_server_from_language_server: UnboundedSender<JsonRpcMessage>,
}

impl Connection {
    async fn send(
        &self,
        sink: &mut Channel<BufWriter<ChildStdin>>,
        buffer: &mut String,
        message: JsonRpcMessage,
        sender: Option<UnboundedSender<Results>>,
        token: Option<ProgressToken>,
    ) {
        implies!(token.is_some() => sender.is_some());
        maybe!(sender.is_some());

        let connection = self;

        // WARN:
        // We add to `pending_*` before writing; there could be a race if we
        // get a response back without having had a chance to update it.
        if let JsonRpcMessage::Request { id, method, .. } = &message {
            if let Some(token) = &token
                && let Some(sender) = &sender
            {
                debug_assert!(method.supports_partial_results());
                _ = connection
                    .pending_partial_requests
                    .insert(token.clone(), (*method, sender.clone()));
            }

            _ = connection
                .pending_requests
                .insert(id.clone(), (*method, sender, token.clone()));
        }

        if let Err(err) = sink.write_message(buffer, &message).await {
            std::hint::cold_path();
            error!(
                "{language_server} err: <- {err:?}",
                language_server = connection.name
            );

            // WARN:
            // If the write failed, we want to remove from `pending_*` as they
            // would never be fulfilled (and look like a memory leak).
            if let JsonRpcMessage::Request { id, method, .. } = &message {
                if let Some(token) = &token {
                    debug_assert!(method.supports_partial_results());
                    _ = connection.pending_partial_requests.remove(token);
                }

                _ = connection.pending_requests.remove(id);
            }

            return;
        }

        info!(
            "{language_server} -> {message:?}",
            language_server = connection.name
        );

        // TODO: Check performance impact, and if it's needed.
        // std::thread::spawn(|| drop(message));
    }

    /// Returns the next request id.
    #[inline]
    pub fn next_id(&self) -> Id {
        let connection = self;
        let id = connection.next_id.fetch_add(1, Ordering::Relaxed);
        Id::Number(id)
    }

    /// Indicates whether the language server went through initialization.
    #[inline]
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        let connection = self;
        connection.is_initialized.load(Ordering::Acquire)
    }

    /// Indicates whether the language server has shutdown (but not necessarily exited; see: [`Self::has_exited`]).
    #[inline]
    #[must_use]
    pub fn is_shutdown(&self) -> bool {
        let connection = self;
        debug_assert!(connection.is_initialized());
        connection.is_shutdown.load(Ordering::Acquire)
    }

    #[inline]
    pub fn shutdown(&self) {
        let connection = self;
        debug_assert!(connection.is_initialized());
        debug_assert!(!connection.is_shutdown());
        connection.is_shutdown.store(true, Ordering::Release);
    }

    /// Indicates whether the language server has exited.
    #[inline]
    #[must_use]
    pub fn has_exited(&self) -> bool {
        let connection = self;
        debug_assert!(connection.is_initialized());
        debug_assert!(connection.is_shutdown());
        connection.has_exited.load(Ordering::Acquire)
    }

    #[inline]
    pub fn exit(&self) {
        let connection = self;
        debug_assert!(connection.is_initialized());
        debug_assert!(connection.is_shutdown());
        connection.has_exited.store(true, Ordering::Release);
    }
}

pub fn open(
    id: LanguageServerId,
    name: String,
    stream: Channel<BufReader<ChildStdout>>,
    sink: Channel<BufWriter<ChildStdin>>,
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
        sink,
        from_editor_to_language_server,
        from_language_server_to_language_server,
    );
    tokio::spawn(send);

    let recv = self::recv(connection.clone(), stream, to_editor_from_language_server);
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
    mut sink: Channel<BufWriter<ChildStdin>>,
    mut from_editor: UnboundedReceiver<EditorMessage>,
    mut from_server: UnboundedReceiver<JsonRpcMessage>,
) {
    let mut buffer = String::new();

    loop {
        if stdx::hint::unlikely(connection.has_exited()) {
            break;
        }

        tokio::select! {
            biased; // QUESTION: Is this needed anymore? This could starve `from_server`
            Some(message) = from_editor.recv() => {
                match message {
                    // TODO: Order for better perf (even if small gains).
                    EditorMessage::Notification { method, params } => {
                        let message = JsonRpcMessage::Notification { jsonrpc: TwoPointZero, method, params };
                        connection.send(&mut sink,&mut buffer, message, None, None).await;
                    }
                    EditorMessage::Response{ id, result } => {
                        let message = JsonRpcMessage::Response { jsonrpc: TwoPointZero, id, result };
                        connection.send(&mut sink,&mut buffer, message, None, None).await;
                    }
                    EditorMessage::Request { id, method, params, sender, token } => {
                        let message = JsonRpcMessage::Request { jsonrpc: TwoPointZero, id, method , params };
                        connection.send(&mut sink,&mut buffer, message, sender, token).await;
                    }
                }
            }
            Some(message) = from_server.recv() => {
                match message {
                   message @ (JsonRpcMessage::Response { .. } | JsonRpcMessage::Notification { .. }) => {
                        connection.send(&mut sink,&mut buffer, message, None, None).await;
                    }
                    JsonRpcMessage::Request { .. } => unreachable!("`Connection::recv` should never directly send a Request to the server; only the editor can send a Request"),
                }
            }
            else => {
                // Channel closed.
                std::hint::cold_path();
                break;
            }
        }
    }
}

#[inline]
#[allow(clippy::too_many_lines)]
async fn recv(
    connection: Arc<Connection>,
    mut stream: Channel<BufReader<ChildStdout>>,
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
                        message: format!("Unsupported method was received"),
                        data: None,
                    };
                    let response = Response::error($id, error);
                    let message = JsonRpcMessage::from(response);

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

    let mut header = String::new();
    let mut content = Vec::new();

    while let Some(content) = stream.next_message(&mut header, &mut content).await
        // TODO: Check this.
        // COMPLIANCE:
        // We can still receive messages from a shutdown server, but not an exited server.
        && stdx::hint::likely(!connection.has_exited())
    {
        let message = match jsonrpc::decode(content) {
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

        #[expect(clippy::items_after_statements)]
        #[derive(Deserialize, Debug)]
        struct ProgressParamsLazy<'a> {
            /// The progress token provided by the client or server.
            pub token: ProgressToken,
            /// The progress data.
            #[serde(borrow)]
            pub value: LazyValue<'a>,
        }

        // WARN: Order can be important here; be careful if altering.
        match message {
            ServerMessage::Notification {
                jsonrpc: _,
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
                    debug_assert!(method.supports_partial_results());

                    let results = Results::from_partial_request(*method, progress_params.value);

                    if let Err(err) = sender.send(results) {
                        std::hint::cold_path();
                        error!("failed to send partial result for {method:?} to editor: {err}");
                    }
                }
                method => {
                    let message = Message::Notification {
                        method,
                        params: params.map(|params| Params::from_notification(method, params)),
                    };

                    if let Err(err) = to_editor.send((connection.id, message)) {
                        std::hint::cold_path();
                        error!("failed to send notification to editor: {err}");
                    }
                }
            },
            ServerMessage::Response {
                jsonrpc: _,
                id: Some(id),
                kind: Kind::Result { result },
            } => match connection.pending_requests.remove(&id) {
                Some((_, (method, None, token))) if let Some(value) = result => {
                    if let Some(token) = token {
                        // NOTE: This is the final response for a partial result; remove from pending.
                        _ = connection.pending_partial_requests.remove(&token);
                    }

                    let message = Message::Response {
                        id: Some(id),
                        method,
                        result: ResultOrError::Result {
                            result: Some(Results::from_request(method, value)),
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

                    let result = Results::from_request(method, value);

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
                let message = JsonRpcMessage::from(response);

                if let Err(err) = connection
                    .to_language_server_from_language_server
                    .send(message)
                {
                    std::hint::cold_path();
                    error!("failed to send null responses to shutdown server {err}");
                }
            }
            ServerMessage::Request {
                jsonrpc: _,
                id,
                method,
                params,
            } => {
                let method = request_method!(id, method);
                let message = Message::Request {
                    id,
                    params: params.map(|params| Params::from_request(method, params)),
                    method,
                };

                if let Err(err) = to_editor.send((connection.id, message)) {
                    std::hint::cold_path();
                    error!("failed to send request to editor: {err}");
                }
            }
            ServerMessage::Response {
                jsonrpc: _,
                id: Some(id),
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
        let message = JsonRpcMessage::from(notification);

        if let Err(err) = connection
            .to_language_server_from_language_server
            .send(message)
        {
            std::hint::cold_path();
            error!("Could not cancel request on a closed channel (id={id:?}): {err:?}");
        }
    }

    connection.pending_partial_requests.clear();

    // TODO: There must be a better way to handle cleanup.
    // HACK: Send an exit notification so we trigger code that needs to happen after exit.
    let notification = Notification::new::<ExitNotification>();
    let message = JsonRpcMessage::from(notification);

    if let Err(err) = connection
        .to_language_server_from_language_server
        .send(message)
    {
        std::hint::cold_path();
        error!("err: <- {err:?}");
    }
}

#[inline]
async fn err(connection: Arc<Connection>, mut stream: Channel<BufReader<ChildStderr>>) {
    let mut line = String::new();

    while let Some(line) = stream.next_line(&mut line).await
        && stdx::hint::likely(!connection.is_shutdown())
        && stdx::hint::likely(!connection.has_exited())
    {
        error!(
            "{language_server} err <- {line:?}",
            language_server = connection.name
        );
    }
}
