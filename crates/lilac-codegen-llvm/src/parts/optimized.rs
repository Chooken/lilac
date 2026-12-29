//! The parts of an optimized build. LLVM sees one part at a time, so each is
//! given what it would have used of the others:
//!
//! - **What belongs together is together.** A function that one other uses goes where
//!   that one is, and the functions of one type or namespace go in one part.
//! - **Copies of what may be inlined**: the functions it calls, and those they
//!   call, up to a size that shrinks with each step ([`MOST_COPIED`]).
//! - **What nothing else uses is private**, so that LLVM knows every call of it.

use std::collections::BTreeMap;

use lilac_ir::{LirBlock, LirCallee, LirFunc, LirInst, LirModule, LirTerm, Symbol};
use lilac_span::hash::{HashMap, HashSet};

use super::{size, Held, Part};
use crate::inlining::is_unlikely;

/// The instructions a part should hold at least. A program with fewer than two
/// parts' is optimized whole, which makes it about 6% quicker.
const INSTRUCTIONS_PER_PART: usize = 25_000;

/// The most parts there are without being asked. More would hold more copies of the
/// same functions, and take longer in all.
const MOST_PARTS: usize = 16;

/// The largest function that is copied to where it is called, by its cost
/// ([`Costs`]). With 100 a program builds a tenth quicker and is 5% slower.
const MOST_COPIED: usize = 150;

/// What is left of that for what a copy calls, in percent.
const KEPT_PER_STEP: usize = 70;

/// How many parts `lir` is split into when nobody says. What a program does depends on
/// it as little as on any other choice of LLVM's, but its speed does, so
/// the number comes from the program and not from the computer.
pub(crate) fn automatic_count(lir: &LirModule) -> usize {
    let instructions: usize = lir.funcs.iter().map(size).sum();
    (instructions / INSTRUCTIONS_PER_PART).clamp(1, MOST_PARTS)
}

/// Splits `lir` in `count` parts to optimize one by one.
pub(crate) fn plan(lir: &LirModule, count: usize) -> Vec<Part<'_>> {
    let defined: Vec<&LirFunc> = lir.funcs.iter().filter(|func| !func.is_extern).collect();
    let by_name: HashMap<&str, &LirFunc> = defined
        .iter()
        .map(|func| (func.name.as_str(), *func))
        .collect();
    let uses = Uses::of(lir);
    let costs = Costs::of(&defined, &by_name);
    let groups = groups(&defined, &uses, count);
    let groups = groups.into_iter().map(|own| {
        let copies = copies(&own, &by_name, &costs);
        Group { own, copies }
    });

    let mut parts = share_out(groups.collect(), count.max(1));
    keep_private(&mut parts, &uses);
    parts
}

/// Functions that stay together, and the copies they need.
struct Group<'a> {
    own: Vec<&'a LirFunc>,
    copies: Vec<&'a LirFunc>,
}

/// The functions of `defined` by the type or namespace they are in, a function that
/// only one other calls with that one. What is too large for its share of
/// `count` parts is a group for each such function.
fn groups<'a>(defined: &[&'a LirFunc], uses: &Uses<'_>, count: usize) -> Vec<Vec<&'a LirFunc>> {
    let mut by_root: BTreeMap<&str, Vec<&LirFunc>> = BTreeMap::new();
    for func in defined {
        by_root
            .entry(uses.root(func.name.as_str()))
            .or_default()
            .push(func);
    }
    let mut by_home: BTreeMap<&str, Vec<Vec<&LirFunc>>> = BTreeMap::new();
    for (root, funcs) in by_root {
        let home = root
            .rsplit_once('.')
            .map_or(root, |(namespace, _)| namespace);
        by_home.entry(home).or_default().push(funcs);
    }

    let sum = |funcs: &[&LirFunc]| -> usize { funcs.iter().map(|func| size(func)).sum() };
    let share = defined.iter().map(|func| size(func)).sum::<usize>() / count.max(1);
    let mut groups = Vec::new();
    for roots in by_home.into_values() {
        if roots.iter().map(|funcs| sum(funcs)).sum::<usize>() > share / 8 {
            groups.extend(roots);
        } else {
            groups.push(roots.concat());
        }
    }
    // The largest first, so that the small ones even the parts out.
    groups.sort_by_cached_key(|funcs| std::cmp::Reverse(sum(funcs)));
    groups
}

