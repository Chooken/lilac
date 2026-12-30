//! A function of some statements, and a variable of a part of one.
//!
//! What goes in and out comes from what the check noted (`meaning/uses.rs`). The result may be several
//! ways to write it, the best first: the compiler checks them (`changing/accepting.rs`), and the first that it
//! finds nothing wrong with is the answer.

use lilac_hir::{HirExprKind, HirProgram, Layout, LocalSite};
use lilac_span::Span;
use lilac_tree::{NodeKind, Part};
use lilac_ty::{TypeId, TypeKind};

use super::edits::{is_name, Edit, Place, SHARES};
use super::text::{is_body, is_value, Code, Cut, Want, Wanted};
use crate::meaning::{Asked, Taken, Target};

/// How many numbers a value may be made of to be copied without a thought.
const FEW: usize = 4;

/// A variable that the new function takes.
struct Passed {
    name: String,
    /// `ref `, `readonly ` or nothing.
    way: &'static str,
    written_type: String,
    /// What the call gives for it.
    argument: String,
}

/// What stands in the code for a function to be made of.
struct Maker<'a> {
    asked: &'a Asked<'a>,
    code: &'a Code<'a>,
    first: usize,
    last: usize,
    /// The function that the statements are in.
    func: usize,
}

/// The ways to make a function called `name` of the statements from `first` to `last`.
pub fn function(
    asked: &Asked,
    code: &Code,
    first: usize,
    last: usize,
    name: &str,
) -> Result<Vec<Vec<Cut>>, String> {
    if !is_name(name) {
        return Err(format!("`{name}` can't be a name"));
    }
    if !asked.knows_changes() {
        return Err("The project has mistakes, so it isn't known what these change".to_owned());
    }
    let (first, last) = (first.min(last), first.max(last));
    let func = around(code, first, |kind| {
        matches!(kind, NodeKind::Function | NodeKind::Test)
    });
    let func = func.ok_or("These aren't in a function")?;
    let maker = Maker {
        asked,
        code,
        first,
        last,
        func,
    };
    maker.check_name(name)?;
    let mut ways = vec![maker.make(name, false)?];
    // What a reference may lead to only moves when it is said.
    let said = maker.make(name, true)?;
    if said[0].text != ways[0][0].text {
        ways.push(said);
    }
    Ok(ways)
}

/// The nearest node around `node` of such a kind.
fn around(code: &Code, node: usize, is_it: impl Fn(NodeKind) -> bool) -> Option<usize> {
    let mut node = node;
    while node != 0 {
        node = code.parent(node);
        if is_it(code.kind(node)) {
            return Some(node);
        }
    }
    None
}

