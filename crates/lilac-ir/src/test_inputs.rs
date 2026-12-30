//! What each test's answer depends on (`docs/roadmap-done.md` 23.1), as a number:
//! while it stays the same, a test that passed passes again.
//!
//! A number covers all that a test reaches and all that runs before and after any
//! test: functions, global variables and layouts, by contents and never by a
//! number that an edit elsewhere changes (`c12`). **Whatever a function's code
//! says has to be in it**, but for where it is in its file, which only
//! `@trace_site` can see.
//!
//! A test that reaches the outside world has no number. All of those end in a
//! function with no body here, an `extern` or an `assembly function`, so any
//! of them counts but behind a function that a library's manifest calls
//! `repeatable`.

use std::hash::Hash;

use lilac_span::hash::{Fingerprint, HashMap, HashSet};
use lilac_span::{parallel, SourceMap, Span};

use crate::{
    AddressTarget, LirCallee, LirConst, LirFunc, LirInst, LirModule, LirTy, Symbol, TABLE_PREFIX,
};

/// The function that reads the stack trace, and so where calls are.
const TRACE_SITE: &str = ".lilac.trace_site";

/// What manifests say of the world outside (`[test]`).
#[derive(Clone, Debug, Default)]
pub struct Outside {
    /// Functions that give a test the same answer every time.
    pub repeatable: HashSet<Symbol>,
    /// Functions and global variables that don't, though nothing shows it.
    pub varying: HashSet<Symbol>,
    /// Of `repeatable`, those whose answer goes by environment variables, and which.
    pub variables: HashMap<Symbol, Vec<String>>,
}

/// What a test's answer depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestInputs {
    /// The program, and the environment variables that a manifest says its functions read.
    Program {
        /// The number of all that it reaches.
        number: u128,
        /// Those variables, in the order of their names.
        variables: Vec<String>,
    },
    /// The world outside, which it reaches through `through`.
    World {
        /// The function or global variable that reads it.
        through: Symbol,
        /// The function that uses that one.
        user: Option<Symbol>,
    },
}

/// The inputs of each of `tests`, the names of `module`'s test functions. A
/// test's process runs the functions `entry` and one test: what else the module
/// keeps, such as `main` or an `export` nothing uses, never runs. Do this after
/// dead code is gone and before [`crate::trace::instrument`] writes places into
/// the code.
#[must_use]
pub fn test_inputs(
    module: &LirModule,
    tests: &[Symbol],
    entry: &[&str],
    outside: &Outside,
    sources: &SourceMap,
) -> Vec<TestInputs> {
    let names = Names::of(module);
    let nodes_of: Vec<Option<usize>> = tests
        .iter()
        .map(|test| names.funcs.get(test.as_str()).copied())
        .collect();
    let program = Program {
        module,
        outside,
        sources,
        is_test: HashSet::from_iter(nodes_of.iter().copied().flatten()),
        names,
    };
    let nodes = program.nodes();
    let common = program.common(&nodes, entry);

    parallel::each(
        tests.len(),
        || (),
        |(), index| match nodes_of[index] {
            Some(test) => program.inputs(&nodes, &common, test),
            None => TestInputs::World {
                through: tests[index].clone(),
                user: None,
            },
        },
    )
}

/// Where each name is: functions first, then globals, then layouts, all in one
/// row of nodes.
struct Names<'a> {
    funcs: HashMap<&'a str, usize>,
    globals: HashMap<&'a str, usize>,
    layouts: HashMap<&'a str, usize>,
    /// The layouts' names, in order.
    laid_out: Vec<&'a str>,
    data: HashMap<&'a str, &'a [u8]>,
    formats: HashMap<&'a str, usize>,
}