/// Gives each group to the part that has the least to do with it: what it needs
/// copies of may be there already.
fn share_out(groups: Vec<Group<'_>>, count: usize) -> Vec<Part<'_>> {
    let mut held: Vec<HashMap<&str, (&LirFunc, Held)>> = vec![HashMap::default(); count];
    let mut loads = vec![0_usize; count];
    for group in groups {
        let own: usize = group.own.iter().map(|func| size(func)).sum();
        let with = |part: usize| {
            let new = group.copies.iter();
            let new = new.filter(|func| !held[part].contains_key(func.name.as_str()));
            loads[part] + own + new.map(|func| size(func)).sum::<usize>()
        };
        let (load, part) = (0..count)
            .map(|part| (with(part), part))
            .min()
            .unwrap_or_default();
        loads[part] = load;
        let holds = &mut held[part];
        for func in group.copies {
            holds
                .entry(func.name.as_str())
                .or_insert((func, Held::Copy));
        }
        for func in group.own {
            holds.insert(func.name.as_str(), (func, Held::Shared));
        }
    }

    let parts = held.into_iter().enumerate();
    parts
        .map(|(index, held)| {
            let mut funcs: Vec<(&LirFunc, Held)> = held.into_values().collect();
            funcs.sort_by(|(left, _), (right, _)| left.name.as_str().cmp(right.name.as_str()));
            Part { index, funcs }
        })
        .collect()
}

/// About how many instructions each function is once its temporaries are in
/// registers and what it always inlines is part of it.
struct Costs<'a>(HashMap<&'a str, usize>);

impl<'a> Costs<'a> {
    fn of(defined: &[&'a LirFunc], funcs: &HashMap<&'a str, &'a LirFunc>) -> Self {
        let mut costs = Self(HashMap::default());
        for func in defined {
            costs.find(func.name.as_str(), funcs);
        }
        costs
    }

    fn find(&mut self, name: &'a str, funcs: &HashMap<&'a str, &'a LirFunc>) -> usize {
        if let Some(cost) = self.0.get(name) {
            return *cost;
        }
        let Some(func) = funcs.get(name) else {
            return CALL_COST;
        };
        // An inlined function may call itself.
        self.0.insert(name, CALL_COST);

        let mut cost = 0;
        for block in func.blocks.iter().filter(|block| !is_cold(block)) {
            cost += usize::from(matches!(block.term, LirTerm::BranchIf { .. }));
            for inst in &block.insts {
                cost += match called(inst) {
                    Some(callee) if funcs.get(callee).is_some_and(|callee| callee.inline) => {
                        self.find(callee, funcs)
                    }
                    Some(_) => CALL_COST,
                    None => own_cost(inst),
                };
            }
        }
        self.0.insert(name, cost);
        cost
    }

    fn get(&self, name: &str) -> usize {
        self.0.get(name).copied().unwrap_or(CALL_COST)
    }
}

/// What a call costs, with its arguments.
const CALL_COST: usize = 5;

/// 1 for an instruction that is still one when temporaries are gone.
fn own_cost(inst: &LirInst) -> usize {
    match inst {
        LirInst::CopyReg { .. }
        | LirInst::CopyPlace { .. }
        | LirInst::Const { .. }
        | LirInst::Load { .. }
        | LirInst::Addr { .. }
        | LirInst::AddrFunc { .. }
        | LirInst::AddrGlobal { .. }
        | LirInst::FieldAddr { .. }
        | LirInst::Alloca { .. }
        | LirInst::Drop { .. }
        | LirInst::Zero { .. } => 0,
        LirInst::Call { .. } | LirInst::Format { .. } => CALL_COST,
        _ => 1,
    }
}

/// Who uses each function.
struct Uses<'a> {
    /// The one function that calls it, or `None` when more do.
    callers: HashMap<&'a str, Option<&'a str>>,
    /// Those whose address is somewhere, or that the entry or C calls.
    open: HashSet<&'a str>,
}

