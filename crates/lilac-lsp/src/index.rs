//! Analysis index derived from the retained session (editor queries).

use lilac_driver::{Analysis, LirStage, Session};
use lilac_hir::{AliasSite, HirExprKind, HoleSite, LocalSite, NameSite, SemanticSite};
use lilac_ir::LirModule;
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::HashMap;
use lilac_span::{FileId, Span};
use lilac_ty::TypeRef;
use lsp_types::Url;
use std::mem::take;

use crate::changing::Opposites;

/// Display info for one definition (hover / go-to-definition).
#[derive(Clone, Debug)]
pub struct DefInfo {
    /// Local (unqualified) name.
    pub name: String,
    /// Namespace- (and owner-) qualified name.
    pub qualified: String,
    /// `function`/`hook`/`structure`/`either`/`const`/`field`.
    pub kind: &'static str,
    /// Whole-declaration span.
    pub span: Span,
    /// The declaration name's token span (the whole span's leading token).
    pub name_span: Span,
    /// Owning object or enum, for members and variants.
    pub parent: Option<DefId>,
}

/// Derived index: definitions, resolved uses, and what the bodies say. The bodies go once it is made:
/// with those of every instance they are the largest that a check has.
#[derive(Clone, Debug, Default)]
pub struct AnalysisIndex {
    /// `DefId` → display info.
    pub defs: HashMap<DefId, DefInfo>,
    /// Resolved uses, deduped and sorted by `(file, lo)`.
    pub uses: Vec<NameSite>,
    /// The type of each checked expression, by its place; of a generic body the first instance's.
    pub exprs: Vec<(Span, TypeRef)>,
    /// Each place where a local goes to someone else, and that local's declaration; sorted, and each
    /// once.
    pub moves: Vec<(Span, Span)>,
    /// The comparisons of a type that hasn't the opposite operator; sorted, and each once.
    pub without_opposite: Vec<Span>,
    /// Non-item semantic-token sites (locals, parameters, type names,
    /// builtins), deduped by `(span, kind)` and sorted by `(file, lo)`.
    pub semantics: Vec<SemanticSite>,
    /// Local and parameter names, each linked to its declaration; deduped
    /// and sorted by `(file, lo)`.
    pub locals: Vec<LocalSite>,
    /// `using … as` alias names, each linked to its declaration: every
    /// declaration (as its own site) and every path head naming one;
    /// deduped and sorted by `(file, lo)`.
    pub aliases: Vec<AliasSite>,
    /// F-string holes with their `@format` hooks, deduped by `(span,
    /// type, hook)` and sorted by `(file, lo)`; a hole in a generic body
    /// can have one per instance.
    pub holes: Vec<HoleSite>,
}

/// The IR modules captured at each pipeline boundary during a compile.
#[derive(Clone, Debug, Default)]
pub struct LirStages {
    /// Stage name → module as it stood at that boundary, in pipeline order.
    pub modules: Vec<(LirStage, LirModule)>,
}

/// A retained compile: the session plus its derived index and URI maps.
pub struct Retained {
    /// The last compile's session (owns the source map and analysis).
    pub session: Session,
    /// Derived index for editor queries.
    pub index: AnalysisIndex,
    /// `FileId` → document URI.
    pub file_uris: HashMap<FileId, Url>,
    /// Document URI → `FileId`.
    pub uri_files: HashMap<Url, FileId>,
    /// IR modules captured at each pipeline boundary.
    pub stages: LirStages,
    /// Only for a program that works on code ([`crate::meaning`]).
    pub(crate) meaning: Option<crate::meaning::Index>,
    /// Only for an editor that shows them ([`Self::find_copies`]).
    pub(crate) copies: Option<HashMap<FileId, Vec<lilac_driver::Finding>>>,
}

impl Retained {
    /// Builds a retained compile from a finished session and its URI maps.
    #[must_use]
    pub fn build(
        session: Session,
        file_uris: HashMap<FileId, Url>,
        uri_files: HashMap<Url, FileId>,
    ) -> Self {
        Self::build_with(session, file_uris, uri_files, LirStages::default(), false)
    }

