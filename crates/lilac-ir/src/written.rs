//! Places that nothing reads before they are written, so that a backend need
//! not zero them first.

use lilac_span::hash::HashSet;

use crate::{LirBlock, LirFunc, LirInst, LirOperand, PlaceName};

/// The places of `func` whose first mention in every block writes all of them.
/// Most temporaries are such: a value goes in, and a call takes it.
#[must_use]
pub fn written_first(func: &LirFunc) -> HashSet<&PlaceName> {
    let mut written = HashSet::default();
    let mut others = HashSet::default();
    for block in &func.blocks {
        note_first(block, &mut written, &mut others);
    }
    written.retain(|place| !others.contains(place));
    written
}

/// Puts each place `block` names in `written` when its first mention there writes all
/// of it, else in `others`.
fn note_first<'a>(
    block: &'a LirBlock,
    written: &mut HashSet<&'a PlaceName>,
    others: &mut HashSet<&'a PlaceName>,
) {
    let mut seen = HashSet::default();
    for inst in &block.insts {
        let (used, set) = mentions(inst);
        // What an instruction uses, it uses before it writes.
        for place in used {
            if seen.insert(place) {
                others.insert(place);
            }
        }
        if let Some(place) = set {
            if seen.insert(place) {
                written.insert(place);
            }
        }
    }
}

/// The places `inst` reads, writes in part or takes the address of, and the one it
/// writes all of.
pub(crate) fn mentions(inst: &LirInst) -> (Vec<&PlaceName>, Option<&PlaceName>) {
    fn of(operand: &LirOperand) -> Vec<&PlaceName> {
        match operand {
            LirOperand::Place(place) => vec![place],
            LirOperand::Reg(_) => Vec::new(),
        }
    }

    match inst {
        LirInst::CopyPlace { src, dst, .. } => (of(src), Some(dst)),
        LirInst::CopyDeref { src, dst, .. } => (vec![src], Some(dst)),
        LirInst::Zero { place, .. } => (Vec::new(), Some(place)),
        LirInst::CopyReg { src, .. } => (of(src), None),
        LirInst::Load { src, .. } => (vec![src], None),
        LirInst::Addr { place, .. } | LirInst::Drop { place, .. } => (vec![place], None),
        LirInst::Call { ins, outs, .. } => (ins.iter().chain(outs).collect(), None),
        LirInst::Field { obj, .. } | LirInst::FieldAddr { obj, .. } => (vec![obj], None),
        LirInst::StoreField { value, obj, .. } => {
            let mut used = of(value);
            used.push(obj);
            (used, None)
        }
        LirInst::Store { src, dst, .. } => {
            let mut used = of(src);
            used.push(dst);
            (used, None)
        }
        LirInst::Format { dst, .. } => (vec![dst], None),
        // An `alloca` is where a place starts, and says nothing of its use.
        LirInst::Alloca { .. }
        | LirInst::Const { .. }
        | LirInst::AddrFunc { .. }
        | LirInst::AddrGlobal { .. }
        | LirInst::Convert { .. }
        | LirInst::ElemAddr { .. }
        | LirInst::Arith { .. }
        | LirInst::Unary { .. }
        | LirInst::MulAdd { .. }
        | LirInst::Vector { .. }
        | LirInst::CompileError { .. }
        | LirInst::AtomicLoad { .. }
        | LirInst::AtomicStore { .. }
        | LirInst::AtomicRmw { .. }
        | LirInst::CmpXchg { .. }
        | LirInst::Fence { .. } => (Vec::new(), None),
    }
}

#[cfg(test)]
mod tests {
    use lilac_span::Span;

    use super::written_first;
    use crate::{
        LirAbi, LirBlock, LirCallee, LirFunc, LirInst, LirOperand, LirOrigin, LirTerm, LirTy,
    };

    fn copy(src: &str, dst: &str) -> LirInst {
        LirInst::CopyPlace {
            src: LirOperand::Place(src.into()),
            dst: dst.into(),
            span: Span::dummy(),
        }
    }

    fn call(ins: &[&str], outs: &[&str]) -> LirInst {
        LirInst::Call {
            func: LirCallee::Func("f".into()),
            ins: ins.iter().map(|&place| place.into()).collect(),
            outs: outs.iter().map(|&place| place.into()).collect(),
            span: Span::dummy(),
        }
    }

    fn written(blocks: Vec<Vec<LirInst>>) -> Vec<String> {
        let blocks = blocks.into_iter().enumerate();
        let func = LirFunc {
            name: "g".into(),
            ins: vec![("p".into(), LirTy::Bit(8))],
            outs: Vec::new(),
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: blocks
                .map(|(number, insts)| LirBlock {
                    label: format!("b{number}").as_str().into(),
                    insts,
                    term: LirTerm::Return {
                        span: Span::dummy(),
                    },
                    span: Span::dummy(),
                })
                .collect(),
        };
        let found = written_first(&func);
        let mut found: Vec<String> = found
            .iter()
            .map(|place| place.as_str().to_owned())
            .collect();
        found.sort();
        found
    }

    #[test]
    fn a_place_filled_in_each_block_that_uses_it_is_written_first() {
        let insts = vec![copy("p", "a"), call(&["a"], &[])];
        assert_eq!(written(vec![insts.clone(), insts]), ["a"]);
    }

    #[test]
    fn one_read_first_in_any_block_is_not() {
        let fills = vec![copy("p", "a")];
        let reads = vec![copy("a", "b"), copy("p", "a")];
        assert_eq!(written(vec![fills, reads]), ["b"]);
    }

    #[test]
    fn a_copy_onto_itself_and_what_a_call_fills_are_not() {
        assert!(written(vec![vec![copy("a", "a"), call(&[], &["c"])]]).is_empty());
    }
}