impl<'a> Uses<'a> {
    fn of(lir: &'a LirModule) -> Self {
        let mut callers: HashMap<&str, Option<&str>> = HashMap::default();
        let mut open: HashSet<&str> = lir.roots.iter().map(Symbol::as_str).collect();
        for func in &lir.funcs {
            let name = func.name.as_str();
            if func.export.is_some() {
                open.insert(name);
            }
            for used in used_by(func) {
                match used {
                    Use::Call(callee) => {
                        let only = callers.entry(callee).or_insert(Some(name));
                        if *only != Some(name) {
                            *only = None;
                        }
                    }
                    Use::Address(taken) => {
                        open.insert(taken);
                    }
                }
            }
        }
        for format in &lir.formats {
            open.extend(format.formats.iter().map(Symbol::as_str));
        }
        for global in &lir.globals {
            for address in &global.addresses {
                if let lilac_ir::AddressTarget::Func(name) = &address.target {
                    open.insert(name.as_str());
                }
            }
        }
        Self { callers, open }
    }

    /// The function that alone uses `name`, or that alone uses that one, and so
    /// on; `name` itself when more do.
    fn root<'b>(&'b self, name: &'b str) -> &'b str {
        let mut name = name;
        // Two functions may call only each other.
        for _ in 0..16 {
            match self.callers.get(name) {
                Some(Some(caller)) if !self.open.contains(name) && *caller != name => name = caller,
                _ => break,
            }
        }
        name
    }
}

enum Use<'a> {
    Call(&'a str),
    Address(&'a str),
}

/// The functions `func` names.
fn used_by(func: &LirFunc) -> impl Iterator<Item = Use<'_>> {
    let insts = func.blocks.iter().flat_map(|block| &block.insts);
    insts.filter_map(|inst| match inst {
        LirInst::Call {
            func: LirCallee::Func(name),
            ..
        } => Some(Use::Call(name.as_str())),
        LirInst::AddrFunc { func, .. } => Some(Use::Address(func.as_str())),
        _ => None,
    })
}

/// Whether nothing is gained by inlining what `block` calls: it seldom runs, or
/// only when the program fails.
fn is_cold(block: &LirBlock) -> bool {
    matches!(block.term, LirTerm::Unreachable { .. }) || is_unlikely(block)
}

/// The functions that `own` call and that may be inlined, and what those call.
fn copies<'a>(
    own: &[&'a LirFunc],
    by_name: &HashMap<&str, &'a LirFunc>,
    costs: &Costs<'_>,
) -> Vec<&'a LirFunc> {
    let is_own: HashSet<&str> = own.iter().map(|func| func.name.as_str()).collect();
    // How large a function each may still bring along.
    let mut room: HashMap<&str, usize> = HashMap::default();
    let mut found = Vec::new();
    let mut step: Vec<(&LirFunc, usize)> = own.iter().map(|func| (*func, MOST_COPIED)).collect();
    while !step.is_empty() {
        let mut next = Vec::new();
        for (func, limit) in step {
            for block in &func.blocks {
                let is_cold = is_cold(block);
                for name in block.insts.iter().filter_map(called) {
                    let Some(callee) = by_name.get(name).filter(|_| !is_own.contains(name)) else {
                        continue;
                    };
                    if !callee.inline && (is_cold || costs.get(name) > limit) {
                        continue;
                    }
                    let had = room.get(name).copied();
                    if had.is_some_and(|had| had >= limit) {
                        continue;
                    }
                    room.insert(name, limit);
                    if had.is_none() {
                        found.push(*callee);
                    }
                    let left = if callee.inline {
                        limit
                    } else {
                        limit * KEPT_PER_STEP / 100
                    };
                    next.push((*callee, left));
                }
            }
        }
        step = next;
    }
    found
}

fn called(inst: &LirInst) -> Option<&str> {
    match inst {
        LirInst::Call {
            func: LirCallee::Func(name),
            ..
        } => Some(name.as_str()),
        _ => None,
    }
}

