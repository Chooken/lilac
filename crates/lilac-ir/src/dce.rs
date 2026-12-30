//! Reachability sweep: drops functions with no path from a root, data
//! consts and templates no surviving instruction names, globals neither a
//! surviving instruction nor a surviving global names, and layouts no
//! surviving type names.
//!
//! The frontend lowers every declaration, so a function that nothing calls and a
//! `!data` const nothing references still survive into `verify`. This pass is
//! conservative and infallible: with no root it leaves the module untouched.
//! [`CallGraph`] keeps every edge, for the caller trees of `E031`, `E037`
//! and `E078`.

use std::collections::VecDeque;

use lilac_error::TraceFrame;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;

use crate::verify::cannot_compile;
use crate::{
    AddressTarget, LirAssembly, LirCallee, LirConst, LirFormat, LirFunc, LirGlobal, LirInst,
    LirModule, LirTy, Symbol,
};

/// How a caller reaches a callee: a direct `call`, or a taken address
/// (`addr.func`, a formatter in a `format`'s template, or a function the
/// initial value of an `addr.global`'s global points at).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    /// `call @f`.
    Call,
    /// `addr.func @f`, a `format` whose template names `@f`, or an
    /// `addr.global` whose global's initial value reaches `@f`.
    Address,
}

/// One edge into a reached function: the caller, the instruction's span and
/// its kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    /// Calling function.
    pub caller: Symbol,
    /// Span of the `call` / `addr.func`.
    pub span: Span,
    /// Edge kind.
    pub kind: EdgeKind,
}

/// The functions reachable from the roots.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    reached: HashSet<Symbol>,
}

impl Reach {
    /// Whether `func` is reachable.
    #[must_use]
    pub fn contains(&self, func: &str) -> bool {
        self.reached.contains(func)
    }
}

/// Every `call` and `addr.func` edge between a module's functions, by
/// callee, in module order. [`Self::trace`] turns it into a diagnostic's
/// caller tree.
#[derive(Clone, Debug, Default)]
pub struct CallGraph {
    callers: HashMap<Symbol, Vec<Edge>>,
    /// The functions the compiler wrote, which traces splice out.
    hidden: HashSet<Symbol>,
}

impl CallGraph {
    /// The call graph of `module` as it stands (run it after DCE to see only
    /// live callers, before it to see every caller).
    #[must_use]
    pub fn new(module: &LirModule) -> Self {
        let formats = formats_by_name(module);
        let globals = global_funcs(module);
        let mut callers: HashMap<Symbol, Vec<Edge>> = HashMap::default();
        for func in &module.funcs {
            for (target, span, kind) in callees(func, &formats, &globals) {
                callers.entry(target.clone()).or_default().push(Edge {
                    caller: func.name.clone(),
                    span,
                    kind,
                });
            }
        }
        let hidden = module
            .funcs
            .iter()
            .filter(|func| func.is_hidden())
            .map(|func| func.name.clone())
            .collect();
        Self { callers, hidden }
    }

    /// Every edge into `func`, in module order.
    #[must_use]
    pub fn callers(&self, func: &str) -> &[Edge] {
        self.callers.get(func).map_or(&[], Vec::as_slice)
    }

    /// The caller tree of `func`, whose own site is `site`: every call site
    /// that reaches it, with the compiler's glue spliced out (its callers stand in
    /// its place). Each function's callers are expanded once; a later frame of
    /// it is a `repeat`. Names come from `names` (LIR symbol to source name).
    #[must_use]
    pub fn trace(&self, func: &str, site: Span, names: &HashMap<String, String>) -> TraceFrame {
        let mut expanded = HashSet::from_iter([func.to_owned()]);
        TraceFrame {
            func: display(func, names),
            span: site,
            address: false,
            repeat: false,
            callers: self.frames(func, None, &mut expanded, names),
        }
    }

    /// The ways the functions `starts` reach `func`, as the frames calling
    /// it: only through what `reach` (theirs) holds, each ending at a start.
    #[must_use]
    pub fn paths(
        &self,
        func: &str,
        starts: &HashSet<String>,
        reach: &Reach,
        names: &HashMap<String, String>,
    ) -> Vec<TraceFrame> {
        let mut expanded = HashSet::from_iter([func.to_owned()]);
        let starts = starts.iter().map(String::as_str).collect();
        self.frames(func, Some((&starts, reach)), &mut expanded, names)
    }

