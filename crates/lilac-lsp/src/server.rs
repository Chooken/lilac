//! Server state: documents, compile loop, and diagnostics publishing.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lilac_driver::{Planted, Target};
use lilac_manifest::{Manifest, Overrides, Settings};
use lilac_module::ParsedFiles;
use lilac_span::hash::{HashMap, HashSet};
use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::{
    Diagnostic as LspDiagnostic, DidChangeConfigurationParams, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    PublishDiagnosticsParams, Url,
};

use crate::changing::{
    self, known_of, AcceptJob, Code, Extract, ExtractJob, FileChange, NewText, Way,
};
use crate::compile::{self, Job, Old, Order, Outcome, Worker};
use crate::documents::{Document, Documents, Edit};
use crate::index::Retained;
use crate::manifest::{self, ManifestFile};
use crate::roots::{self, canonical_file_uri};
use crate::trees::Trees;
use crate::trying::{TryJob, TryResult, TryWorker, Wanted};

/// Quiet time after the last change before recompiling. Requests (hover,
/// tokens) do not extend it.
const DEBOUNCE: Duration = Duration::from_millis(200);

/// JSON-RPC code for an unknown method.
const METHOD_NOT_FOUND: i32 = -32601;

/// LSP code for a request the server understood but refuses (a rename of a
/// hook).
const REQUEST_FAILED: i32 = -32803;
/// JSON-RPC: the server failed (a request handler panicked).
const INTERNAL_ERROR: i32 = -32603;
/// LSP: the client cancelled the request.
const REQUEST_CANCELLED: i32 = -32800;

/// A request result as JSON (`null` for `None`).
macro_rules! value {
    ($result:expr $(,)?) => {
        $result
            .and_then(|result| serde_json::to_value(result).ok())
            .unwrap_or(serde_json::Value::Null)
    };
}

/// A request's params, or an early `null` reply when they are malformed.
macro_rules! params {
    ($request:expr, $ty:ty) => {
        match serde_json::from_value::<$ty>($request.params.clone()) {
            Ok(params) => params,
            Err(_) => return Some(Ok(serde_json::Value::Null)),
        }
    };
}

/// Why a request is not answered right away (see [`Server::parked`]).
enum Wait {
    /// A compile of the current text is due or running.
    Compile,
    /// No compile is coming.
    Never,
}

/// The settings the editor can change while the server runs.
pub(crate) struct EditorSettings {
    /// Each entry in `lilac.libraries` replaces the manifest's library of its name.
    libraries: Vec<(String, PathBuf)>,
    /// Whether to show `lilac report copies` in the editor.
    pub(crate) copy_hints: bool,
}

/// Language-server state.
pub struct Server {
    connection: Connection,
    documents: Documents,
    /// The workspace folder (holds `lilac.toml`).
    workspace: Option<PathBuf>,
    pub(crate) editor: EditorSettings,
    /// The workspace's `lilac.toml` as last read (`None` without one).
    manifest: Option<ManifestFile>,
    /// The last manifest that was TOML Lilac reads: a syntax error
    /// (`E075`) keeps its settings.
    good_manifest: Option<Manifest>,
    /// The settings every session gets: `editor.libraries` over
    /// `good_manifest`.
    settings: Settings,
    /// The project root: the manifest's `project.root`, else the
    /// workspace folder.
    root: Option<PathBuf>,
    /// Whether the user was told `lilac.json` is no longer read.
    warned_json: bool,
    /// Whether the client accepts `workspace/semanticTokens/refresh`.
    refresh_tokens: bool,
    /// Id of the next server-to-client request.
    next_request: i32,
    /// When to recompile: [`DEBOUNCE`] after the last change, `None` when
    /// no compile is due.
    deadline: Option<Instant>,
    /// Counts changes; a compile is current when it saw the latest.
    generation: u64,
    /// The generation before the client changed anything.
    first_generation: u64,
    /// The cancel token of the compile on the worker (`None` when it is
    /// idle). One compile runs at a time: when the next is due, the running
    /// one is cancelled, and the next starts once it has stopped.
    running: Option<Arc<AtomicBool>>,
    /// The compile thread.
    worker: Worker,
    /// Tries functions. It starts with the first `lilac/try`.
    tries: Option<TryWorker>,
    /// Set by whoever wants the server to end now: messages that still wait are
    /// left.
    closing: Arc<AtomicBool>,
    /// Called once much was freed.
    tidy: fn(),
    /// The generation whose compiler panic the user was told about; cleared
    /// by the next compile that finishes, so a run of failing compiles says
    /// it once.
    reported_panic: Option<u64>,
    published: HashMap<Url, Published>,
    shutdown: bool,
    /// Retained project compile (project mode).
    project: Option<Retained>,
    /// Compiles of open files the project does not reach, by canonical URI
    /// (files of one unit share a compile).
    per_file: HashMap<Url, Arc<Retained>>,
    /// The generation of the analysis the server holds (`None` before the
    /// first compile finishes).
    compiled: Option<u64>,
    /// The version of each open document the installed compile saw (a
    /// document opened since is missing: the compile read its file).
    compiled_versions: HashMap<Url, i32>,
    /// Requests waiting for a compile, oldest first: completions after a
    /// `.` wait for one of the current text
    /// ([`crate::complete::needs_current_compile`]), and `lilac/lir`
    /// requests for one that kept its IR stages.
    parked: Vec<Request>,
    /// Whether compiles keep their IR stages, and whether the one held did.
    ir_view: IrView,
    /// What `lilac/tree` was asked for.
    trees: Trees,
    /// The syntax trees of the files, which every compile of theirs shares.
    parsed: ParsedFiles,
    options: Options,
}

/// What a client asks for when it starts the server (`initializationOptions`),
/// beside the settings that can change later.
#[derive(Clone, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct Options {
    /// Where `{ bundled = true }` libraries are.
    pub bundled: Option<PathBuf>,
    /// Whether to send `lilac/checked` after each compile.
    pub report_checks: bool,
    /// Whether checks keep what `lilac/meaning` and its questions are answered from.
    pub keep_meaning: bool,
    /// Whether to publish the faded hints of an editor ([`crate::hints`]) too.
    pub sends_hints: bool,
    /// Whether the client asks for the edits of a code action once somebody picked it.
    pub resolves_actions: bool,
    /// For tests ([`lilac_driver::Config::planted`]).
    pub planted: Option<(Planted, String)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            bundled: manifest::bundled_dir(),
            report_checks: false,
            keep_meaning: false,
            sends_hints: true,
            resolves_actions: false,
            planted: None,
        }
    }
}

/// The IR view's state: compiles keep their IR stages
/// ([`Job::capture_lir`]) once the client has sent a `lilac/lir` request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IrView {
    /// The client never asked: no compile keeps its stages.
    Unused,
    /// Compiles keep their stages, but the one held did not (it started
    /// before the first request): `lilac/lir` waits for one that did.
    Waiting,
    /// The compile held kept its stages.
    Held,
}

/// What was said of a file, and of which version of its text.
type Published = (Vec<LspDiagnostic>, Option<i32>);

/// The questions of [`crate::meaning`].
const MEANING: [&str; 7] = [
    "lilac/meaning",
    "lilac/values",
    "lilac/membersOf",
    "lilac/fits",
    "lilac/slots",
    "lilac/uses",
    "lilac/flow",
];

impl Server {
    /// New server over `connection` for `workspace` (project mode) or `None`,
    /// with the `lilac.libraries` setting `setting_libraries` (over the
    /// manifest's libraries). With `refresh_tokens`, the client is asked to
    /// re-request semantic tokens after every compile.
    #[must_use]
    pub fn new(
        connection: Connection,
        workspace: Option<PathBuf>,
        setting_libraries: Vec<(String, PathBuf)>,
        refresh_tokens: bool,
    ) -> Self {
        let options = Options::default();
        Self::with_options(
            connection,
            workspace,
            setting_libraries,
            refresh_tokens,
            options,
        )
    }

    /// [`Server::new`] for a client that asked for `options`.
    #[must_use]
    pub fn with_options(
        connection: Connection,
        workspace: Option<PathBuf>,
        setting_libraries: Vec<(String, PathBuf)>,
        refresh_tokens: bool,
        options: Options,
    ) -> Self {
        let mut server = Self {
            connection,
            documents: Documents::new(),
            workspace,
            editor: EditorSettings {
                libraries: setting_libraries,
                copy_hints: false,
            },
            manifest: None,
            good_manifest: None,
            settings: Settings::default(),
            root: None,
            warned_json: false,
            refresh_tokens,
            next_request: 0,
            deadline: None,
            generation: 0,
            first_generation: 0,
            running: None,
            worker: compile::spawn_worker(),
            tries: None,
            closing: Arc::new(AtomicBool::new(false)),
            tidy: || {},
            reported_panic: None,
            published: HashMap::default(),
            shutdown: false,
            project: None,
            per_file: HashMap::default(),
            compiled: None,
            compiled_versions: HashMap::default(),
            parked: Vec::new(),
            ir_view: IrView::Unused,
            trees: Trees::default(),
            parsed: ParsedFiles::default(),
            options,
        };
        server.read_manifest();
        // Show the manifest's errors before any document opens.
        if server.manifest.is_some() {
            server.touch();
        }
        server.first_generation = server.generation;
        server
    }

    /// Re-reads the workspace's `lilac.toml` from disk, then the settings.
    /// A workspace with only a `lilac.json` is told once that it is no
    /// longer read.
    fn read_manifest(&mut self) {
        self.manifest = self
            .workspace
            .as_deref()
            .and_then(|workspace| manifest::read(workspace, self.options.bundled.as_deref()));
        match &self.manifest {
            Some(file) => {
                if let Some(manifest) = &file.manifest {
                    self.good_manifest = Some(manifest.clone());
                }
            }
            None => self.good_manifest = None,
        }
        let json = self
            .workspace
            .as_deref()
            .is_some_and(|workspace| workspace.join("lilac.json").is_file());
        if json && self.manifest.is_none() && !self.warned_json {
            self.warned_json = true;
            self.show_message(
                lsp_types::MessageType::WARNING,
                "Lilac no longer reads lilac.json: move its `root` and `libraries` into a \
                 lilac.toml (`lilac init` writes one).",
            );
        }
        self.configure();
    }