impl<'a> Names<'a> {
    fn of(module: &'a LirModule) -> Self {
        let funcs = module.funcs.iter().map(|func| func.name.as_str());
        let globals = module.globals.iter().map(|global| global.name.as_str());
        let formats = module.formats.iter().map(|format| format.name.as_str());
        let data = module.data.iter();
        let laid_out: Vec<&str> = module.layouts.keys().map(String::as_str).collect();
        let first_global = module.funcs.len();
        let first_layout = first_global + module.globals.len();
        let numbered = |first: usize| move |(index, name)| (name, first + index);
        Self {
            funcs: funcs.enumerate().map(numbered(0)).collect(),
            globals: globals.enumerate().map(numbered(first_global)).collect(),
            layouts: laid_out
                .iter()
                .copied()
                .enumerate()
                .map(numbered(first_layout))
                .collect(),
            laid_out,
            data: data
                .map(|datum| (datum.name.as_str(), datum.bytes.as_slice()))
                .collect(),
            formats: formats.enumerate().map(numbered(0)).collect(),
        }
    }
}

/// A function, global variable or layout: what is in it, and what it leads to.
#[derive(Default)]
struct Node {
    contents: Fingerprint,
    /// What it calls or uses in any way.
    uses: Vec<usize>,
    /// The functions among those whose address it takes, which something else
    /// may then call.
    addresses: Vec<usize>,
    /// The files its code is in.
    files: Vec<u32>,
}

impl Node {
    fn add(&mut self, what: &impl Hash) {
        what.hash(&mut self.contents);
    }

    fn note_file(&mut self, span: Span) {
        if !span.is_dummy() && self.files.last() != Some(&span.file.0) {
            self.files.push(span.file.0);
        }
    }

    fn finish(mut self) -> Self {
        for list in [&mut self.uses, &mut self.addresses] {
            list.sort_unstable();
            list.dedup();
        }
        self.files.sort_unstable();
        self.files.dedup();
        self
    }
}

/// What counts for every test.
struct Common {
    /// All that runs beside a test.
    contents: Fingerprint,
    /// The environment variables it reads.
    variables: HashSet<String>,
    /// The files it is in, whose text counts for a test that sees places.
    files: HashSet<u32>,
    reads_places: bool,
    /// How a test could reach the world through a function whose address it
    /// was handed.
    world: Option<TestInputs>,
}

struct Program<'a> {
    module: &'a LirModule,
    outside: &'a Outside,
    sources: &'a SourceMap,
    is_test: HashSet<usize>,
    names: Names<'a>,
}

impl<'a> Program<'a> {
    fn nodes(&self) -> Vec<Node> {
        let funcs = &self.module.funcs;
        let mut nodes = parallel::each(
            funcs.len(),
            || (),
            |(), index| self.function(index, &funcs[index]),
        );
        nodes.extend((0..self.module.globals.len()).map(|index| self.global(index)));
        let layouts = self.names.laid_out.iter();
        nodes.extend(layouts.map(|name| self.layout(name)));
        nodes
    }

    fn function(&self, index: usize, func: &'a LirFunc) -> Node {
        let mut node = Node::default();
        self.signature(&mut node, index, func);
        for block in &func.blocks {
            node.add(&block.label);
            // How long the last text was that says where a panic is.
            let mut site_length = None;
            for inst in &block.insts {
                self.instruction(&mut node, inst, &mut site_length);
            }
            node.add(&block.term.without_span());
            node.note_file(block.term.span());
        }

        let mut node = node.finish();
        if node.uses.iter().any(|used| self.is_test.contains(used)) {
            // It lists the tests, so it changes with each new one. What was
            // written didn't.
            node.contents = Fingerprint::default();
            self.signature(&mut node, index, func);
            for file in &node.files {
                self.file(*file).hash(&mut node.contents);
            }
            node = node.finish();
        }
        node
    }

