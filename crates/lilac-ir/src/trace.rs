//! Shadow-stack stack traces: the call-site text, and the pass that records
//! it.
//!
//! Each instrumented function keeps a `#.lilac.frame { prev, site }` record
//! in its own stack frame, linked onto the list `@trace_head` points at while
//! the function runs. Before each call the record's `site` is set to a
//! preformatted `"  at <function> (<file:line:col>)\n"` constant, so the
//! panic handler (`.lilac.panic`, see [`crate::panic_runtime`]) only copies
//! bytes when it walks the list.

use lilac_span::hash::{HashMap, HashSet};
use lilac_span::parallel;
use lilac_span::{SourceMap, Span};

use crate::runtime::fill_byte_buffer;
use crate::{
    Leaf, LirCallee, LirConst, LirData, LirFunc, LirInst, LirModule, LirOperand, LirTerm, LirTy,
    Reg, Symbol,
};

/// The frame record place, the place holding the head slot's address, and
/// the place holding the address of the frame's `site`.
const FRAME: &str = ".lilac.frame";
const HEAD: &str = ".lilac.head";
const SITE: &str = ".lilac.site";

/// One stack-trace line, newline included: `"  at main (main.lilac:3:5)\n"`,
/// or `"  at main\n"` for a compiler-generated call with no location. The
/// panic site (lowering) and every call site (the pass) are formatted here.
#[must_use]
pub fn site_text(func: &str, location: Option<&str>) -> String {
    match location {
        Some(location) => format!("  at {func} ({location})\n"),
        None => format!("  at {func}\n"),
    }
}

/// Instruments every user function with a shadow-stack frame.
///
/// - **Prologue** (entry block, after its leading `alloca`s, so every
///   `alloca` stays static): the frame and head places, `call @trace_head`,
///   `frame.prev ← *head`, `*head ← addr frame`.
/// - **Before each call** (not to a leaf builtin or a [`silent`] function,
///   which cannot panic):
///   `frame.site ← !site`, the call's [`site_text`] as a data constant,
///   deduplicated, written field by field through `frame.site`'s address
///   (a `#byte_buffer` is an aggregate, so it never passes through a
///   register).
/// - **Before each `return`**: `*head ← frame.prev`.
///
/// A function that can only be in a trace once it fails ([`links_late`]) links its
/// frame there, and does neither at its start nor at its `return`s.
///
/// `.lilac.*` runtime functions, `extern`s and [`silent`] functions are
/// skipped. `names` maps a
/// LIR symbol to its source name (`lilac_lower::Lowered::names`); a missing
/// one prints as the symbol. Run it after DCE.
pub fn instrument(module: &mut LirModule, sources: &SourceMap, names: &HashMap<String, String>) {
    let silent = silent(module);
    let known = module.data.iter();
    let known: HashMap<&[u8], &Symbol> = known
        .map(|datum| (datum.bytes.as_slice(), &datum.name))
        .collect();
    let runs = parallel::change(&mut module.funcs, |_, funcs| {
        let mut sites = Sites::new(&known);
        for func in funcs {
            if func.is_extern
                || func.is_hidden()
                || func.blocks.is_empty()
                || silent.contains(&func.name)
            {
                continue;
            }
            let symbol = func.name.as_str();
            let name = names.get(symbol).map_or(symbol, String::as_str).to_owned();
            instrument_func(func, &name, sources, &silent, &mut sites);
        }
        sites.added
    });

    // Each run numbered its own sites from 0.
    let mut sites = Sites::new(&known);
    let runs: Vec<Vec<Symbol>> = runs
        .into_iter()
        .map(|added| added.into_iter().map(|bytes| sites.symbol(bytes)).collect())
        .collect();
    let added = sites.added.into_iter().enumerate();
    let added: Vec<LirData> = added
        .map(|(number, bytes)| LirData {
            name: site_name(number),
            bytes,
            span: Span::dummy(),
        })
        .collect();
    parallel::change(&mut module.funcs, |run, funcs| {
        for func in funcs {
            renumber(func, &runs[run]);
        }
    });
    module.data.extend(added);
}

const SITE_PREFIX: &str = ".lilac.site.";

/// The name of the site constant with this `number`.
fn site_name(number: usize) -> Symbol {
    Symbol::new(format!("{SITE_PREFIX}{number}"))
}

