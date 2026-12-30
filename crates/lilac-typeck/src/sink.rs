//! Where the checker's diagnostics go ([`Sink`]).

use lilac_error::{Diagnostic, Diags, ErrorGuaranteed, Level};
use lilac_span::Span;

use crate::Requirement;

/// A diagnostic held while an instance body is checked, with what the
/// checker knows about it.
#[derive(Clone, Debug)]
pub(crate) struct Pending {
    pub diagnostic: Diagnostic,
    /// The duck-typing requirement it reports; a generic instance folds
    /// these into one `E042`.
    pub requirement: Option<Requirement>,
    /// Whether it is about a type containing a generic parameter, which a
    /// template check cannot decide, so it drops it.
    pub dependent: bool,
    /// Whether some generic arguments could make it pass: only then is a
    /// template's error an instance's requirement, never the body's own
    /// (`GenericErrors::template_errors`). Never set when `dependent` is not.
    pub varies: bool,
}

/// The checker's diagnostic sink.
///
/// Outside instance bodies a diagnostic goes straight to the session's
/// [`Diags`]. While a body is checked they are held ([`Sink::hold`]), and
/// once the body is done the checker decides what to report
/// (`Checker::settle`): each as it is, folded into `E042`, or dropped.
pub(crate) struct Sink<'a> {
    diags: &'a mut Diags,
    /// The diagnostics of the body being checked, when one is.
    held: Option<Vec<Pending>>,
    /// The token of an error kept to report at the end, folded into its
    /// instance's `E042` (`Checker::emit_failures`).
    kept: Option<ErrorGuaranteed>,
    /// How often the body being checked met something that failed elsewhere, whose
    /// error isn't among those held: a type, or the function of a call.
    poisoned: usize,
}

/// What was held before a [`Sink::hold`], for the matching [`Sink::release`].
pub(crate) struct Outer {
    held: Option<Vec<Pending>>,
    poisoned: usize,
}

impl Outer {
    /// Whether that hold is inside another body.
    pub(crate) fn is_body(&self) -> bool {
        self.held.is_some()
    }
}

impl<'a> Sink<'a> {
    pub(crate) fn new(diags: &'a mut Diags) -> Self {
        Self {
            diags,
            held: None,
            kept: None,
            poisoned: 0,
        }
    }

    /// Reports `diagnostic`, or holds it while a body is checked.
    pub(crate) fn emit(&mut self, diagnostic: Diagnostic) -> ErrorGuaranteed {
        self.push(Pending {
            diagnostic,
            requirement: None,
            dependent: false,
            varies: false,
        })
    }

    /// Reports `pending`'s diagnostic, or holds it while a body is checked.
    pub(crate) fn push(&mut self, pending: Pending) -> ErrorGuaranteed {
        match &mut self.held {
            Some(held) => {
                let error = ErrorGuaranteed::held(&pending.diagnostic);
                held.push(pending);
                error
            }
            None => self.diags.emit(pending.diagnostic),
        }
    }

    /// Reports `diagnostic` now, also while a body is checked: an error
    /// about the whole check (`E068`), which no body may fold into `E042`
    /// or drop.
    pub(crate) fn report_now(&mut self, diagnostic: Diagnostic) -> ErrorGuaranteed {
        self.diags.emit(diagnostic)
    }

    /// Reports a warning, which says nothing about whether the body around
    /// it holds. One at the same place is reported once, however many types
    /// the function is compiled for.
    pub(crate) fn warn(&mut self, warning: Diagnostic) {
        self.diags.emit(warning);
    }

    /// How many diagnostics were reported.
    pub(crate) fn count(&self) -> usize {
        self.diags.diagnostics().len()
    }

    /// Moves the last `count` reported before those from `place` on.
    pub(crate) fn move_last(&mut self, count: usize, place: usize) {
        self.diags.move_last(count, place);
    }

    /// Whether nothing was reported, not even a warning.
    pub(crate) fn is_empty(&self) -> bool {
        self.diags.diagnostics().is_empty()
    }

    /// How many errors were reported (held ones not included).
    pub(crate) fn error_count(&self) -> usize {
        self.diags.error_count()
    }

    /// How many errors were reported or are held, and how often one was met
    /// again ([`Sink::note_poison`]): code that checked leaves it as it was.
    pub(crate) fn errors(&self) -> usize {
        let held = self.held.iter().flatten();
        self.diags.error_count()
            + self.poisoned
            + held
                .filter(|pending| pending.diagnostic.level == Level::Error)
                .count()
    }

    /// Whether the body being checked failed: an error is held, or it met one.
    pub(crate) fn holds_error(&self) -> bool {
        self.poisoned > 0 || self.held.as_deref().is_some_and(has_error)
    }

    /// Notes that the body being checked uses what failed, which is reported where
    /// that is. What follows in the body from having no type for it is no news.
    pub(crate) fn note_poison(&mut self) {
        if self.held.is_some() {
            self.poisoned += 1;
        }
    }

    /// Whether the code checked since the last [`Sink::hold`] uses what failed elsewhere.
    pub(crate) fn met_failure(&self) -> bool {
        self.poisoned > 0
    }

    /// Notes `diagnostic`, an error of a failed instance, which is reported
    /// at the end: what it left without a type is poison from now on.
    pub(crate) fn keep(&mut self, diagnostic: &Diagnostic) {
        if diagnostic.level == Level::Error {
            self.kept = Some(ErrorGuaranteed::held(diagnostic));
        }
    }

    /// The token for poison passed along after an error, reported, held or
    /// kept. Debug builds check there is one.
    pub(crate) fn already_reported(&self) -> ErrorGuaranteed {
        let held = self.held.iter().flatten();
        match held
            .into_iter()
            .find(|pending| pending.diagnostic.level == Level::Error)
        {
            Some(pending) => ErrorGuaranteed::held(&pending.diagnostic),
            None => self.kept.unwrap_or_else(|| self.diags.already_reported()),
        }
    }

    /// Starts holding diagnostics. Returns what was held so far, for the
    /// matching [`Sink::release`] to restore.
    pub(crate) fn hold(&mut self) -> Outer {
        Outer {
            held: self.held.replace(Vec::new()),
            poisoned: std::mem::take(&mut self.poisoned),
        }
    }

    /// Ends a [`Sink::hold`]: returns the diagnostics held since, and holds
    /// `outer` again.
    pub(crate) fn release(&mut self, outer: Outer) -> Vec<Pending> {
        self.poisoned = outer.poisoned;
        std::mem::replace(&mut self.held, outer.held).unwrap_or_default()
    }

    /// Ends a [`Sink::hold`] around a look at the code at `span`, whose own errors
    /// are reported elsewhere. Others are passed on: a type the code names
    /// may have been laid out just then, and that reports once.
    ///
    /// Every look whose errors are dropped goes through here: an error lost for good
    /// leaves a program that seems to be right. Gives whether there was one.
    pub(crate) fn release_outside(&mut self, outer: Outer, span: Span) -> bool {
        let held = self.release(outer);
        let failed = has_error(&held);
        for pending in held {
            let mut labels = pending.diagnostic.labels.iter();
            let at = labels.find(|label| label.primary).map(|label| label.span);
            let is_inside = at.is_some_and(|at| {
                at.file == span.file && span.lo.0 <= at.lo.0 && at.hi.0 <= span.hi.0
            });
            if !is_inside {
                self.push(pending);
            }
        }
        failed
    }
}

/// Whether any of `held` is an error.
pub(crate) fn has_error(held: &[Pending]) -> bool {
    held.iter()
        .any(|pending| pending.diagnostic.level == Level::Error)
}