    /// Resolves the settings: the `lilac.libraries` setting over the last
    /// good manifest, whose `project.root` is the project root.
    fn configure(&mut self) {
        let overrides = Overrides {
            libraries: self.editor.libraries.clone(),
            ..Overrides::default()
        };
        self.settings = Settings::resolve(self.good_manifest.as_ref(), &overrides, Target::host());
        self.root = self
            .settings
            .root
            .clone()
            .or_else(|| self.workspace.clone());
    }

    /// Asks the client to report changes to `.lilac` files and
    /// `lilac.toml` (`workspace/didChangeWatchedFiles`), for a client that
    /// supports registering watchers.
    pub fn watch_files(&mut self) {
        self.next_request += 1;
        let _ = self.connection.sender.send(Message::Request(Request {
            id: format!("lilac-watch-{}", self.next_request).into(),
            method: "client/registerCapability".to_owned(),
            params: serde_json::json!({
                "registrations": [{
                    "id": "lilac-watched-files",
                    "method": "workspace/didChangeWatchedFiles",
                    "registerOptions": {
                        "watchers": [
                            { "globPattern": "**/*.lilac" },
                            { "globPattern": "**/lilac.toml" },
                        ],
                    },
                }],
            }),
        }));
    }

    /// Runs until the client sends `exit`.
    ///
    /// Returns `Ok(())` when `exit` follows `shutdown`, and an error when
    /// `exit` arrives first (the client violated the protocol).
    pub fn main_loop(&mut self) -> Result<(), Box<dyn Error + Send + Sync>> {
        loop {
            if self.closing.load(Ordering::Relaxed) {
                return Ok(());
            }
            // A deadline, not a timeout per receive: a stream of requests
            // must not keep postponing the compile. Requests are answered
            // from the last compile while the worker runs the next.
            // A compile that is stopping after its cancel ends the wait.
            let due = match (self.deadline, &self.running) {
                (Some(_), Some(running)) if running.load(Ordering::Relaxed) => {
                    crossbeam_channel::never()
                }
                (Some(deadline), _) => crossbeam_channel::at(deadline),
                (None, _) => crossbeam_channel::never(),
            };
            let never = crossbeam_channel::never();
            let tried = self.tries.as_ref().map_or(&never, |tries| &tries.results);
            let message = crossbeam_channel::select! {
                recv(self.connection.receiver) -> message => match message {
                    Ok(message) => message,
                    Err(_) => return Ok(()),
                },
                recv(self.worker.results) -> result => {
                    if let Ok((generation, compiled)) = result {
                        self.finish_compile(generation, compiled);
                    }
                    continue;
                }
                recv(tried) -> result => {
                    if let Ok((id, result)) = result {
                        self.end_try(id, result);
                    }
                    continue;
                }
                recv(due) -> _ => {
                    self.compile_due();
                    continue;
                }
            };
            match message {
                Message::Request(request) => self.handle_request(request)?,
                Message::Notification(notification) => {
                    if notification.method == "exit" {
                        return if self.shutdown {
                            Ok(())
                        } else {
                            Err("exit received before shutdown".into())
                        };
                    }
                    self.handle_notification(notification);
                }
                Message::Response(_) => {}
            }
        }
    }

    /// Has [`Server::main_loop`] end once `closing` is set, and calls `tidy`, on another thread, after
    /// something large was freed: a program that goes on for hours wants that memory back.
    pub fn close_with(&mut self, closing: Arc<AtomicBool>, tidy: fn()) {
        self.closing = closing;
        self.tidy = tidy;
    }

    /// Tells the client of a panic outside a compile and outside a request, after
    /// which [`Server::main_loop`] can go on with what it held.
    pub fn report_panic(&self, panic: &str) {
        self.show_error(&format!(
            "The Lilac language server hit an internal error; its answers may be stale. {panic}"
        ));
    }

    /// Ends the compile thread, and the compile that runs.
    pub fn stop(self) {
        if let Some(running) = &self.running {
            running.store(true, Ordering::Relaxed);
        }
        self.worker.stop();
        if let Some(tries) = self.tries {
            tries.stop();
        }
    }

    fn handle_request(&mut self, request: Request) -> Result<(), Box<dyn Error + Send + Sync>> {
        if request.method == "shutdown" {
            self.shutdown = true;
            self.connection
                .sender
                .send(Message::Response(Response::new_ok(
                    request.id,
                    serde_json::Value::Null,
                )))?;
            return Ok(());
        }
        if request.method == "lilac/tree" {
            let result = compile::guarded(|| self.tree_response(&request));
            return self.answer(request, result.map(|tree| Some(Ok(tree))));
        }
        if request.method == "lilac/try" {
            self.start_try(request);
            return Ok(());
        }
        if request.method == "codeAction/resolve" {
            self.start_offer(request);
            return Ok(());
        }
        if matches!(&*request.method, "lilac/change" | "lilac/rename") {
            let result = compile::guarded(|| self.change_response(&request));
            return self.answer(request, result.map(|change| Some(Ok(change))));
        }
        if matches!(&*request.method, "lilac/corrections" | "lilac/layout") {
            let result = compile::guarded(|| self.whole_response(&request));
            return self.answer(request, result.map(|reply| Some(Ok(reply))));
        }
        if request.method == "lilac/extract" {
            let ways = compile::guarded(|| self.extract_ways(&request));
            return self.start_check(request, ways, false);
        }
        if request.method == "lilac/accepts" {
            let ways = compile::guarded(|| self.ways_of_change(&request));
            return self.start_check(request, ways, true);
        }
        if MEANING.contains(&request.method.as_str()) {
            let result = compile::guarded(|| self.meaning_response(&request));
            return self.answer(request, result.map(|found| Some(Ok(found))));
        }
        let wait = self
            .dot_completion(&request)
            .or_else(|| self.lir_wait(&request));
        match wait {
            Some(Wait::Compile) => {
                self.parked.push(request);
                self.compile_now();
                Ok(())
            }
            Some(Wait::Never) => {
                let response = Response::new_ok(request.id, serde_json::Value::Null);
                self.connection.sender.send(Message::Response(response))?;
                Ok(())
            }
            None => self.respond(request),
        }
    }

    /// For a completion after a `.` ([`crate::complete::needs_current_compile`])
    /// asked of text the analysis held has not seen: whether a compile of
    /// it is due or running, or will not come (the last one panicked, so
    /// it gets no answer). `None` for any other request, answered now.
    fn dot_completion(&self, request: &Request) -> Option<Wait> {
        if request.method != "textDocument/completion" || self.compiled == Some(self.generation) {
            return None;
        }
        let params =
            serde_json::from_value::<lsp_types::CompletionParams>(request.params.clone()).ok()?;
        let position = &params.text_document_position;
        let document = self.documents.get(&position.text_document.uri)?;
        if !crate::complete::needs_current_compile(&document.lines(), position.position) {
            return None;
        }
        Some(if self.running.is_some() || self.deadline.is_some() {
            Wait::Compile
        } else {
            Wait::Never
        })
    }

    /// For a `lilac/lir` request while the compile held kept no IR stages
    /// (they are kept only once the client asks): a compile that keeps them
    /// is due or running (the first request turns keeping on and makes one
    /// due now), or none is coming (the last one panicked). `None` when the
    /// stages are held, or for any other request: answered now.
    fn lir_wait(&mut self, request: &Request) -> Option<Wait> {
        if request.method != "lilac/lir" {
            return None;
        }
        match self.ir_view {
            IrView::Held => return None,
            IrView::Waiting => {}
            IrView::Unused => {
                self.ir_view = IrView::Waiting;
                // The compile held, and any running, keep no stages.
                self.deadline = Some(Instant::now());
            }
        }
        Some(if self.running.is_some() || self.deadline.is_some() {
            Wait::Compile
        } else {
            Wait::Never
        })
    }

    /// Starts the due compile now, skipping the debounce (once the running
    /// one, cancelled, has stopped).
    fn compile_now(&mut self) {
        if self.deadline.is_none() {
            return;
        }
        self.deadline = Some(Instant::now());
        self.compile_due();
    }

    /// The due compile's deadline passed: it starts, or, while an older
    /// compile runs, that one is cancelled so it starts when that stops.
    fn compile_due(&mut self) {
        match &self.running {
            Some(running) => running.store(true, Ordering::Relaxed),
            None => self.start_compile(),
        }
    }

    /// Answers `request` from the analysis held.
    fn respond(&self, request: Request) -> Result<(), Box<dyn Error + Send + Sync>> {
        // A handler that panics answers with an internal error, and the
        // server keeps running.
        let result = compile::guarded(|| self.query_response(&request));
        self.answer(request, result)
    }

    /// Sends what a request led to: an answer, no such method, or a panic.
    fn answer(
        &self,
        request: Request,
        result: Result<Option<Result<serde_json::Value, String>>, String>,
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        let response = match result {
            Ok(Some(Ok(value))) => Response::new_ok(request.id, value),
            Ok(Some(Err(message))) => Response::new_err(request.id, REQUEST_FAILED, message),
            Ok(None) => {
                let method = request.method;
                Response::new_err(
                    request.id,
                    METHOD_NOT_FOUND,
                    format!("method not found: {method}"),
                )
            }
            Err(panic) => Response::new_err(
                request.id,
                INTERNAL_ERROR,
                format!("the Lilac language server hit an internal error: {panic}"),
            ),
        };
        self.connection.sender.send(Message::Response(response))?;
        Ok(())
    }