    /// The visible frames calling `func`; with `within`, those of the
    /// functions its second reaches, and none past its first.
    fn frames(
        &self,
        func: &str,
        within: Option<(&HashSet<&str>, &Reach)>,
        expanded: &mut HashSet<String>,
        names: &HashMap<String, String>,
    ) -> Vec<TraceFrame> {
        let mut edges = Vec::new();
        let mut spliced = HashSet::from_iter([func.to_owned()]);
        self.visible_edges(func, &mut spliced, &mut edges);
        let is_within =
            |edge: &&Edge| within.is_none_or(|(_, reach)| reach.contains(edge.caller.as_str()));
        edges
            .into_iter()
            .filter(is_within)
            .map(|edge| {
                let caller = edge.caller.as_str();
                let is_start = within.is_some_and(|(starts, _)| starts.contains(caller));
                let repeat = !is_start && !expanded.insert(caller.to_owned());
                let callers = if repeat || is_start {
                    Vec::new()
                } else {
                    self.frames(caller, within, expanded, names)
                };
                TraceFrame {
                    func: display(edge.caller.as_str(), names),
                    span: edge.span,
                    address: edge.kind == EdgeKind::Address,
                    repeat,
                    callers,
                }
            })
            .collect()
    }

    /// Edges into `func` from visible callers, looking through hidden ones.
    fn visible_edges<'a>(
        &'a self,
        func: &str,
        spliced: &mut HashSet<String>,
        out: &mut Vec<&'a Edge>,
    ) {
        for edge in self.callers(func) {
            if !self.hidden.contains(&edge.caller) {
                out.push(edge);
            } else if spliced.insert(edge.caller.as_str().to_owned()) {
                self.visible_edges(edge.caller.as_str(), spliced, out);
            }
        }
    }
}

/// The calls that `@fields` and `@build` wrote out, by the symbols of who calls
/// whom, with the fields they are for.
pub type FieldCalls = HashMap<(String, String), String>;

/// The fields that a message about `func` is about: on each way out of it, those
/// of the first call that is for a field, the nearest first.
pub(crate) fn fields_behind<'a>(
    graph: &CallGraph,
    func: &str,
    fields: &'a FieldCalls,
) -> Vec<&'a String> {
    let mut found = Vec::new();
    if fields.is_empty() {
        return found;
    }
    let mut seen = HashSet::from_iter([func.to_owned()]);
    let mut queue = VecDeque::from([func.to_owned()]);
    while let Some(callee) = queue.pop_front() {
        for edge in graph.callers(&callee) {
            let caller = edge.caller.as_str().to_owned();
            let call = (caller.clone(), callee.clone());
            if let Some(field) = fields.get(&call) {
                if !found.contains(&field) {
                    found.push(field);
                }
            } else if seen.insert(caller.clone()) {
                queue.push_back(caller);
            }
        }
    }
    found
}

/// `func`'s source name, else the symbol itself.
fn display(func: &str, names: &HashMap<String, String>) -> String {
    names.get(func).cloned().unwrap_or_else(|| func.to_owned())
}

/// Walks the call graph breadth-first from `extra_roots`.
/// Returns `None` when there is no root (the pass is then a no-op).
#[must_use]
pub fn reach(module: &LirModule, extra_roots: &HashSet<String>) -> Option<Reach> {
    let funcs: HashMap<&str, &LirFunc> = module
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    let formats = formats_by_name(module);
    let globals = global_funcs(module);
    let mut reached: HashSet<Symbol> = HashSet::default();
    let mut queue: VecDeque<Symbol> = VecDeque::new();
    let mut extra: Vec<&String> = extra_roots.iter().collect();
    extra.sort();
    for root in extra {
        if reached.insert(root.into()) {
            queue.push_back(root.into());
        }
    }
    if queue.is_empty() {
        return None;
    }

    while let Some(name) = queue.pop_front() {
        let Some(func) = funcs.get(name.as_str()) else {
            continue;
        };
        for (target, _, _) in callees(func, &formats, &globals) {
            if !reached.contains(target) && funcs.contains_key(target.as_str()) {
                reached.insert(target.clone());
                queue.push_back(target.clone());
            }
        }
    }
    Some(Reach { reached })
}