impl Maker<'_> {
    fn check_name(&self, name: &str) -> Result<(), String> {
        let resolved = &self.asked.analysis.resolved;
        let owner = self.owner();
        let is_member = owner.is_some_and(|owner| {
            let siblings = self.code.children(owner);
            siblings.iter().any(|node| self.declares(*node, name))
        });
        let is_item = resolved.namespaces[self.asked.ns.0 as usize]
            .items
            .contains_key(name);
        let is_seen = resolved.lookup(self.asked.file, name).is_some();
        let own = self.code.tree.nodes[self.func].next as usize;
        let is_local = (self.func..own).any(|node| {
            self.code.kind(node) == NodeKind::Name
                && self.code.part(node) == Part::Name
                && self.code.of(node) == name
        });
        if is_member || is_item || is_seen || is_local {
            return Err(format!("there is a `{name}` already"));
        }
        Ok(())
    }

    fn declares(&self, node: usize, name: &str) -> bool {
        let own = self.code.child(node, Part::Name);
        let inner = self.code.kind(node) == NodeKind::Private;
        own.is_some_and(|own| self.code.of(own) == name)
            || inner
                && self.code.child(node, Part::Body).is_some_and(|body| {
                    self.code
                        .children(body)
                        .iter()
                        .any(|node| self.declares(*node, name))
                })
    }

    /// The body of the type that the function belongs to.
    fn owner(&self) -> Option<usize> {
        around(self.code, self.func, |kind| kind == NodeKind::Members)
    }

    fn function_body(&self) -> Option<usize> {
        self.code.child(self.func, Part::Body)
    }

    /// The statements, and what is said about them.
    fn region(&self) -> Span {
        Span::new(
            self.asked.span(self.first).lo.0,
            self.asked.span(self.last).hi.0,
            self.asked.file,
        )
    }

    fn make(&self, name: &str, says_moves: bool) -> Result<Vec<Cut>, String> {
        let (asked, code) = (self.asked, self.code);
        let flow = asked.flow_of(self.first, self.last)?;
        let lines = code.lines_of(self.first, self.last).ok_or(SHARES)?;
        let is_whole_end = self.function_body() == Some(code.parent(self.first))
            && code.children(code.parent(self.first)).last() == Some(&self.last);
        if flow.exits.returns && !is_whole_end {
            return Err(
                "One of these leaves the function, and another function can't do that for it"
                    .to_owned(),
            );
        }
        if flow.exits.breaks || flow.exits.continues {
            return Err("One of these leaves a loop. Take all of the loop".to_owned());
        }

        let mut takes: Vec<Passed> = Vec::new();
        let mut gives: Vec<LocalSite> = flow.gives.clone();
        let mut are_there = false;
        let mut uses_self = false;
        for taken in &flow.takes {
            let name = self.text(taken.site.decl);
            if name == "self" {
                uses_self = true;
            } else if flow.exits.fails && self.is_out(taken, Part::Failure) {
                // The new one has them too.
            } else if self.is_out(taken, Part::Out)
                && taken.is_changed
                && !self.is_used_before(taken)
            {
                are_there = true;
                gives.push(taken.site);
            } else {
                takes.push(self.passed(taken, says_moves));
            }
        }
        if are_there && !flow.gives.is_empty() {
            return Err(
                "They make something that is needed later, and what the function gives. Take fewer"
                    .to_owned(),
            );
        }

        let mut own_takes: Vec<String> = Vec::new();
        if uses_self {
            let slot = self
                .slot_of("self")
                .ok_or("It isn't known what `self` is")?;
            own_takes.push(slot);
        }
        own_takes.extend(
            takes
                .iter()
                .map(|one| format!("{}: {}{}", one.name, one.way, one.written_type)),
        );
        let outs = self.outs(&gives)?;
        let failure = if flow.exits.fails {
            self.failure()
        } else {
            String::new()
        };
        let generics = self.generics();
        let arguments: Vec<&str> = takes.iter().map(|one| &*one.argument).collect();
        let receiver = if uses_self { "self." } else { "" };
        let brackets: Vec<String> = generics.iter().map(|(name, _)| name.clone()).collect();
        let brackets = if brackets.is_empty() {
            String::new()
        } else {
            format!("[{}]", brackets.join(", "))
        };
        let call = format!("{receiver}{name}{brackets}({})", arguments.join(", "));
        let fails = if flow.exits.fails { " else fail" } else { "" };

        let (body, fixed) = self.body(lines, &gives, are_there)?;
        let call = self.call(&gives, are_there, fixed, &call) + fails;
        let declared: Vec<String> = generics.into_iter().map(|(_, all)| all).collect();
        let declared = if declared.is_empty() {
            String::new()
        } else {
            format!("[{}]", declared.join(", "))
        };
        let own_lead = code.lead(code.place(self.func).0);
        let newline = code.newline;
        let head = format!(
            "{name}{declared}: function ({}) {outs}{failure} {{",
            own_takes.join(", ")
        );
        let function = format!("{own_lead}{head}{newline}{body}{own_lead}}}{newline}");

        let lead = code.lead(code.place(self.first).0);
        let mut cut = Cut::new(lines.0, lines.1, format!("{lead}{call}{newline}"));
        cut.wants.push(Want {
            start: 0,
            end: cut.text.len(),
            kind: Wanted::Steps(NodeKind::Block),
            is_made: true,
        });
        let mut cuts = vec![cut];
        cuts.extend(code.put_step(Place::After(self.func), &function, own_lead)?);
        Ok(cuts)
    }

    fn text(&self, span: Span) -> &str {
        &self.code.text[span.lo.0 as usize..span.hi.0 as usize]
    }

    /// The slot that declares the name at `decl`.
    fn declared_at(&self, decl: Span) -> Option<usize> {
        let mut nodes = 1..self.code.tree.nodes.len();
        nodes.find(|node| {
            self.code.kind(*node) == NodeKind::Slot && {
                let name = self.code.child(*node, Part::Name).unwrap_or(*node);
                self.asked.span(name).lo == decl.lo
            }
        })
    }

    /// The parameter called `name` as the function has it.
    fn slot_of(&self, name: &str) -> Option<String> {
        let children = self.code.children(self.func);
        let params = children
            .iter()
            .filter(|child| self.code.part(**child) == Part::Parameter);
        let mut params = params.map(|child| self.code.of(*child));
        let begins = |text: &&str| {
            text.strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
        };
        params.find(begins).map(str::to_owned)
    }

    fn is_out(&self, taken: &Taken, part: Part) -> bool {
        self.declared_at(taken.site.decl)
            .is_some_and(|slot| self.code.part(slot) == part && self.code.parent(slot) == self.func)
    }

    /// Whether something was done with it before the statements.
    fn is_used_before(&self, taken: &Taken) -> bool {
        let region = self.region();
        // In a loop, what is behind them comes before them too.
        let mut inner = self.first;
        let mut is_in_loop = false;
        while let Some(up) = around(self.code, inner, |_| true).filter(|up| *up > self.func) {
            is_in_loop |= self.code.kind(up) == NodeKind::Loop;
            inner = up;
        }
        let sites = self.asked.retained.index.locals.iter();
        let mut sites = sites.filter(|site| site.decl == taken.site.decl && site.span != site.decl);
        sites.any(|site| site.span.lo < region.lo || is_in_loop && site.span.lo >= region.hi)
    }

    fn passed(&self, taken: &Taken, says_moves: bool) -> Passed {
        let name = self.text(taken.site.decl).to_owned();
        let slot = self.declared_at(taken.site.decl);
        let written = slot.and_then(|slot| self.code.child(slot, Part::Type));
        let written = written.map_or_else(
            || self.asked.analysis.types.display(taken.site.ty.id),
            |ty| self.code.of(ty).to_owned(),
        );
        let words = ["readonly ", "ref "];
        let word = words.into_iter().find(|word| written.starts_with(word));
        let bare = word
            .map_or(&*written, |word| &written[word.len()..])
            .trim()
            .to_owned();
        let is_function = bare.starts_with("function") && word.is_none();
        let changes = taken.is_changed || taken.is_lent;
        let is_moved = is_moved(&self.asked.analysis.hir, taken.site.decl, self.region());
        let is_plain = is_function || is_plain(self.asked, taken.site.ty.id, &mut FEW.clone());

        let way = if let Some(word) = word {
            word
        } else if changes {
            "ref "
        } else if is_moved || is_plain {
            ""
        } else {
            "readonly "
        };
        let argument = if way == "ref " {
            format!("ref {name}")
        } else if is_moved && says_moves && way.is_empty() {
            format!("@move({name})")
        } else {
            name.clone()
        };
        Passed {
            name,
            way,
            written_type: bare,
            argument,
        }
    }

    /// The generic parameters of the function: each one's name, and all of it.
    fn generics(&self) -> Vec<(String, String)> {
        let children = self.code.children(self.func);
        let own = children
            .iter()
            .filter(|child| self.code.part(**child) == Part::GenericParameter);
        own.map(|node| {
            let text = self.code.of(*node);
            let name = text.split(':').next().unwrap_or(text).trim();
            (name.to_owned(), text.to_owned())
        })
        .collect()
    }

    /// What the function says when it fails, with its `else`.
    fn failure(&self) -> String {
        let Some(body) = self.function_body() else {
            return String::new();
        };
        let children = self.code.children(self.func);
        let outs = children
            .iter()
            .filter(|child| matches!(self.code.part(**child), Part::Out | Part::Parameter));
        let from = outs
            .map(|node| self.code.place(*node).1)
            .max()
            .unwrap_or(self.code.place(self.func).0);
        let head = &self.code.text[from..self.code.place(body).0];
        head.find("else")
            .map_or_else(String::new, |at| format!(" {}", head[at..].trim()))
    }

    fn written_type(&self, site: &LocalSite) -> Result<String, String> {
        let slot = self.declared_at(site.decl);
        let ty = slot.and_then(|slot| self.code.child(slot, Part::Type));
        let ty = ty.ok_or_else(|| format!("It isn't known what `{}` is", self.text(site.decl)))?;
        Ok(self.code.of(ty).to_owned())
    }

    fn outs(&self, gives: &[LocalSite]) -> Result<String, String> {
        let outs: Result<Vec<String>, String> = gives
            .iter()
            .map(|site| {
                Ok(format!(
                    "{}: {}",
                    self.text(site.decl),
                    self.written_type(site)?
                ))
            })
            .collect();
        let outs = outs?;
        Ok(match &outs[..] {
            [] => "nothing".to_owned(),
            [one] => one.clone(),
            _ => format!("({})", outs.join(", ")),
        })
    }

    /// The statement that runs it. `fixed` says that nothing changes what it gives.
    fn call(&self, gives: &[LocalSite], are_there: bool, fixed: bool, call: &str) -> String {
        if gives.is_empty() {
            return call.to_owned();
        }
        let names = gives.iter().map(|site| {
            let name = self.text(site.decl);
            if are_there {
                return name.to_owned();
            }
            format!("{name}: {}", self.written_type(site).unwrap_or_default())
        });
        let names: Vec<String> = names.collect();
        let sign = if fixed { "=>" } else { "=" };
        let word = if gives.iter().any(|site| site.ty.is_ref) {
            "ref "
        } else {
            ""
        };
        format!("{} {sign} {word}{call}", names.join(", "))
    }

    /// The statements as the function's body. What they give is there already, so it is set and not made.
    fn body(
        &self,
        lines: (usize, usize),
        gives: &[LocalSite],
        are_there: bool,
    ) -> Result<(String, bool), String> {
        let code = self.code;
        let mut text = String::new();
        let mut copied = lines.0;
        let mut fixed = false;
        let steps = code.children(code.parent(self.first));
        let steps = steps
            .iter()
            .filter(|step| (self.first..=self.last).contains(*step));
        let mut left: Vec<Span> = if are_there {
            Vec::new()
        } else {
            gives.iter().map(|site| site.decl).collect()
        };
        for step in steps {
            let slots: Vec<usize> = code
                .children(*step)
                .into_iter()
                .filter(|child| {
                    code.kind(*child) == NodeKind::Slot
                        && !matches!(code.part(*child), Part::Capture | Part::ElseCapture)
                })
                .collect();
            let is_given = |slot: &usize| {
                let name = code.child(*slot, Part::Name).unwrap_or(*slot);
                gives
                    .iter()
                    .any(|site| site.decl.lo == self.asked.span(name).lo)
            };
            let count = slots.iter().filter(|slot| is_given(slot)).count();
            if are_there || count == 0 {
                continue;
            }
            if count < slots.len() {
                return Err(
                    "One of these makes several things, and only some are needed later".to_owned(),
                );
            }
            for slot in &slots {
                let name = code.child(*slot, Part::Name).unwrap_or(*slot);
                text.push_str(&code.text[copied..code.place(name).1]);
                copied = code.place(*slot).1;
                left.retain(|decl| decl.lo != self.asked.span(name).lo);
            }
            if code.next_word(copied) == "=>" {
                if gives.len() > 1 {
                    return Err(
                        "Something that never changes is needed later, and more than that"
                            .to_owned(),
                    );
                }
                let at = copied + code.text[copied..].find("=>").unwrap_or(0);
                text.push_str(&code.text[copied..=at]);
                copied = at + 2;
                fixed = true;
            }
        }
        if let Some(decl) = left.first() {
            return Err(format!(
                "`{}` is made inside of something, and is needed later",
                self.text(*decl)
            ));
        }
        text.push_str(&code.text[copied..lines.1]);
        let lead = code.lead(code.place(self.first).0);
        let own = format!("{}{}", code.lead(code.place(self.func).0), code.unit);
        Ok((code.led(&text, lead, &own), fixed))
    }
}

