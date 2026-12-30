//! What cannot be compiled in code that no root reaches: `E031` and `E078`
//! for functions that nothing calls yet.

use lilac_error::{Diagnostic, TraceFrame};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{parallel, Span};

use crate::verify::{cannot_compile, compile_errors, wide_float_error, wide_float_operations};
use crate::{reach, AddressTarget, CallGraph, FieldCalls, LirCallee, LirInst, LirModule, Symbol};

/// An error that calling one of `starts` would be.
pub struct Uncalled {
    /// The function that cannot be compiled.
    pub func: Symbol,
    /// The functions that reach it, sorted.
    pub starts: Vec<String>,
    /// The error, with the calls between them.
    pub diagnostic: Diagnostic,
}

/// What in `module` cannot be compiled and is reached from a function that
/// `is_start` holds for, as if something called that one. A `@compile_error` in
/// such a function's own body is no mistake: it is for whoever calls it. Run
/// before DCE, on every function; `names` and `fields` are lowering's.
pub fn uncalled_failures(
    module: &LirModule,
    names: &HashMap<String, String>,
    fields: &FieldCalls,
    is_start: impl Fn(&str) -> bool,
) -> Vec<Uncalled> {
    let count = module.funcs.len();
    let fails = parallel::each(
        count,
        || (),
        |(), index| cannot_compile(&module.funcs[index]),
    );
    let failing: Vec<usize> = (0..count).filter(|index| fails[*index]).collect();
    if failing.is_empty() {
        return Vec::new();
    }

    let mut found = Vec::new();
    let callers = Callers::new(module);
    let mut graph = None;
    for index in failing {
        let func = &module.funcs[index];
        let name = func.name.as_str();
        let callers: HashSet<String> = callers
            .reaching(index)
            .map(|caller| module.funcs[caller].name.as_str())
            .filter(|caller| is_start(caller))
            .map(str::to_owned)
            .collect();
        let is_start_itself = !func.is_hidden() && is_start(name);
        if callers.is_empty() && !is_start_itself {
            continue;
        }

        let graph = graph.get_or_insert_with(|| CallGraph::new(module));
        let frames = match reach(module, &callers) {
            Some(reach) => graph.paths(name, &callers, &reach, names),
            None => Vec::new(),
        };
        let trace = |span: Span| TraceFrame {
            func: names.get(name).cloned().unwrap_or_else(|| name.to_owned()),
            span,
            address: false,
            repeat: false,
            callers: frames.clone(),
        };
        let mut starts: Vec<String> = callers.iter().cloned().collect();
        starts.sort();
        let mut add = |diagnostic: Diagnostic, span: Span, starts: Vec<String>| {
            found.push(Uncalled {
                func: func.name.clone(),
                starts,
                diagnostic: diagnostic.trace(trace(span)),
            });
        };

        if !callers.is_empty() {
            for site in compile_errors(func) {
                let diagnostic = site.diagnostic(graph, func, fields);
                add(diagnostic, site.call_span, starts.clone());
            }
        }
        if !func.is_hidden() {
            if is_start_itself {
                starts.push(name.to_owned());
            }
            for span in wide_float_operations(func) {
                add(wide_float_error(module, span), span, starts.clone());
            }
        }
    }
    found
}

/// Who names each function and global, by their numbers in the module, the
/// globals after the functions: what a [`CallGraph`] knows without the places, made
/// for every check of a project, which seldom has more to ask.
struct Callers {
    funcs: usize,
    of: Vec<Vec<usize>>,
}

impl Callers {
    fn new(module: &LirModule) -> Self {
        let funcs = module.funcs.len();
        let func_names = module.funcs.iter().map(|func| func.name.as_str());
        let func_numbers: HashMap<&str, usize> = func_names.zip(0..).collect();
        let global_names = module.globals.iter().map(|global| global.name.as_str());
        let global_numbers: HashMap<&str, usize> = global_names.zip(funcs..).collect();
        let formats = module.formats.iter();
        let formats: HashMap<&str, &[Symbol]> = formats
            .map(|format| (format.name.as_str(), format.formats.as_slice()))
            .collect();
        let func_number = |name: &Symbol| func_numbers.get(name.as_str()).copied();
        let global_number = |name: &Symbol| global_numbers.get(name.as_str()).copied();

        let named_by_func = |(): &mut (), index: usize| {
            let mut named = Vec::new();
            let blocks = module.funcs[index].blocks.iter();
            for inst in blocks.flat_map(|block| &block.insts) {
                match inst {
                    LirInst::Call {
                        func: LirCallee::Func(name),
                        ..
                    }
                    | LirInst::AddrFunc { func: name, .. } => named.extend(func_number(name)),
                    LirInst::AddrGlobal { global, .. } => named.extend(global_number(global)),
                    LirInst::Format { template, .. } => {
                        let formatters = formats.get(template.as_str()).into_iter();
                        named.extend(formatters.copied().flatten().filter_map(func_number));
                    }
                    _ => {}
                }
            }
            named.sort_unstable();
            named.dedup();
            named
        };
        let named_by_funcs = parallel::each(funcs, || (), named_by_func);
        let named_by_globals = module.globals.iter().map(|global| {
            let targets = global.address_targets();
            let named = targets.filter_map(|target| match target {
                AddressTarget::Func(name) => func_number(name),
                AddressTarget::Global(name) => global_number(name),
                AddressTarget::Data(_) => None,
            });
            named.collect()
        });

        let mut of = vec![Vec::new(); funcs + module.globals.len()];
        for (caller, named) in named_by_funcs
            .into_iter()
            .chain(named_by_globals)
            .enumerate()
        {
            for callee in named {
                of[callee].push(caller);
            }
        }
        Self { funcs, of }
    }

    /// The functions that reach function `func`, but itself.
    fn reaching(&self, func: usize) -> impl Iterator<Item = usize> + '_ {
        let mut found = vec![false; self.of.len()];
        let mut waiting = vec![func];
        while let Some(callee) = waiting.pop() {
            for &caller in &self.of[callee] {
                if !found[caller] {
                    found[caller] = true;
                    waiting.push(caller);
                }
            }
        }
        (0..self.funcs).filter(move |caller| *caller != func && found[*caller])
    }
}