    /// The reply to an editor query (`None` for another method): a result,
    /// `null` when nothing is under the cursor (or the params are malformed),
    /// or a refusal.
    fn query_response(&self, request: &Request) -> Option<Result<serde_json::Value, String>> {
        use lsp_types::{
            DocumentHighlightParams, DocumentSymbolParams, DocumentSymbolResponse,
            GotoDefinitionParams, ReferenceParams, SemanticTokensParams,
            TextDocumentPositionParams, WorkspaceSymbolParams, WorkspaceSymbolResponse,
        };

        use crate::{handlers, navigate};

        let at = |position: &TextDocumentPositionParams| {
            let uri = &position.text_document.uri;
            Some((self.retained_for(uri)?, uri.clone(), position.position))
        };

        let result = match request.method.as_str() {
            "lilac/copyHints" => {
                let doc = params!(request, lsp_types::VersionedTextDocumentIdentifier);
                // Null means keep the last decorations until a fresh analysis.
                let current = self.compiled == Some(self.generation)
                    && self.compiled_versions.get(&doc.uri) == Some(&doc.version);
                let places = if !self.editor.copy_hints {
                    Some(Vec::new())
                } else if current {
                    self.retained_for(&doc.uri)
                        .and_then(|r| handlers::copy_hints(r, &doc.uri))
                } else {
                    None
                };
                value!(places)
            }
            "textDocument/hover" => {
                let params = params!(request, lsp_types::HoverParams);
                value!(at(&params.text_document_position_params).and_then(
                    |(retained, uri, position)| {
                        if self.editor.copy_hints && self.compiled == Some(self.generation) {
                            handlers::copy_hover(retained, &uri, position)
                        } else {
                            handlers::hover(retained, &uri, position)
                        }
                    }
                ))
            }
            "textDocument/definition" => {
                let params = params!(request, GotoDefinitionParams);
                value!(at(&params.text_document_position_params).and_then(
                    |(retained, uri, position)| handlers::definition(retained, &uri, position)
                ))
            }
            "textDocument/typeDefinition" => {
                let params = params!(request, GotoDefinitionParams);
                value!(at(&params.text_document_position_params).and_then(
                    |(retained, uri, position)| navigate::type_definition(retained, &uri, position)
                ))
            }
            "textDocument/references" => {
                let params = params!(request, ReferenceParams);
                value!(
                    at(&params.text_document_position).map(|(retained, uri, position)| {
                        navigate::references(
                            retained,
                            &uri,
                            position,
                            params.context.include_declaration,
                        )
                    })
                )
            }
            "textDocument/documentHighlight" => {
                let params = params!(request, DocumentHighlightParams);
                value!(at(&params.text_document_position_params).map(
                    |(retained, uri, position)| navigate::highlights(retained, &uri, position)
                ))
            }
            "textDocument/documentSymbol" => {
                let params = params!(request, DocumentSymbolParams);
                let uri = &params.text_document.uri;
                value!(self.retained_for(uri).map(|retained| {
                    DocumentSymbolResponse::Nested(navigate::document_symbols(retained, uri))
                }))
            }
            "workspace/symbol" => {
                let params = params!(request, WorkspaceSymbolParams);
                value!(Some(WorkspaceSymbolResponse::Nested(
                    self.workspace_symbols(&params.query),
                )))
            }
            "textDocument/prepareRename" | "textDocument/rename" => {
                return Some(self.rename_response(request));
            }
            "textDocument/semanticTokens/full" => {
                let params = params!(request, SemanticTokensParams);
                let uri = &params.text_document.uri;
                value!(self
                    .retained_for(uri)
                    .map(|retained| handlers::semantic_tokens(retained, uri)),)
            }
            "lilac/lir" => self.lir_response(request),
            _ => return self.editing_response(request),
        };
        Some(Ok(result))
    }

    /// The `textDocument/prepareRename` and `textDocument/rename` replies:
    /// the name's range or the edit, `null` when nothing is under the
    /// cursor, or why the name cannot be renamed.
    fn rename_response(&self, request: &Request) -> Result<serde_json::Value, String> {
        let null = serde_json::Value::Null;
        let refused = |refusal: String| format!("cannot rename: {refusal}");
        let result = if request.method == "textDocument/prepareRename" {
            let Ok(params) = serde_json::from_value::<lsp_types::TextDocumentPositionParams>(
                request.params.clone(),
            ) else {
                return Ok(null);
            };
            let uri = &params.text_document.uri;
            let Some(retained) = self.retained_for(uri) else {
                return Ok(null);
            };
            crate::navigate::prepare_rename(
                retained,
                uri,
                params.position,
                &retained.session.config.libraries,
            )
            .map_err(refused)?
            .and_then(|range| serde_json::to_value(range).ok())
        } else {
            let Ok(params) =
                serde_json::from_value::<lsp_types::RenameParams>(request.params.clone())
            else {
                return Ok(null);
            };
            let position = params.text_document_position;
            let uri = &position.text_document.uri;
            let Some(retained) = self.retained_for(uri) else {
                return Ok(null);
            };
            crate::navigate::rename(
                retained,
                uri,
                position.position,
                &params.new_name,
                &retained.session.config.libraries,
            )
            .map_err(refused)?
            .and_then(|edit| serde_json::to_value(edit).ok())
        };
        Ok(result.unwrap_or(null))
    }

    /// The replies to `lilac/items`, completion, signature help and quick fixes (`None`
    /// for another method).
    fn editing_response(&self, request: &Request) -> Option<Result<serde_json::Value, String>> {
        let result = match request.method.as_str() {
            "lilac/items" => {
                let name = request.params.get("namespace");
                let name = name.and_then(serde_json::Value::as_str).unwrap_or("");
                value!(self
                    .project
                    .as_ref()
                    .and_then(|project| crate::complete::public_items(project, name)))
            }
            "textDocument/completion" => {
                let params = params!(request, lsp_types::CompletionParams);
                let position = &params.text_document_position;
                let uri = &position.text_document.uri;
                value!(self
                    .document_and_compile(uri)
                    .and_then(|(document, edits, retained)| {
                        crate::complete::completion(
                            retained,
                            uri,
                            &document.lines(),
                            edits,
                            position.position,
                        )
                    }))
            }
            "textDocument/signatureHelp" => {
                let params = params!(request, lsp_types::SignatureHelpParams);
                let position = &params.text_document_position_params;
                let uri = &position.text_document.uri;
                value!(self
                    .document_and_compile(uri)
                    .and_then(|(document, edits, retained)| {
                        crate::complete::signature_help(
                            retained,
                            uri,
                            &document.lines(),
                            edits,
                            position.position,
                        )
                    }))
            }
            "textDocument/formatting" => {
                let params = params!(request, lsp_types::DocumentFormattingParams);
                let document = self.documents.get(&params.text_document.uri);
                value!(document.and_then(|document| crate::actions::format(&document.lines())))
            }
            "textDocument/codeAction" => {
                let params = params!(request, lsp_types::CodeActionParams);
                let mut actions = crate::actions::code_actions(&params);
                let uri = &params.text_document.uri;
                if let Some((document, [], retained)) = self.document_and_compile(uri) {
                    let lines = document.lines();
                    actions.extend(crate::actions::missing_arms(&params, retained, &lines));
                    actions.extend(crate::actions::fix_all(&params, retained, &lines));
                }
                if let Some(document) = self.documents.get(uri) {
                    let can_resolve = self.options.resolves_actions;
                    let known = self.retained_for(uri).and_then(|retained| {
                        Some((retained, crate::handlers::file_for(retained, uri)?))
                    });
                    let offers = changing::offers(&params, &document.lines(), can_resolve, known);
                    let offers = offers.into_iter();
                    actions.extend(offers.map(lsp_types::CodeActionOrCommand::CodeAction));
                }
                value!(Some(actions))
            }
            _ => return None,
        };
        Some(Ok(result))
    }

    /// An open document, the edits made since the compile covering it
    /// saw it, and that compile.
    fn document_and_compile(&self, uri: &Url) -> Option<(&Document, &[Edit], &Retained)> {
        let document = self.documents.get(uri)?;
        let edits = document.edits_after(self.compiled_versions.get(uri).copied());
        Some((document, edits, self.retained_for(uri)?))
    }

    /// Symbols matching `query` from every retained compile, each once.
    fn workspace_symbols(&self, query: &str) -> Vec<lsp_types::WorkspaceSymbol> {
        let mut seen = HashSet::default();
        let compiles = self
            .project
            .iter()
            .chain(self.per_file.values().map(|retained| &**retained));
        let mut symbols = Vec::new();
        for retained in compiles {
            for symbol in crate::navigate::workspace_symbols(retained, query) {
                let lsp_types::OneOf::Left(location) = &symbol.location else {
                    continue;
                };
                let key = (
                    canonical_file_uri(&location.uri),
                    location.range.start.line,
                    location.range.start.character,
                );
                if seen.insert(key) {
                    symbols.push(symbol);
                }
            }
        }
        symbols.sort_by(|a, b| a.name.cmp(&b.name));
        symbols
    }

    /// The compile that covers `uri`: its own unit's, else the project's.
    fn retained_for(&self, uri: &Url) -> Option<&Retained> {
        self.per_file
            .get(&canonical_file_uri(uri))
            .map(|retained| &**retained)
            .or(self.project.as_ref())
    }