    /// All of `func` but its body.
    fn signature(&self, node: &mut Node, index: usize, func: &'a LirFunc) {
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
        // A test's name says how many come before it.
        if !self.is_test.contains(&index) {
            node.add(name);
        }
        node.add(&(ins, outs, is_extern, abi));
        node.add(&(origin, export, variadic, inline));

        let places = ins.iter().chain(outs).map(|(_, ty)| ty);
        let exported = export.iter();
        let exported = exported.flat_map(|export| export.ins.iter().chain(&export.outs));
        for ty in places.chain(exported) {
            self.ty(node, ty);
        }
    }

    fn instruction(&self, node: &mut Node, inst: &'a LirInst, site_length: &mut Option<u64>) {
        node.note_file(inst.span());
        if let Some(ty) = inst.ty() {
            self.ty(node, ty);
        }

        match inst {
            LirInst::Const {
                dst,
                value: LirConst::Data(name),
                ty,
                span,
            } => {
                node.add(&("data", dst, ty));
                let bytes = self.names.data.get(name.as_str()).copied();
                let bytes = bytes.unwrap_or_default();
                if let Some(site) = self.site(bytes, *span) {
                    node.add(&("site", site));
                    *site_length = Some(bytes.len() as u64);
                } else {
                    node.add(&bytes);
                }
            }
            LirInst::Const {
                dst,
                value: LirConst::Int(length),
                ..
            } if *site_length == Some(*length) => {
                node.add(&("site length", dst));
                *site_length = None;
            }
            LirInst::Format {
                template,
                holes,
                dst,
                ..
            } => {
                node.add(&("format", holes, dst));
                let format = self.names.formats.get(template.as_str());
                if let Some(format) = format.map(|index| &self.module.formats[*index]) {
                    node.add(&(&format.pieces, &format.formats));
                    for formatter in &format.formats {
                        self.address(node, formatter);
                    }
                }
            }
            LirInst::AddrGlobal {
                global, dst, ty, ..
            } => {
                node.add(&("global", dst, ty));
                self.use_global(node, global);
            }
            LirInst::AddrFunc { func, dst, ty, .. } => {
                node.add(&("address", dst, ty));
                self.address(node, func);
                if !self.is_a_test(func) {
                    node.add(func);
                }
            }
            LirInst::Call {
                func: LirCallee::Func(func),
                ..
            } => {
                node.add(&inst.without_span());
                node.uses.extend(self.names.funcs.get(func.as_str()));
            }
            _ => node.add(&inst.without_span()),
        }
    }

