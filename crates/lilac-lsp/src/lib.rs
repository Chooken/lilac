//! Lilac language server: lifecycle and message loop.

#![forbid(unsafe_code)]

use std::error::Error;

use lilac_driver::Planted;
use lsp_server::Connection;
use lsp_types::{
    CodeActionKind, CodeActionOptions, CodeActionProviderCapability, CompletionOptions,
    HoverProviderCapability, InitializeParams, OneOf, RenameOptions, SemanticTokenModifier,
    SemanticTokenType, SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions,
    SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo, SignatureHelpOptions,
    TextDocumentSyncCapability, TextDocumentSyncKind, TypeDefinitionProviderCapability,
    WorkDoneProgressOptions,
};

/// Legend token types, in the index order shared by the encoder
/// (`handlers::semantic_tokens`) and the `VSCode` `semanticTokenScopes`.
pub(crate) const TOKEN_TYPES: [SemanticTokenType; 8] = [
    SemanticTokenType::FUNCTION,
    SemanticTokenType::TYPE,
    SemanticTokenType::ENUM,
    SemanticTokenType::PROPERTY,
    SemanticTokenType::ENUM_MEMBER,
    SemanticTokenType::VARIABLE,
    SemanticTokenType::PARAMETER,
    SemanticTokenType::NAMESPACE,
];

/// Legend token modifiers, in the index order of the encoder's bits.
pub(crate) const TOKEN_MODIFIERS: [SemanticTokenModifier; 2] = [
    SemanticTokenModifier::DEFAULT_LIBRARY,
    SemanticTokenModifier::READONLY,
];

pub mod actions;
pub mod changing;
pub mod compile;
pub mod complete;
pub mod context;
pub mod convert;
pub mod docs;
pub mod documents;
pub mod fs;
pub mod handlers;
pub mod hints;
pub mod index;
pub mod lir;
pub mod manifest;
pub mod meaning;
pub mod navigate;
pub mod render;
mod requirements;
pub mod roots;
pub mod server;
pub mod trees;
pub mod trying;
pub mod workspace;

/// Runs the server over `connection` until the client sends `exit`.
///
/// Returns `Ok(())` when `exit` follows a `shutdown`, and an error when `exit`
/// arrives first (the client violated the protocol).
pub fn run(connection: Connection) -> Result<(), Box<dyn Error + Send + Sync>> {
    start(connection)?.main_loop()
}

/// Answers the client's `initialize`, and gives the server that does the rest.
///
/// # Errors
///
/// When the client begins with something else.
pub fn start(connection: Connection) -> Result<server::Server, Box<dyn Error + Send + Sync>> {
    let (id, params) = connection.initialize_start()?;
    let params: InitializeParams = serde_json::from_value(params)?;

    let capabilities = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(
            TextDocumentSyncKind::INCREMENTAL,
        )),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".to_owned(), "@".to_owned()]),
            ..CompletionOptions::default()
        }),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: Some(vec!["(".to_owned(), ",".to_owned()]),
            retrigger_characters: None,
            work_done_progress_options: WorkDoneProgressOptions::default(),
        }),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![
                CodeActionKind::QUICKFIX,
                CodeActionKind::REFACTOR_REWRITE,
                CodeActionKind::REFACTOR_EXTRACT,
                CodeActionKind::from(actions::FIX_ALL),
            ]),
            resolve_provider: Some(true),
            ..CodeActionOptions::default()
        })),
        definition_provider: Some(OneOf::Left(true)),
        type_definition_provider: Some(TypeDefinitionProviderCapability::Simple(true)),
        references_provider: Some(OneOf::Left(true)),
        document_highlight_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        workspace_symbol_provider: Some(OneOf::Left(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        })),
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                work_done_progress_options: WorkDoneProgressOptions::default(),
                legend: SemanticTokensLegend {
                    token_types: TOKEN_TYPES.to_vec(),
                    token_modifiers: TOKEN_MODIFIERS.to_vec(),
                },
                range: Some(false),
                full: Some(SemanticTokensFullOptions::Bool(true)),
            },
        )),
        ..ServerCapabilities::default()
    };
    let server_info = ServerInfo {
        name: "lilac-lsp".to_owned(),
        version: Some(env!("CARGO_PKG_VERSION").to_owned()),
    };
    connection.initialize_finish(
        id,
        serde_json::json!({ "capabilities": capabilities, "serverInfo": server_info }),
    )?;

    let workspace = roots::root_from_params(&params);
    let libraries = roots::libraries_from_params(&params, workspace.as_deref());
    let watch_files = params
        .capabilities
        .workspace
        .as_ref()
        .and_then(|workspace| workspace.did_change_watched_files.as_ref())
        .and_then(|watched| watched.dynamic_registration)
        .unwrap_or(false);
    let refresh_tokens = params
        .capabilities
        .workspace
        .as_ref()
        .and_then(|workspace| workspace.semantic_tokens.as_ref())
        .and_then(|tokens| tokens.refresh_support)
        .unwrap_or(false);
    let mut options = params
        .initialization_options
        .as_ref()
        .map_or_else(server::Options::default, options_from);
    let actions = params.capabilities.text_document.as_ref();
    let actions = actions.and_then(|document| document.code_action.as_ref());
    options.resolves_actions = actions
        .and_then(|actions| actions.resolve_support.as_ref())
        .is_some_and(|support| support.properties.iter().any(|name| name == "edit"));
    let mut server =
        server::Server::with_options(connection, workspace, libraries, refresh_tokens, options);
    server.editor.copy_hints = params
        .initialization_options
        .as_ref()
        .and_then(|options| options.get("copyHints"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if watch_files {
        server.watch_files();
    }
    Ok(server)
}

/// `bundledLibraries` (a folder), `reportChecks`, `keepMeaning`, `hints`, and in a compiler with debug
/// assertions `plantedPanic` or `plantedEndless` (a function's name). There the variable
/// `LILAC_PLANTED_PANIC` is the same as the first, for trying it with a program as it is.
fn options_from(given: &serde_json::Value) -> server::Options {
    let text = |name| given.get(name).and_then(serde_json::Value::as_str);
    let mut options = server::Options::default();
    if let Some(folder) = text("bundledLibraries") {
        options.bundled = Some(folder.into());
    }
    options.keep_meaning = given
        .get("keepMeaning")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    options.report_checks = given
        .get("reportChecks")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    options.sends_hints = given
        .get("hints")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    if cfg!(debug_assertions) {
        let named = |kind, option| text(option).map(|name| (kind, name.to_owned()));
        options.planted = named(Planted::Panic, "plantedPanic")
            .or_else(|| named(Planted::Endless, "plantedEndless"))
            .or_else(|| {
                let name = std::env::var("LILAC_PLANTED_PANIC").ok()?;
                Some((Planted::Panic, name))
            });
    }
    options
}