    /// Has `lilac/try` ([`crate::trying`]) answered on its own thread, from the texts of now.
    /// The answer is `null` for one that names no file, or outside of a project.
    fn start_try(&mut self, request: Request) {
        let uri = request.params.pointer("/textDocument/uri");
        let uri = uri.and_then(|uri| Url::parse(uri.as_str()?).ok());
        let path = uri.and_then(|uri| self.path_of(&uri));
        let wanted = path.and_then(|path| Wanted::from_json(path, &request.params));
        if self.tries.is_none() {
            self.tries = TryWorker::start(&self.parsed);
        }
        let (Some(wanted), Some(root), Some(tries)) = (wanted, &self.root, &mut self.tries) else {
            let response = Response::new_ok(request.id, serde_json::Value::Null);
            let _ = self.connection.sender.send(Message::Response(response));
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let job = TryJob {
            overlay: self.documents.overlay(),
            root: root.clone(),
            settings: self.settings.clone(),
            // It runs here.
            target: Target::host(),
            cancel: Arc::clone(&cancel),
            wanted,
        };
        let work = Box::new(move |parsed: &mut ParsedFiles| job.run(parsed).map(Ok));
        tries.ask(request.id, cancel, work);
    }

    /// Works out what `codeAction/resolve` asks for, on the thread that tries functions.
    fn start_offer(&mut self, request: Request) {
        if self.tries.is_none() {
            self.tries = TryWorker::start(&self.parsed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let mut check = self.compile_job(&cancel);
        check.keep_meaning = true;
        check.capture_lir = false;
        let job = ExtractJob {
            action: request.params,
            check,
        };
        if let Some(tries) = &mut self.tries {
            let work = Box::new(move |parsed: &mut ParsedFiles| job.run(parsed));
            tries.ask(request.id, cancel, work);
        } else {
            let why = "The system has no thread left".to_owned();
            let refusal = Response::new_err(request.id, REQUEST_FAILED, why);
            let _ = self.connection.sender.send(Message::Response(refusal));
        }
    }

    /// Has the compiler say what it has against `ways` to change the code, on the thread that tries
    /// functions.
    fn start_check(
        &mut self,
        request: Request,
        ways: Result<Result<Vec<Way>, String>, String>,
        is_question: bool,
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        let why = |why: String| Some(Ok(serde_json::json!({ "why": why, "current": true })));
        let ways = match ways {
            Ok(Ok(ways)) => ways,
            Ok(Err(reason)) => return self.answer(request, Ok(why(reason))),
            Err(panic) => return self.answer(request, Err(panic)),
        };
        if self.tries.is_none() {
            self.tries = TryWorker::start(&self.parsed);
        }
        let (Some(root), Some(tries)) = (&self.root, &mut self.tries) else {
            let reason = "It is in no project".to_owned();
            return self.answer(request, Ok(why(reason)));
        };
        let project = self.project.as_ref().map(|project| &project.session);
        let known = project.map(|session| known_of(session.diags.diagnostics()));
        let cancel = Arc::new(AtomicBool::new(false));
        let job = AcceptJob {
            overlay: self.documents.overlay(),
            root: root.clone(),
            settings: self.settings.clone(),
            cancel: Arc::clone(&cancel),
            ways,
            read: project.map(changing::files_read).unwrap_or_default(),
            known: known.unwrap_or_default(),
            is_question,
        };
        let work = Box::new(move |parsed: &mut ParsedFiles| {
            let mut reply = job.run(parsed)?;
            reply["current"] = serde_json::json!(true);
            Some(Ok(reply))
        });
        tries.ask(request.id, cancel, work);
        Ok(())
    }

    /// The file that a request names, and what it holds.
    fn text_of(&self, request: &Request) -> Result<(Url, String), String> {
        let uri = request.params["textDocument"]["uri"].as_str();
        let uri = uri.and_then(|uri| Url::parse(uri).ok());
        let uri = uri.ok_or("It names no file")?;
        let text = self.text_at(&uri).ok_or("The file can't be read")?;
        Ok((uri, text))
    }

    fn text_at(&self, uri: &Url) -> Option<String> {
        // The compiler's own addresses may be spelled otherwise than the client's.
        let same = |open: &Url| canonical_file_uri(open) == canonical_file_uri(uri);
        let open = self.documents.get(uri).or_else(|| {
            let mut all = self.documents.iter();
            all.find(|(open, _)| same(open))
                .map(|(_, document)| document)
        });
        if let Some(document) = open {
            return Some(document.text.clone());
        }
        std::fs::read_to_string(roots::url_to_path(uri)?).ok()
    }

    /// `lilac/didEdit`: `textDocument/didChange` for one place, by its bytes. So whoever sends it
    /// needs to count no lines.
    fn edit(&mut self, params: &serde_json::Value) {
        let document = &params["textDocument"];
        let uri = document["uri"]
            .as_str()
            .and_then(|uri| Url::parse(uri).ok());
        let version = document["version"].as_i64();
        let version = version.and_then(|version| i32::try_from(version).ok());
        let byte = |name: &str| usize::try_from(params[name].as_u64()?).ok();

        if let (Some(uri), Some(version), Some(start), Some(end), Some(text)) = (
            uri,
            version,
            byte("start"),
            byte("end"),
            params["text"].as_str(),
        ) {
            self.documents.edit(&uri, version, (start, end), text);
        }
    }

    /// The replies to `lilac/change` and `lilac/rename` ([`crate::changing`]).
    fn change_response(&mut self, request: &Request) -> serde_json::Value {
        let is_current = self.compiled == Some(self.generation);
        let result = if request.method == "lilac/change" {
            self.change(request)
        } else {
            self.renaming(request)
        };
        let mut reply = result.unwrap_or_else(|why| serde_json::json!({ "why": why }));
        reply["current"] = serde_json::json!(is_current || reply["why"].is_null());
        reply
    }

    /// The replies to `lilac/corrections`, which has the problem's `range` and `message`, and to
    /// `lilac/layout`.
    fn whole_response(&self, request: &Request) -> serde_json::Value {
        let is_current = self.compiled == Some(self.generation);
        let result = self.text_of(request).and_then(|(uri, text)| {
            if request.method == "lilac/layout" {
                let change = changing::layout(uri, &text)?;
                return Ok(serde_json::json!({ "files": [change.written()], "made": [] }));
            }
            if !is_current {
                return Err(changing::NOT_CURRENT.to_owned());
            }

            let published = self.published.get(&uri);
            let published = published.or_else(|| self.published.get(&canonical_file_uri(&uri)));
            let problems = published.iter().flat_map(|published| &published.0);
            let asked = problems.filter(|problem| {
                serde_json::json!(problem.range) == request.params["range"]
                    && request.params["message"] == *problem.message
            });
            let found = asked.flat_map(|problem| {
                changing::corrections(problem, &uri, |file| self.text_at(file))
            });
            Ok(serde_json::json!({ "corrections": found.collect::<Vec<_>>() }))
        });
        let mut reply = result.unwrap_or_else(|why| serde_json::json!({ "why": why }));
        reply["current"] = (is_current || request.method == "lilac/layout").into();
        reply
    }

    fn change(&mut self, request: &Request) -> Result<serde_json::Value, String> {
        let (uri, text) = self.text_of(request)?;
        let documents = &self.documents;
        let is_open = |file: &Url| documents.get(file).is_some();
        let known = self.trees.known(&uri, &text, is_open);
        let code = Code::new(&text, known.tree());
        let row = |json: &serde_json::Value| {
            let id = u32::try_from(json.as_u64()?).ok()?;
            known.ids().iter().position(|own| *own == id)
        };
        let edits = request.params["edits"].as_array().into_iter().flatten();
        let edits: Result<Vec<changing::Edit>, String> = edits
            .map(|edit| changing::Edit::from_json(edit, row))
            .collect();
        let retained = self.per_file.get(&canonical_file_uri(&uri));
        let retained = retained
            .map(|retained| &**retained)
            .or(self.project.as_ref());
        let mut edits = edits?;
        let checked = retained
            .and_then(|retained| Some((retained, crate::handlers::file_for(retained, &uri)?)));
        for edit in &mut edits {
            if let changing::Edit::Invert(node, _) = *edit {
                *edit = changing::inversion(checked, &code, node)?;
            }
        }
        let checked = checked
            .and_then(|(retained, file)| Some((&retained.session.analysis()?.resolved, file)));
        let change = changing::edited(uri, &code, &edits, checked)?;
        Ok(self.written_change(&change))
    }

    /// The reply for a change of one file, with the numbers of what it makes.
    fn written_change(&mut self, change: &FileChange) -> serde_json::Value {
        let ids = self
            .trees
            .numbers_after(&change.uri, &change.before, &change.changed.text);
        let made = change.changed.made.iter().filter_map(|node| ids.get(*node));
        serde_json::json!({ "files": [change.written()], "made": made.collect::<Vec<_>>() })
    }

    /// Looks at the file that `request` names as the last check did, which has to be as it is now.
    fn with_checked<T>(
        &mut self,
        request: &Request,
        look: impl FnOnce(&crate::meaning::Asked, &Url) -> Result<T, String>,
    ) -> Result<T, String> {
        let (uri, text) = self.text_of(request)?;
        if self.compiled != Some(self.generation) {
            return Err(changing::NOT_CURRENT.to_owned());
        }
        let retained = self.per_file.get(&canonical_file_uri(&uri));
        let retained = retained
            .map(|retained| &**retained)
            .or(self.project.as_ref());
        let retained = retained.ok_or(crate::meaning::NOT_CHECKED)?;
        let file = crate::handlers::file_for(retained, &uri).ok_or(crate::meaning::NOT_CHECKED)?;
        let checked = retained.session.source_map.file(file).map(|file| &file.src);
        if checked.is_none_or(|checked| **checked != *text) {
            return Err(changing::NOT_CURRENT.to_owned());
        }
        let documents = &self.documents;
        let view = self
            .trees
            .view(&uri, &text, &text, |file| documents.get(file).is_some());
        let asked = crate::meaning::Asked::new(retained, file, &view, true);
        look(&asked.ok_or(crate::meaning::NOT_CHECKED)?, &uri)
    }

    fn renaming(&mut self, request: &Request) -> Result<serde_json::Value, String> {
        let new = request.params["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let nodes = request.params["nodes"].clone();
        self.with_checked(request, |asked, uri| {
            let [node] = asked.nodes(&nodes)?[..] else {
                return Err("One thing gets another name at a time".to_owned());
            };
            let target = changing::target_of(asked, node).ok_or("It has no name of its own")?;
            let retained = asked.retained;
            let home = roots::url_to_path(uri);
            let libraries = &retained.session.config.libraries;
            let renamed = changing::rename(retained, home.as_deref(), target, &new, libraries)
                .map_err(|why| format!("It can't be called `{new}`: {why}"))?;
            let mut files = Vec::new();
            for (file, spans) in renamed.places {
                let uri = retained.file_uris.get(&file).ok_or("It is in no file")?;
                let source = retained
                    .session
                    .source_map
                    .file(file)
                    .ok_or("It is in no file")?;
                files.push(
                    changing::renamed_file(uri.clone(), &source.src, &spans, &new)?.written(),
                );
            }
            let unseen = renamed.unseen.iter();
            let unseen = unseen.filter_map(|span| crate::navigate::location(retained, *span));
            Ok(serde_json::json!({
                "files": files,
                "made": [],
                "unseen": unseen.collect::<Vec<_>>(),
            }))
        })
    }

    /// The ways to do what `lilac/extract` asks for.
    fn extract_ways(&mut self, request: &Request) -> Result<Vec<Way>, String> {
        if !self.options.keep_meaning {
            return Err("`keepMeaning` was not asked for".to_owned());
        }
        let name = request.params["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let nodes = request.params["nodes"].clone();
        let what = match request.params["as"].as_str() {
            Some("variable") => Extract::Variable,
            _ => Extract::Function,
        };
        let changes = self.with_checked(request, |asked, uri| {
            let nodes = asked.nodes(&nodes)?;
            let (Some(first), Some(last)) = (nodes.first(), nodes.last()) else {
                return Err("It names nothing in the code".to_owned());
            };
            let code = Code::new(&asked.view.text, &asked.view.tree);
            changing::extraction(asked, uri, &code, what, (*first, *last), &name)
        })?;
        let mut ways = Vec::new();
        for change in changes {
            let path = self.path_of(&change.uri).ok_or("It is in no file")?;
            ways.push(Way {
                files: vec![change.new_text(path)],
                reply: self.written_change(&change),
            });
        }
        Ok(ways)
    }

    fn path_of(&self, uri: &Url) -> Option<PathBuf> {
        let open = self.documents.path_of(uri).map(Path::to_path_buf);
        open.or_else(|| roots::url_to_path(uri))
    }

    /// The change that `lilac/accepts` asks about.
    fn ways_of_change(&self, request: &Request) -> Result<Vec<Way>, String> {
        let mut files = Vec::new();
        for file in request.params["files"].as_array().into_iter().flatten() {
            let uri = file["uri"].as_str().and_then(|uri| Url::parse(uri).ok());
            let uri = uri.ok_or("It names no file")?;
            let before = self.text_at(&uri).ok_or("The file can't be read")?;
            let after = changing::put_back(&before, file).ok_or(changing::IS_OLD)?;
            let path = self.path_of(&uri).ok_or("It is in no file")?;
            files.push(NewText {
                path,
                before,
                after,
            });
        }
        Ok(vec![Way {
            files,
            reply: serde_json::Value::Null,
        }])
    }

    fn end_try(&mut self, id: RequestId, result: TryResult) {
        if let Some(tries) = &mut self.tries {
            tries.end(&id);
        }
        let response = match result {
            Ok(Some(Ok(answer))) => Response::new_ok(id, answer),
            Ok(Some(Err(why))) => Response::new_err(id, REQUEST_FAILED, why),
            Ok(None) => Response::new_err(id, REQUEST_CANCELLED, "cancelled".to_owned()),
            Err(panic) => Response::new_err(
                id,
                INTERNAL_ERROR,
                format!("the Lilac compiler hit an internal error: {panic}"),
            ),
        };
        let _ = self.connection.sender.send(Message::Response(response));
        self.forget_old_trees();
        self.let_go(Old::default());
    }

    /// The `lilac/tree` reply ([`crate::trees`]): `null` for a file that can't be read.
    fn tree_response(&mut self, request: &Request) -> serde_json::Value {
        let params =
            serde_json::from_value::<lsp_types::DocumentSymbolParams>(request.params.clone());
        let Ok(uri) = params.map(|params| params.text_document.uri) else {
            return serde_json::Value::Null;
        };
        let saved;
        let text = if let Some(document) = self.documents.get(&uri) {
            &document.text
        } else {
            let read = roots::url_to_path(&uri).map(std::fs::read_to_string);
            let Some(Ok(text)) = read else {
                return serde_json::Value::Null;
            };
            saved = text;
            &saved
        };
        let documents = &self.documents;
        let is_open = |file: &Url| documents.get(file).is_some();
        // Of another text of the file, such as what a program was built from.
        match request.params["text"].as_str() {
            Some(other) => self.trees.view(&uri, text, other, is_open).written(),
            None => self.trees.answer(&uri, text, is_open),
        }
    }

    /// The replies of [`crate::meaning`], about the text that the last check read.
    fn meaning_response(&mut self, request: &Request) -> serde_json::Value {
        let unknown = |why: &str| serde_json::json!({ "why": why, "current": false });
        let uri = request.params["textDocument"]["uri"].as_str();
        let Some(uri) = uri.and_then(|uri| Url::parse(uri).ok()) else {
            return unknown("It names no file");
        };
        if !self.options.keep_meaning {
            return unknown("`keepMeaning` was not asked for");
        }
        // Not through a function: the trees are lent to change at once.
        let retained = self.per_file.get(&canonical_file_uri(&uri));
        let retained = retained
            .map(|retained| &**retained)
            .or(self.project.as_ref());
        let file = retained
            .and_then(|retained| Some((retained, crate::handlers::file_for(retained, &uri)?)));
        let source = file.and_then(|(retained, file)| {
            Some((retained, file, &retained.session.source_map.file(file)?.src))
        });
        let Some((retained, file, checked)) = source else {
            return unknown(crate::meaning::NOT_CHECKED);
        };
        let now = self
            .documents
            .get(&uri)
            .map_or(&**checked, |document| &document.text);
        let documents = &self.documents;
        let is_open = |file: &Url| documents.get(file).is_some();
        let view = self.trees.view(&uri, now, checked, is_open);
        let is_current = self.compiled == Some(self.generation);
        crate::meaning::Asked::new(retained, file, &view, is_current).map_or_else(
            || unknown(crate::meaning::NOT_CHECKED),
            |asked| asked.answer(&request.method, &request.params),
        )
    }

    /// The `lilac/lir` reply: a stage payload, or `null`.
    fn lir_response(&self, request: &Request) -> serde_json::Value {
        let params = &request.params;
        let Some(uri) = params
            .get("uri")
            .and_then(serde_json::Value::as_str)
            .and_then(|uri| Url::parse(uri).ok())
        else {
            return serde_json::Value::Null;
        };
        let Some(stage) = params.get("stage").and_then(serde_json::Value::as_str) else {
            return serde_json::Value::Null;
        };
        let retained = self.retained_for(&uri);
        let Some(retained) = retained else {
            return serde_json::Value::Null;
        };
        crate::lir::lir_payload(retained, &uri, stage).unwrap_or(serde_json::Value::Null)
    }

    /// Takes back a request that isn't answered yet.
    fn cancel_request(&mut self, id: &RequestId) {
        self.tries.iter().for_each(|tries| tries.cancel(id));
        if let Some(at) = self.parked.iter().position(|request| request.id == *id) {
            self.parked.remove(at);
            let _ = self
                .connection
                .sender
                .send(Message::Response(Response::new_err(
                    id.clone(),
                    REQUEST_CANCELLED,
                    "cancelled".to_owned(),
                )));
        }
    }

    fn handle_notification(&mut self, notification: Notification) {
        let method = notification.method.clone();
        match method.as_str() {
            "textDocument/didOpen" => {
                if let Ok(params) =
                    notification.extract::<DidOpenTextDocumentParams>("textDocument/didOpen")
                {
                    self.documents.open(&params.text_document);
                    // The analysis held read the file before it opened.
                    self.compiled_versions.remove(&params.text_document.uri);
                    self.touch();
                }
            }
            "textDocument/didChange" => {
                if let Ok(params) =
                    notification.extract::<DidChangeTextDocumentParams>("textDocument/didChange")
                {
                    self.documents.change(&params);
                    self.touch();
                }
            }
            "lilac/didEdit" => {
                self.edit(&notification.params);
                self.touch();
            }
            "textDocument/didClose" => {
                if let Ok(params) =
                    notification.extract::<DidCloseTextDocumentParams>("textDocument/didClose")
                {
                    self.documents.close(&params.text_document.uri);
                    self.touch();
                }
            }
            // Files changed on disk (new, deleted, `git checkout`): files
            // are read afresh on every compile, so recompiling is enough,
            // plus re-reading the workspace's `lilac.toml` when it changed
            // (it is read from disk, so an edit applies once saved).
            "workspace/didChangeWatchedFiles" => {
                if let Ok(params) = notification
                    .extract::<DidChangeWatchedFilesParams>("workspace/didChangeWatchedFiles")
                {
                    let manifest = self
                        .workspace
                        .as_ref()
                        .map(|workspace| workspace.join(lilac_manifest::MANIFEST_FILE));
                    let changed = params.changes.iter().any(|change| {
                        roots::url_to_path(&change.uri).is_some_and(|path| {
                            manifest
                                .as_ref()
                                .is_some_and(|manifest| same_file(&path, manifest))
                        })
                    });
                    if changed {
                        self.read_manifest();
                    }
                    self.touch();
                }
            }
            // The client sends the `lilac` section when a setting changes.
            "workspace/didChangeConfiguration" => {
                if let Ok(params) = notification
                    .extract::<DidChangeConfigurationParams>("workspace/didChangeConfiguration")
                {
                    if let Some(enabled) = params
                        .settings
                        .pointer("/lilac/copyHints")
                        .and_then(serde_json::Value::as_bool)
                    {
                        if self.editor.copy_hints != enabled {
                            self.editor.copy_hints = enabled;
                            self.refresh_copy_hints();
                            if enabled {
                                // The last check didn't look for them.
                                self.touch();
                            }
                        }
                    }
                    if let Some(libraries) = params
                        .settings
                        .get("lilac")
                        .and_then(|lilac| lilac.get("libraries"))
                    {
                        let libraries =
                            roots::parse_libraries(libraries, self.workspace.as_deref());
                        if libraries != self.editor.libraries {
                            self.editor.libraries = libraries;
                            self.configure();
                            self.touch();
                        }
                    }
                }
            }
            // A parked completion the client gave up on; others are
            // answered too fast to cancel.
            "$/cancelRequest" => {
                if let Ok(params) =
                    notification.extract::<lsp_types::CancelParams>("$/cancelRequest")
                {
                    let id: lsp_server::RequestId = match params.id {
                        lsp_types::NumberOrString::Number(id) => id.into(),
                        lsp_types::NumberOrString::String(id) => id.into(),
                    };
                    self.cancel_request(&id);
                }
            }
            _ => {}
        }
    }

    /// Settles the parked requests after a compile finished: each is
    /// answered once the analysis held can (a `.` completion when it is of
    /// the current text, `lilac/lir` when it kept its IR stages); while a
    /// compile is due they wait for it, started now; with none coming (this
    /// one panicked) they get no answer.
    fn settle_parked(&mut self) {
        let mut waiting = Vec::new();
        for request in std::mem::take(&mut self.parked) {
            let ready = if request.method == "lilac/lir" {
                self.ir_view == IrView::Held
            } else {
                self.compiled == Some(self.generation)
            };
            if ready {
                let _ = self.respond(request);
            } else if self.deadline.is_some() || self.running.is_some() {
                waiting.push(request);
            } else {
                let response = Response::new_ok(request.id, serde_json::Value::Null);
                let _ = self.connection.sender.send(Message::Response(response));
            }
        }
        self.parked = waiting;
        if !self.parked.is_empty() {
            self.compile_now();
        }
    }

    /// Schedules a recompile [`DEBOUNCE`] from now; a compile already
    /// running is now stale, and is cancelled when that time comes.
    fn touch(&mut self) {
        self.generation += 1;
        self.deadline = Some(Instant::now() + DEBOUNCE);
    }

    /// Starts a compile of the current state on the worker.
    fn start_compile(&mut self) {
        self.deadline = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = self.compile_job(&cancel);
        let order = Order::Compile(Box::new(job));
        if self.worker.orders.send(order).is_ok() {
            self.running = Some(cancel);
        }
    }

    /// A compile of the current state, which stops once `cancel` is set.
    fn compile_job(&self, cancel: &Arc<AtomicBool>) -> Job {
        Job {
            generation: self.generation,
            documents: self.documents.clone(),
            root: self.root.clone(),
            settings: self.settings.clone(),
            setting_libraries: self.editor.libraries.clone(),
            manifest: self
                .manifest
                .as_ref()
                .map(|file| (file.uri.clone(), file.diagnostics.clone())),
            cancel: Arc::clone(cancel),
            capture_lir: self.ir_view != IrView::Unused,
            bundled: self.options.bundled.clone(),
            keep_meaning: self.options.keep_meaning,
            sends_hints: self.options.sends_hints,
            parsed: self.parsed.clone(),
            copy_hints: self.editor.copy_hints,
            planted: self.options.planted.clone(),
        }
    }

    /// Takes a finished compile: its analysis answers requests from now on
    /// (it is newer than what the server had), and its diagnostics are
    /// published unless an edit arrived meanwhile (the next compile, already
    /// scheduled, publishes instead). A compile that was cancelled changes
    /// nothing (the due one starts next). A compile that panicked changes
    /// nothing, but the user is told (once until a compile succeeds).
    fn finish_compile(&mut self, generation: u64, outcome: Outcome) {
        self.running = None;
        let compiled = match outcome {
            Outcome::Compiled(compiled) => *compiled,
            Outcome::Cancelled => {
                self.settle_parked();
                return;
            }
            Outcome::Panicked(panic) => {
                let is_new = self.reported_panic.replace(generation).is_none();
                let said = format!(
                    "The Lilac compiler hit an internal error; diagnostics may be stale. {panic}"
                );
                if self.options.report_checks {
                    self.settle_parked();
                    self.report_check(generation, Some(&said));
                    return;
                }
                if is_new {
                    self.show_error(&said);
                }
                self.settle_parked();
                return;
            }
        };
        self.reported_panic = None;
        self.compiled = Some(generation);
        let old = Old {
            project: std::mem::replace(&mut self.project, compiled.project),
            per_file: std::mem::replace(&mut self.per_file, compiled.per_file),
        };
        self.forget_old_trees();
        // Freeing it here would keep every request waiting, and before the next compile is soon enough.
        self.let_go(old);
        // Compiles finish in order, so no older one answers again.
        for (uri, version) in &compiled.versions {
            self.documents.forget_edits(uri, *version);
        }
        self.compiled_versions = compiled.versions;
        if self.ir_view != IrView::Unused {
            self.ir_view = if compiled.captured_lir {
                IrView::Held
            } else {
                IrView::Waiting
            };
        }
        if generation == self.generation {
            self.publish(compiled.diagnostics);
        }
        self.settle_parked();

        if self.options.report_checks {
            self.report_check(generation, None);
        }

        self.notify("lilac/lirInvalidated", serde_json::Value::Null);

        if self.editor.copy_hints && generation == self.generation {
            self.refresh_copy_hints();
        }

        // Tokens the client asked for before this compile (on open, or
        // mid-edit) came from no analysis or a stale one; ask again.
        if self.refresh_tokens {
            self.next_request += 1;
            let _ = self.connection.sender.send(Message::Request(Request {
                id: format!("lilac-refresh-{}", self.next_request).into(),
                method: "workspace/semanticTokens/refresh".to_owned(),
                params: serde_json::Value::Null,
            }));
        }
    }

    /// Has `old` freed on the thread that compiles.
    fn let_go(&self, old: Old) {
        let order = Order::LetGo(Box::new(old), self.tidy);
        let _ = self.worker.orders.send(order);
    }

    /// Lets go of the trees that no analysis is made of: of texts that are gone, and what trying a
    /// function needed.
    fn forget_old_trees(&self) {
        let units = self.per_file.values().map(|unit| &**unit);
        let all = self.project.iter().chain(units);
        self.parsed
            .keep(all.flat_map(|unit| unit.session.project_files()));
    }

    /// Says that the check of `generation` ended, or that it `failed` by a mistake of
    /// the compiler's own.
    fn report_check(&self, generation: u64, failed: Option<&str>) {
        let mut params = serde_json::json!({
            "changes": generation - self.first_generation,
            "current": generation == self.generation,
        });
        if let Some(failed) = failed {
            params["failed"] = failed.into();
        }
        self.notify("lilac/checked", params);
    }

    fn refresh_copy_hints(&self) {
        self.notify("lilac/copiesChanged", serde_json::Value::Null);
    }

    fn notify(&self, method: &str, params: serde_json::Value) {
        let notification = Notification {
            method: method.to_owned(),
            params,
        };
        let _ = self
            .connection
            .sender
            .send(Message::Notification(notification));
    }

    /// Shows `message` to the user as an error (`window/showMessage`).
    fn show_error(&self, message: &str) {
        self.show_message(lsp_types::MessageType::ERROR, message);
    }

    /// Shows `message` to the user (`window/showMessage`).
    fn show_message(&self, typ: lsp_types::MessageType, message: &str) {
        let params = lsp_types::ShowMessageParams {
            typ,
            message: message.to_owned(),
        };
        if let Ok(params) = serde_json::to_value(params) {
            self.notify("window/showMessage", params);
        }
    }

    /// Publishes what a compile said of each file, where that isn't what the client has: a library
    /// has hundreds of files that no edit of a project changes anything about.
    fn publish(&mut self, current: HashMap<Url, Published>) {
        let nothing = (Vec::new(), None);

        for (uri, published) in &current {
            if self.published.get(uri).unwrap_or(&nothing) != published {
                self.send_diagnostics(uri, &published.0, published.1);
            }
        }

        for uri in self.published.keys() {
            if !current.contains_key(uri) {
                self.send_diagnostics(uri, &[], None);
            }
        }
        self.published = current;
    }

    /// Publishes `diagnostics` for `uri`, computed from the open
    /// document's `version` (`None` for a file that is not open).
    fn send_diagnostics(&self, uri: &Url, diagnostics: &[LspDiagnostic], version: Option<i32>) {
        let params = PublishDiagnosticsParams {
            uri: uri.clone(),
            diagnostics: diagnostics.to_vec(),
            version,
        };
        if let Ok(params) = serde_json::to_value(params) {
            self.notify("textDocument/publishDiagnostics", params);
        }
    }
}

/// Whether two paths name one file, however the client spells the drive.
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (Url::from_file_path(a), Url::from_file_path(b)) {
        (Ok(a), Ok(b)) => canonical_file_uri(&a) == canonical_file_uri(&b),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::Compiled;
    use lsp_types::{TextDocumentItem, VersionedTextDocumentIdentifier};

    fn open(server: &mut Server, uri: &Url, text: &str) {
        let params = DidOpenTextDocumentParams {
            text_document: TextDocumentItem {
                uri: uri.clone(),
                language_id: "lilac".to_owned(),
                version: 1,
                text: text.to_owned(),
            },
        };
        server.handle_notification(Notification {
            method: "textDocument/didOpen".to_owned(),
            params: serde_json::to_value(params).expect("params"),
        });
    }

    fn job(server: &Server) -> Job {
        Job {
            generation: server.generation,
            documents: server.documents.clone(),
            root: server.root.clone(),
            settings: Settings::default(),
            setting_libraries: Vec::new(),
            manifest: None,
            cancel: Arc::new(AtomicBool::new(false)),
            capture_lir: server.ir_view != IrView::Unused,
            bundled: None,
            keep_meaning: false,
            sends_hints: server.options.sends_hints,
            parsed: ParsedFiles::default(),
            copy_hints: server.editor.copy_hints,
            planted: None,
        }
    }

    #[test]
    fn copy_hints_follow_the_report_only_when_enabled() {
        let uri = Url::from_file_path(std::env::temp_dir().join("lilac-copy-hints.lilac")).unwrap();
        let source = "Ticket: structure {
            number: @bit8
            @add: function (left: Ticket, right: readonly Ticket) Ticket => Ticket { number = left.number }
            @on_copy: function (self) copy: Ticket { copy = Ticket { number = self.number } }
        }
        main: function () nothing {
            first: Ticket { number = 0x1 }
            first += first
            second: Ticket = first
            third: Ticket = first
        }";
        for program in [
            source.to_owned(),
            source.replace("third: Ticket = first", "third: Ticket = @move(first)"),
        ] {
            let (connection, client) = Connection::memory();
            let mut server = Server::new(connection, None, Vec::new(), false);
            open(&mut server, &uri, &program);
            let compiled = job(&server).run().unwrap();
            server.finish_compile(compiled.generation, Outcome::Compiled(Box::new(compiled)));
            let hints = |server: &Server, version| {
                let request = Request {
                    id: 1.into(),
                    method: "lilac/copyHints".to_owned(),
                    params: serde_json::json!({"uri":uri, "version":version}),
                };
                server.query_response(&request).unwrap().unwrap()
            };
            let toggle = |server: &mut Server, enabled| {
                server.handle_notification(Notification {
                    method: "workspace/didChangeConfiguration".to_owned(),
                    params: serde_json::json!({"settings":{"lilac":{"copyHints":enabled}}}),
                });
                assert!(client.receiver.try_iter().any(|message| matches!(message,
                    Message::Notification(req) if req.method == "lilac/copiesChanged")));
            };
            assert_eq!(hints(&server, 1), serde_json::json!([]));
            assert!(server.retained_for(&uri).unwrap().copies.is_none());
            toggle(&mut server, true);
            assert!(hints(&server, 1).is_null(), "the last check didn't look");
            let compiled = job(&server).run().unwrap();
            server.finish_compile(compiled.generation, Outcome::Compiled(Box::new(compiled)));
            let retained = server.retained_for(&uri).unwrap();
            let mut session = lilac_driver::Session::new();
            session.config.keep_analysis = lilac_driver::Keep::Partial;
            let _ = session.compile_lir(&uri.to_file_path().unwrap().to_string_lossy(), &program);
            let report = session.findings(lilac_driver::Report::Copies);
            let all = hints(&server, 1);
            assert_eq!(report.len(), if program.contains("@move") { 2 } else { 3 });
            assert_eq!(all.as_array().unwrap().len(), report.len());
            for (hint, finding) in all.as_array().unwrap().iter().zip(report) {
                let range =
                    crate::convert::span_range(&retained.session.source_map, finding.span).unwrap();
                assert_eq!(hint["range"], serde_json::json!(range));
                assert_eq!(hint["kind"], finding.ownership.unwrap());
                let request = Request {
                    id: 2.into(),
                    method: "textDocument/hover".to_owned(),
                    params: serde_json::json!({"textDocument":{"uri":uri}, "position":range.start}),
                };
                let hover = server.query_response(&request).unwrap().unwrap();
                let text = hover["contents"]["value"].as_str().unwrap();
                assert!(
                    text.contains(match finding.ownership.unwrap() {
                        "move" => "Moved here",
                        "may copy" => "May copy here",
                        _ => "Copied here",
                    }),
                    "{text}"
                );
            }
            assert_eq!(all[0]["kind"], "may copy");
            assert_eq!(all[1]["kind"], "copy");
            if !program.contains("@move") {
                assert_eq!(all[2]["kind"], "move");
            }
            assert!(hints(&server, 2).is_null());
            change(&mut server, &uri, 2, &format!("\n{program}"));
            assert!(hints(&server, 2).is_null());
            let compiled = job(&server).run().unwrap();
            server.finish_compile(compiled.generation, Outcome::Compiled(Box::new(compiled)));
            let updated = hints(&server, 2);
            assert_eq!(
                updated[0]["range"]["start"]["line"].as_u64().unwrap(),
                all[0]["range"]["start"]["line"].as_u64().unwrap() + 1
            );
            toggle(&mut server, false);
            assert_eq!(hints(&server, 1), serde_json::json!([]));
        }
    }

    fn published(client: &Connection) -> Vec<i32> {
        client
            .receiver
            .try_iter()
            .filter_map(|message| match message {
                Message::Notification(notification)
                    if notification.method == "textDocument/publishDiagnostics" =>
                {
                    serde_json::from_value::<PublishDiagnosticsParams>(notification.params)
                        .ok()
                        .and_then(|params| params.version)
                }
                _ => None,
            })
            .collect()
    }

    /// A compile that an edit overtook installs its analysis (newer than
    /// what the server had) but publishes nothing; the current one
    /// publishes.
    #[test]
    fn a_stale_compile_answers_requests_but_is_not_published() {
        let (connection, client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let dir = std::env::temp_dir().join("lilac-lsp-stale-compile");
        let uri = Url::from_file_path(dir.join("main.lilac")).expect("uri");
        open(
            &mut server,
            &uri,
            "main: function () nothing {\n    x: @bit8 = y\n}\n",
        );
        let stale = job(&server).run().expect("not cancelled");

        server.handle_notification(Notification {
            method: "textDocument/didChange".to_owned(),
            params: serde_json::to_value(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 2,
                },
                content_changes: vec![lsp_types::TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: "main: function () nothing {\n}\n".to_owned(),
                }],
            })
            .expect("params"),
        });
        server.finish_compile(stale.generation, Outcome::Compiled(Box::new(stale)));
        assert!(server.retained_for(&uri).is_some());
        assert_eq!(published(&client), Vec::<i32>::new());

        let current = job(&server).run().expect("not cancelled");
        server.finish_compile(current.generation, Outcome::Compiled(Box::new(current)));
        assert_eq!(published(&client), vec![2]);
    }

    fn shown_errors(client: &Connection) -> Vec<String> {
        client
            .receiver
            .try_iter()
            .filter_map(|message| match message {
                Message::Notification(notification)
                    if notification.method == "window/showMessage" =>
                {
                    serde_json::from_value::<lsp_types::ShowMessageParams>(notification.params)
                        .ok()
                        .map(|params| params.message)
                }
                _ => None,
            })
            .collect()
    }

    /// A compile that panicked is shown to the user once, with its message,
    /// until a compile succeeds again.
    #[test]
    fn a_compiler_panic_is_shown_once() {
        let (connection, client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let failed = compile::guarded(|| -> Compiled { panic!("boom") });
        server.finish_compile(0, Outcome::Panicked(failed.err().expect("panicked")));
        server.finish_compile(1, Outcome::Panicked("again".to_owned()));
        let shown = shown_errors(&client);
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(shown[0].contains("internal error") && shown[0].contains("boom"));

        let fine = job(&server).run().expect("not cancelled");
        server.finish_compile(fine.generation, Outcome::Compiled(Box::new(fine)));
        server.finish_compile(2, Outcome::Panicked("later".to_owned()));
        let shown = shown_errors(&client);
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(shown[0].contains("later"));
    }

    fn change(server: &mut Server, uri: &Url, version: i32, text: &str) {
        server.handle_notification(Notification {
            method: "textDocument/didChange".to_owned(),
            params: serde_json::to_value(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version,
                },
                content_changes: vec![lsp_types::TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: text.to_owned(),
                }],
            })
            .expect("params"),
        });
    }