/// Marks the functions that only their own part names, copies included.
fn keep_private(parts: &mut [Part<'_>], uses: &Uses<'_>) {
    let mut named_by: HashMap<&str, Option<usize>> = HashMap::default();
    for part in parts.iter() {
        for used in part.funcs.iter().flat_map(|(func, _)| used_by(func)) {
            let Use::Call(name) = used else { continue };
            let only = named_by.entry(name).or_insert(Some(part.index));
            if *only != Some(part.index) {
                *only = None;
            }
        }
    }
    for part in parts {
        let index = part.index;
        for (func, held) in &mut part.funcs {
            let name = func.name.as_str();
            let is_own = named_by.get(name).is_none_or(|only| *only == Some(index));
            if *held == Held::Shared && is_own && !uses.open.contains(name) {
                *held = Held::Private;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use lilac_ir::{LirAbi, LirBlock, LirCallee, LirFunc, LirInst, LirModule, LirOrigin, LirTerm};
    use lilac_span::Span;

    use super::{plan, Held, Part};

    /// A function that calls each of `calls`, and before that takes `size`
    /// instructions that count.
    fn func(name: &str, size: usize, calls: &[&str]) -> LirFunc {
        let span = Span::dummy();
        let fence = LirInst::Fence {
            order: lilac_ir::AtomicOrdering::SeqCst,
            span,
        };
        let mut insts = vec![fence; size];
        insts.extend(calls.iter().map(|&callee| LirInst::Call {
            func: LirCallee::Func(callee.into()),
            ins: Vec::new(),
            outs: Vec::new(),
            span,
        }));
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

    /// `A.run` and `B.run` are large. Both call `C.small` and `C.large`; only `A.run`
    /// calls `D.own`.
    fn module() -> LirModule {
        let target = lilac_target::Target::parse("x86_64-unknown-none").expect("a triple");
        let mut module = LirModule::new(target);
        module.funcs = vec![
            func("A.run", 900, &["C.small", "C.large", "D.own"]),
            func("B.run", 1000, &["C.small", "C.large"]),
            func("C.small", 10, &["C.deeper"]),
            func("C.deeper", 10, &[]),
            func("C.large", 400, &[]),
            func("D.own", 300, &[]),
        ];
        module.roots = vec!["A.run".into(), "B.run".into()];
        module
    }

    fn held(part: &Part<'_>, name: &str) -> Option<Held> {
        let mut funcs = part.funcs.iter();
        let found = funcs.find(|(func, _)| func.name.as_str() == name);
        found.map(|(_, held)| *held)
    }

    fn owner<'a, 'b>(parts: &'b [Part<'a>], name: &str) -> &'b Part<'a> {
        let owns = |part: &&Part<'_>| held(part, name).is_some_and(|held| held != Held::Copy);
        let owners: Vec<&Part<'_>> = parts.iter().filter(owns).collect();
        assert_eq!(owners.len(), 1, "{name}");
        owners[0]
    }

    #[test]
    fn each_part_has_what_it_may_inline_and_no_more() {
        let module = module();
        let parts = plan(&module, 2);
        let (a, b) = (owner(&parts, "A.run"), owner(&parts, "B.run"));
        assert_ne!(a.index, b.index);
        for part in [a, b] {
            assert!(held(part, "C.small").is_some(), "{part:?}");
            assert!(held(part, "C.deeper").is_some(), "{part:?}");
        }
        // Too large to be inlined, so only its owner has it.
        let large = parts.iter().filter(|part| held(part, "C.large").is_some());
        assert_eq!(large.count(), 1);
    }

    #[test]
    fn what_one_function_uses_is_with_it_and_private() {
        let module = module();
        let parts = plan(&module, 2);
        let a = owner(&parts, "A.run");
        assert_eq!(held(a, "D.own"), Some(Held::Private));
        // The program starts there, and another part calls that one.
        assert_eq!(held(a, "A.run"), Some(Held::Shared));
        let large = owner(&parts, "C.large");
        assert_eq!(held(large, "C.large"), Some(Held::Shared));
    }

    #[test]
    fn an_address_that_is_taken_is_not_private() {
        let mut module = module();
        module.funcs[1].blocks[0].insts.push(LirInst::AddrFunc {
            func: "D.own".into(),
            dst: "1".into(),
            ty: lilac_ir::LirTy::parse("ref #unknown").expect("a type"),
            span: Span::dummy(),
        });
        let parts = plan(&module, 2);
        assert_eq!(held(owner(&parts, "D.own"), "D.own"), Some(Held::Shared));
    }

    #[test]
    fn functions_that_inline_each_other_end() {
        let mut module = module();
        module.funcs.push(func("E.ping", 5, &["E.pong"]));
        module.funcs.push(func("E.pong", 5, &["E.ping"]));
        for func in &mut module.funcs[6..] {
            func.inline = true;
        }
        let parts = plan(&module, 2);
        owner(&parts, "E.ping");
        owner(&parts, "E.pong");
    }
}