/// Removes functions unreachable from a root and data consts nothing names,
/// and returns the reachability it pruned by (`None` when it was a no-op).
///
/// Roots are the module's [`LirModule::roots`]. Reachability follows direct `call` and
/// `addr.func` targets (an address-taken function survives even when it is
/// never called directly). A `format` reaches its template's formatters.
/// Data consts survive only when a surviving instruction names them (a
/// `const` of [`LirConst::Data`]), and templates when a surviving `format`
/// does, and globals when a surviving `addr.global` names them or a
/// surviving global's initial value points at them (an `addr.global`
/// reaches the functions such a chain of globals points at). Layouts
/// survive when a surviving function's signature or instruction type names
/// them, directly or through another surviving layout's fields. With no
/// roots the pass is a no-op.
pub fn prune_unreachable(module: &mut LirModule) -> Option<Reach> {
    let roots: HashSet<String> = module
        .roots
        .iter()
        .map(|root| root.as_str().to_owned())
        .collect();
    let reach = reach(module, &roots)?;

    module
        .funcs
        .retain(|func| reach.contains(func.name.as_str()));

    let mut referenced: HashSet<&Symbol> = HashSet::default();
    for func in &module.funcs {
        for block in &func.blocks {
            for inst in &block.insts {
                match inst {
                    LirInst::Const {
                        value: LirConst::Data(name),
                        ..
                    }
                    | LirInst::AddrGlobal { global: name, .. }
                    | LirInst::Format { template: name, .. } => {
                        referenced.insert(name);
                    }
                    _ => {}
                }
            }
        }
    }
    // A named global keeps the globals its initial value points at.
    let by_name: HashMap<&Symbol, &LirGlobal> = module
        .globals
        .iter()
        .map(|global| (&global.name, global))
        .collect();
    let mut live_globals: HashSet<&Symbol> = HashSet::default();
    for name in &referenced {
        if by_name.contains_key(name) && !live_globals.contains(name) {
            live_globals.extend(reached_from(name, &by_name).1);
        }
    }
    // It keeps the data constants there too.
    for name in &live_globals {
        let targets = by_name
            .get(name)
            .into_iter()
            .flat_map(|global| global.address_targets());
        referenced.extend(targets.filter_map(|target| match target {
            AddressTarget::Data(data) => Some(data),
            _ => None,
        }));
    }
    let live_globals: HashSet<Symbol> = live_globals.into_iter().cloned().collect();
    let referenced: HashSet<Symbol> = referenced.into_iter().cloned().collect();
    module.data.retain(|datum| referenced.contains(&datum.name));
    module
        .formats
        .retain(|format| referenced.contains(&format.name));
    module
        .globals
        .retain(|global| live_globals.contains(&global.name));
    prune_layouts(module);
    Some(reach)
}

/// Drops the `assembly` functions that nothing left in a pruned module calls or
/// takes the address of, and that no line of the others names. Those for which
/// `keeps` is true stay.
pub fn drop_unused_assembly(module: &mut LirModule, keeps: impl Fn(&LirAssembly) -> bool) {
    let declared: HashSet<&str> = module.funcs.iter().map(|func| func.name.as_str()).collect();
    let mut stays: Vec<bool> = module
        .assembly
        .iter()
        .map(|assembly| keeps(assembly) || declared.contains(assembly.symbol.as_str()))
        .collect();

    // One that stays keeps those it names, and they keep others.
    let mut waiting: Vec<usize> = (0..stays.len()).filter(|index| stays[*index]).collect();
    while let Some(index) = waiting.pop() {
        let named: HashSet<&str> = module.assembly[index]
            .lines
            .iter()
            .flat_map(|(line, _)| {
                line.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            })
            .collect();
        for (other, assembly) in module.assembly.iter().enumerate() {
            // Apple and 32-bit Windows put a `_` before a symbol.
            let is_named = named
                .iter()
                .any(|word| word.strip_prefix('_') == Some(&assembly.symbol))
                || named.contains(assembly.symbol.as_str());
            if is_named && !stays[other] {
                stays[other] = true;
                waiting.push(other);
            }
        }
    }

    let mut stays = stays.into_iter();
    module.assembly.retain(|_| stays.next().unwrap_or(true));
}