    fn complete_request(uri: &Url, line: u32, character: u32) -> Request {
        Request {
            id: "complete".to_owned().into(),
            method: "textDocument/completion".to_owned(),
            params: serde_json::json!({
                "textDocument": { "uri": uri.as_str() },
                "position": { "line": line, "character": character },
            }),
        }
    }

    fn responses(client: &Connection) -> Vec<Response> {
        client
            .receiver
            .try_iter()
            .filter_map(|message| match message {
                Message::Response(response) => Some(response),
                _ => None,
            })
            .collect()
    }

    const SHAPES: &str = "Shape: either {\n    Dot\n    Line\n}\nPaint: either {\n    Red\n    Blue\n}\nmain: function () nothing {\n    s: Shape = .\n}\n";

    /// A `.` completion waits for a compile of the text it was asked
    /// about; an edit while it waits makes it wait for the next compile,
    /// which answers it.
    #[test]
    fn a_parked_completion_is_answered_from_the_newest_compile() {
        let (connection, client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let dir = std::env::temp_dir().join("lilac-lsp-parked-completion");
        let uri = Url::from_file_path(dir.join("main.lilac")).expect("uri");
        open(&mut server, &uri, SHAPES);
        let stale = job(&server).run().expect("not cancelled");
        server
            .handle_request(complete_request(&uri, 9, 16))
            .expect("request");
        assert_eq!(server.parked.len(), 1);
        change(
            &mut server,
            &uri,
            2,
            &SHAPES.replace("s: Shape", "s: Paint"),
        );

        server.finish_compile(stale.generation, Outcome::Compiled(Box::new(stale)));
        assert!(responses(&client).is_empty());
        assert_eq!(server.parked.len(), 1);

        let current = job(&server).run().expect("not cancelled");
        server.finish_compile(current.generation, Outcome::Compiled(Box::new(current)));
        let answered = responses(&client);
        let [response] = answered.as_slice() else {
            panic!("one response: {answered:?}");
        };
        let items: Vec<lsp_types::CompletionItem> =
            serde_json::from_value(response.response_result.clone().expect("result"))
                .expect("items");
        let mut labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        labels.sort_unstable();
        assert_eq!(labels, ["Blue", "Red"]);
        assert!(server.parked.is_empty());
    }

    fn lir_request(uri: &Url) -> Request {
        Request {
            id: "lir".to_owned().into(),
            method: "lilac/lir".to_owned(),
            params: serde_json::json!({ "uri": uri.as_str(), "stage": "final" }),
        }
    }

    /// The IR text of the one response the client got.
    fn lir_answer(client: &Connection) -> String {
        let answered = responses(client);
        let [response] = answered.as_slice() else {
            panic!("one response: {answered:?}");
        };
        let result = response.response_result.clone().expect("result");
        result["text"].as_str().expect("text").to_owned()
    }

    /// Compiles keep no IR until the client asks for it: its first
    /// `lilac/lir` request waits for a compile that keeps it, and every
    /// compile after keeps it too.
    #[test]
    fn the_ir_is_kept_once_the_client_asks_for_it() {
        let (connection, client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let dir = std::env::temp_dir().join("lilac-lsp-ir-on-demand");
        let uri = Url::from_file_path(dir.join("main.lilac")).expect("uri");
        open(&mut server, &uri, "main: function () nothing {\n}\n");
        let plain = job(&server).run().expect("not cancelled");
        server.finish_compile(plain.generation, Outcome::Compiled(Box::new(plain)));
        let held = server.retained_for(&uri).expect("retained");
        assert!(held.stages.modules.is_empty());

        server.handle_request(lir_request(&uri)).expect("request");
        assert_eq!(server.parked.len(), 1);
        assert!(responses(&client).is_empty());
        let kept = job(&server).run().expect("not cancelled");
        server.finish_compile(kept.generation, Outcome::Compiled(Box::new(kept)));
        assert!(lir_answer(&client).contains("function @.root.main"));
        let held = server.retained_for(&uri).expect("retained");
        let stages: Vec<&str> = held
            .stages
            .modules
            .iter()
            .map(|(stage, _)| stage.name())
            .collect();
        assert_eq!(stages, ["lower", "runtime", "final"]);

        change(
            &mut server,
            &uri,
            2,
            "main: function () nothing {\n    x: @bit16 = 0x1\n}\n",
        );
        let next = job(&server).run().expect("not cancelled");
        server.finish_compile(next.generation, Outcome::Compiled(Box::new(next)));
        server.handle_request(lir_request(&uri)).expect("request");
        assert!(server.parked.is_empty());
        assert!(lir_answer(&client).contains("#bit16"));
    }

    /// A parked completion the client cancels is answered as cancelled.
    #[test]
    fn a_parked_completion_can_be_cancelled() {
        let (connection, client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let dir = std::env::temp_dir().join("lilac-lsp-cancelled-completion");
        let uri = Url::from_file_path(dir.join("main.lilac")).expect("uri");
        open(&mut server, &uri, SHAPES);
        server
            .handle_request(complete_request(&uri, 9, 16))
            .expect("request");
        server.handle_notification(Notification {
            method: "$/cancelRequest".to_owned(),
            params: serde_json::json!({ "id": "complete" }),
        });
        assert!(server.parked.is_empty());
        let answered = responses(&client);
        let [response] = answered.as_slice() else {
            panic!("one response: {answered:?}");
        };
        assert_eq!(
            response
                .response_result
                .as_ref()
                .err()
                .map(|error| error.code),
            Some(REQUEST_CANCELLED)
        );
    }

    /// Two checks have one tree of a file between them, and what a text that is gone was read as goes.
    #[test]
    fn checks_share_the_trees_of_files_that_stay() {
        let (connection, _client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let folder = std::env::temp_dir().join("lilac-lsp-shared-trees");
        let _ = std::fs::create_dir_all(folder.join("A"));
        std::fs::write(
            folder.join("A/other.lilac"),
            "other: function () nothing {}\n",
        )
        .unwrap();
        std::fs::write(folder.join("main.lilac"), "").unwrap();
        let uri = Url::from_file_path(folder.join("main.lilac")).expect("uri");
        let mut check = |version: i32, text: &str| {
            if version == 1 {
                open(&mut server, &uri, text);
            } else {
                change(&mut server, &uri, version, text);
            }
            let mut job = job(&server);
            job.root = Some(folder.clone());
            job.parsed = server.parsed.clone();
            let compiled = job.run().expect("not cancelled");
            server.finish_compile(compiled.generation, Outcome::Compiled(Box::new(compiled)));
            let analysis = server.project.as_ref().unwrap().session.analysis().unwrap();
            let decl = |name: &str| {
                let mut defs = analysis.resolved.defs.iter();
                let def = defs.find(|def| def.name == name).expect(name);
                let lilac_resolve::DefKind::Func(decl) = &def.kind else {
                    panic!("a function");
                };
                Arc::clone(decl)
            };
            (decl("main"), decl("other"))
        };
        let (main, other) = check(1, "main: function () nothing {}\n");
        let (next_main, next_other) = check(2, "main: function () nothing {\n}\n");
        assert!(Arc::ptr_eq(&other, &next_other));
        assert!(!Arc::ptr_eq(&main, &next_main));
        // The worker may still be freeing the first check.
        while Arc::strong_count(&main) > 1 {
            std::thread::yield_now();
        }
    }

    /// A library's file is published once and not after each compile, and again when its
    /// problems change. Without hints, one with nothing else to say never is.
    #[test]
    fn a_file_is_published_when_its_problems_change() {
        let dir = std::env::temp_dir().join("lilac-lsp-changed-problems");
        std::fs::create_dir_all(&dir).expect("creates the folder");
        let main = Url::from_file_path(dir.join("main.lilac")).expect("uri");
        let code = "main: function () nothing {\n    helper()\n}\n";
        let unused = "helper: function () nothing {\n    unused: @bit8 = 1\n}\n";
        let wrong = "helper: function () nothing {\n    unused: @bit8 = what\n}\n";
        let files = |client: &Connection| -> Vec<String> {
            let notifications = client
                .receiver
                .try_iter()
                .filter_map(|message| match message {
                    Message::Notification(notification) => Some(notification),
                    _ => None,
                });
            let published = notifications
                .filter(|notification| notification.method == "textDocument/publishDiagnostics");
            let mut names: Vec<String> = published
                .filter_map(|notification| {
                    let uri = notification.params["uri"].as_str()?;
                    Some(uri.rsplit('/').next()?.to_owned())
                })
                // The open one, each of whose texts has its own.
                .filter(|name| name != "main.lilac")
                .collect();
            names.sort();
            names
        };

        for sends_hints in [true, false] {
            std::fs::write(dir.join("helper.lilac"), unused).expect("writes a file");
            let (connection, client) = Connection::memory();
            let mut server = Server::new(connection, Some(dir.clone()), Vec::new(), false);
            server.options.sends_hints = sends_hints;
            open(&mut server, &main, code);
            let mut check = |version: i32| {
                change(&mut server, &main, version, code);
                let compiled = job(&server).run().expect("not cancelled");
                server.finish_compile(compiled.generation, Outcome::Compiled(Box::new(compiled)));
                files(&client)
            };
            let hinted = if sends_hints {
                vec!["helper.lilac"]
            } else {
                vec![]
            };
            assert_eq!(check(2), hinted);
            assert_eq!(check(3), Vec::<String>::new());
            std::fs::write(dir.join("helper.lilac"), wrong).expect("writes a file");
            assert_eq!(check(4), ["helper.lilac"]);
            assert_eq!(check(5), Vec::<String>::new());
            std::fs::write(dir.join("helper.lilac"), unused).expect("writes a file");
            assert_eq!(check(6), ["helper.lilac"]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A cancelled compile installs and publishes nothing: the previous
    /// analysis keeps answering requests. A job whose token is set stops.
    #[test]
    fn a_cancelled_compile_changes_nothing() {
        let (connection, client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let dir = std::env::temp_dir().join("lilac-lsp-cancelled-compile");
        let uri = Url::from_file_path(dir.join("main.lilac")).expect("uri");
        open(&mut server, &uri, "main: function () nothing {\n}\n");
        let first = job(&server).run().expect("not cancelled");
        let first_generation = first.generation;
        server.finish_compile(first_generation, Outcome::Compiled(Box::new(first)));
        assert_eq!(published(&client), vec![1]);

        change(
            &mut server,
            &uri,
            2,
            "main: function () nothing {\n    x: @bit8 = y\n}\n",
        );
        let cancelled = job(&server);
        cancelled.cancel.store(true, Ordering::Relaxed);
        assert!(cancelled.run().is_none());
        server.finish_compile(cancelled.generation, Outcome::Cancelled);
        assert_eq!(published(&client), Vec::<i32>::new());
        assert_eq!(server.compiled, Some(first_generation));
        assert!(server.retained_for(&uri).is_some());
    }

    /// When the next compile is due while one runs, the running one is
    /// cancelled rather than waited for.
    #[test]
    fn a_due_compile_cancels_the_running_one() {
        let (connection, _client) = Connection::memory();
        let mut server = Server::new(connection, None, Vec::new(), false);
        let dir = std::env::temp_dir().join("lilac-lsp-due-compile");
        let uri = Url::from_file_path(dir.join("main.lilac")).expect("uri");
        open(&mut server, &uri, "main: function () nothing {\n}\n");
        server.start_compile();
        let running = server.running.clone().expect("a compile runs");
        change(&mut server, &uri, 2, "main: function () nothing {\n\n}\n");
        assert!(!running.load(Ordering::Relaxed));
        server.compile_due();
        assert!(running.load(Ordering::Relaxed));
        assert!(server.deadline.is_some(), "the due compile still waits");
    }

    #[test]
    fn guarded_turns_a_panic_into_its_message() {
        let formatted = 7;
        assert_eq!(compile::guarded(|| 3), Ok(3));
        assert_eq!(
            compile::guarded(|| -> u8 { panic!("static") }),
            Err("static".to_owned())
        );
        assert_eq!(
            compile::guarded(|| -> u8 { panic!("value {formatted}") }),
            Err("value 7".to_owned())
        );
    }
}