/// Gives the sites `func` names, by their numbers in its run, their `names` in
/// the module.
fn renumber(func: &mut LirFunc, names: &[Symbol]) {
    for inst in func.blocks.iter_mut().flat_map(|block| &mut block.insts) {
        let LirInst::Const {
            value: LirConst::Data(name),
            ..
        } = inst
        else {
            continue;
        };
        let number = name.as_str().strip_prefix(SITE_PREFIX);
        if let Some(number) = number.and_then(|number| number.parse::<usize>().ok()) {
            name.clone_from(&names[number]);
        }
    }
}

/// The functions during which nothing can read the trace: all they call is
/// leaf builtins and each other. A small operator such as `Float32`'s `+` is
/// one, and is worth no frame. A runtime function may be the reader, and an
/// `extern` or a function value may call anything, so those never are, nor is
/// a function that calls one.
fn silent(module: &LirModule) -> HashSet<Symbol> {
    let mut callers: HashMap<&Symbol, Vec<&Symbol>> = HashMap::default();
    let mut heard: Vec<&Symbol> = Vec::new();
    for func in &module.funcs {
        if func.is_extern || func.is_hidden() || func.blocks.is_empty() {
            heard.push(&func.name);
            continue;
        }
        for inst in func.blocks.iter().flat_map(|block| &block.insts) {
            match inst {
                LirInst::Call {
                    func: LirCallee::Func(callee),
                    ..
                } => callers.entry(callee).or_default().push(&func.name),
                LirInst::Call {
                    func: LirCallee::Builtin(_),
                    ..
                } => {}
                LirInst::Call { .. } => heard.push(&func.name),
                _ => {}
            }
        }
    }
    let mut silent: HashSet<&Symbol> = module.funcs.iter().map(|func| &func.name).collect();
    while let Some(name) = heard.pop() {
        if silent.remove(name) {
            heard.extend(callers.remove(name).unwrap_or_default());
        }
    }
    silent.into_iter().cloned().collect()
}

/// Site data constants: existing ones are reused by content, new ones are
/// named `.lilac.site.N`.
struct Sites<'a> {
    known: &'a HashMap<&'a [u8], &'a Symbol>,
    by_bytes: HashMap<Vec<u8>, Symbol>,
    added: Vec<Vec<u8>>,
}

impl<'a> Sites<'a> {
    fn new(known: &'a HashMap<&'a [u8], &'a Symbol>) -> Self {
        Self {
            known,
            by_bytes: HashMap::default(),
            added: Vec::new(),
        }
    }

    /// The data constant holding `text`, and its length.
    fn intern(&mut self, text: String) -> (Symbol, u64) {
        let bytes = text.into_bytes();
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        (self.symbol(bytes), len)
    }

    fn symbol(&mut self, bytes: Vec<u8>) -> Symbol {
        if let Some(name) = self.known.get(bytes.as_slice()) {
            return (*name).clone();
        }
        if let Some(name) = self.by_bytes.get(&bytes) {
            return name.clone();
        }

        let name = site_name(self.added.len());
        self.by_bytes.insert(bytes.clone(), name.clone());
        self.added.push(bytes);
        name
    }
}

/// The frame's place and the two that [`link`] fills.
fn places(span: Span) -> [LirInst; 3] {
    let frame_ref = LirTy::trace_frame().to_ref();
    [
        LirInst::Alloca {
            ty: LirTy::trace_frame(),
            place: FRAME.into(),
            span,
        },
        LirInst::Alloca {
            ty: frame_ref.to_ref(),
            place: HEAD.into(),
            span,
        },
        LirInst::Alloca {
            ty: LirTy::byte_buffer().to_ref(),
            place: SITE.into(),
            span,
        },
    ]
}

/// Links the frame: `frame.prev ← *head`, `*head ← addr frame`, through the
/// registers `top` and `me`; then keeps `frame.site`'s address in
/// `.lilac.site`, through `site`.
fn link(top: Reg, me: Reg, site: Reg, span: Span) -> [LirInst; 7] {
    let frame_ref = LirTy::trace_frame().to_ref();
    let site_ref = LirTy::byte_buffer().to_ref();
    [
        LirInst::Call {
            func: LirCallee::Builtin(Leaf::TraceHead),
            ins: Vec::new(),
            outs: vec![HEAD.into()],
            span,
        },
        LirInst::Load {
            src: HEAD.into(),
            dst: top.clone(),
            ty: frame_ref.clone(),
            span,
        },
        LirInst::StoreField {
            value: LirOperand::Reg(top),
            obj: FRAME.into(),
            name: "prev".to_owned(),
            idx: 0,
            span,
        },
        LirInst::Addr {
            place: FRAME.into(),
            dst: me.clone(),
            ty: frame_ref,
            span,
        },
        LirInst::Store {
            src: LirOperand::Reg(me),
            dst: HEAD.into(),
            span,
        },
        LirInst::FieldAddr {
            obj: FRAME.into(),
            name: "site".to_owned(),
            idx: 1,
            dst: site.clone(),
            ty: site_ref,
            span,
        },
        LirInst::CopyPlace {
            src: LirOperand::Reg(site),
            dst: SITE.into(),
            span,
        },
    ]
}