    /// Builds a retained compile that carries the captured IR stages, and what is copied where if
    /// `finds_copies`.
    #[must_use]
    pub fn build_with(
        mut session: Session,
        file_uris: HashMap<FileId, Url>,
        uri_files: HashMap<Url, FileId>,
        stages: LirStages,
        finds_copies: bool,
    ) -> Self {
        let copies = finds_copies.then(|| copies_of(&session));
        let mut analysis = session.output.analysis.take();
        let index = analysis
            .as_mut()
            .map_or_else(AnalysisIndex::default, build_index);
        let mut retained = Self {
            session,
            index,
            file_uris,
            uri_files,
            stages,
            meaning: None,
            copies,
        };
        if let Some(mut analysis) = analysis {
            if retained.session.config.keep_meaning {
                retained.meaning = Some(crate::meaning::Index::new(&retained, &mut analysis));
            }
            analysis.hir.funcs = Vec::new();
            analysis.templates = Vec::new();
            retained.session.output.analysis = Some(analysis);
        }
        retained
    }
}

fn copies_of(session: &Session) -> HashMap<FileId, Vec<lilac_driver::Finding>> {
    let mut files: HashMap<FileId, Vec<lilac_driver::Finding>> = HashMap::default();
    for finding in session.findings(lilac_driver::Report::Copies) {
        files.entry(finding.span.file).or_default().push(finding);
    }
    files
}

/// Builds the index from a session's retained analysis, whose lists it takes.
fn build_index(analysis: &mut Analysis) -> AnalysisIndex {
    let resolved = &analysis.resolved;
    let mut defs = HashMap::default();
    for id in resolved.ids() {
        let def = resolved.def(id);
        let kind = match &def.kind {
            DefKind::Func(_) => "function",
            DefKind::Hook(_) => "hook",
            DefKind::Object { .. } => "structure",
            DefKind::Enum { .. } => "either",
            DefKind::Alias(_) => "alias",
            DefKind::Const { .. } => "const",
            DefKind::Global { .. } => "global",
            DefKind::Field(_) => "field",
            DefKind::Variant { .. } => "variant",
        };
        defs.insert(
            id,
            DefInfo {
                name: def.name.clone(),
                qualified: resolved.qualified_name(id),
                kind,
                span: def.span,
                name_span: def.name_span,
                parent: def.parent,
            },
        );
    }

    let mut uses = take(&mut analysis.hir.uses);
    uses.sort_by_key(|s| (s.span.file.0, s.span.lo.0, s.span.hi.0, s.def.0));
    uses.dedup_by_key(|s| (s.span.file.0, s.span.lo.0, s.span.hi.0, s.def.0));
    uses.shrink_to_fit();

    let mut locals = take(&mut analysis.hir.locals);
    locals.sort_by_key(|site| (site.span.file.0, site.span.lo.0, site.span.hi.0));
    locals.dedup();
    locals.shrink_to_fit();

    let mut aliases = take(&mut analysis.hir.alias_uses);
    aliases.extend(resolved.files.values().flat_map(|scope| {
        scope.aliases.values().map(|(_, decl)| AliasSite {
            span: *decl,
            decl: *decl,
        })
    }));
    aliases.retain(|site| !site.span.is_dummy());
    aliases.sort_by_key(|site| (site.span.file.0, site.span.lo.0, site.span.hi.0));
    aliases.dedup();

    let mut holes = take(&mut analysis.hir.holes);
    holes.sort_by_key(hole_key);
    holes.dedup_by_key(|site| hole_key(site));

    let mut semantics = take(&mut analysis.semantics);
    semantics.shrink_to_fit();

    let mut exprs = Vec::new();
    let mut moves = Vec::new();
    let mut without_opposite = Vec::new();
    let mut opposites = Opposites::new(analysis);
    for func in analysis.hir.funcs.iter().chain(&analysis.templates) {
        let Some(body) = &func.body else { continue };
        body.walk_exprs(&mut |expr| {
            exprs.push((expr.span, expr.ty));
            match &expr.kind {
                HirExprKind::Move(value) => {
                    if let HirExprKind::Local(local) = &value.kind {
                        moves.push((expr.span, func.locals[local.0 as usize].span));
                    }
                }
                HirExprKind::Call { callee, .. } if opposites.lacks_one(callee) => {
                    without_opposite.push(expr.span);
                }
                _ => {}
            }
        });
    }
    for value in analysis.hir.consts.values() {
        value.walk(&mut |expr| exprs.push((expr.span, expr.ty)));
    }
    exprs.sort_by_key(|(at, _)| place(*at));
    exprs.dedup_by_key(|(at, _)| *at);
    exprs.shrink_to_fit();
    moves.sort_unstable_by_key(|(at, decl)| (place(*at), place(*decl)));
    moves.dedup();
    moves.shrink_to_fit();
    without_opposite.sort_unstable_by_key(|at| place(*at));
    without_opposite.dedup();

    AnalysisIndex {
        defs,
        uses,
        exprs,
        moves,
        without_opposite,
        semantics,
        locals,
        aliases,
        holes,
    }
}