    /// The text of a panic's place without where it is: `"  at name"`, when
    /// `bytes` is that of the panic at `span`.
    fn site<'b>(&self, bytes: &'b [u8], span: Span) -> Option<&'b [u8]> {
        if !bytes.starts_with(b"  at ") {
            return None;
        }
        let place = format!(" ({})\n", self.sources.location(span)?);
        bytes.strip_suffix(place.as_bytes())
    }

    fn is_a_test(&self, func: &Symbol) -> bool {
        let index = self.names.funcs.get(func.as_str());
        index.is_some_and(|index| self.is_test.contains(index))
    }

    fn address(&self, node: &mut Node, func: &Symbol) {
        let func = self.names.funcs.get(func.as_str());
        node.uses.extend(func);
        node.addresses.extend(func);
    }

    /// The global variable `name`. A table the compiler made is one of many
    /// numbered ones, so what is in it counts as its user's own.
    fn use_global(&self, node: &mut Node, name: &'a Symbol) {
        let Some(&index) = self.names.globals.get(name.as_str()) else {
            node.add(name);
            return;
        };
        if name.as_str().starts_with(TABLE_PREFIX) {
            self.global_contents(node, index);
        } else {
            node.add(name);
            node.uses.push(index);
        }
    }

    fn global(&self, index: usize) -> Node {
        let mut node = Node::default();
        let index = self.module.funcs.len() + index;
        self.global_contents(&mut node, index);
        node.finish()
    }

    fn global_contents(&self, node: &mut Node, index: usize) {
        let global = &self.module.globals[index - self.module.funcs.len()];
        if !global.name.as_str().starts_with(TABLE_PREFIX) {
            node.add(&global.name);
        }
        node.add(&(&global.ty, &global.init, global.thread_local));
        self.ty(node, &global.ty);
        for address in &global.addresses {
            node.add(&address.offset);
            match &address.target {
                AddressTarget::Func(func) => {
                    self.address(node, func);
                    if !self.is_a_test(func) {
                        node.add(&("function", func));
                    }
                }
                AddressTarget::Global(global) => {
                    node.add(&("global", global));
                    node.uses.extend(self.names.globals.get(global.as_str()));
                }
                AddressTarget::Data(data) => {
                    node.add(&("data", self.names.data.get(data.as_str())));
                }
            }
        }
    }

    fn layout(&self, name: &str) -> Node {
        let mut node = Node::default();
        node.add(&name);
        if let Some(layout) = self.module.layouts.get(name) {
            node.add(layout);
            for field in &layout.fields {
                self.ty(&mut node, &field.ty);
            }
        }
        node.finish()
    }

    /// The layout `ty` names, by value or through a `ref`.
    fn ty(&self, node: &mut Node, ty: &LirTy) {
        match ty {
            LirTy::Ref(inner) | LirTy::Array(inner, _) | LirTy::Vector(inner, _) => {
                self.ty(node, inner);
            }
            LirTy::Named(name) => node.uses.extend(self.names.layouts.get(name.as_str())),
            LirTy::Bit(_) | LirTy::BitNative | LirTy::FBit(_) => {}
        }
    }

    /// The name and text of a file.
    fn file(&self, file: u32) -> Option<(&str, &str)> {
        let file = self.sources.file(lilac_span::FileId(file))?;
        Some((file.name.as_str(), file.src.as_str()))
    }

    fn common(&self, nodes: &[Node], entry: &[&str]) -> Common {
        let roots = entry.iter().filter_map(|root| self.names.funcs.get(root));
        let roots: Vec<usize> = roots.copied().collect();
        let reached = walk(nodes, &roots, |node| !self.is_test.contains(&node));

        let mut contents = Fingerprint::default();
        sum(nodes, &reached).hash(&mut contents);
        for assembly in &self.module.assembly {
            assembly.symbol.hash(&mut contents);
            for (line, _) in &assembly.lines {
                line.hash(&mut contents);
            }
        }

        // What it calls itself ends before the test begins, but a test may be
        // handed any function whose address it takes.
        let own = walk(nodes, &roots, |node| {
            !self.is_test.contains(&node) && !self.is_repeatable(node)
        });
        let handed = own.iter().filter(|node| !self.is_repeatable(**node));
        let handed = handed.flat_map(|node| &nodes[*node].addresses);
        let handed: Vec<usize> = handed
            .copied()
            .filter(|func| !self.is_test.contains(func))
            .collect();
        Common {
            contents,
            variables: self.variables(&reached),
            files: files(nodes, &reached),
            reads_places: self.reads_places(&reached),
            world: self.world(nodes, &handed),
        }
    }

    fn inputs(&self, nodes: &[Node], common: &Common, test: usize) -> TestInputs {
        let world = common.world.clone().or_else(|| self.world(nodes, &[test]));
        if let Some(world) = world {
            return world;
        }

        let reached = walk(nodes, &[test], |_| true);
        let mut whole = common.contents;
        sum(nodes, &reached).hash(&mut whole);
        if common.reads_places || self.reads_places(&reached) {
            let mut files: Vec<u32> = files(nodes, &reached)
                .union(&common.files)
                .copied()
                .collect();
            files.sort_unstable();
            for file in files {
                self.file(file).hash(&mut whole);
            }
        }

        // A name that is new in a manifest counts as a change: nobody knows what it was.
        let mut variables = self.variables(&reached);
        variables.extend(common.variables.iter().cloned());
        let mut variables: Vec<String> = variables.into_iter().collect();
        variables.sort_unstable();
        variables.hash(&mut whole);
        TestInputs::Program {
            number: whole.finish(),
            variables,
        }
    }

    /// The environment variables that functions among `reached` read, those behind a
    /// `repeatable` one too.
    fn variables(&self, reached: &[usize]) -> HashSet<String> {
        let names = reached.iter().filter_map(|node| self.name(*node));
        let read = names.filter_map(|name| self.outside.variables.get(name));
        read.flatten().cloned().collect()
    }

    fn reads_places(&self, reached: &[usize]) -> bool {
        let reader = self.names.funcs.get(TRACE_SITE);
        reader.is_some_and(|reader| reached.contains(reader))
    }

    /// The name of a function or global variable.
    fn name(&self, node: usize) -> Option<&'a Symbol> {
        let funcs = &self.module.funcs;
        if let Some(func) = funcs.get(node) {
            return Some(&func.name);
        }
        let global = self.module.globals.get(node - funcs.len());
        global.map(|global| &global.name)
    }

    fn is_repeatable(&self, node: usize) -> bool {
        let name = self.name(node);
        name.is_some_and(|name| self.outside.repeatable.contains(name))
    }

    /// How `starts` reach the world, if they do: the nearest way.
    fn world(&self, nodes: &[Node], starts: &[usize]) -> Option<TestInputs> {
        let is_outside = |node: usize| {
            let is_extern = self.module.funcs.get(node).is_some_and(|f| f.is_extern);
            let name = self.name(node);
            is_extern || name.is_some_and(|name| self.outside.varying.contains(name))
        };
        let mut users: HashMap<usize, Option<usize>> = HashMap::default();
        let mut reached = Vec::new();
        for start in starts {
            if users.insert(*start, None).is_none() {
                reached.push(*start);
            }
        }

        let mut next = 0;
        while let Some(&node) = reached.get(next) {
            next += 1;
            if self.is_repeatable(node) {
                continue;
            }
            if is_outside(node) {
                let user = users.get(&node).copied().flatten();
                return Some(TestInputs::World {
                    through: self.name(node)?.clone(),
                    user: user.and_then(|user| self.name(user)).cloned(),
                });
            }
            for &used in &nodes[node].uses {
                if let std::collections::hash_map::Entry::Vacant(user) = users.entry(used) {
                    user.insert(Some(node));
                    reached.push(used);
                }
            }
        }
        None
    }
}