/// Whether nothing can read the trace while `inst` runs: it is no call, or one
/// to a leaf builtin or a [`silent`] function.
fn is_quiet(inst: &LirInst, silent: &HashSet<Symbol>) -> bool {
    match inst {
        LirInst::Call { func, .. } => match func {
            LirCallee::Builtin(_) => true,
            LirCallee::Func(name) => silent.contains(name),
            _ => false,
        },
        _ => true,
    }
}

/// Whether the trace can be read only in blocks that never return, as in an
/// `+` that panics when it overflows. Those link the frame themselves, so the
/// function costs nothing when it doesn't fail.
fn links_late(func: &LirFunc, silent: &HashSet<Symbol>) -> bool {
    func.blocks.iter().all(|block| {
        matches!(block.term, LirTerm::Unreachable { .. })
            || block.insts.iter().all(|inst| is_quiet(inst, silent))
    })
}

fn instrument_func(
    func: &mut LirFunc,
    name: &str,
    sources: &SourceMap,
    silent: &HashSet<Symbol>,
    sites: &mut Sites<'_>,
) {
    let frame_ref = LirTy::trace_frame().to_ref();
    let mut regs = 0_u32;
    let mut reg = || {
        regs += 1;
        Reg::new(format!(".lilac.t{regs}"))
    };
    let late = links_late(func, silent);
    for (index, block) in func.blocks.iter_mut().enumerate() {
        let span = block.span;
        let mut is_linked = !late;
        let mut old = std::mem::take(&mut block.insts).into_iter().peekable();
        let mut insts = Vec::new();
        if index == 0 {
            while let Some(alloca) = old.next_if(|inst| matches!(inst, LirInst::Alloca { .. })) {
                insts.push(alloca);
            }
            // At the function's start, for a debugger, not at the `return`.
            let start = insts.iter().chain(old.peek()).map(LirInst::span);
            let start = start.chain([span]).find(|span| !span.is_dummy());
            let start = start.unwrap_or(span);
            insts.extend(places(start));
            if !late {
                insts.extend(link(reg(), reg(), reg(), start));
            }
        }
        for inst in old {
            if !is_quiet(&inst, silent) {
                let call_span = inst.span();
                if !is_linked {
                    insts.extend(link(reg(), reg(), reg(), call_span));
                    is_linked = true;
                }
                let location = sources.location(call_span);
                let (data, len) = sites.intern(site_text(name, location.as_deref()));
                insts.extend(fill_byte_buffer(
                    &SITE.into(),
                    data,
                    len,
                    (reg(), reg()),
                    call_span,
                ));
            }
            insts.push(inst);
        }
        if !late && matches!(block.term, LirTerm::Return { .. }) {
            let prev = reg();
            insts.extend([
                LirInst::Field {
                    obj: FRAME.into(),
                    name: "prev".to_owned(),
                    idx: 0,
                    dst: prev.clone(),
                    ty: frame_ref.clone(),
                    span,
                },
                LirInst::Store {
                    src: LirOperand::Reg(prev),
                    dst: HEAD.into(),
                    span,
                },
            ]);
        }
        block.insts = insts;
    }
}

#[cfg(test)]
mod tests {
    use lilac_span::hash::HashMap;

    use lilac_span::{SourceMap, Span};

    use super::instrument;
    use crate::{verify, LirBlock, LirCallee, LirFunc, LirInst, LirModule, LirOperand, LirTerm};
    use crate::{Leaf, LirAbi, LirData, LirOrigin, LirTy};

    fn call(func: &str, span: Span) -> LirInst {
        LirInst::Call {
            func: LirCallee::Func(func.into()),
            ins: Vec::new(),
            outs: Vec::new(),
            span,
        }
    }

    fn block(label: &str, insts: Vec<LirInst>, term: LirTerm) -> LirBlock {
        LirBlock {
            label: label.into(),
            insts,
            term,
            span: Span::dummy(),
        }
    }

