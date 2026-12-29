//! The fixes that can be made unasked, which `lilac fix` and an editor's
//! "fix all" make.

use lilac_error::{codes, Diagnostic, Level, Suggestion};
use lilac_span::hash::HashSet;
use lilac_span::{BytePos, FileId};

use crate::Session;

/// A fix to the user's own code, and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub suggestion: Suggestion,
    pub help: String,
}

impl Session {
    /// The sure fixes ([`Suggestion::is_sure`]) in the project's own files, or in
    /// those of the library that was compiled on its own, of a compile that kept
    /// its analysis ([`crate::Keep::Partial`]).
    ///
    /// While a file does not parse, only the fixes that help it parse: the
    /// names it declares are missing, so the other errors may not be real. And none
    /// where another error, with no such fix, is: it is not all that is wrong there
    /// (`List[Action]` of a function type wants a `ref`, and may not hold one).
    #[must_use]
    pub fn sure_fixes(&self) -> Vec<Fix> {
        let Some(analysis) = self.analysis() else {
            return Vec::new();
        };
        let errors = || {
            let found = self.diags.diagnostics().iter();
            found.filter(|diagnostic| diagnostic.level == Level::Error)
        };
        let is_unparsed = errors().any(is_syntax_error);

        let unfixed: HashSet<(FileId, BytePos)> = errors()
            .filter(|error| sure_fix(error).is_none())
            .filter_map(start)
            .collect();

        let mut fixes: Vec<Fix> = errors()
            .filter(|error| !is_unparsed || is_syntax_error(error))
            .filter(|error| start(error).is_none_or(|start| !unfixed.contains(&start)))
            .filter_map(sure_fix)
            .collect();
        fixes.extend(self.output.old_words.iter().map(|word| Fix {
            suggestion: Suggestion {
                span: *word,
                replacement: "ref".to_owned(),
                is_sure: true,
            },
            help: "`lent` is the old name for `ref`".to_owned(),
        }));
        fixes.retain(|fix| self.is_own_file(&analysis.resolved, fix.suggestion.span.file));
        fixes
    }

    /// How many errors the last compile found in how files are written.
    #[must_use]
    pub fn syntax_error_count(&self) -> usize {
        let found = self.diags.diagnostics().iter();
        found.filter(|found| is_syntax_error(found)).count()
    }
}

fn is_syntax_error(diagnostic: &Diagnostic) -> bool {
    [codes::E000.id(), codes::E001.id()].contains(&diagnostic.code)
}

/// Where `error` is.
fn start(error: &Diagnostic) -> Option<(FileId, BytePos)> {
    let label = error.labels.iter().find(|label| label.primary)?;
    Some((label.span.file, label.span.lo))
}

/// The sure fix of `error`, unless it has several, which leave a choice.
fn sure_fix(error: &Diagnostic) -> Option<Fix> {
    let mut sure = error.helps.iter().filter_map(|help| {
        let suggestion = help.fix.clone().filter(|fix| fix.is_sure)?;
        let help = help.text.clone();
        Some(Fix { suggestion, help })
    });
    let first = sure.next()?;
    sure.next().is_none().then_some(first)
}