/// For a module with no program in it (a library checked alone), which
/// [`prune_unreachable`] leaves whole: drops every function that cannot be
/// compiled for the target ([`crate::check_live_compile_errors`] and the
/// other live checks) and that no `export` in `exports` reaches, with
/// everything that names it. Nothing runs it, so it is no mistake; a program
/// that reaches it gets the error.
pub fn drop_unused_failures(module: &mut LirModule, exports: &HashSet<String>) {
    let live = reach(module, exports);
    let is_live = |name: &str| live.as_ref().is_some_and(|live| live.contains(name));
    let mut dropped: HashSet<Symbol> = module
        .funcs
        .iter()
        .filter(|func| !is_live(func.name.as_str()) && cannot_compile(func))
        .map(|func| func.name.clone())
        .collect();
    if dropped.is_empty() {
        return;
    }
    {
        // What names a dropped function goes with it.
        let formats = formats_by_name(module);
        let globals = global_funcs(module);
        loop {
            let before = dropped.len();
            for func in &module.funcs {
                let names_one = callees(func, &formats, &globals)
                    .into_iter()
                    .any(|(target, _, _)| dropped.contains(target));
                if names_one {
                    dropped.insert(func.name.clone());
                }
            }
            if dropped.len() == before {
                break;
            }
        }
    }
    module.funcs.retain(|func| !dropped.contains(&func.name));
    module
        .formats
        .retain(|format| !format.formats.iter().any(|name| dropped.contains(name)));
    loop {
        let before = module.globals.len();
        let kept: HashSet<Symbol> = module.globals.iter().map(|g| g.name.clone()).collect();
        module.globals.retain(|global| {
            global
                .addresses
                .iter()
                .all(|address| match &address.target {
                    AddressTarget::Func(name) => !dropped.contains(name),
                    AddressTarget::Global(name) => kept.contains(name),
                    AddressTarget::Data(_) => true,
                })
        });
        if module.globals.len() == before {
            return;
        }
    }
}

/// Keeps only the layouts the surviving functions use.
fn prune_layouts(module: &mut LirModule) {
    let mut pending: Vec<&LirTy> = module.globals.iter().map(|global| &global.ty).collect();
    for func in &module.funcs {
        pending.extend(func.ins.iter().map(|(_, ty)| ty));
        pending.extend(func.outs.iter().map(|(_, ty)| ty));
        for block in &func.blocks {
            pending.extend(block.insts.iter().filter_map(inst_ty));
        }
    }
    let mut used: HashSet<&str> = HashSet::default();
    while let Some(ty) = pending.pop() {
        match ty {
            LirTy::Ref(inner) | LirTy::Array(inner, _) | LirTy::Vector(inner, _) => {
                pending.push(inner);
            }
            LirTy::Named(name) => {
                if used.insert(name) {
                    if let Some(layout) = module.layouts.get(name) {
                        pending.extend(layout.fields.iter().map(|field| &field.ty));
                    }
                }
            }
            LirTy::Bit(_) | LirTy::BitNative | LirTy::FBit(_) => {}
        }
    }
    let used: HashSet<String> = used.into_iter().map(str::to_owned).collect();
    module.layouts.retain(|name, _| used.contains(name));
}

/// The type an instruction names, if any.
pub(crate) fn inst_ty(inst: &LirInst) -> Option<&LirTy> {
    match inst {
        LirInst::CopyReg { ty, .. }
        | LirInst::Const { ty, .. }
        | LirInst::Load { ty, .. }
        | LirInst::Addr { ty, .. }
        | LirInst::AddrFunc { ty, .. }
        | LirInst::AddrGlobal { ty, .. }
        | LirInst::Field { ty, .. }
        | LirInst::Convert { ty, .. }
        | LirInst::FieldAddr { ty, .. }
        | LirInst::ElemAddr { ty, .. }
        | LirInst::Alloca { ty, .. }
        | LirInst::Arith { ty, .. }
        | LirInst::Unary { ty, .. }
        | LirInst::MulAdd { ty, .. }
        | LirInst::Vector { ty, .. }
        | LirInst::AtomicLoad { ty, .. }
        | LirInst::AtomicStore { ty, .. }
        | LirInst::AtomicRmw { ty, .. }
        | LirInst::CmpXchg { ty, .. } => Some(ty),
        LirInst::CopyPlace { .. }
        | LirInst::CopyDeref { .. }
        | LirInst::Call { .. }
        | LirInst::StoreField { .. }
        | LirInst::Store { .. }
        | LirInst::Drop { .. }
        | LirInst::CompileError { .. }
        | LirInst::Zero { .. }
        | LirInst::Fence { .. }
        | LirInst::Format { .. } => None,
    }
}