/// What orders places.
pub(crate) fn place(span: Span) -> (u32, u32, u32) {
    (span.file.0, span.lo.0, span.hi.0)
}

/// What orders and dedupes [`HoleSite`]s.
fn hole_key(site: &HoleSite) -> (u32, u32, u32, u32, u32) {
    let span = site.span;
    (span.file.0, span.lo.0, span.hi.0, site.ty.0, site.hook.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lilac_span::hash::HashMap;

    use lilac_span::FileId;
    use lsp_types::Url;

    fn retained(src: &str) -> Retained {
        let mut session = lilac_driver::Session::new();
        session.config.keep_analysis = lilac_driver::Keep::Analysis;
        let _ = session.compile_lir("test.lilac", src);
        let uri = Url::parse("file:///c:/test.lilac").expect("uri");
        Retained::build(
            session,
            HashMap::from_iter([(FileId(0), uri.clone())]),
            HashMap::from_iter([(uri, FileId(0))]),
        )
    }

    #[test]
    fn retained_carries_captured_stages() {
        let mut session = lilac_driver::Session::new();
        let mut stages = LirStages::default();
        let _ = session.compile_lir_with_stages(
            "t.lilac",
            "main: function () nothing {\n}\n",
            &mut |name, lir| {
                stages.modules.push((name, lir.clone()));
            },
        );
        let uri = Url::parse("file:///c:/t.lilac").expect("uri");
        let retained = Retained::build_with(
            session,
            HashMap::from_iter([(FileId(0), uri.clone())]),
            HashMap::from_iter([(uri, FileId(0))]),
            stages,
            false,
        );
        let names: Vec<&str> = retained
            .stages
            .modules
            .iter()
            .map(|(stage, _)| stage.name())
            .collect();
        assert_eq!(names, vec!["lower", "runtime", "final"]);
    }

    #[test]
    fn index_has_defs_uses_and_exprs_and_no_body_is_kept() {
        let retained =
            retained("pi: @bit32 = 0x2A\nmain: function () nothing {\n    x: @bit32 = pi\n}\n");
        assert!(retained
            .index
            .defs
            .values()
            .any(|d| d.name == "pi" && d.kind == "global"));
        assert!(retained
            .index
            .defs
            .values()
            .any(|d| d.name == "main" && d.kind == "function"));
        assert!(!retained.index.uses.is_empty());
        assert!(!retained.index.exprs.is_empty());
        let analysis = retained.session.analysis().expect("it checked");
        assert!(analysis.hir.funcs.is_empty() && analysis.templates.is_empty());
    }

    #[test]
    fn index_qualifies_member_hooks_by_owner() {
        let retained = retained(
            "Int64: structure {\n    data: @bit64\n\
             @add: function (lhs: Int64, rhs: Int64) Int64 => lhs\n}\n\
             main: function () nothing {\n}\n",
        );
        assert!(
            retained
                .index
                .defs
                .values()
                .any(|d| d.name == "@add" && d.qualified == "Int64.@add" && d.kind == "hook"),
            "{:?}",
            retained
                .index
                .defs
                .values()
                .map(|d| &d.qualified)
                .collect::<Vec<_>>()
        );
    }
}