    fn ret() -> LirTerm {
        LirTerm::Return {
            span: Span::dummy(),
        }
    }

    fn func(name: &str, blocks: Vec<LirBlock>) -> LirFunc {
        LirFunc {
            name: name.into(),
            ins: Vec::new(),
            outs: Vec::new(),
            is_extern: false,
            abi: LirAbi::Places,
            origin: if name.starts_with(".lilac.") {
                LirOrigin::Compiler
            } else {
                LirOrigin::Program
            },
            export: None,
            variadic: false,
            inline: false,
            blocks,
        }
    }

    /// `f` (a branch on its parameter to two returns, two calls at one span, a call in between),
    /// `g` (which calls `e`), the runtime function `.lilac.x` and the `extern` `e`.
    fn module(sources: &mut SourceMap) -> LirModule {
        let file = sources.add_file("m.lilac", "f()\n  g()\n");
        let at = Span::new(6, 9, file);
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-unknown-none").expect("triple"));
        module.funcs.push(LirFunc {
            ins: vec![("p".into(), LirTy::Bit(8))],
            ..func(
                "f",
                vec![
                    block(
                        "entry",
                        vec![
                            LirInst::Alloca {
                                ty: LirTy::Bit(32),
                                place: "x".into(),
                                span: Span::dummy(),
                            },
                            call("g", at),
                            LirInst::CopyReg {
                                src: LirOperand::Place("p".into()),
                                dst: "c".into(),
                                ty: LirTy::Bit(8),
                                span: Span::dummy(),
                            },
                        ],
                        LirTerm::BranchIf {
                            cond: "c".into(),
                            then: "a".into(),
                            els: Some("b".into()),
                            span: Span::dummy(),
                        },
                    ),
                    block("a", vec![call("g", at)], ret()),
                    block("b", Vec::new(), ret()),
                ],
            )
        });
        module
            .funcs
            .push(func("g", vec![block("entry", vec![call("e", at)], ret())]));
        module.funcs.push(func(
            ".lilac.x",
            vec![block("entry", vec![call("g", at)], ret())],
        ));
        module.funcs.push(LirFunc {
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            ..func("e", Vec::new())
        });
        module
    }

    fn calls_trace_head(inst: &LirInst) -> bool {
        matches!(
            inst,
            LirInst::Call {
                func: LirCallee::Builtin(Leaf::TraceHead),
                ..
            }
        )
    }

    /// Ends in `*head ← frame.prev`.
    fn unlinks(insts: &[LirInst]) -> bool {
        matches!(
            insts,
            [
                ..,
                LirInst::Field { obj, name, .. },
                LirInst::Store { dst, .. },
            ] if obj == ".lilac.frame" && name == "prev" && dst == ".lilac.head"
        )
    }

    #[test]
    fn instruments_user_functions() {
        let mut sources = SourceMap::new();
        let mut module = module(&mut sources);
        let names = HashMap::from_iter([("f".to_owned(), "F".to_owned())]);
        instrument(&mut module, &sources, &names);

        let f = &module.funcs[0];
        let entry = &f.blocks[0].insts;
        // The allocas stay leading and static.
        assert!(matches!(&entry[0], LirInst::Alloca { place, .. } if place == "x"));
        assert!(matches!(&entry[1], LirInst::Alloca { place, .. } if place == ".lilac.frame"));
        assert!(matches!(&entry[2], LirInst::Alloca { place, .. } if place == ".lilac.head"));
        assert!(matches!(&entry[3], LirInst::Alloca { place, .. } if place == ".lilac.site"));
        assert!(calls_trace_head(&entry[4]));

        // The call's site is stored just before it, under the source name:
        // the data's address, then its length, through `frame.site`'s
        // address.
        let call_at = entry
            .iter()
            .position(|inst| matches!(inst, LirInst::Call { func: LirCallee::Func(name), .. } if name == "g"))
            .expect("call kept");
        let stores = |index: usize, field: &str| {
            matches!(
                &entry[index],
                LirInst::StoreField { obj, name, value: LirOperand::Reg(_), .. }
                    if obj == ".lilac.site" && name == field
            )
        };
        assert!(stores(call_at - 1, "len"));
        assert!(matches!(
            &entry[call_at - 2],
            LirInst::Const {
                value: crate::LirConst::Int(21),
                ..
            }
        ));
        assert!(stores(call_at - 3, "data"));
        assert!(matches!(
            &entry[call_at - 4],
            LirInst::Const { value: crate::LirConst::Data(name), .. } if *name == ".lilac.site.0"
        ));
        let site: Vec<&LirData> = module
            .data
            .iter()
            .filter(|datum| datum.bytes.starts_with(b"  at F "))
            .collect();
        // Both calls at the same span share one constant.
        assert_eq!(site.len(), 1);
        assert_eq!(site[0].bytes, b"  at F (m.lilac:2:3)\n");

        // Every return unlinks; a branch does not.
        assert!(!unlinks(entry));
        assert!(unlinks(&f.blocks[1].insts));
        assert!(unlinks(&f.blocks[2].insts));
        // `g` (no name given) is instrumented too.
        assert!(calls_trace_head(&module.funcs[1].blocks[0].insts[3]));

        // Runtime functions and externs are untouched.
        assert_eq!(module.funcs[2].blocks[0].insts.len(), 1);
        assert!(module.funcs[3].blocks.is_empty());

        let mut diags = lilac_error::Diags::new();
        assert!(
            verify(&module, &mut diags).is_ok(),
            "{:?}\n{}",
            diags.diagnostics(),
            module.to_text()
        );
    }