/// The module's templates by name.
fn formats_by_name(module: &LirModule) -> HashMap<&str, &LirFormat> {
    module
        .formats
        .iter()
        .map(|format| (format.name.as_str(), format))
        .collect()
}

/// The functions each global's initial value points at, directly or
/// through the addresses of other globals it points at, for every global a
/// function's `addr.global` names (each searched once, in address order).
fn global_funcs(module: &LirModule) -> HashMap<&Symbol, Vec<Symbol>> {
    let by_name: HashMap<&Symbol, &LirGlobal> = module
        .globals
        .iter()
        .map(|global| (&global.name, global))
        .collect();
    let mut closures: HashMap<&Symbol, Vec<Symbol>> = HashMap::default();
    for func in &module.funcs {
        for block in &func.blocks {
            for inst in &block.insts {
                let LirInst::AddrGlobal { global, .. } = inst else {
                    continue;
                };
                if !closures.contains_key(global) {
                    let funcs = reached_from(global, &by_name).0;
                    closures.insert(global, funcs);
                }
            }
        }
    }
    closures
}

/// The functions and the globals that global `root`'s initial value
/// reaches through its addresses, `root` among the globals.
fn reached_from<'m>(
    root: &'m Symbol,
    by_name: &HashMap<&'m Symbol, &'m LirGlobal>,
) -> (Vec<Symbol>, HashSet<&'m Symbol>) {
    let mut funcs = Vec::new();
    let mut seen_funcs: HashSet<&Symbol> = HashSet::default();
    let mut globals: HashSet<&Symbol> = HashSet::from_iter([root]);
    let mut queue = VecDeque::from([root]);
    while let Some(name) = queue.pop_front() {
        let Some(global) = by_name.get(name) else {
            continue;
        };
        for target in global.address_targets() {
            match target {
                AddressTarget::Func(func) => {
                    if seen_funcs.insert(func) {
                        funcs.push(func.clone());
                    }
                }
                AddressTarget::Global(other) => {
                    if globals.insert(other) {
                        queue.push_back(other);
                    }
                }
                AddressTarget::Data(_) => {}
            }
        }
    }
    (funcs, globals)
}

