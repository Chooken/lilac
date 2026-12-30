//! What a part of a split module is made from (`docs/roadmap.md` 22.5), as a number
//! that is known before the part is lowered: a build that still has the object
//! made from it needs no LLVM code of that part.
//!
//! **Everything the lowering of a part reads has to be in it.** What a function
//! names is followed: the signature of a function, the contents of a
//! constant or a template (never its number, which an edit elsewhere changes),
//! the layout of a type, the text of the file a span is in. The first part
//! reads the whole program and has no such number. A compiler that checks
//! itself (`LlvmBackend::with_verify`) lowers each part all the same and
//! compares.

use std::hash::Hash;

use lilac_ir::debug::DebugSources;
use lilac_ir::{LirCallee, LirConst, LirFunc, LirInst, LirModule, LirTy, Symbol};
use lilac_span::hash::{Fingerprint, HashSet};
use lilac_span::Span;

use crate::lower::Index;
use crate::parts::Part;

/// The program parts are cut from.
#[derive(Clone, Copy)]
pub(crate) struct Program<'a> {
    pub lir: &'a LirModule,
    pub index: &'a Index<'a>,
    pub debug: Option<&'a DebugSources>,
    /// The functions only seldom-run code calls, when they are set aside
    /// (`crate::inlining`): what other parts call decides that.
    pub unlikely: &'a HashSet<&'a Symbol>,
}

impl Program<'_> {
    /// What every part reads: `settings`, how the backend writes any code, and
    /// what it asks of the program as a whole.
    pub(crate) fn common(&self, settings: &str) -> Fingerprint {
        let mut common = Fingerprint::default();
        settings.hash(&mut common);
        self.index.leaves_in_order().hash(&mut common);
        let externs = self.lir.funcs.iter().filter(|func| func.is_extern);
        for func in externs {
            func.name.hash(&mut common);
        }
        common
    }

    /// What `part`'s code is made from, on top of what all are.
    pub(crate) fn made_from(&self, part: &Part<'_>, common: Fingerprint) -> u128 {
        let mut reads = Reads {
            program: *self,
            whole: common,
            named: HashSet::default(),
            types: HashSet::default(),
            files: HashSet::default(),
        };
        for (func, held) in &part.funcs {
            held.hash(&mut reads.whole);
            self.unlikely.contains(&func.name).hash(&mut reads.whole);
            reads.function(func);
        }
        reads.whole.finish()
    }
}

/// What was read so far, and the names met, each of which is followed once.
struct Reads<'a> {
    program: Program<'a>,
    whole: Fingerprint,
    named: HashSet<&'a str>,
    types: HashSet<&'a str>,
    files: HashSet<u32>,
}

impl<'a> Reads<'a> {
    fn function(&mut self, func: &'a LirFunc) {
        self.signature(func);
        for block in &func.blocks {
            block.label.hash(&mut self.whole);
            for inst in &block.insts {
                self.instruction(inst);
            }
            block.term.hash(&mut self.whole);
            self.place(block.term.span());
        }

        let Some(debug) = self.program.debug else {
            return;
        };
        let name = func.name.as_str();
        debug.name(name).hash(&mut self.whole);
        for variable in debug.variables(name) {
            variable.hash(&mut self.whole);
            self.place(variable.span);
        }
    }

    /// All of `func` but its body.
    fn signature(&mut self, func: &'a LirFunc) {
        let LirFunc {
            name,
            ins,
            outs,
            is_extern,
            abi,
            origin,
            export,
            variadic,
            inline,
            blocks: _,
        } = func;
        (name, ins, outs, is_extern, abi).hash(&mut self.whole);
        (origin, export, variadic, inline).hash(&mut self.whole);
        for (_, ty) in ins.iter().chain(outs) {
            self.layouts(ty);
        }
        if let Some(export) = export {
            for ty in export.ins.iter().chain(&export.outs) {
                self.layouts(ty);
            }
        }
    }

    fn instruction(&mut self, inst: &'a LirInst) {
        self.place(inst.span());
        if let Some(ty) = inst.ty() {
            self.layouts(ty);
        }

        match inst {
            LirInst::Const {
                dst,
                value: LirConst::Data(name),
                ty,
                span,
            } => {
                ("data", dst, ty, span).hash(&mut self.whole);
                self.constant(name.as_str());
            }
            LirInst::Format {
                template,
                holes,
                dst,
                span,
            } => {
                ("format", holes, dst, span).hash(&mut self.whole);
                self.constant(template.as_str());
            }
            LirInst::AddrGlobal { global, .. } => {
                inst.hash(&mut self.whole);
                self.constant(global.as_str());
            }
            LirInst::AddrFunc { func, .. }
            | LirInst::Call {
                func: LirCallee::Func(func),
                ..
            } => {
                inst.hash(&mut self.whole);
                self.named_function(func.as_str());
            }
            _ => inst.hash(&mut self.whole),
        }
    }

