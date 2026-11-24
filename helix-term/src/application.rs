use arc_swap::{access::Map, ArcSwap};
use futures_util::Stream;
use helix_core::{diagnostic::Severity, pos_at_coords, syntax, Range, Selection, Uri};
use helix_view::{
    align_view,
    document::{DocumentOpenError, DocumentSavedEventResult},
    editor::{ConfigEvent, EditorEvent},
    events::{LanguageServerExited, LanguageServerInitialized},
    graphics::Rect,
    theme,
    tree::Layout,
    Align, Editor,
};
use lsp::{
    jsonrpc::{self, ErrorCode, Message, Notification, Params, Response, ResultOrError, Results},
    types::{
        notification::{
            DidChangeWatchedFilesNotification, ExitNotification, InitializedNotification,
            NotificationMethod,
        },
        request::{RequestMethod, WorkspaceConfigurationResult, WorkspaceFoldersResult},
        ApplyWorkspaceEditResult, MessageActionItem, MessageType, ProgressParams,
        ShowDocumentParams, ShowDocumentResult, WorkDoneProgressBegin, WorkDoneProgressEnd,
        WorkDoneProgressReport,
    },
    util::lsp_range_to_range,
    LanguageServerId, LspProgressMap,
};
use sonic_rs::JsonValueTrait as _;
use stdx::path::get_relative_path;
use tui::backend::Backend;

use crate::{
    args::Args,
    compositor::{Compositor, Event},
    config::Config,
    handlers,
    job::Jobs,
    keymap::Keymaps,
    ui::{self, overlay::overlaid},
};

use log::{debug, error, info, warn};
use std::fmt::Write as _;
use std::{
    io::{stdin, IsTerminal},
    path::Path,
    sync::Arc,
};

#[cfg_attr(windows, allow(unused_imports))]
use anyhow::{Context, Error};

#[cfg(not(windows))]
use {signal_hook::consts::signal, signal_hook_tokio::Signals};
#[cfg(windows)]
type Signals = futures_util::stream::Empty<()>;

#[cfg(all(not(windows), not(feature = "integration")))]
use tui::backend::TerminaBackend;

#[cfg(all(windows, not(feature = "integration")))]
use tui::backend::CrosstermBackend;

#[cfg(feature = "integration")]
use tui::backend::TestBackend;

#[cfg(all(not(windows), not(feature = "integration")))]
type TerminalBackend = TerminaBackend;
#[cfg(all(windows, not(feature = "integration")))]
type TerminalBackend = CrosstermBackend<std::io::Stdout>;
#[cfg(feature = "integration")]
type TerminalBackend = TestBackend;

#[cfg(not(windows))]
type TerminalEvent = termina::Event;
#[cfg(windows)]
type TerminalEvent = crossterm::event::Event;

type Terminal = tui::terminal::Terminal<TerminalBackend>;

pub struct Application {
    compositor: Compositor,
    terminal: Terminal,
    pub editor: Editor,

    config: Arc<ArcSwap<Config>>,

    signals: Signals,
    jobs: Jobs,
    lsp_progress: LspProgressMap,

    theme_mode: Option<theme::Mode>,
}

#[cfg(feature = "integration")]
fn setup_integration_logging() {
    let level = std::env::var("HELIX_LOG_LEVEL")
        .map(|lvl| lvl.parse().unwrap())
        .unwrap_or(log::LevelFilter::Info);

    crate::logging::init_stdout(level);
}

