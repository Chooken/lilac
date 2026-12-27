//! `lilac calls <from> <to>`: every way one function reaches another, as the
//! caller tree compile errors show. It only reports: calls through function
//! values are listed as not followed, so no path is no promise.

use std::collections::BTreeSet;
use std::process::ExitCode;

use lilac_ir::{CallGraph, LirCallee, LirInst, LirModule};
use lilac_span::hash::HashSet;

/// How many calls deep a tree is shown without `--verbose`.
const SHOWN_DEPTH: usize = 12;

/// How many calls through function values are listed without `--verbose`.
const SHOWN_VALUES: usize = 10;

pub fn cmd_calls(args: &[String]) -> ExitCode {
    let mut names = Vec::new();
    let mut rest = Vec::new();
    for arg in args {
        if arg.starts_with('-') || names.len() == 2 {
            rest.push(arg.clone());
        } else {
            names.push(arg.as_str());
        }
    }
    let [from, to] = names[..] else {
        eprintln!("usage: lilac calls <from> <to> [<file-or-dir>]\n\nPrints every way the function <from> reaches the function <to>.");
        return ExitCode::from(2);
    };
    let mut common = match crate::parse_common(&rest, false) {
        Ok(common) => common,
        Err(code) => return code,
    };
    let quiet = common.quiet();
    let (settings, input) = match common.configure() {
        Ok(configured) => configured,
        Err(code) => return code,
    };
    let mut session = common.session;
    if settings.target.is_none() {
        session.config.target = session.config.host;
    }
    let (result, _) = match crate::compile_input(&mut session, &input, &mut crate::StdFs, None) {
        Ok(pair) => pair,
        Err(code) => return code,
    };
    crate::print_diagnostics(&session, quiet);
    let Ok(module) = result else {
        return ExitCode::from(1);
    };
    let look_up = |wanted: &str| {
        let found = find(&module, session.names(), wanted);
        if found.is_empty() {
            let names = session.names().values().map(|name| last(name));
            let names: BTreeSet<String> = names.collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let hint = crate::did_you_mean(&last(wanted), &names);
            eprintln!("error: the program runs no function `{wanted}`{hint}");
        }
        found
    };
    let (starts, targets) = (look_up(from), look_up(to));
    if starts.is_empty() || targets.is_empty() {
        return ExitCode::from(1);
    }
    let reach = lilac_ir::reach(&module, &starts).unwrap_or_default();
    let graph = CallGraph::new(&module);
    let mut trees = Vec::new();
    for func in module
        .funcs
        .iter()
        .filter(|func| targets.contains(func.name.as_str()))
    {
        let name = func.name.as_str();
        if reach.contains(name) && !starts.contains(name) {
            trees.extend(graph.paths(name, &starts, &reach, session.names()));
        }
    }
    let depth = if session.config.opts.verbose {
        None
    } else {
        Some(SHOWN_DEPTH)
    };
    if trees.is_empty() {
        println!("`{from}` does not reach `{to}`");
    } else {
        let tree = lilac_error::trace_text(&trees, &session.source_map, depth);
        println!("`{to}` is {tree}");
    }
    print_values(&module, &reach, &session);
    ExitCode::SUCCESS
}

/// Lists the calls through function values in what `reach` holds.
fn print_values(module: &LirModule, reach: &lilac_ir::Reach, session: &lilac_driver::Session) {
    let mut found = BTreeSet::new();
    let reached = module
        .funcs
        .iter()
        .filter(|func| reach.contains(func.name.as_str()));
    for func in reached.filter(|func| !func.is_hidden()) {
        for inst in func.blocks.iter().flat_map(|block| &block.insts) {
            if let LirInst::Call {
                func: LirCallee::Reg(_) | LirCallee::CReg(_),
                span,
                ..
            } = inst
            {
                let name = session.names().get(func.name.as_str());
                let name = name.map_or(func.name.as_str(), String::as_str);
                let at = session.source_map.location(*span).unwrap_or_default();
                found.insert(format!("  {name} ({at})"));
            }
        }
    }
    if found.is_empty() {
        return;
    }
    println!("\ncalls through a function value, which are not followed:");
    let shown = if session.config.opts.verbose {
        found.len()
    } else {
        SHOWN_VALUES
    };
    for line in found.iter().take(shown) {
        println!("{line}");
    }
    if found.len() > shown {
        println!("  ... {} more (use --verbose)", found.len() - shown);
    }
}

/// The symbols of the functions `wanted` names: by its whole name, or by the
/// end of it (`List.add`), generic arguments aside.
fn find(
    module: &LirModule,
    names: &lilac_span::hash::HashMap<String, String>,
    wanted: &str,
) -> HashSet<String> {
    let wanted = without_arguments(wanted);
    let end = format!(".{wanted}");
    let is_it = |symbol: &str| {
        names.get(symbol).is_some_and(|name| {
            let name = without_arguments(name);
            name == wanted || name.ends_with(&end)
        })
    };
    let symbols = module.funcs.iter().map(|func| func.name.as_str());
    symbols
        .filter(|symbol| is_it(symbol))
        .map(str::to_owned)
        .collect()
}

/// `List[Int].add` as `List.add`.
pub fn without_arguments(name: &str) -> String {
    let mut depth = 0_usize;
    name.chars()
        .filter(|c| {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth = depth.saturating_sub(1);
                    return false;
                }
                _ => {}
            }
            depth == 0
        })
        .collect()
}

/// The last name of a path.
fn last(name: &str) -> String {
    let name = without_arguments(name);
    name.rsplit('.').next().unwrap_or(&name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::{last, without_arguments};

    #[test]
    fn names_without_their_arguments() {
        assert_eq!(
            without_arguments("A.List[B.Map[C, D]].add[E]"),
            "A.List.add"
        );
        assert_eq!(last("A.List[B.C].add"), "add");
        assert_eq!(last("main"), "main");
    }
}