/// Whether the variable declared at `decl` goes to someone else in `region`.
fn is_moved(hir: &HirProgram, decl: Span, region: Span) -> bool {
    let mut found = false;
    for func in &hir.funcs {
        let Some(body) = &func.body else { continue };
        body.walk_exprs(&mut |expr| {
            let is_there = expr.span.file == region.file
                && region.lo <= expr.span.lo
                && expr.span.hi <= region.hi;
            if let (true, HirExprKind::Move(value)) = (is_there, &expr.kind) {
                if let HirExprKind::Local(local) = &value.kind {
                    let own = &func.locals[local.0 as usize];
                    found |= own.span == decl;
                }
            }
        });
    }
    found
}

/// Whether a value of type `ty` is a few numbers and nothing more, of which `left` may still come.
fn is_plain(asked: &Asked, ty: TypeId, left: &mut usize) -> bool {
    let analysis = asked.analysis;
    match analysis.types.kind(ty) {
        TypeKind::Object(def) | TypeKind::Instance { base: def, .. } => {
            let hooks = analysis.resolved.def(*def).hooks();
            let is_owner = hooks.iter().any(|hook| {
                matches!(
                    &*analysis.resolved.def(*hook).name,
                    "@on_copy" | "@on_drop" | "@on_override"
                )
            });
            let layout = analysis.hir.layouts.get(&ty);
            !is_owner
                && layout.is_some_and(|layout| {
                    !matches!(layout, Layout::Union { .. })
                        && layout
                            .slots()
                            .iter()
                            .all(|(_, slot)| slot.is_ref || is_plain(asked, slot.id, left))
                })
        }
        TypeKind::Param { .. } | TypeKind::Array { .. } | TypeKind::FormatArgs { .. } => false,
        _ => {
            *left = left.saturating_sub(1);
            *left > 0
        }
    }
}