/// Direct `call` and `addr.func` targets of every instruction in `func`, in
/// order, with their spans. A `format` takes the address of each formatter
/// in its template (`formats`), and an `addr.global` of each function the
/// global's initial value reaches (`globals`, [`global_funcs`]).
fn callees<'a>(
    func: &'a LirFunc,
    formats: &HashMap<&str, &'a LirFormat>,
    globals: &'a HashMap<&Symbol, Vec<Symbol>>,
) -> Vec<(&'a Symbol, Span, EdgeKind)> {
    let mut targets = Vec::new();
    for block in &func.blocks {
        for inst in &block.insts {
            match inst {
                LirInst::Call {
                    func: LirCallee::Func(name),
                    span,
                    ..
                } => targets.push((name, *span, EdgeKind::Call)),
                LirInst::AddrFunc { func, span, .. } => {
                    targets.push((func, *span, EdgeKind::Address));
                }
                LirInst::AddrGlobal { global, span, .. } => {
                    for func in globals.get(global).map_or(&[][..], Vec::as_slice) {
                        targets.push((func, *span, EdgeKind::Address));
                    }
                }
                LirInst::Format { template, span, .. } => {
                    let formatters = formats
                        .get(template.as_str())
                        .map_or(&[][..], |format| format.formats.as_slice());
                    for formatter in formatters {
                        targets.push((formatter, *span, EdgeKind::Address));
                    }
                }
                _ => {}
            }
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    fn t(text: &str) -> crate::LirTy {
        crate::LirTy::parse(text).expect("type spelling")
    }

    use super::*;
    use crate::{LirAbi, LirBlock, LirData, LirGlobal, LirOrigin, LirTerm};
    use lilac_span::Span;

    /// Builds one function whose `entry` block calls each name in `calls`
    /// (directly) and takes the address of each name in `addr`.
    fn func(name: &str, calls: &[&str], addr: &[&str]) -> LirFunc {
        let mut insts = Vec::new();
        for callee in calls {
            insts.push(LirInst::Call {
                func: LirCallee::Func((*callee).into()),
                ins: Vec::new(),
                outs: Vec::new(),
                span: Span::dummy(),
            });
        }
        for (i, target) in addr.iter().enumerate() {
            insts.push(LirInst::AddrFunc {
                func: (*target).into(),
                dst: format!("a{i}").into(),
                ty: t("ref #bit8"),
                span: Span::dummy(),
            });
        }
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
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts,
                term: LirTerm::Return {
                    span: Span::dummy(),
                },
                span: Span::dummy(),
            }],
        }
    }

    /// Builds a module from function names plus data-const names. The root
    /// (`names[0]`) references `names[1]`: by direct `call` when more
    /// functions follow (leaving the tail dead), and by `addr.func` when
    /// exactly two functions exist (indirect-only reachability). The last
    /// function carries a `Const` reference to `data[0]` when data is given,
    /// so a dead function can pin otherwise-dead data.
    /// Prunes `module` from `roots`.
    fn prune(module: &mut LirModule, roots: &HashSet<String>) {
        let mut roots: Vec<&String> = roots.iter().collect();
        roots.sort();
        module.roots = roots.into_iter().map(|root| root.as_str().into()).collect();
        prune_unreachable(module);
    }

    /// The tests' modules are rooted at `main`, as `@entry` roots a
    /// program's.
    fn main_root() -> HashSet<String> {
        HashSet::from_iter(["main".to_owned()])
    }

    fn module_with(names: &[&str], data: &[&str]) -> LirModule {
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-unknown-none").expect("triple"));
        for (i, name) in names.iter().enumerate() {
            let root = i == 0 && names.len() > 1;
            let calls: Vec<&str> = if root && names.len() > 2 {
                vec![names[1]]
            } else {
                Vec::new()
            };
            let addr: Vec<&str> = if root && names.len() == 2 {
                vec![names[1]]
            } else {
                Vec::new()
            };
            let mut f = func(name, &calls, &addr);
            if i + 1 == names.len() {
                if let Some(datum) = data.first() {
                    f.blocks[0].insts.push(LirInst::Const {
                        dst: "d".into(),
                        value: LirConst::Data((*datum).into()),
                        ty: t("#byte_buffer"),
                        span: Span::dummy(),
                    });
                }
            }
            module.funcs.push(f);
        }
        for name in data {
            module.data.push(LirData {
                name: (*name).into(),
                bytes: Vec::new(),
                span: Span::dummy(),
            });
        }
        module
    }

    #[test]
    fn sweeps_unreachable_funcs_and_data() {
        // main -> a; b is dead; !c0 is referenced only by b's Const.
        let mut module = module_with(&["main", "a", "b"], &["c0"]);
        prune(&mut module, &main_root());
        let names: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["main", "a"]);
        assert!(module.data.iter().all(|d| d.name != "c0"));
    }

    #[test]
    fn sweeps_layouts_no_survivor_names() {
        // main's alloca names #Outer, whose field names #Inner through a
        // `ref`; #Dead is named only by the dead function `b`.
        let mut module = module_with(&["main", "a", "b"], &[]);
        let alloca = |ty: &str| LirInst::Alloca {
            ty: t(ty),
            place: "x".into(),
            span: Span::dummy(),
        };
        module.funcs[0].blocks[0].insts.push(alloca("#Outer"));
        module.funcs[2].blocks[0].insts.push(alloca("#Dead"));
        let layout = |name: &str, ty: &str| {
            crate::LirLayout::of_struct(
                vec![(name.to_owned(), t(ty))],
                &HashMap::<String, crate::LirLayout>::default(),
                &lilac_target::Target::default(),
            )
            .expect("a layout")
        };
        module
            .layouts
            .insert("Outer".to_owned(), layout("inner", "ref #Inner"));
        module
            .layouts
            .insert("Inner".to_owned(), layout("value", "#bit32"));
        module
            .layouts
            .insert("Dead".to_owned(), layout("value", "#bit32"));
        prune(&mut module, &main_root());
        let mut layouts: Vec<&str> = module.layouts.keys().map(String::as_str).collect();
        layouts.sort_unstable();
        assert_eq!(layouts, ["Inner", "Outer"]);
    }

    #[test]
    fn addr_func_target_survives() {
        // main takes `addr.func @only_indirect` but never `call`s it.
        let mut module = module_with(&["main", "only_indirect"], &[]);
        prune(&mut module, &main_root());
        let names: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["main", "only_indirect"]);
    }

    #[test]
    fn no_root_is_a_noop() {
        let mut module = module_with(&["a", "b"], &[]);
        let before = module.funcs.len();
        prune(&mut module, &HashSet::<String>::default());
        assert_eq!(module.funcs.len(), before);
    }

    #[test]
    fn const_reference_retains_data() {
        // main -> a (via `addr.func`); only a names `!c0`.
        let mut module = module_with(&["main", "a"], &["c0"]);
        prune(&mut module, &main_root());
        assert!(
            module.data.iter().any(|d| d.name == "c0"),
            "a surviving Const must keep its data const"
        );
    }

    #[test]
    fn data_referenced_only_by_dead_func_is_swept() {
        // main -> a; b is dead and is the only referencer of `!c0`.
        let mut module = module_with(&["main", "a", "b"], &["c0"]);
        prune(&mut module, &main_root());
        assert!(
            module.data.is_empty(),
            "data referenced only by a swept function must be swept too"
        );
    }

    #[test]
    fn extra_root_survives_without_a_call() {
        // main -> a; b and api are never called, but api is exported.
        let mut module = module_with(&["main", "a", "b", "api"], &[]);
        let roots = HashSet::from_iter(["main".to_owned(), "api".to_owned()]);
        prune(&mut module, &roots);
        let names: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["main", "a", "api"]);
    }

    #[test]
    fn extra_root_prunes_without_main() {
        // No `main`: `api` is exported and roots the module; `dead` is swept.
        let mut module = module_with(&["api"], &[]);
        module.funcs.push(func("dead", &[], &[]));
        let roots = HashSet::from_iter(["api".to_owned()]);
        prune(&mut module, &roots);
        let names: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["api"]);
    }

    #[test]
    fn assembly_stays_when_something_names_it() {
        let mut module = module_with(&["main", "used"], &[]);
        let assembly = |symbol: &str, line: &str| LirAssembly {
            symbol: symbol.to_owned(),
            lines: vec![(line.to_owned(), Span::dummy())],
            span: Span::dummy(),
        };
        module.assembly = vec![
            assembly("unused", "call used"),
            assembly("used", "callq _named"),
            assembly("named", "jmp named_too"),
            assembly("named_too", "ret"),
            assembly("own", "ret"),
            assembly("name", "ret"),
        ];
        drop_unused_assembly(&mut module, |assembly| assembly.symbol == "own");
        let left: Vec<&str> = module.assembly.iter().map(|a| a.symbol.as_str()).collect();
        assert_eq!(left, ["used", "named", "named_too", "own"]);
    }

    /// `func [&] [^] (callers...)` for a trace, one level per parenthesis.
    fn shape(frame: &TraceFrame) -> String {
        let mut text = frame.func.clone();
        if frame.address {
            text.push_str(" &");
        }
        if frame.repeat {
            text.push_str(" ^");
        }
        if !frame.callers.is_empty() {
            let callers: Vec<String> = frame.callers.iter().map(shape).collect();
            text.push_str(" (");
            text.push_str(&callers.join(", "));
            text.push(')');
        }
        text
    }

    fn trace_of(module: &LirModule, func: &str) -> String {
        let names: HashMap<String, String> = HashMap::default();
        shape(&CallGraph::new(module).trace(func, Span::dummy(), &names))
    }

    #[test]
    fn trace_lists_every_call_site() {
        // main -> a -> c, main -> c, b -> c: c has three callers.
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-unknown-none").expect("triple"));
        module.funcs.push(func("main", &["a", "c"], &[]));
        module.funcs.push(func("a", &["c"], &[]));
        module.funcs.push(func("b", &["c"], &[]));
        module.funcs.push(func("c", &[], &[]));
        assert_eq!(trace_of(&module, "c"), "c (main, a (main ^), b)");
    }

    #[test]
    fn trace_marks_recursion_as_repeat() {
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-unknown-none").expect("triple"));
        module.funcs.push(func("main", &["f"], &[]));
        module.funcs.push(func("f", &["f"], &[]));
        assert_eq!(trace_of(&module, "f"), "f (main, f ^)");
    }

    #[test]
    fn trace_splices_out_hidden_glue() {
        // main -> .lilac.drop.T -> hook, and the glue recurses on itself.
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-unknown-none").expect("triple"));
        module.funcs.push(func("main", &[".lilac.drop.T"], &[]));
        module
            .funcs
            .push(func(".lilac.drop.T", &["hook", ".lilac.drop.T"], &[]));
        module.funcs.push(func("hook", &[], &[]));
        assert_eq!(trace_of(&module, "hook"), "hook (main)");
    }

    #[test]
    fn trace_marks_an_address_edge() {
        let module = module_with(&["main", "only_indirect"], &[]);
        assert_eq!(trace_of(&module, "only_indirect"), "only_indirect (main &)");
    }

    #[test]
    fn trace_names_come_from_the_map() {
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-unknown-none").expect("triple"));
        module.funcs.push(func(".root.f", &["g"], &[]));
        module.funcs.push(func("g", &[], &[]));
        let names = HashMap::from_iter([(".root.f".to_owned(), "f".to_owned())]);
        let trace = CallGraph::new(&module).trace("g", Span::dummy(), &names);
        assert_eq!(trace.callers[0].func, "f");
    }

    /// A global named `name` whose initial value points at `targets`.
    fn table(name: &str, targets: Vec<AddressTarget>) -> LirGlobal {
        LirGlobal {
            name: name.into(),
            ty: t("[2 x ref #unknown]"),
            init: Vec::new(),
            addresses: targets
                .into_iter()
                .zip(0..)
                .map(|(target, slot)| crate::LirAddress {
                    offset: slot * 8,
                    target,
                })
                .collect(),
            thread_local: false,
            span: Span::dummy(),
        }
    }

    /// `main` takes the address of global `global`.
    fn naming(global: &str) -> LirFunc {
        let mut main = func("main", &[], &[]);
        main.blocks[0].insts.push(LirInst::AddrGlobal {
            global: global.into(),
            dst: "g".into(),
            ty: t("ref [2 x ref #unknown]"),
            span: Span::dummy(),
        });
        main
    }

    /// `main` names `!outer`, which points at `!inner` and `@f`; `!inner`
    /// points at `@g` and back at `!outer`. `!dead` and `@h` are unnamed.
    fn vtable_module() -> LirModule {
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-unknown-none").expect("triple"));
        module.funcs.push(naming("outer"));
        for name in ["f", "g", "h"] {
            module.funcs.push(func(name, &[], &[]));
        }
        module.globals.push(table(
            "outer",
            vec![
                AddressTarget::Global("inner".into()),
                AddressTarget::Func("f".into()),
            ],
        ));
        module.globals.push(table(
            "inner",
            vec![
                AddressTarget::Func("g".into()),
                AddressTarget::Global("outer".into()),
            ],
        ));
        module
            .globals
            .push(table("dead", vec![AddressTarget::Func("h".into())]));
        module
    }

    #[test]
    fn a_chain_of_globals_keeps_its_functions() {
        let mut module = vtable_module();
        prune(&mut module, &main_root());
        let funcs: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(funcs, ["main", "f", "g"]);
        let globals: Vec<&str> = module.globals.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(globals, ["outer", "inner"]);
    }

    #[test]
    fn an_unnamed_vtable_keeps_nothing() {
        let mut module = vtable_module();
        module.funcs[0] = func("main", &[], &[]);
        prune(&mut module, &main_root());
        let funcs: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(funcs, ["main"]);
        assert!(module.globals.is_empty());
    }

    #[test]
    fn trace_passes_through_a_vtable() {
        let module = vtable_module();
        assert_eq!(trace_of(&module, "g"), "g (main &)");
        assert_eq!(trace_of(&module, "h"), "h");
    }
    #[test]
    fn no_root_reaches_nothing() {
        let module = module_with(&["a", "b"], &[]);
        assert!(reach(&module, &HashSet::<String>::default()).is_none());
    }
}
