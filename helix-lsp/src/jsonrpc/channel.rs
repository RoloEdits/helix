use log::error;
use std::fmt::Write as _;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

use crate::jsonrpc::JsonRpcMessage;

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
    #[inline]
    pub(crate) async fn next_message<'content>(
        &mut self,
        header: &mut String,
        content: &'content mut Vec<u8>,
    ) -> Option<&'content Vec<u8>> {
        content.clear();

        let channel = self;

        let mut content_length = None;

        // COMPLIANCE: The base protocol consists of a header and a content part.
        //
        // The header and content part are separated by a `\r\n`.
        //
        // The header part consists of header fields. Each header field is
        // comprised of a name and a value, separated by `: ` (a colon and a space).
        //
        // The structure of header fields conforms to the HTTP semantic. Each
        // header field is terminated by `\r\n`.
        //
        // Considering the last header field and the overall header itself are
        // each terminated with `\r\n`, and that at least one header is mandatory,
        // this means that two `\r\n` sequences always immediately precede the
        // content part of a message.
        //
        // The header part is encoded using the `ascii` encoding. This includes
        // the `\r\n` separating the header and content part.
        //
        // Currently the following header fields are supported:
        // - `Content-Length`
        // - `Content-Type`
        //
        // See: <https://microsoft.github.io/language-server-protocol/specifications/lsp/3.18/specification/#baseProtocol>
        while let Some(line) = channel.next_line(header).await
            // Header separator.
            && line != "\r\n"
        {
            if let Some((name, value)) = line.split_once(':')
                // NOTE: We ignore `Content-Type`; we only care about `Content-Length`.
                && name.trim().eq_ignore_ascii_case("content-length")
                && let Ok(length) = value.trim().parse::<u64>()
            {
                content_length = Some(length);
            }
        }

        debug_assert!(
            content_length.is_some(),
            "`Content-Length` is a required header"
        );
        debug_assert!(
            header.len() <= 14 /* `Content-Length` */ + 2 /* `: ` */ + 40, /* `application/vscode-jsonrpc; charset=utf-8` */
            "`header` buffer should only ever buffer header content, and should always stay under a size: {}",
            header.len()
        );

        // COMPLIANCE:
        // See: <https://microsoft.github.io/language-server-protocol/specifications/lsp/3.18/specification/#headerPart>
        let content_length = content_length.expect("`Content-Length` is a required header");

        debug_assert!(
            content_length < u64::from(u32::MAX),
            "`sonic-rs` can only handle json that is less than 4GB large"
        );

        let stream = &mut channel.stream;

        if let Err(err) = stream.take(content_length).read_to_end(content).await {
            std::hint::cold_path();
            error!("error when reading stream from language server: {err}");
            return None;
        }

        debug_assert_eq!(content.len() as u64, content_length);
        debug_assert!(
            matches!(content.as_slice(), [first, .., last] if *first == b'{' && *last == b'}'),
            "JSON-RPC messages should always be sent as objects"
        );

        Some(content)
    }

    #[inline]
    pub async fn next_line<'line>(&mut self, line: &'line mut String) -> Option<&'line str> {
        line.clear();

        let stream = &mut self.stream;

        // PERF: Internally, `read_line` uses `memchr`; already pretty optimized.
        if stdx::hint::unlikely(stream.read_line(line).await.ok()? == 0) {
            return None;
        }

        Some(line)
    }
}

impl<T: AsyncWriteExt + Unpin> Channel<T> {
    /// # Errors
    ///
    ///
    #[inline]
    pub(crate) async fn write_message(
        &mut self,
        buffer: &mut String,
        message: &JsonRpcMessage,
    ) -> std::io::Result<()> {
        buffer.clear();

        let sink = &mut self.stream;

        let content = sonic_rs::to_string(message)
            .expect("`Message` should always have an infallible serialization");

        // TODO: COMPLIANCE
        // WHY: Writing to a `String` cannot fail.
        _ = write!(
            buffer,
            "Content-Length: {length}\r\n\r\n{content}",
            length = content.len(),
        );

        // CHECK:
        // WARN:
        // We need to write_all once as `buffer` is reused, and between awaits
        // there could be partial writes between two await calls.
        if let Err(err) = sink.write_all(buffer.as_bytes()).await {
            std::hint::cold_path();
            return Err(err);
        }

        if let Err(err) = sink.flush().await {
            std::hint::cold_path();
            return Err(err);
        }

        Ok(())
    }
}