/// The ways to make a variable called `name` of the value `node`, on a line before the statement that it is in.
pub fn variable(
    asked: &Asked,
    code: &Code,
    node: usize,
    name: &str,
) -> Result<Vec<Vec<Cut>>, String> {
    if !is_name(name) {
        return Err(format!("`{name}` can't be a name"));
    }
    if !is_value(code.kind(node))
        || matches!(code.part(node), Part::Name | Part::Target | Part::Callee)
    {
        return Err("Only a value can have a name of its own".to_owned());
    }
    if code.is_step(node) {
        return Err("Nothing uses what it gives".to_owned());
    }
    if code.kind(code.parent(node)) == NodeKind::Reference || is_target(code, node) {
        return Err("It is changed there, so it has to be the thing itself".to_owned());
    }
    let step = statement_of(code, node)?;
    if let Some(other) = happens_before(asked, code, step, node) {
        return Err(format!(
            "`{other}` happens before it. Give that a name first"
        ));
    }
    let func = around(code, step, |kind| {
        matches!(kind, NodeKind::Function | NodeKind::Test)
    })
    .unwrap_or(0);
    let end = code.tree.nodes[func].next as usize;
    let is_taken =
        (func..end).any(|other| code.kind(other) == NodeKind::Name && code.of(other) == name);
    if is_taken || asked.analysis.resolved.lookup(asked.file, name).is_some() {
        return Err(format!("there is a `{name}` already"));
    }
    let types = asked.type_texts(node)?;
    // It needs no brackets of its own any more.
    let inner = if code.kind(node) == NodeKind::Group {
        code.child(node, Part::Value)
    } else {
        None
    };
    let text = code.of(inner.unwrap_or(node));

    let is_place = matches!(
        code.kind(node),
        NodeKind::Name | NodeKind::Member | NodeKind::Call
    ) && code.part(node) == Part::Owner;
    let is_reference = code.kind(node) == NodeKind::Reference;
    let mut ways = Vec::new();
    for ty in &types {
        let mut add = |statement: String, use_text: &str| -> Result<(), String> {
            let mut cuts = Edit::Insert(Place::Before(step), statement).cuts(code)?;
            let mut own = Edit::Replace(node, use_text.to_owned()).cuts(code)?;
            cuts.append(&mut own);
            ways.push(cuts);
            Ok(())
        };
        if is_reference {
            add(format!("{name}: ref {ty} = {text}"), &format!("ref {name}"))?;
            continue;
        }
        if is_place {
            add(format!("{name}: ref {ty} = ref {text}"), name)?;
            add(format!("{name}: readonly {ty} = ref {text}"), name)?;
        }
        add(format!("{name}: {ty} = {text}"), name)?;
    }
    Ok(ways)
}

