//! What `--timings` says of the program itself: the generics with the most
//! code over all their instances, and the biggest functions. Each is counted
//! in the instructions the backend was given, which is what its time goes by
//! in a debug build.

use lilac_driver::Session;
use lilac_ir::LirModule;
use lilac_span::hash::HashMap;

use crate::calls::without_arguments;

/// How many of each are listed.
const SHOWN: usize = 10;

/// The report for `module`, the last compile of `session`.
pub fn report(session: &Session, module: &LirModule) -> String {
    let sizes = module.funcs.iter().filter_map(|func| {
        let name = session.names().get(func.name.as_str())?;
        let insts = func.blocks.iter().map(|block| block.insts.len() + 1).sum();
        Some((name.as_str(), insts))
    });
    text(sizes.collect())
}

fn text(mut sizes: Vec<(&str, usize)>) -> String {
    let total: usize = sizes.iter().map(|(_, size)| size).sum();
    if total == 0 {
        return String::new();
    }
    let mut generics: HashMap<String, (usize, usize)> = HashMap::default();
    for (name, size) in &sizes {
        if name.contains('[') {
            let (count, all) = generics.entry(without_arguments(name)).or_default();
            *count += 1;
            *all += size;
        }
    }
    let mut generics: Vec<(String, (usize, usize))> = generics.into_iter().collect();
    generics.sort_by(|a, b| (b.1 .1, &a.0).cmp(&(a.1 .1, &b.0)));
    sizes.sort_by(|a, b| (b.1, a.0).cmp(&(a.1, b.0)));
    let count = sizes.len();
    let mut lines = vec![format!("{total} instructions in {count} functions")];
    let mut list = |title: &str, rows: Vec<String>| {
        if !rows.is_empty() {
            lines.push(format!("  {title}"));
            lines.extend(rows);
        }
    };
    let rows = generics.iter().take(SHOWN).map(|(name, (count, size))| {
        let noun = if *count == 1 { "instance" } else { "instances" };
        format!("    {size:>8}  {name} ({count} {noun})")
    });
    list("generics with the most code", rows.collect());
    let rows = sizes
        .iter()
        .take(SHOWN)
        .map(|(name, size)| format!("    {size:>8}  {name}"));
    list("biggest functions", rows.collect());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::text;

    #[test]
    fn instances_of_one_generic_add_up() {
        let report = text(vec![("List[A].add", 5), ("List[B].add", 7), ("main", 9)]);
        assert_eq!(
            report,
            "21 instructions in 3 functions\n  generics with the most code\n          12  List.add (2 instances)\n  biggest functions\n           9  main\n           7  List[B].add\n           5  List[A].add"
        );
        assert_eq!(text(Vec::new()), "");
    }
}