impl Application {
    pub fn new(
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: helix_loader::workspace_trust::WorkspaceTrust,
    ) -> Result<Self, Error> {
        #[cfg(feature = "integration")]
        setup_integration_logging();

        use helix_view::editor::Action;

        let mut theme_parent_dirs = vec![helix_loader::config_dir()];
        theme_parent_dirs.extend(helix_loader::runtime_dirs().iter().cloned());
        let theme_loader = theme::Loader::new(&theme_parent_dirs);

        #[cfg(all(not(windows), not(feature = "integration")))]
        let backend = TerminaBackend::new((&config.editor).into())
            .context("failed to create terminal backend")?;
        #[cfg(all(windows, not(feature = "integration")))]
        let backend = CrosstermBackend::new(std::io::stdout(), (&config.editor).into());

        #[cfg(feature = "integration")]
        let backend = TestBackend::new(120, 150);

        let theme_mode = backend.get_theme_mode();
        let mut terminal = Terminal::new(backend)?;
        let area = terminal.size();
        let mut compositor = Compositor::new(area);
        let config = Arc::new(ArcSwap::from_pointee(config));
        let handlers = handlers::setup(config.clone());
        let mut editor = Editor::new(
            area,
            Arc::new(theme_loader),
            Arc::new(ArcSwap::from_pointee(lang_loader)),
            Arc::new(Map::new(Arc::clone(&config), |config: &Config| {
                &config.editor
            })),
            handlers,
            workspace_trust,
        );
        Self::load_configured_theme(&mut editor, &config.load(), &mut terminal, theme_mode);

        let keys = Box::new(Map::new(Arc::clone(&config), |config: &Config| {
            &config.keys
        }));
        let editor_view = Box::new(ui::EditorView::new(Keymaps::new(keys)));
        compositor.push(editor_view);

        let jobs = Jobs::new();

        if args.load_tutor {
            let path = helix_loader::runtime_file(Path::new("tutor"));
            editor.open(&path, Action::VerticalSplit)?;
            // Unset path to prevent accidentally saving to the original tutor file.
            doc_mut!(editor).set_path(None);
        } else if !args.files.is_empty() {
            let mut files_it = args.files.into_iter().peekable();

            // If the first file is a directory, skip it and open a picker
            if let Some((first, _)) = files_it.next_if(|(p, _)| p.is_dir()) {
                let picker = ui::file_picker(&editor, first);
                compositor.push(Box::new(overlaid(picker)));
            }

            // If there are any more files specified, open them
            if files_it.peek().is_some() {
                let mut nr_of_files = 0;
                for (file, pos) in files_it {
                    nr_of_files += 1;
                    if file.is_dir() {
                        return Err(anyhow::anyhow!(
                            "expected a path to file, but found a directory: {file:?}. (to open a directory pass it as first argument)"
                        ));
                    } else {
                        // If the user passes in either `--vsplit` or
                        // `--hsplit` as a command line argument, all the given
                        // files will be opened according to the selected
                        // option. If neither of those two arguments are passed
                        // in, just load the files normally.
                        let action = match args.split {
                            _ if nr_of_files == 1 => Action::VerticalSplit,
                            Some(Layout::Vertical) => Action::VerticalSplit,
                            Some(Layout::Horizontal) => Action::HorizontalSplit,
                            None => Action::Load,
                        };
                        let old_id = editor.document_id_by_path(&file);
                        let doc_id = match editor.open(&file, action) {
                            // Ignore irregular files during application init.
                            Err(DocumentOpenError::IrregularFile) => {
                                nr_of_files -= 1;
                                continue;
                            }
                            Err(err) => return Err(anyhow::anyhow!(err)),
                            // We can't open more than 1 buffer for 1 file, in this case we already have opened this file previously
                            Ok(doc_id) if old_id == Some(doc_id) => {
                                nr_of_files -= 1;
                                doc_id
                            }
                            Ok(doc_id) => doc_id,
                        };
                        // with Action::Load all documents have the same view
                        // NOTE: this isn't necessarily true anymore. If
                        // `--vsplit` or `--hsplit` are used, the file which is
                        // opened last is focused on.
                        let view_id = editor.tree.focus;
                        let doc = doc_mut!(editor, &doc_id);
                        let selection = pos
                            .into_iter()
                            .map(|coords| {
                                Range::point(pos_at_coords(doc.text().slice(..), coords, true))
                            })
                            .collect();
                        doc.set_selection(view_id, selection);
                    }
                }

                // if all files were invalid, replace with empty buffer
                if nr_of_files == 0 {
                    editor.new_file(Action::VerticalSplit);
                } else {
                    editor.set_status(format!(
                        "Loaded {} file{}.",
                        nr_of_files,
                        if nr_of_files == 1 { "" } else { "s" } // avoid "Loaded 1 files." grammo
                    ));
                    // align the view to center after all files are loaded,
                    // does not affect views without pos since it is at the top
                    let (view, doc) = current!(editor);
                    align_view(doc, view, Align::Center);
                }
            } else {
                editor.new_file(Action::VerticalSplit);
            }
        } else if stdin().is_terminal() || cfg!(feature = "integration") {
            editor.new_file(Action::VerticalSplit);
        } else {
            editor
                .new_file_from_stdin(Action::VerticalSplit)
                .unwrap_or_else(|_| editor.new_file(Action::VerticalSplit));
        }

        #[cfg(windows)]
        let signals = futures_util::stream::empty();
        #[cfg(not(windows))]
        let signals = Signals::new([
            signal::SIGTSTP,
            signal::SIGCONT,
            signal::SIGUSR1,
            signal::SIGTERM,
            signal::SIGINT,
        ])
        .context("build signal handler")?;

        let app = Self {
            compositor,
            terminal,
            editor,
            config,
            signals,
            jobs,
            lsp_progress: LspProgressMap::new(),
            theme_mode,
        };

        Ok(app)
    }

    async fn render(&mut self) {
        if self.compositor.full_redraw {
            self.terminal.clear().expect("Cannot clear the terminal");
            self.compositor.full_redraw = false;
        }

        let mut cx = crate::compositor::Context {
            editor: &mut self.editor,
            jobs: &mut self.jobs,
            scroll: None,
        };

        helix_event::start_frame();
        cx.editor.needs_redraw = false;

        let area = self
            .terminal
            .autoresize()
            .expect("Unable to determine terminal size");

        // TODO: need to recalculate view tree if necessary

        let surface = self.terminal.current_buffer_mut();

        self.compositor.render(area, surface, &mut cx);
        let (pos, kind) = self.compositor.cursor(area, &self.editor);
        // reset cursor cache
        self.editor.cursor_cache.reset();

        let pos = pos.map(|pos| (pos.col as u16, pos.row as u16));
        self.terminal.draw(pos, kind).unwrap();
    }

    pub async fn event_loop<S>(&mut self, input_stream: &mut S)
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        self.render().await;