/// The statement of a block that the value `node` is always worked out in, once.
fn statement_of(code: &Code, node: usize) -> Result<usize, String> {
    const SOMETIMES: &str = "It is only worked out sometimes, so it can't be on a line before";
    let mut node = node;
    loop {
        let up = code.parent(node);
        if code.is_step(node) && code.kind(up) == NodeKind::Block {
            return Ok(node);
        }
        let part = code.part(node);
        let is_sometimes = match code.kind(up) {
            NodeKind::IfValue => part != Part::Condition,
            NodeKind::MatchValue => part != Part::Value,
            NodeKind::Arm | NodeKind::Closure => true,
            NodeKind::Loop => {
                return Err(
                    "It is worked out in every round, so it can't be on a line before".to_owned(),
                )
            }
            NodeKind::Binary => {
                part == Part::Right && {
                    let left = code
                        .child(up, Part::Left)
                        .map_or(0, |left| code.place(left).1);
                    matches!(code.next_word(left), "and" | "or")
                }
            }
            // The condition of an `else if`.
            NodeKind::If | NodeKind::Match => code.part(up) == Part::Else,
            _ => false,
        };
        if is_sometimes {
            return Err(SOMETIMES.to_owned());
        }
        if up == 0 || is_body(code.kind(up)) {
            return Err("There is no line before it".to_owned());
        }
        node = up;
    }
}

