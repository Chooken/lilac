//! What a missing name is called now, from the `[renamed]` lists of the libraries
//! and of the project ([`lilac_resolve::renames`]).
//!
//! A list is read only here, when a name is missing. It goes before any other guess at what was
//! meant: the name may be another thing's by now, somewhere else.

use lilac_error::Diagnostic;
use lilac_resolve::renames::{split, Rename};
use lilac_resolve::{DefId, Lookup, NsId, Segment};
use lilac_span::Span;

use crate::paths::{segment_spans, Head};
use crate::suggest::add_using;
use crate::Checker;

/// How a file can say a new name.
enum Spelling {
    /// These words, in place of the path's segments from this one to the missing one.
    Words(usize, String),
    /// It needs a `using` of this namespace first.
    Using(String),
}

impl Checker<'_> {
    /// `diagnostic`, about the name or path `name` at `span`, which names nothing, with the
    /// new name of the first segment that doesn't. `None` when no list has it.
    pub(crate) fn renamed_item(
        &self,
        diagnostic: &Diagnostic,
        name: &str,
        span: Span,
    ) -> Option<Diagnostic> {
        if self.res.renames.is_empty() {
            return None;
        }

        // The namespace each segment names, up to the missing one.
        let mut walked: Vec<NsId> = Vec::new();
        let mut segments = name.split('.');
        let missing = loop {
            let segment = segments.next()?;
            let found = match walked.last() {
                None => match self.lookup_head(segment) {
                    Head::One(found) => Some(found),
                    Head::Ambiguous(_) => return None,
                    Head::Missing => None,
                },
                Some(ns) => self.res.ns_member(*ns, segment, self.file_ns()),
            };
            match found {
                Some(Segment::Ns(ns)) => walked.push(ns),
                // Past an item it goes on in that: `renamed_member`.
                Some(Segment::Def(_)) => return None,
                None => break segment,
            }
        };

        let holders = match walked.last() {
            Some(ns) => vec![*ns],
            None => self.res.searched(self.file()),
        };
        let mut found: Vec<(&Rename, Segment)> = Vec::new();
        for holder in holders {
            for entry in self
                .res
                .renames
                .of(self.res.namespace_path(holder), missing)
            {
                let is_new = found.iter().all(|(other, _)| other.new != entry.new);
                // One whose new name is not there is the list's mistake.
                if let Some(target) = self.res.find(&entry.new).filter(|_| is_new) {
                    found.push((entry, target));
                }
            }
        }

        let spans = segment_spans(span, name);
        let is_sure = found.len() == 1;
        let mut told: Option<Diagnostic> = None;
        for (entry, target) in found {
            let diagnostic = told.take().unwrap_or_else(|| diagnostic.clone());
            told = Some(match (self.spelling(entry, target, &walked), &spans) {
                (Spelling::Using(path), _) => {
                    let using = format!("using {path}");
                    let help = format!("{}; add `{using}`", entry.says());
                    add_using(self, diagnostic, is_sure, &using, &help)
                }
                (Spelling::Words(first, words), Some(spans)) => {
                    let (first, last) = (spans[first], spans[walked.len()]);
                    let at = Span::new(first.lo.0, last.hi.0, first.file);
                    diagnostic.fix_if(is_sure, at, words, entry.says())
                }
                (Spelling::Words(..), None) => diagnostic.help(entry.says()),
            });
        }
        told
    }

    /// How this file says `entry`'s new name, which is `target`, after the namespaces
    /// `walked`.
    fn spelling(&self, entry: &Rename, target: Segment, walked: &[NsId]) -> Spelling {
        // As much of the path as is right stays.
        for (at, ns) in walked.iter().enumerate().rev() {
            let holder = self.res.namespace_path(*ns);
            let rest = match holder {
                "" => Some(entry.new.as_str()),
                _ => entry
                    .new
                    .strip_prefix(holder)
                    .and_then(|rest| rest.strip_prefix('.')),
            };
            if let Some(rest) = rest {
                return Spelling::Words(at + 1, rest.to_owned());
            }
        }
        let whole = Spelling::Words(0, entry.new.clone());
        if !walked.is_empty() {
            return whole;
        }

        match target {
            Segment::Ns(ns) => {
                let (_, last) = split(&entry.new);
                match self.lookup_head(last) {
                    Head::One(Segment::Ns(found)) if found == ns => {
                        Spelling::Words(0, last.to_owned())
                    }
                    _ => whole,
                }
            }
            Segment::Def(def) => {
                // A member is said after its type.
                let owner = self.res.def(def).parent;
                let item = self.res.def(owner.unwrap_or(def));
                let short = match owner {
                    Some(_) => format!("{}.{}", item.name, self.res.def(def).name),
                    None => item.name.clone(),
                };
                let holder = self.res.namespace_path(item.ns);
                match self.res.lookup(self.file(), &item.name) {
                    Some(Lookup::One(found)) if *found == owner.unwrap_or(def) => {
                        Spelling::Words(0, short)
                    }
                    None if !holder.is_empty() && self.using_site().is_some() => {
                        Spelling::Using(holder.to_owned())
                    }
                    _ => whole,
                }
            }
        }
    }

    /// `diagnostic`, about the missing member `name` of `owner` at `span`, with the
    /// member's new name.
    pub(crate) fn renamed_member(
        &self,
        diagnostic: &Diagnostic,
        owner: DefId,
        name: &str,
        span: Span,
    ) -> Option<Diagnostic> {
        if self.res.renames.is_empty() {
            return None;
        }
        let holder = self.res.qualified_name(owner);
        let mut entries = self.res.renames.of(&holder, name);
        let entry = entries.find(|entry| {
            let (now_in, now) = split(&entry.new);
            now_in == holder && self.res.member(owner, now).is_some()
        })?;
        let (_, now) = split(&entry.new);
        Some(diagnostic.clone().fix(span, now, entry.says()))
    }
}