/// All that `starts` lead to, themselves too, through what `enters` lets in.
fn walk(nodes: &[Node], starts: &[usize], enters: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut is_reached = vec![false; nodes.len()];
    let mut reached = Vec::new();
    let mut next = 0;
    let mut add = |node: usize, reached: &mut Vec<usize>| {
        if !is_reached[node] && enters(node) {
            is_reached[node] = true;
            reached.push(node);
        }
    };
    for start in starts {
        add(*start, &mut reached);
    }
    while let Some(&node) = reached.get(next) {
        next += 1;
        for used in &nodes[node].uses {
            add(*used, &mut reached);
        }
    }
    reached
}

/// The contents of all `reached`, in whatever order.
fn sum(nodes: &[Node], reached: &[usize]) -> (usize, u128) {
    let contents = reached.iter().map(|node| nodes[*node].contents.finish());
    (reached.len(), contents.fold(0, u128::wrapping_add))
}

fn files(nodes: &[Node], reached: &[usize]) -> HashSet<u32> {
    let files = reached.iter().flat_map(|node| &nodes[*node].files);
    files.copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        LirAbi, LirAddress, LirBlock, LirData, LirField, LirGlobal, LirLayout, LirLayoutKind,
        LirOrigin, LirTerm,
    };

    const TEST: &str = ".root.test.0";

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

    fn call(name: &str) -> LirInst {
        LirInst::Call {
            func: LirCallee::Func(name.into()),
            ins: Vec::new(),
            outs: Vec::new(),
            span: Span::dummy(),
        }
    }

    fn address_of_global(name: &str) -> LirInst {
        LirInst::AddrGlobal {
            global: name.into(),
            dst: "g".into(),
            ty: LirTy::opaque_ref(),
            span: Span::dummy(),
        }
    }

    fn global(name: &str, functions: &[&str]) -> LirGlobal {
        let addresses = functions.iter().zip((0..).step_by(8));
        LirGlobal {
            name: name.into(),
            ty: LirTy::BitNative,
            init: Vec::new(),
            addresses: addresses
                .map(|(name, offset)| LirAddress {
                    offset,
                    target: AddressTarget::Func((*name).into()),
                })
                .collect(),
            thread_local: false,
            span: Span::dummy(),
        }
    }

    /// A program whose entry runs its tests from a table, takes an allocator's
    /// address and asks the system itself. Its one test uses a text, a layout
    /// behind a reference and a function of its own.
    fn program() -> LirModule {
        let mut lir = LirModule::default();
        let mut system = function("system", Vec::new());
        system.is_extern = true;
        system.blocks.clear();
        let text = LirInst::Const {
            dst: "1".into(),
            value: LirConst::Data("c0".into()),
            ty: LirTy::byte_ref(),
            span: Span::dummy(),
        };
        let holder = LirInst::Alloca {
            ty: LirTy::Named("Outer".to_owned()).to_ref(),
            place: "held".into(),
            span: Span::dummy(),
        };
        let run = vec![
            address_of_global(".lilac.table.1"),
            address_of_global("allocator"),
            call("system"),
        ];
        lir.funcs = vec![
            function("start", run),
            function(TEST, vec![text, holder, call("helper")]),
            function("helper", Vec::new()),
            function("allocate", Vec::new()),
            system,
        ];
        lir.globals = vec![
            global(".lilac.table.1", &[TEST]),
            global("allocator", &["allocate"]),
        ];
        lir.data.push(LirData {
            name: "c0".into(),
            bytes: b"text".to_vec(),
            span: Span::dummy(),
        });
        for (name, field) in [
            ("Outer", LirTy::Named("Inner".to_owned()).to_ref()),
            ("Inner", LirTy::Bit(32)),
        ] {
            let layout = LirLayout {
                kind: LirLayoutKind::Struct,
                size: 8,
                align: 8,
                fields: vec![LirField {
                    name: "field".to_owned(),
                    ty: field,
                    offset: 0,
                }],
            };
            lir.layouts.insert(name.to_owned(), layout);
        }
        lir
    }

    /// The inputs of the test in `lir`.
    fn inputs(lir: &LirModule, outside: &Outside) -> TestInputs {
        let test = lir.funcs[1].name.clone();
        let sources = SourceMap::new();
        test_inputs(lir, &[test], &["start"], outside, &sources).remove(0)
    }

    fn number(lir: &LirModule) -> u128 {
        match inputs(lir, &Outside::default()) {
            TestInputs::Program { number, .. } => number,
            world @ TestInputs::World { .. } => panic!("{world:?}"),
        }
    }

    #[test]
    fn everything_a_test_reaches_counts() {
        type Edit = fn(&mut LirModule);
        let edits: [(&str, Edit); 7] = [
            ("a text", |lir| lir.data[0].bytes[0] = b'T'),
            ("what it calls", |lir| lir.funcs[2].inline = true),
            ("a layout behind a `ref`", |lir| {
                lir.layouts.get_mut("Inner").expect("a layout").size = 16;
            }),
            ("what the entry hands out", |lir| {
                lir.funcs[3].blocks[0].insts.push(call("helper"));
            }),
            ("what the entry uses", |lir| {
                lir.globals[1].init.push((0, vec![1]));
            }),
            ("what the entry is", |lir| lir.funcs[0].inline = true),
            ("the test", |lir| {
                lir.funcs[1].blocks[0].insts.pop();
            }),
        ];
        let mut all: HashSet<u128> = HashSet::from_iter([number(&program())]);
        for (what, edit) in edits {
            let mut lir = program();
            edit(&mut lir);
            assert!(all.insert(number(&lir)), "{what}");
        }
    }

    /// Another test before it, and other numbers for a text and a table.
    #[test]
    fn numbers_an_edit_elsewhere_changes_do_not_count() {
        let mut lir = program();
        lir.funcs[1].name = ".root.test.1".into();
        lir.funcs.push(function(TEST, Vec::new()));
        lir.globals[0] = global(".lilac.table.5", &[TEST, ".root.test.1"]);
        lir.funcs[0].blocks[0].insts[0] = address_of_global(".lilac.table.5");
        lir.data[0].name = "c7".into();
        if let LirInst::Const { value, .. } = &mut lir.funcs[1].blocks[0].insts[0] {
            *value = LirConst::Data("c7".into());
        }

        let tests = [Symbol::new(TEST), lir.funcs[1].name.clone()];
        let (outside, sources) = (Outside::default(), SourceMap::new());
        let all = test_inputs(&lir, &tests, &["start"], &outside, &sources);
        let alone = inputs(&program(), &Outside::default());
        assert_eq!(all[1], alone);
    }

    #[test]
    fn variables_count_wherever_they_are_read() {
        let outside = |read: &[(&str, &str)]| Outside {
            repeatable: std::iter::once(Symbol::new("helper")).collect(),
            variables: read
                .iter()
                .map(|(func, name)| (Symbol::new(*func), vec![(*name).to_owned()]))
                .collect(),
            ..Outside::default()
        };
        let read = |lir: &LirModule, outside: &Outside| match inputs(lir, outside) {
            TestInputs::Program { number, variables } => (number, variables),
            world @ TestInputs::World { .. } => panic!("{world:?}"),
        };

        // Behind a function that is `repeatable`, and by what runs before the test.
        let mut lir = program();
        lir.funcs[2].blocks[0].insts.push(call("system"));
        let (plain, none) = read(&lir, &outside(&[]));
        assert_eq!(none, [""; 0]);
        let (number, both) = read(&lir, &outside(&[("system", "TZ"), ("start", "SKY")]));
        assert_eq!(both, ["SKY", "TZ"]);
        assert_ne!(number, plain, "a manifest with a new name");

        let (_, elsewhere) = read(&lir, &outside(&[("nobody", "TZ")]));
        assert_eq!(elsewhere, [""; 0]);
    }

    #[test]
    fn a_test_that_reaches_the_world_has_no_number() {
        let named = |names: &[&str]| names.iter().map(|name| Symbol::new(*name)).collect();
        let world = |through: &str, user: Option<&str>| TestInputs::World {
            through: through.into(),
            user: user.map(Symbol::new),
        };

        let mut lir = program();
        lir.funcs[2].blocks[0].insts.push(call("system"));
        let plain = Outside::default();
        assert_eq!(inputs(&lir, &plain), world("system", Some("helper")));
        let repeatable = Outside {
            repeatable: named(&["helper"]),
            ..Outside::default()
        };
        assert!(matches!(
            inputs(&lir, &repeatable),
            TestInputs::Program { .. }
        ));

        // The entry hands the test a function that asks the system.
        let mut lir = program();
        lir.funcs[3].blocks[0].insts.push(call("system"));
        assert_eq!(inputs(&lir, &plain), world("system", Some("allocate")));

        let varying = Outside {
            varying: named(&["allocator"]),
            ..Outside::default()
        };
        assert!(matches!(
            inputs(&program(), &varying),
            TestInputs::Program { .. }
        ));
        let mut lir = program();
        lir.funcs[2].blocks[0]
            .insts
            .push(address_of_global("allocator"));
        assert_eq!(inputs(&lir, &varying), world("allocator", Some("helper")));
    }
}