/// The call that ends before `node` begins in the statement `step`, when it could matter which of them is first.
fn happens_before(asked: &Asked, code: &Code, step: usize, node: usize) -> Option<String> {
    let start = code.place(node).0;
    let inside = |from: usize| from..code.tree.nodes[from].next as usize;
    // Numbers in variables of its own only change when somebody has their address.
    let is_own = |name: usize| match asked.target(name) {
        Some(Target::Local(decl)) => {
            let sites = asked.retained.index.locals.iter();
            let mut sites = sites.filter(|site| site.decl == decl);
            sites.next().is_some_and(|site| !site.ty.is_ref)
        }
        _ => false,
    };
    let is_steady = inside(node).all(|inner| match code.kind(inner) {
        NodeKind::Call => false,
        NodeKind::Name if code.part(inner) != Part::Name => is_own(inner),
        _ => true,
    });
    let is_constant =
        inside(node).all(|inner| !matches!(code.kind(inner), NodeKind::Call | NodeKind::Name));
    let mut before = (step..node)
        .filter(|other| code.kind(*other) == NodeKind::Call && code.place(*other).1 <= start);
    let found = before.find(|call| {
        let changes = inside(*call).any(|inner| {
            let touch = asked.touch(asked.span(inner));
            code.kind(inner) == NodeKind::Name && (touch.is_changed || touch.is_lent)
        });
        !is_constant && (changes || !is_steady)
    });
    found.map(|call| code.of(call).to_owned())
}

/// Whether `node` is in what a statement gives a value to.
fn is_target(code: &Code, node: usize) -> bool {
    let mut node = node;
    while node != 0 && !code.is_step(node) {
        if code.part(node) == Part::Target {
            return true;
        }
        node = code.parent(node);
    }
    false
}