        loop {
            if !self.event_loop_until_idle(input_stream).await {
                break;
            }
        }
    }

    pub async fn event_loop_until_idle<S>(&mut self, input_stream: &mut S) -> bool
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        loop {
            if self.editor.should_close() {
                return false;
            }

            use futures_util::StreamExt;

            tokio::select! {
                biased;

                Some(signal) = self.signals.next() => {
                    if !self.handle_signals(signal).await {
                        return false;
                    };
                }
                Some(event) = input_stream.next() => {
                    self.handle_terminal_events(event).await;
                }
                Some(callback) = self.jobs.callbacks.recv() => {
                    if let Some(job) = self.jobs.handle_callback(&mut self.editor, &mut self.compositor, Ok(Some(callback))) {
                        self.jobs.add(job);
                    }
                    self.render().await;
                }
                Some(msg) = self.jobs.status_messages.recv() => {
                    let severity = match msg.severity{
                        helix_event::status::Severity::Hint => Severity::Hint,
                        helix_event::status::Severity::Info => Severity::Info,
                        helix_event::status::Severity::Warning => Severity::Warning,
                        helix_event::status::Severity::Error => Severity::Error,
                    };
                    // TODO: show multiple status messages at once to avoid clobbering
                    self.editor.status_msg = Some((msg.message, severity));
                    helix_event::request_redraw();
                }
                Some(callback) = self.jobs.wait_futures.next() => {
                    if let Some(job) = self.jobs.handle_callback(&mut self.editor, &mut self.compositor, callback) {
                        self.jobs.add(job);
                    }
                    self.render().await;
                }
                event = self.editor.wait_event() => {
                    let _idle_handled = self.handle_editor_event(event).await;

                    #[cfg(feature = "integration")]
                    {
                        // Don't report idle while a save is still in flight, or an assertion on the post-save document state (e.g. its path,
                        // set in `handle_document_write`) can run before the `DocumentSavedEvent` is processed. Slow file I/O on Windows
                        // (atomic_save's rename/fsync dance over the still-open temp file) makes this race observable.
                        // Errors produce an event too, so it cannot hang.
                        if _idle_handled && self.editor.write_count == 0 {
                            return true;
                        }
                    }
                }
            }

            // for integration tests only, reset the idle timer after every
            // event to signal when test events are done processing
            #[cfg(feature = "integration")]
            {
                self.editor.reset_idle_timer();
            }
        }
    }

    pub fn handle_config_events(&mut self, config_event: ConfigEvent) {
        let old_editor_config = self.editor.config();

        match config_event {
            ConfigEvent::Refresh => self.refresh_config(),

            // Since only the Application can make changes to Editor's config,
            // the Editor must send up a new copy of a modified config so that
            // the Application can apply it.
            ConfigEvent::Update(editor_config) => {
                let mut app_config = (*self.config.load().clone()).clone();
                app_config.editor = *editor_config;
                if let Err(err) = self.terminal.reconfigure((&app_config.editor).into()) {
                    self.editor.set_error(err.to_string());
                };
                self.config.store(Arc::new(app_config));
            }
            ConfigEvent::ThemeChanged => {
                let _ = self.terminal.backend_mut().set_background_color(
                    self.editor
                        .theme
                        .try_get_exact("ui.background")
                        .and_then(|style| style.bg),
                );
                return;
            }
        }

        // Update all the relevant members in the editor after updating
        // the configuration.
        self.editor.refresh_config(&old_editor_config);

        // reset view position in case softwrap was enabled/disabled
        let scrolloff = self.editor.config().scrolloff;
        for (view, _) in self.editor.tree.views() {
            let doc = doc_mut!(self.editor, &view.doc);
            view.ensure_cursor_in_view(doc, scrolloff);
        }
    }

    fn refresh_config(&mut self) {
        let mut refresh_config = || -> Result<(), Error> {
            let default_config = Config::load_default()
                .map_err(|err| anyhow::anyhow!("Failed to load config: {}", err))?;

            // Apply any change to editor.workspace_trust before reading local language config.
            self.editor
                .workspace_trust
                .set_config((&default_config.editor.workspace_trust).into());

            // Update the syntax language loader before setting the theme. Setting the theme will
            // call `Loader::set_scopes` which must be done before the documents are re-parsed for
            // the sake of locals highlighting.
            let lang_loader = helix_core::config::user_lang_loader(&self.editor.workspace_trust)?;
            self.editor.syn_loader.store(Arc::new(lang_loader));
            Self::load_configured_theme(
                &mut self.editor,
                &default_config,
                &mut self.terminal,
                self.theme_mode,
            );

            // Re-parse any open documents with the new language config.
            let lang_loader = self.editor.syn_loader.load();
            for document in self.editor.documents.values_mut() {
                // Re-detect .editorconfig
                document.detect_editor_config();
                document.detect_language(&lang_loader);
                let diagnostics = Editor::doc_diagnostics(
                    &self.editor.language_servers,
                    &self.editor.diagnostics,
                    document,
                );
                document.replace_diagnostics(diagnostics, &[], None);
            }

            self.terminal.reconfigure((&default_config.editor).into())?;
            // Store new config
            self.config.store(Arc::new(default_config));
            Ok(())
        };

        match refresh_config() {
            Ok(_) => {
                self.editor.set_status("Config refreshed");
            }
            Err(err) => {
                self.editor.set_error(err.to_string());
            }
        }
    }

    /// Load the theme set in configuration
    fn load_configured_theme(
        editor: &mut Editor,
        config: &Config,
        terminal: &mut Terminal,
        mode: Option<theme::Mode>,
    ) {
        let true_color = terminal.backend().supports_true_color()
            || config.editor.true_color
            || crate::true_color();
        let theme = config
            .theme
            .as_ref()
            .and_then(|theme_config| {
                let theme = theme_config.choose(mode);
                editor
                    .theme_loader
                    .load(theme)
                    .map_err(|e| {
                        warn!("failed to load theme `{}` - {}", theme, e);
                        e
                    })
                    .ok()
                    .filter(|theme| {
                        let colors_ok = true_color || theme.is_16_color();
                        if !colors_ok {
                            warn!(
                                "loaded theme `{}` but cannot use it because true color \
                                support is not enabled",
                                theme.name()
                            );
                        }
                        colors_ok
                    })
            })
            .unwrap_or_else(|| editor.theme_loader.default_theme(true_color));
        let _ = editor.set_theme(theme);
    }

    #[cfg(windows)]
    // no signal handling available on windows
    pub async fn handle_signals(&mut self, _signal: ()) -> bool {
        true
    }

    #[cfg(not(windows))]
    pub async fn handle_signals(&mut self, signal: i32) -> bool {
        match signal {
            signal::SIGTSTP => {
                self.restore_term().unwrap();

                // SAFETY:
                //
                // - helix must have permissions to send signals to all processes in its signal
                //   group, either by already having the requisite permission, or by having the
                //   user's UID / EUID / SUID match that of the receiving process(es).
                let res = unsafe {
                    // A pid of 0 sends the signal to the entire process group, allowing the user to
                    // regain control of their terminal if the editor was spawned under another process
                    // (e.g. when running `git commit`).
                    //
                    // We have to send SIGSTOP (not SIGTSTP) to the entire process group, because,
                    // as mentioned above, the terminal will get stuck if `helix` was spawned from
                    // an external process and that process waits for `helix` to complete. This may
                    // be an issue with signal-hook-tokio, but the author of signal-hook believes it
                    // could be a tokio issue instead:
                    // https://github.com/vorner/signal-hook/issues/132
                    libc::kill(0, signal::SIGSTOP)
                };

                if res != 0 {
                    let err = std::io::Error::last_os_error();
                    eprintln!("{}", err);
                    let res = err.raw_os_error().unwrap_or(1);
                    std::process::exit(res);
                }
            }
            signal::SIGCONT => {
                // Copy/Paste from same issue from neovim:
                // https://github.com/neovim/neovim/issues/12322
                // https://github.com/neovim/neovim/pull/13084
                for retries in 1..=10 {
                    match self.terminal.claim() {
                        Ok(()) => break,
                        Err(err) if retries == 10 => panic!("Failed to claim terminal: {}", err),
                        Err(_) => continue,
                    }
                }

                // redraw the terminal
                let area = self.terminal.size();
                self.compositor.resize(area);
                self.terminal.clear().expect("couldn't clear terminal");

                self.render().await;
            }
            signal::SIGUSR1 => {
                self.refresh_config();
                self.render().await;
            }
            signal::SIGTERM | signal::SIGINT => {
                self.restore_term().unwrap();
                return false;
            }
            _ => unreachable!(),
        }

        true
    }

    pub async fn handle_idle_timeout(&mut self) {
        let mut cx = crate::compositor::Context {
            editor: &mut self.editor,
            jobs: &mut self.jobs,
            scroll: None,
        };
        let should_render = self.compositor.handle_event(&Event::IdleTimeout, &mut cx);
        if should_render || self.editor.needs_redraw {
            self.render().await;
        }
    }

    pub fn handle_document_write(&mut self, doc_save_event: DocumentSavedEventResult) {
        let doc_save_event = match doc_save_event {
            Ok(event) => event,
            Err(err) => {
                self.editor.set_error(err.to_string());
                return;
            }
        };

        let doc = match self.editor.document_mut(doc_save_event.doc_id) {
            None => {
                warn!(
                    "received document saved event for non-existent doc id: {}",
                    doc_save_event.doc_id
                );

                return;
            }
            Some(doc) => doc,
        };

        debug!(
            "document {:?} saved with revision {}",
            doc.path(),
            doc_save_event.revision
        );

        doc.set_last_saved_revision(doc_save_event.revision, doc_save_event.save_time);

        let lines = doc_save_event.text.len_lines();
        let size = doc_save_event.text.len_bytes();

        enum Size {
            Bytes(u16),
            HumanReadable(f32, &'static str),
        }

        impl std::fmt::Display for Size {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    Self::Bytes(bytes) => write!(f, "{bytes}B"),
                    Self::HumanReadable(size, suffix) => write!(f, "{size:.1}{suffix}"),
                }
            }
        }

        let size = if size < 1024 {
            Size::Bytes(size as u16)
        } else {
            const SUFFIX: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
            let mut size = size as f32;
            let mut i = 0;
            while i < SUFFIX.len() - 1 && size >= 1024.0 {
                size /= 1024.0;
                i += 1;
            }
            Size::HumanReadable(size, SUFFIX[i])
        };

        self.editor
            .set_doc_path(doc_save_event.doc_id, &doc_save_event.path);
        // TODO: fix being overwritten by lsp
        self.editor.set_status(format!(
            "'{}' written, {lines}L {size}",
            get_relative_path(&doc_save_event.path).to_string_lossy(),
        ));
    }

    #[inline(always)]
    pub async fn handle_editor_event(&mut self, event: EditorEvent) -> bool {
        let application = self;

        debug!("received editor event: {:?}", event);

        match event {
            EditorEvent::DocumentSaved(event) => {
                application.handle_document_write(event);
                application.render().await;
            }
            EditorEvent::ConfigEvent(event) => {
                application.handle_config_events(event);
                application.render().await;
            }
            EditorEvent::LanguageServerMessage((id, message)) => {
                application
                    .handle_language_server_message(id, message)
                    .await;
                // PERF:
                // Limit render calls for fast language server messages.
                helix_event::request_redraw();
            }
            EditorEvent::DebuggerEvent((id, payload)) => {
                let needs_render = application
                    .editor
                    .handle_debugger_message(id, payload)
                    .await;

                if needs_render {
                    application.render().await;
                }
            }
            EditorEvent::Redraw => {
                application.render().await;
            }
            EditorEvent::IdleTimer => {
                application.editor.clear_idle_timer();

                application.handle_idle_timeout().await;

                #[cfg(feature = "integration")]
                {
                    return true;
                }
            }
        }

        false
    }

    pub async fn handle_terminal_events(&mut self, event: std::io::Result<TerminalEvent>) {
        #[cfg(not(windows))]
        use termina::escape::csi;

        let mut cx = crate::compositor::Context {
            editor: &mut self.editor,
            jobs: &mut self.jobs,
            scroll: None,
        };
        // Handle key events
        let should_redraw = match event.unwrap() {
            #[cfg(not(windows))]
            termina::Event::WindowResized(termina::WindowSize { rows, cols, .. }) => {
                self.terminal
                    .resize(Rect::new(0, 0, cols, rows))
                    .expect("Unable to resize terminal");

                let area = self.terminal.size();

                self.compositor.resize(area);

                self.compositor
                    .handle_event(&Event::Resize(cols, rows), &mut cx)
            }
            #[cfg(not(windows))]
            // Ignore keyboard release events.
            termina::Event::Key(termina::event::KeyEvent {
                kind: termina::event::KeyEventKind::Release,
                ..
            }) => false,
            #[cfg(not(windows))]
            termina::Event::Csi(csi::Csi::Mode(csi::Mode::ReportTheme(mode))) => {
                let config = self.config.load();
                let mode = mode.into();
                let mode_changed = self.theme_mode.as_ref().is_none_or(|m| m != &mode);
                if mode_changed && config.theme.as_ref().is_some_and(|t| t.is_adaptive()) {
                    self.theme_mode = Some(mode);
                    Self::load_configured_theme(
                        &mut self.editor,
                        &config,
                        &mut self.terminal,
                        self.theme_mode,
                    );
                    true
                } else {
                    false
                }
            }
            #[cfg(windows)]
            TerminalEvent::Resize(width, height) => {
                self.terminal
                    .resize(Rect::new(0, 0, width, height))
                    .expect("Unable to resize terminal");

                let area = self.terminal.size();

                self.compositor.resize(area);

                self.compositor
                    .handle_event(&Event::Resize(width, height), &mut cx)
            }
            #[cfg(windows)]
            // Ignore keyboard release events.
            crossterm::event::Event::Key(crossterm::event::KeyEvent {
                kind: crossterm::event::KeyEventKind::Release,
                ..
            }) => false,
            #[cfg(not(windows))]
            event if event.is_escape() => false,
            event => self.compositor.handle_event(&event.into(), &mut cx),
        };

        if should_redraw && !self.editor.should_close() {
            self.render().await;
        }
    }

    #[allow(clippy::too_many_lines, clippy::unused_async)]
    #[expect(clippy::missing_panics_doc, clippy::future_not_send)]
    pub async fn handle_language_server_message(
        &mut self,
        language_server_id: LanguageServerId,
        message: Message,
    ) {
        let application = self;

        macro_rules! language_server {
            ($id:expr) => {
                match application.editor.language_server_by_id($id) {
                    Some(language_server) => language_server,
                    None => {
                        std::hint::cold_path();
                        warn!(
                            "can't find language server with id `{}`",
                            language_server_id
                        );
                        return;
                    }
                }
            };
        }

        {
            let language_server = language_server!(language_server_id);

            if stdx::hint::unlikely(!language_server.is_initialized()) {
                match message {
                    Message::Response {
                        id,
                        method: RequestMethod::Initialize,
                        result: kind,
                    } => match kind {
                        ResultOrError::Result {
                            result: Some(Results::Initialize(result)),
                        } => {
                            debug_assert!(!language_server.is_initialized());

                            language_server.notify(Notification::new::<InitializedNotification>());

                            let capabilities = result.capabilities;
                            let offset_encoding =
                                capabilities.position_encoding.unwrap_or_default();

                            language_server.set_capabilities(capabilities);
                            language_server.set_offset_encoding(offset_encoding);

                            language_server.set_as_initialized();

                            // TODO:
                            // - `didOpen` for all docs (currently an event); can do here now.

                            // Trigger a `workspace/didChangeConfiguration` notification after initialization.
                            //
                            // This might not be required by the spec, but Neovim does this as well; it's
                            // probably a good idea for compatibility.
                            if let Some(config) = language_server.config() {
                                language_server.did_change_configuration(config.clone());
                            }

                            // TODO:
                            // Some events take longer than others (like workspace diagnostics)
                            // and can block other events from processing (like document symbols).
                            //
                            // Might be worth to handle more things here that can be done quickly, and then leave
                            // other, longer things to the event system? This would mean we can curate the quickest
                            // feedback for the user.
                            helix_event::dispatch(LanguageServerInitialized {
                                editor: &mut application.editor,
                                server_id: language_server_id,
                            });
                        }
                        ResultOrError::Error { error } => todo!(),

                        // WHY: Server must return `InitializeResult` as a response to `Initialize`.
                        ResultOrError::Result { result: _ } => unreachable!(),
                    },
                    Message::Response {
                        id,
                        method,
                        result: ResultOrError::Error { error },
                    } => {
                        // TODO:
                        // Currently `Error` does not include `data; this could
                        // provide a `retry` here:
                        //
                        // (1) show the message provided by the ResponseError to the user
                        // (2) user selects retry or cancel
                        // (3) if user selected retry the initialize method is sent again.
                    }
                    Message::Notification {
                        method: NotificationMethod::WindowShowMessage,
                        params,
                    } => {}
                    Message::Notification {
                        method: NotificationMethod::WindowLogMessage,
                        params,
                    } => {}
                    Message::Notification {
                        method: NotificationMethod::TelemetryEvent,
                        params,
                    } => {}
                    Message::Request {
                        id,
                        method: RequestMethod::WindowShowMessageRequest,
                        params,
                    } => {}
                    Message::Notification {
                        method: NotificationMethod::Progress,
                        params,
                    } => {}

                    _ => {
                        // TODO:
                        // LSP spec states that only the above messages can be sent
                        // by the server while not initialized; do nothing?
                        //
                        // If server sends request that it shouldn't, might also need
                        // to respond so that the JSON-RPC protocol is adhered to.
                    }
                }

                return;
            }

            // QUESTION: Is this even useful? This could be tricky to check for
            // as no more messages should come here to even check if this it
            // has exited.
            if stdx::hint::unlikely(language_server.has_exited()) {
                let status = format!("Language server exited: {}", language_server.name());
                application.editor.set_status(status);

                // LSPs may produce diagnostics for files that haven't been opened in helix,
                // we need to clear those and remove the entries from the list if this leads to
                // an empty diagnostic list for said files
                for diags in application.editor.diagnostics.values_mut() {
                    diags.retain(|(_, provider)| {
                        provider.language_server_id() != Some(language_server_id)
                    });
                }

                application
                    .editor
                    .diagnostics
                    .retain(|_, diags| !diags.is_empty());

                // Clear any diagnostics for documents with this server open.
                for doc in application.editor.documents_mut() {
                    doc.clear_diagnostics_for_language_server(language_server_id);
                }

                helix_event::dispatch(LanguageServerExited {
                    id: language_server_id,
                    editor: &mut application.editor,
                });

                // Remove the language server from the registry.
                application
                    .editor
                    .language_servers
                    .remove_by_id(language_server_id);

                return;
            }
        }

        // TODO: Order by most frequent.
        match message {
            Message::Notification {
                method: NotificationMethod::Progress,
                params: Some(Params::Progress(ProgressParams { token, value })),
            } if let Some(editor_view) = application.compositor.find::<ui::EditorView>() => {
                // TODO: Refactor this so that it's not horrendous.

                let mut print = |title: Option<&String>,
                                 message: Option<&String>,
                                 percentage: Option<u32>| {
                    if application.editor.config().lsp.display_progress_messages {
                        let title = title
                            .or_else(|| application.lsp_progress.title(language_server_id, &token));

                        if title.is_some() || percentage.is_some() || message.is_some() {
                            let mut status =
                                format!("{}: ", language_server!(language_server_id).name());

                            if let Some(percentage) = percentage {
                                write!(status, "{percentage:>2}% ").unwrap();
                            }

                            if let Some(title) = title {
                                status.push_str(title);
                            }

                            if title.is_some() && message.is_some() {
                                status.push_str(" ⋅ ");
                            }

                            if let Some(message) = message {
                                status.push_str(message);
                            }

                            application.editor.set_status(status);
                        }
                    }
                };

                if let Ok(begin) = sonic_rs::from_value::<WorkDoneProgressBegin>(&value) {
                    print(Some(&begin.title), begin.message.as_ref(), begin.percentage);
                    application
                        .lsp_progress
                        .begin(language_server_id, token.clone(), begin);
                } else if let Ok(report) = sonic_rs::from_value::<WorkDoneProgressReport>(&value) {
                    print(None, report.message.as_ref(), report.percentage);
                    application
                        .lsp_progress
                        .update(language_server_id, token.clone(), report);
                } else if let Ok(WorkDoneProgressEnd { message }) =
                    sonic_rs::from_value::<WorkDoneProgressEnd>(&value)
                {
                    if message.is_some() {
                        print(None, message.as_ref(), None);
                    }

                    application
                        .lsp_progress
                        .end_progress(language_server_id, &token);

                    if !application.lsp_progress.is_progressing(language_server_id) {
                        editor_view
                            .spinners_mut()
                            .get_or_create(language_server_id)
                            .stop();

                        handlers::diagnostics::request_all_document_diagnostics_for_language_server(
                            &mut application.editor,
                            language_server_id,
                        );
                    }

                    application.editor.clear_status();

                    // We want to render to clear any leftover spinners or messages.
                } else {
                    // TODO: If not work, do what?
                }
            }
            // CHECK:
            Message::Notification {
                method: NotificationMethod::Progress,
                params: _,
            } => {
                // Do nothing.
            }
            Message::Notification {
                method: NotificationMethod::TextDocumentPublishDiagnostics,
                params: Some(Params::PublishDiagnostics(params)),
            } => {
                let uri = match Uri::try_from(params.uri) {
                    Ok(uri) => uri,
                    Err(err) => {
                        std::hint::cold_path();
                        error!("{err}");
                        return;
                    }
                };

                let language_server = language_server!(language_server_id);

                if !language_server.is_initialized() {
                    std::hint::cold_path();
                    error!("Discarding publishDiagnostic notification sent by an uninitialized server: {}", language_server.name());
                    return;
                }

                let provider = helix_core::diagnostic::DiagnosticProvider::Lsp {
                    server_id: language_server_id,
                    identifier: None,
                };

                application.editor.handle_lsp_diagnostics(
                    &provider,
                    uri,
                    params.version,
                    params.diagnostics,
                );
            }
            Message::Notification {
                method: NotificationMethod::WindowShowMessage,
                params: Some(Params::ShowMessage(params)),
            } => {
                application.handle_show_message(params.kind, params.message);
            }
            Message::Notification {
                method: NotificationMethod::WindowLogMessage,
                params,
            } => {
                info!("window/logMessage: {params:?}");
            }
            Message::Request {
                id,
                method: RequestMethod::WindowWorkDoneProgressCreate,
                params: Some(Params::WorkDoneProgressCreate(params)),
            } => {
                application
                    .lsp_progress
                    .create(language_server_id, params.token);

                let editor_view = application
                    .compositor
                    .find::<ui::EditorView>()
                    .expect("expected at least one EditorView");

                let spinner = editor_view.spinners_mut().get_or_create(language_server_id);

                if spinner.is_stopped() {
                    spinner.start();
                }

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send reply to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceApplyEdit,
                params: Some(Params::ApplyWorkspaceEdit(params)),
            } => {
                // TODO: Need to see if this is still needed after all the changes.
                // The savepoints of a previewed completion would later undo the edit
                // without telling the server.
                if let Some(editor_view) = application.compositor.find::<ui::EditorView>() {
                    editor_view.clear_completion(&mut application.editor);
                }

                let language_server = language_server!(language_server_id);
                let offset_encoding = language_server.offset_encoding();

                let edit = application
                    .editor
                    .apply_workspace_edit(offset_encoding, &params.edit);

                let result = ApplyWorkspaceEditResult {
                    applied: edit.is_ok(),
                    failure_reason: edit.as_ref().err().map(|err| err.kind.to_string()),
                    failed_change: edit.as_ref().err().map(|err| err.failed_change_idx as u32),
                };

                let response = Response::result(id.clone(), result);

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send reply to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceWorkspaceFolders,
                params: None,
            } => {
                let language_server = language_server!(language_server_id);

                // If empty return None?
                let result = language_server.workspace_folders();
                let response = Response::result(id.clone(), WorkspaceFoldersResult(Some(result)));

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceConfiguration,
                params: Some(Params::Configuration(params)),
            } => {
                let language_server = language_server!(language_server_id);

                let result: Vec<_> = params
                    .items
                    .iter()
                    .map(|item| {
                        let mut config = language_server.config()?;

                        if let Some(section) = item.section.as_ref() {
                            // TRICKY:
                            // For some reason some LSPs send an empty string.
                            //
                            // See: `vscode-eslint-language-server`.
                            if !section.is_empty() {
                                for part in section.split('.') {
                                    config = config.get(part)?;
                                }
                            }
                        }
                        Some(config)
                    })
                    .map(|v| v.map_or_else(sonic_rs::Value::new, Clone::clone))
                    .collect();

                let response = Response::result(id.clone(), WorkspaceConfigurationResult(result));

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send reply to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::ClientRegisterCapability,
                params: Some(Params::Registration(params)),
            } => {
                if let Some(language_server) = application
                    .editor
                    .language_servers
                    .get_by_id(language_server_id)
                {
                    for registration in params.registrations {
                        match registration.method.as_str() {
                            method if method == <DidChangeWatchedFilesNotification as lsp::types::notification::Notification>::METHOD.as_str() => {
                                let Some(options) = registration.register_options else {
                                    continue;
                                };

                                match sonic_rs::from_value(&options) {
                                    Ok(options) => application
                                        .editor
                                        .language_servers
                                        .file_event_handler
                                        .register(
                                            language_server.id(),
                                            Arc::downgrade(&language_server),
                                            registration.id,
                                            options,
                                        ),
                                    Err(err) => {
                                        std::hint::cold_path();
                                        warn!("Failed to deserialize DidChangeWatchedFilesRegistrationOptions: {err}");
                                    }
                                }
                            }
                            _ => {
                                std::hint::cold_path();
                                // TODO: Make sure this us handled.
                                // Language Servers based on the `vscode-languageserver-node` library often send
                                // `client/registerCapability` even though we do not enable dynamic registration
                                // for most capabilities. We should send a `MethodNotFound` JSON-RPC error in this
                                // case but that rejects the registration promise in the server which causes an
                                // exit. So we work around this by ignoring the request and sending back an OK
                                // response.
                                warn!("Ignoring a `client/registerCapability` request because dynamic capability registration is not enabled. Please report this upstream to the language server");
                            }
                        }
                    }
                }

                let language_server = language_server!(language_server_id);

                if let Err(err) = language_server.respond(Response::null(id.clone())) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::ClientUnregisterCapability,
                params: Some(Params::Unregistration(params)),
            } => {
                for unregistration in params.unregisterations {
                    match unregistration.method.as_str() {
                        method if method == <DidChangeWatchedFilesNotification as lsp::types::notification::Notification>::METHOD.as_str() => {
                            application.editor
                                .language_servers
                                .file_event_handler
                                .unregister(language_server_id, unregistration.id);
                        }
                        _ => {
                            std::hint::cold_path();
                            warn!(
                                "Received unregistration request for unsupported method: {}",
                                unregistration.method
                            );
                        }
                    }
                }

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WindowShowDocument,
                params: Some(Params::ShowDocument(params)),
            } => {
                let language_server = language_server!(language_server_id);
                let offset_encoding = language_server.offset_encoding();

                let result = application.handle_show_document(params, offset_encoding);
                let response = Response::result(id.clone(), result);

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceDiagnosticRefresh,
                params: None,
            } => {
                handlers::diagnostics::request_all_document_diagnostics_for_language_server(
                    &mut application.editor,
                    language_server_id,
                );

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceSemanticTokensRefresh,
                params: None,
            } => {
                // NOTE: `helix` does not use semantic tokens
                // for highlighting; we use Tree-sitter; this
                // is only for making sure we respond to all
                // requests.

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceInlayHintRefresh,
                params: None,
            } => {
                // TODO:

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceInlineValueRefresh,
                params: None,
            } => {
                // TODO: @since 3.17.0

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceFoldingRangeRefresh,
                params: None,
            } => {
                // TODO: @since 3.18.0

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceTextDocumentContentRefresh,
                params: Some(Params::TextDocumentContentRefresh(params)),
            } => {
                // TODO: @since 3.18.0

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WorkspaceCodeLensRefresh,
                params: None,
            } => {
                // TODO: Implement when implementing CodeLens.

                let language_server = language_server!(language_server_id);

                let response = Response::null(id.clone());

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send response to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Request {
                id,
                method: RequestMethod::WindowShowMessageRequest,
                params: Some(Params::ShowMessageRequest(params)),
            } => {
                if let Some(actions) = params.actions.filter(|a| !a.is_empty()) {
                    let select = ui::Select::new(
                        params.message,
                        actions,
                        (),
                        move |editor, action, event| {
                            let result = match event {
                                ui::PromptEvent::Update => return,
                                ui::PromptEvent::Validate => Some(action.clone()),
                                ui::PromptEvent::Abort => None,
                            };

                            if let Some(language_server) =
                                editor.language_server_by_id(language_server_id)
                            {
                                let response = Response::result(id.clone(), result);

                                if let Err(err) = language_server.respond(response) {
                                    std::hint::cold_path();
                                    error!(
                                        "Failed to send reply to server '{}' request {id}: {err}",
                                        language_server.name()
                                    );
                                }
                            }
                        },
                    );

                    application
                        .compositor
                        .replace_or_push("lsp-show-message-request", select);

                    // TODO: Examine the old logic for this.
                    // WARN: Avoid sending a reply.
                    //
                    // The `Select` callback above sends the reply.
                    // return;
                } else {
                    application.handle_show_message(params.kind, params.message);

                    let language_server = language_server!(language_server_id);

                    let response = Response::null(id.clone());

                    if let Err(err) = language_server.respond(response) {
                        std::hint::cold_path();
                        error!(
                            "Failed to send response to server '{}' request {id}: {err}",
                            language_server.name()
                        );
                    }
                }
            }
            Message::Response { id, method, result } => {}

            Message::Response {
                id: _,
                method: RequestMethod::Shutdown,
                result,
            } => {
                std::hint::cold_path();

                let language_server = language_server!(language_server_id);
                language_server.notify(Notification::new::<ExitNotification>());
                // TODO: set connection to exited.

                let status = format!("Language server exited: {}", language_server.name());
                application.editor.set_status(status);

                // LSPs may produce diagnostics for files that haven't been opened in helix,
                // we need to clear those and remove the entries from the list if this leads to
                // an empty diagnostic list for said files
                for diagnostics in application.editor.diagnostics.values_mut() {
                    diagnostics.retain(|(_, provider)| {
                        provider.language_server_id() != Some(language_server_id)
                    });
                }

                application
                    .editor
                    .diagnostics
                    .retain(|_, diags| !diags.is_empty());

                // Clear any diagnostics for documents with this server open.
                for doc in application.editor.documents_mut() {
                    doc.clear_diagnostics_for_language_server(language_server_id);
                }

                // TODO:
                // - Clean up editor state (diagnostics, symbols, etc.).

                // TODO: Much of the code run in the event could be moved here.
                helix_event::dispatch(LanguageServerExited {
                    id: language_server_id,
                    editor: &mut application.editor,
                });

                // Remove the language server from the registry.
                application
                    .editor
                    .language_servers
                    .remove_by_id(language_server_id);
            }

            // -------------------------Unhandled-------------------------------
            Message::Request {
                id,
                method,
                params: _,
            } => {
                std::hint::cold_path();

                let language_server = language_server!(language_server_id);

                let response = Response::error(
                    id.clone(),
                    jsonrpc::Error {
                        code: ErrorCode::MethodNotFound,
                        message: format!("Method not found: {method}"),
                        data: None,
                    },
                );

                if let Err(err) = language_server.respond(response) {
                    std::hint::cold_path();
                    error!(
                        "Failed to send reply to server '{}' request {id}: {err}",
                        language_server.name()
                    );
                }
            }
            Message::Notification {
                method: _,
                params: _,
            } => {
                std::hint::cold_path();
                // Unhandled notification.
            }
        }
    }

    fn handle_show_message(&mut self, message_type: MessageType, message: String) {
        let application = self;
        if application.config.load().editor.lsp.display_messages {
            match message_type {
                MessageType::Error => application.editor.set_error(message),
                MessageType::Warning => application.editor.set_warning(message),
                _ => application.editor.set_status(message),
            }
        }
    }

    fn handle_show_document(
        &mut self,
        params: ShowDocumentParams,
        offset_encoding: lsp::OffsetEncoding,
    ) -> ShowDocumentResult {
        if let ShowDocumentParams {
            external: Some(true),
            uri,
            ..
        } = params
        {
            self.jobs.callback(crate::open_external_url_callback(uri));
            return ShowDocumentResult { success: true };
        }

        let ShowDocumentParams {
            uri,
            selection,
            take_focus,
            ..
        } = params;

        let uri = match Uri::try_from(uri) {
            Ok(uri) => uri,
            Err(err) => {
                error!("{err}");
                return ShowDocumentResult { success: false };
            }
        };

        // If `Uri` gets another variant other than `Path` this may not be valid.
        let path = uri.as_path().expect("URIs are valid paths");

        // Determine the focus strategy based on the current UI state and LSP request:
        // 1. If there is no pop-up overlay, jump directly (Replace).
        // 2. If there is a pop-up overlay, unless the LSP forces take_focus, only load in the background (Load) to prevent interruption of input.
        // Note: We assume layer_count() == 1 means only the EditorView is present (no popups/overlays).
        let action = if self.compositor.layer_count() == 1 {
            helix_view::editor::Action::Replace
        } else {
            match take_focus {
                Some(true) => helix_view::editor::Action::Replace,
                _ => helix_view::editor::Action::Load,
            }
        };

        let doc_id = match self.editor.open(path, action) {
            Ok(id) => id,
            Err(err) => {
                error!("failed to open path: {uri:?}: {err:?}");
                return ShowDocumentResult { success: false };
            }
        };

        let doc = doc_mut!(self.editor, &doc_id);
        if let Some(range) = selection {
            // TODO: convert inside server
            if let Some(new_range) = lsp_range_to_range(doc.text(), range, offset_encoding) {
                let view = view_mut!(self.editor);

                // we flip the range so that the cursor sits on the start of the symbol
                // (for example start of the function).
                doc.set_selection(view.id, Selection::single(new_range.head, new_range.anchor));
                if action.align_view(view, doc.id()) {
                    align_view(doc, view, Align::Center);
                }
            } else {
                warn!("lsp position out of bounds - {:?}", range);
            }
        }

        ShowDocumentResult { success: true }
    }

    fn restore_term(&mut self) -> std::io::Result<()> {
        use helix_view::graphics::CursorKind;
        self.terminal
            .backend_mut()
            .show_cursor(CursorKind::Block)
            .ok();
        self.terminal.restore()
    }

    #[cfg(all(not(feature = "integration"), not(windows)))]
    pub fn event_stream(&self) -> impl Stream<Item = std::io::Result<TerminalEvent>> + Unpin {
        use termina::{escape::csi, Terminal as _};
        let reader = self.terminal.backend().terminal().event_reader();
        termina::EventStream::new(reader, |event| {
            // Accept either non-escape sequences or theme mode updates.
            !event.is_escape()
                || matches!(
                    event,
                    termina::Event::Csi(csi::Csi::Mode(csi::Mode::ReportTheme(_)))
                )
        })
    }

    #[cfg(all(not(feature = "integration"), windows))]
    pub fn event_stream(&self) -> impl Stream<Item = std::io::Result<TerminalEvent>> + Unpin {
        crossterm::event::EventStream::new()
    }

    #[cfg(feature = "integration")]
    pub fn event_stream(&self) -> impl Stream<Item = std::io::Result<TerminalEvent>> + Unpin {
        use std::{
            pin::Pin,
            task::{Context, Poll},
        };

        /// A dummy stream that never polls as ready.
        pub struct DummyEventStream;

        impl Stream for DummyEventStream {
            type Item = std::io::Result<TerminalEvent>;

            fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
                Poll::Pending
            }
        }

        DummyEventStream
    }

    pub async fn run<S>(&mut self, input_stream: &mut S) -> Result<i32, Error>
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        self.terminal.claim()?;

        self.event_loop(input_stream).await;

        let close_errs = self.close().await;

        self.restore_term()?;

        for err in close_errs {
            self.editor.exit_code = 1;
            eprintln!("Error: {}", err);
        }

        Ok(self.editor.exit_code)
    }

    pub async fn close(&mut self) -> Vec<anyhow::Error> {
        let application = self;
        // NOTE:
        // We intentionally do not return early for errors because we
        // want to try to run as much cleanup as we can, regardless of
        // errors along the way.
        let mut errs = Vec::new();

        if let Err(err) = application
            .jobs
            .finish(&mut application.editor, Some(&mut application.compositor))
            .await
        {
            error!("Error executing job: {}", err);
            errs.push(err);
        };

        if let Err(err) = application.editor.flush_writes().await {
            error!("Error writing: {}", err);
            errs.push(err);
        }

        application.editor.close_language_servers(None).await;

        errs
    }
}

impl ui::menu::Item for MessageActionItem {
    type Data = ();
    fn format(&self, _data: &Self::Data) -> tui::widgets::Row<'_> {
        self.title.as_str().into()
    }
}