    /// The function `name`, of which only the signature is read.
    fn named_function(&mut self, name: &'a str) {
        if !self.named.insert(name) {
            return;
        }
        match self.program.index.function(name) {
            Some(func) => self.signature(func),
            None => name.hash(&mut self.whole),
        }
    }

    /// The data constant, template or global variable `name`: what is in it, or
    /// for a variable, how it is declared.
    fn constant(&mut self, name: &'a str) {
        let index = self.program.index;
        if let Some(datum) = index.datum(name) {
            datum.bytes.hash(&mut self.whole);
        } else if let Some(format) = index.format(name) {
            (&format.pieces, &format.formats).hash(&mut self.whole);
            for formatter in &format.formats {
                self.named_function(formatter.as_str());
            }
        } else if let Some(global) = index.global(name) {
            (name, &global.ty, global.thread_local).hash(&mut self.whole);
            self.layouts(&global.ty);
        } else {
            name.hash(&mut self.whole);
        }
    }

    /// The layouts `ty` leads to, by value or through a `ref`, and what a
    /// debugger calls them.
    fn layouts(&mut self, ty: &'a LirTy) {
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            match ty {
                LirTy::Ref(inner) | LirTy::Array(inner, _) | LirTy::Vector(inner, _) => {
                    pending.push(inner);
                }
                LirTy::Named(name) if self.types.insert(name) => {
                    name.hash(&mut self.whole);
                    if let Some(debug) = self.program.debug {
                        debug.type_name(name).hash(&mut self.whole);
                    }
                    if let Some(layout) = self.program.lir.layouts.get(name) {
                        layout.hash(&mut self.whole);
                        pending.extend(layout.fields.iter().map(|field| &field.ty));
                    }
                }
                LirTy::Named(_) | LirTy::Bit(_) | LirTy::BitNative | LirTy::FBit(_) => {}
            }
        }
    }

    /// The file `span` is in, whose text says which line it is.
    fn place(&mut self, span: Span) {
        let file = span.file.0;
        if span.is_dummy() || !self.files.insert(file) {
            return;
        }
        let debug = self.program.debug;
        if let Some(file) = debug.and_then(|debug| debug.file(file)) {
            file.fingerprint().hash(&mut self.whole);
        }
    }
}

#[cfg(test)]
mod tests {
    use lilac_ir::{
        LirAbi, LirBlock, LirData, LirFormat, LirGlobal, LirLayout, LirLayoutKind, LirOrigin,
        LirTerm,
    };
    use lilac_span::{SourceMap, Span};

    use super::*;

    const TEXT: &str = "one\ntwo\nthree\n";

    /// A program whose function `f` uses one of everything, and `other`, which
    /// is in another part.
    fn program() -> LirModule {
        let target = lilac_target::Target::parse("x86_64-unknown-none").expect("a target");
        let mut lir = LirModule::new(target);
        let named = |name: &str| LirTy::Named(name.to_owned());
        let field = |name: &str, ty: LirTy| lilac_ir::LirField {
            name: name.to_owned(),
            ty,
            offset: 0,
        };
        let layout = |fields| LirLayout {
            kind: LirLayoutKind::Struct,
            size: 8,
            align: 8,
            fields,
        };
        let outer = layout(vec![field("inner", named("Inner").to_ref())]);
        lir.layouts.insert("Outer".to_owned(), outer);
        let inner = layout(vec![field("number", LirTy::Bit(64))]);
        lir.layouts.insert("Inner".to_owned(), inner);
        let slot = layout(vec![field("number", LirTy::Bit(64))]);
        lir.layouts.insert("Slot".to_owned(), slot);

        lir.data = ["text", "elsewhere"]
            .iter()
            .enumerate()
            .map(|(number, text)| LirData {
                name: format!("c{number}").as_str().into(),
                bytes: text.as_bytes().to_vec(),
                span: Span::dummy(),
            })
            .collect();
        lir.formats.push(LirFormat {
            name: "fmt0".into(),
            pieces: vec![b"a".to_vec(), b"b".to_vec()],
            formats: vec!["format".into()],
            span: Span::dummy(),
        });
        lir.globals.push(LirGlobal {
            name: "G".into(),
            ty: LirTy::Bit(32),
            init: Vec::new(),
            addresses: Vec::new(),
            thread_local: false,
            span: Span::dummy(),
        });
        let mut f = function("f", uses());
        f.outs.push(("out".into(), named("Slot")));
        lir.funcs = vec![f];
        for name in ["format", "called", "other"] {
            lir.funcs.push(function(name, Vec::new()));
        }
        lir
    }

