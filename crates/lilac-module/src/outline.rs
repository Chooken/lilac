//! What a file declares, apart from what its functions do. When an edit leaves
//! that as it was, everything checked of the other files still holds
//! (`docs/roadmap.md` 22.5).

use lilac_ast::{Conditional, FuncBody, Item, ItemKind};
use lilac_lex::{Lexer, Token, TokenKind};
use lilac_span::{FileId, SourceFile, Span};

use crate::FileUnit;

/// A parsed file and its text.
pub type Parsed<'a> = (&'a FileUnit, &'a SourceFile);

/// Whether `new` declares what `old` did, so that they differ, if at all,
/// inside the blocks of functions and in space and comments. For a program that
/// `reads_docs`, what a `///` comment says of a declaration counts too.
///
/// A file with a closure is taken to declare more than it did: a closure is a
/// type of its own, which is what its body makes it.
#[must_use]
pub fn declares_the_same(old: Parsed<'_>, new: Parsed<'_>, reads_docs: bool) -> bool {
    let is_whole = |(unit, _): Parsed<'_>| !unit.broken && unit.held.is_empty();
    if !is_whole(old) || !is_whole(new) || !embeds_the_same(old.0, new.0) {
        return false;
    }

    match (
        outside_blocks(old, reads_docs),
        outside_blocks(new, reads_docs),
    ) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

/// Whether both embed the same files, with the same in them.
#[must_use]
pub fn embeds_the_same(old: &FileUnit, new: &FileUnit) -> bool {
    let embedded = |unit: &FileUnit| {
        let files = unit.embedded.iter();
        let files = files.map(|file| (file.path.clone(), file.bytes.clone()));
        files.collect::<Vec<_>>()
    };
    embedded(old) == embedded(new)
}

/// The blocks of `unit`'s functions and tests, in order; `None` when it has a
/// closure.
#[must_use]
pub fn function_blocks(unit: &FileUnit) -> Option<Vec<Span>> {
    let mut blocks = Vec::new();
    find_blocks(&unit.program.items, &mut blocks)?;
    blocks.sort_by_key(|block| block.lo);
    Some(blocks)
}

fn find_blocks(items: &[Item], blocks: &mut Vec<Span>) -> Option<()> {
    for item in items {
        match &item.kind {
            ItemKind::Func(decl) if decl.closures.is_empty() => {
                if let Some(FuncBody::Block(block)) = &decl.body {
                    blocks.push(block.span);
                }
            }
            ItemKind::Test { body, closures, .. } if closures.is_empty() => {
                blocks.push(body.span);
            }
            ItemKind::Func(_) | ItemKind::Test { .. } => return None,
            ItemKind::Object { members, .. } | ItemKind::Enum { members, .. } => {
                find_blocks(members, blocks)?;
            }
            ItemKind::Private { items } => find_blocks(items, blocks)?,
            ItemKind::Conditional(Conditional { arms, els, .. }) => {
                for arm in arms {
                    find_blocks(&arm.items, blocks)?;
                }
                find_blocks(els.as_deref().unwrap_or_default(), blocks)?;
            }
            _ => {}
        }
    }
    Some(())
}

/// What a token says to the parser, wherever it stands, and the text of the
/// comment that documents it.
type Word = (TokenKind, String, Vec<u8>, bool, Option<String>);

/// The file's tokens outside its functions' blocks, each of which is `{}`.
/// The comments are left out unless `with_docs`.
fn outside_blocks((unit, source): Parsed<'_>, with_docs: bool) -> Option<Vec<Word>> {
    let mut text = String::new();
    let mut end = 0;
    for block in function_blocks(unit)? {
        text.push_str(source.src.get(end..block.lo.0 as usize)?);
        text.push_str("{}");
        end = block.hi.0 as usize;
    }
    text.push_str(source.src.get(end..)?);

    let (tokens, _) = Lexer::lex_all(&text, FileId(u32::MAX));
    let word = |token: Token| {
        let doc = token.doc.filter(|_| with_docs);
        let doc = doc.map(|doc| doc.text.clone());
        (
            token.kind,
            token.text,
            token.bytes,
            token.newline_before,
            doc,
        )
    };
    Some(tokens.into_iter().map(word).collect())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lilac_span::SourceMap;

    use super::*;

    fn same(old: &str, new: &str) -> bool {
        same_for(old, new, false)
    }

    fn same_for(old: &str, new: &str, reads_docs: bool) -> bool {
        let mut sources = SourceMap::new();
        let mut parse =
            |src: &str| FileUnit::parse("a", "a", Path::new("a"), 0, "", src, &mut sources);
        let (old, new) = (parse(old), parse(new));
        let source = |unit: &FileUnit| sources.file(unit.file).expect("the file");
        declares_the_same((&old, source(&old)), (&new, source(&new)), reads_docs)
    }

    const BASE: &str = "N: @bit32 => 5\n\
        Point: structure {\n    x: @bit32\n    get: function (self) @bit32 { return }\n}\n\
        run: function () nothing {\n    a: @bit32 = 1\n}\n";

    #[test]
    fn a_block_and_a_comment_declare_nothing() {
        assert!(same(BASE, BASE));
        for (old, new) in [
            ("a: @bit32 = 1", "a: @bit32 = 2\n    b: @bit32 = a"),
            ("{ return }", "{ self.x = 1\n return }"),
            ("run:", "// Runs.\n\nrun:"),
            ("N: @bit32 => 5", "N:   @bit32 => 5 // five"),
        ] {
            assert!(same(BASE, &BASE.replace(old, new)), "{new}");
        }
    }

    #[test]
    fn a_doc_comment_counts_for_a_program_that_reads_it() {
        let documented = BASE.replace("    x:", "    /// Across.\n    x:");
        let other = documented.replace("Across", "Sideways");
        assert!(same(BASE, &documented));
        assert!(same(&documented, &other));
        assert!(!same_for(BASE, &documented, true));
        assert!(!same_for(&documented, &other, true));

        // One that says the same elsewhere, or that documents nothing.
        let moved = documented.replace("Point:", "// A place.\n\nPoint:");
        assert!(same_for(&documented, &moved, true));
        let windows = documented.replace('\n', "\r\n");
        assert!(same_for(&documented, &windows, true));
        let inside = documented.replace("    a: @bit32", "    /// One.\n    a: @bit32");
        assert!(same_for(&documented, &inside, true));
    }

    #[test]
    fn everything_else_declares_something() {
        for (old, new) in [
            ("=> 5", "=> 6"),
            ("x: @bit32", "x: @bit64"),
            ("x: @bit32", "x: @bit32\n    y: @bit32"),
            ("run: function ()", "run: function (n: @bit32)"),
            ("run:", "run2: function () nothing {}\nrun:"),
            ("{ return }", "=> self.x"),
            ("N:", "using Standard\nN:"),
            ("a: @bit32 = 1", "each(() { a() })"),
            ("a: @bit32 = 1", "a: @bit32 = = 1"),
            ("a: @bit32 = 1", "a: @bit32 = \"1"),
        ] {
            assert!(!same(BASE, &BASE.replace(old, new)), "{new}");
        }
    }
}
