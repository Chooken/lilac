//! Decides the top-level conditionals ([`decide_conditions`]).
//!
//! It runs in rounds. Each checks the selectors of the open conditionals
//! and what they reach, nothing else, since the rest may name items no arm
//! has brought in yet, and evaluates them. A selector that fails is tried
//! again in a later round while others still get decided: it may name an
//! item one of them declares. Conditionals inside an arm open once it is
//! picked. A round's diagnostics are scratch: only a stuck selector's own
//! errors (those inside its condition) are reported, and the check of the
//! whole program reports everything else.

use lilac_const::{Evaluator, Value};
use lilac_error::{codes, Diagnostic, Diags, Level};
use lilac_hir::HirProgram;
use lilac_resolve::{ConditionId, Resolved};
use lilac_span::hash::HashMap;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeRef, Types};

use crate::{body, Checker, Env, Options};

/// What became of one selector.
enum Selected {
    /// Checking it reported an error.
    Failed,
    /// It checks, and is not constant (`E039`).
    NotConstant,
    /// The index of the arm it selects.
    Arm(usize),
}

/// Decides every top-level conditional of `res`. One that cannot be decided
/// is reported and has no arm. Returns the editor sites inside the
/// conditions ([`HirProgram::add_sites`] takes them), over `types`, the
/// table [`crate::check`] then goes on with. A set [`Options::cancel`]
/// stops it between rounds (and the checks stop early), leaving the rest
/// undecided; the caller then stops the compile.
pub fn decide_conditions(
    res: &mut Resolved,
    types: &mut Types,
    diags: &mut Diags,
    options: &Options,
) -> HirProgram {
    let mut sites = HirProgram::default();
    loop {
        let open = res.open_conditions();
        if open.is_empty() || options.cancelled() {
            return sites;
        }
        // Scratch starts with the errors so far (the parser's), so poison
        // from a construct the parser reported finds its error.
        let mut scratch = Diags::new();
        for diagnostic in diags.diagnostics() {
            if diagnostic.level == Level::Error {
                scratch.emit(diagnostic.clone());
            }
        }
        let selected = select(res, types, &mut scratch, options, &open);
        if options.cancelled() {
            return sites;
        }
        // While some selector checks, the failed ones may be waiting on an
        // item it declares.
        let progress = selected
            .iter()
            .any(|(selected, _)| !matches!(selected, Selected::Failed));
        let mut decisions = HashMap::default();
        for (id, (selected, own)) in open.into_iter().zip(selected) {
            let tests = &res.conditions[id.0].tests;
            let arm = match selected {
                Selected::Arm(index) => Some(index),
                Selected::NotConstant => {
                    diags.emit(not_constant(tests));
                    None
                }
                Selected::Failed if progress => continue,
                Selected::Failed => {
                    report_stuck(&scratch, tests, diags);
                    None
                }
            };
            sites.add_sites(own);
            decisions.insert(id, arm);
        }
        res.decide(&decisions, diags);
    }
}

/// Checks and evaluates the selectors of `open`. Each comes with the editor
/// sites inside it.
fn select(
    res: &Resolved,
    types: &mut Types,
    diags: &mut Diags,
    options: &Options,
    open: &[ConditionId],
) -> Vec<(Selected, HirProgram)> {
    let mut checker = Checker::new(res, types, diags, options.clone());
    // Every hook is parked (`@entry` reaches the whole program) and queued
    // when something checked uses it.
    checker.work.park_hooks = true;
    checker.collect_hooks();
    checker.emit_failures();
    let ty = TypeRef::value(Builtin::Bit32.id());
    let mut selected = Vec::with_capacity(open.len());
    for id in open {
        let condition = &res.conditions[id.0];
        let selector = &condition.selector;
        let before = checker.diags.error_count();
        let empty_before = checker.empty_names;
        let env = Env {
            file: Some(condition.file),
            ..Env::default()
        };
        drop(checker.out.take_sites());
        let hir = checker.with_env(env, |c| {
            let mut fcx = body::FnCx::new(Span::dummy());
            let hir = c.check_expr(&mut fcx, selector, Some(ty.id));
            c.coerce(hir, ty, selector.span())
        });
        let sites = checker.out.take_sites();
        checker.check_used(&hir);
        checker.drain_queue();
        checker.check_constant_cycles();
        checker.emit_failures();
        // A tag or member still being typed leaves the selector undecided
        // (the parser reported it).
        let decided = checker.diags.error_count() == before && checker.empty_names == empty_before;
        let outcome = if decided {
            match Evaluator::new(&checker).constant(&hir) {
                Some(Value::Int(bits, _)) => {
                    Selected::Arm(usize::try_from(bits).unwrap_or(usize::MAX))
                }
                _ => Selected::NotConstant,
            }
        } else {
            Selected::Failed
        };
        selected.push((outcome, sites));
    }
    selected
}

/// `E039` at the condition of a conditional that checks but is not
/// constant.
fn not_constant(tests: &[Span]) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(codes::E039, "a top-level condition must be constant");
    for (at, span) in tests.iter().enumerate() {
        diagnostic = diagnostic.label(*span, at == 0, "not a constant expression");
    }
    diagnostic.help("conditions over items may only use constants, `=>` functions and `@builtin`")
}

/// Reports why a selector that never checked failed: its errors inside the
/// condition, or `E039` when they all lie elsewhere (in code it calls).
fn report_stuck(scratch: &Diags, tests: &[Span], diags: &mut Diags) {
    let inside = |span: Span| {
        tests
            .iter()
            .any(|test| test.file == span.file && test.lo.0 <= span.lo.0 && span.hi.0 <= test.hi.0)
    };
    let mut reported = false;
    for diagnostic in scratch.diagnostics() {
        let primary = diagnostic.labels.iter().find(|label| label.primary);
        if diagnostic.level == Level::Error && primary.is_some_and(|label| inside(label.span)) {
            diags.emit(diagnostic.clone());
            reported = true;
        }
    }
    if !reported {
        diags.emit(
            not_constant(tests)
                .note("checking it failed in code it uses, reported where that code is used"),
        );
    }
}