    fn function(name: &str, insts: Vec<LirInst>) -> LirFunc {
        let span = Span::dummy();
        LirFunc {
            name: name.into(),
            ins: Vec::new(),
            outs: Vec::new(),
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts,
                term: LirTerm::Return { span },
                span,
            }],
        }
    }

    /// The instructions of `f`, in the first file from the second line on.
    fn uses() -> Vec<LirInst> {
        let span = Span::new(4, 7, lilac_span::FileId(0));
        let address = LirTy::Bit(8).to_ref();
        vec![
            LirInst::Alloca {
                ty: LirTy::Named("Outer".to_owned()),
                place: "place".into(),
                span,
            },
            LirInst::Const {
                dst: "1".into(),
                value: LirConst::Data("c0".into()),
                ty: address.clone(),
                span,
            },
            LirInst::Format {
                template: "fmt0".into(),
                holes: vec!["1".into()],
                dst: "place".into(),
                span,
            },
            LirInst::AddrGlobal {
                global: "G".into(),
                dst: "2".into(),
                ty: address,
                span,
            },
            LirInst::Call {
                func: LirCallee::Func("called".into()),
                ins: Vec::new(),
                outs: Vec::new(),
                span,
            },
        ]
    }

    /// What `f` alone is made from in `lir`, its first file reading `text`.
    fn made_from(lir: &LirModule, text: &str) -> u128 {
        let mut sources = SourceMap::new();
        let file = sources.add_file("main.lilac", text);
        let paths = [(file, "main.lilac".into())];
        let names = lilac_span::hash::HashMap::default();
        let debug = DebugSources::new(
            &sources,
            &paths,
            names.clone(),
            lilac_span::hash::HashMap::default(),
            names,
        );
        let index = Index::of(lir);
        let program = Program {
            lir,
            index: &index,
            debug: Some(&debug),
            unlikely: &HashSet::default(),
        };
        let part = Part {
            index: 1,
            funcs: vec![(&lir.funcs[0], crate::parts::Held::Shared)],
        };
        program.made_from(&part, program.common("settings"))
    }

    #[test]
    fn everything_a_part_reads_counts() {
        type Edit = fn(&mut LirModule);
        let edits: [(&str, Edit); 14] = [
            // Debug information has the types of a function's slots.
            ("its own signature", |lir| {
                lir.funcs[0].ins.push(("in".into(), LirTy::Bit(8)));
            }),
            ("a layout of its signature", |lir| {
                change_layout(lir, "Slot");
            }),
            ("a constant", |lir| lir.data[0].bytes[0] = b'T'),
            ("a template", |lir| lir.formats[0].pieces[1] = Vec::new()),
            ("a formatter", |lir| lir.funcs[1].inline = true),
            ("a global's type", |lir| lir.globals[0].ty = LirTy::Bit(64)),
            ("a global's place", |lir| lir.globals[0].thread_local = true),
            ("a signature", |lir| {
                lir.funcs[2].ins.push(("in".into(), LirTy::Bit(8)));
            }),
            ("a layout", |lir| change_layout(lir, "Outer")),
            ("a layout behind a `ref`", |lir| change_layout(lir, "Inner")),
            ("an instruction", |lir| {
                lir.funcs[0].blocks[0].insts.swap(0, 1);
            }),
            ("a label", |lir| lir.funcs[0].blocks[0].label = "l".into()),
            ("an extern", |lir| lir.funcs[3].is_extern = true),
            ("a leaf", |lir| {
                lir.funcs[3].blocks[0].insts.push(LirInst::Call {
                    func: LirCallee::Builtin(lilac_ir::Leaf::SpinHint),
                    ins: Vec::new(),
                    outs: Vec::new(),
                    span: Span::dummy(),
                });
            }),
        ];

        let mut all: HashSet<u128> = HashSet::from_iter([made_from(&program(), TEXT)]);
        for (what, edit) in edits {
            let mut lir = program();
            edit(&mut lir);
            assert!(all.insert(made_from(&lir, TEXT)), "{what}");
        }
        // The same places are on other lines.
        assert!(all.insert(made_from(&program(), "one two\nthree\n")));
    }

    fn change_layout(lir: &mut LirModule, name: &str) {
        let layout = lir.layouts.get_mut(name).expect("a layout");
        layout.size = 16;
    }

    #[test]
    fn what_a_part_does_not_read_changes_nothing() {
        let before = made_from(&program(), TEXT);
        let mut lir = program();
        lir.funcs[2].blocks[0].insts = uses();
        lir.funcs[3].ins.push(("in".into(), LirTy::Bit(8)));
        lir.data[1].bytes = b"another".to_vec();
        // An edit elsewhere gives the constant another number.
        lir.data[0].name = "c7".into();
        for inst in &mut lir.funcs[0].blocks[0].insts {
            if let LirInst::Const { value, .. } = inst {
                *value = LirConst::Data("c7".into());
            }
        }
        assert_eq!(made_from(&lir, TEXT), before);
    }
}