    #[test]
    fn leaves_silent_functions_alone() {
        let mut sources = SourceMap::new();
        let mut module = module(&mut sources);
        let at = Span::dummy();
        let one = |name: &str, callee: &str| {
            func(name, vec![block("entry", vec![call(callee, at)], ret())])
        };
        // `quiet` and `nested` call nothing that reads the trace, nor does the
        // loop `ping` and `pong` make; `heard` calls a runtime function.
        module
            .funcs
            .push(func("quiet", vec![block("entry", Vec::new(), ret())]));
        module.funcs.push(one("nested", "quiet"));
        module.funcs.push(one("ping", "pong"));
        module.funcs.push(one("pong", "ping"));
        module.funcs.push(one("heard", ".lilac.x"));
        module.funcs.push(func(
            "caller",
            vec![block(
                "entry",
                vec![call("nested", at), call("heard", at)],
                ret(),
            )],
        ));
        instrument(&mut module, &sources, &HashMap::default());

        let insts = |name: &str| {
            let func = module.funcs.iter().find(|func| func.name == *name);
            &func.expect("function kept").blocks[0].insts
        };
        for name in ["quiet", "nested", "ping", "pong"] {
            assert!(!insts(name).iter().any(calls_trace_head), "{name}");
        }
        assert!(insts("heard").iter().any(calls_trace_head));

        // Only the call that can be traced has its site stored.
        let stored = |inst: &LirInst| matches!(inst, LirInst::StoreField { obj, .. } if obj == ".lilac.site");
        assert!(insts("caller").iter().any(calls_trace_head));
        assert_eq!(
            insts("caller").iter().filter(|inst| stored(inst)).count(),
            2
        );
    }

    #[test]
    fn a_function_that_only_fails_links_its_frame_there() {
        let mut sources = SourceMap::new();
        let mut module = module(&mut sources);
        let at = Span::dummy();
        let fails = |label: &str| {
            let insts = vec![call(".lilac.x", at), call(".lilac.x", at)];
            block(label, insts, LirTerm::Unreachable { span: at })
        };
        let start = || {
            let term = LirTerm::Branch {
                target: "last".into(),
                span: at,
            };
            block("entry", Vec::new(), term)
        };
        let returns = block("last", Vec::new(), ret());
        let blocks = vec![start(), fails("fails"), returns];
        module.funcs.push(func("late", blocks));
        // It can be traced in a block that goes on, so it links at once.
        let goes_on = block("last", vec![call(".lilac.x", at)], ret());
        let blocks = vec![start(), fails("fails"), goes_on];
        module.funcs.push(func("early", blocks));
        instrument(&mut module, &sources, &HashMap::default());

        let links = |name: &str| -> Vec<usize> {
            let func = module.funcs.iter().find(|func| func.name == *name);
            let blocks = &func.expect("function kept").blocks;
            let count = |block: &LirBlock| {
                let insts = block.insts.iter();
                insts.filter(|inst| calls_trace_head(inst)).count()
            };
            blocks.iter().map(count).collect()
        };
        assert_eq!(links("late"), [0, 1, 0]);
        assert_eq!(links("early"), [1, 0, 0]);

        let mut diags = lilac_error::Diags::new();
        assert!(
            verify(&module, &mut diags).is_ok(),
            "{:?}",
            diags.diagnostics()
        );
    }
}
