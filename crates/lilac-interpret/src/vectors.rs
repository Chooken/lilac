//! Operations on vectors, lane by lane through [`number`](crate::number).

use lilac_ir::{ArithOp, LaneOp, VectorOp};

use crate::code::Shape;
use crate::number;

/// A vector's lanes, each a number.
type Lanes = Vec<u64>;

/// Takes a vector apart.
pub fn lanes(words: &[u64], shape: Shape) -> Lanes {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let size = usize::from(shape.bits / 8);
    let lane = |bytes: &[u8]| {
        let mut whole = [0; 8];
        whole[..bytes.len()].copy_from_slice(bytes);
        u64::from_le_bytes(whole)
    };
    (bytes.chunks_exact(size).take(usize::from(shape.lanes)))
        .map(lane)
        .collect()
}

/// Puts one together.
pub fn words(lanes: &[u64], shape: Shape) -> Vec<u64> {
    let size = usize::from(shape.bits / 8);
    let mut bytes: Vec<u8> = Vec::with_capacity(64);
    for lane in lanes {
        bytes.extend(&lane.to_le_bytes()[..size]);
    }
    bytes.resize(bytes.len().next_multiple_of(8), 0);
    let (words, _) = bytes.as_chunks();
    words.iter().map(|word| u64::from_le_bytes(*word)).collect()
}

/// One lane of `op`. A comparison gives every bit where the answer is yes.
fn lane(op: &LaneOp, shape: Shape, left: u64, right: u64) -> Option<u64> {
    let bits = shape.bits;
    let (a, b) = (number::signed(left, bits), number::signed(right, bits));
    let is_so = |is_so: bool| if is_so { number::mask(bits) } else { 0 };
    Some(match op {
        LaneOp::Arith(op) if op.is_comparison() => is_so(number::pair(op, bits, left, right)? != 0),
        LaneOp::Arith(op) => number::pair(op, bits, left, right)?,
        LaneOp::Equal if shape.is_float => {
            let below = number::pair(&ArithOp::FLe, bits, left, right)?;
            is_so(below != 0 && number::pair(&ArithOp::FGe, bits, left, right)? != 0)
        }
        LaneOp::Equal => is_so(left == right),
        LaneOp::Min if a < b => left,
        LaneOp::MinU if left < right => left,
        LaneOp::Max if a > b => left,
        LaneOp::MaxU if left > right => left,
        _ => right,
    })
}

/// `op` on `args`, which gives a `shape`.
pub fn run(op: &VectorOp, args: &[(Vec<u64>, Shape)], shape: Shape) -> Option<Vec<u64>> {
    let of = |index: usize| args.get(index).map(|(words, shape)| lanes(words, *shape));
    let from = args.first()?.1;
    let made: Lanes = match op {
        VectorOp::Pair(op) => {
            let pairs = of(0)?.into_iter().zip(of(1)?);
            pairs
                .map(|(left, right)| lane(op, from, left, right))
                .collect::<Option<_>>()?
        }
        VectorOp::Unary(op) => {
            let one = |value| number::unary(*op, from.bits, value);
            of(0)?.into_iter().map(one).collect()
        }
        VectorOp::MulAdd => {
            let all = of(0)?.into_iter().zip(of(1)?).zip(of(2)?);
            all.map(|((a, b), c)| number::multiply_add(from.bits, a, b, c))
                .collect()
        }
        VectorOp::Convert(op) => {
            let one = |value| number::convert(op, from.bits, shape.bits, value);
            of(0)?.into_iter().map(one).collect()
        }
        VectorOp::Reinterpret => return Some(args[0].0.clone()),
        VectorOp::Splat => vec![args[0].0[0]; usize::from(shape.lanes)],
        VectorOp::Extract => {
            let all = of(0)?;
            vec![all[index(args[1].0[0], all.len())]]
        }
        VectorOp::Insert => {
            let mut all = of(0)?;
            let at = index(args[1].0[0], all.len());
            all[at] = args[2].0[0];
            all
        }
        VectorOp::Shuffle(picks) => {
            let mut all = of(0)?;
            all.extend(of(1)?);
            let pick = |pick: &u8| all.get(usize::from(*pick)).copied();
            picks.iter().map(pick).collect::<Option<_>>()?
        }
        VectorOp::Select => {
            let all = of(0)?.into_iter().zip(of(1)?).zip(of(2)?);
            all.map(|((mask, a), b)| if mask == 0 { b } else { a })
                .collect()
        }
        VectorOp::Reduce(op) => {
            let mut all = of(0)?;
            while all.len() > 1 {
                let second = all.split_off(all.len() / 2);
                let pairs = all.into_iter().zip(second);
                all = pairs
                    .map(|(left, right)| lane(op, from, left, right))
                    .collect::<Option<_>>()?;
            }
            all
        }
        VectorOp::Load | VectorOp::Store => return None,
    };
    Some(words(&made, shape))
}

/// A lane's number, which goes around at the end.
fn index(value: u64, count: usize) -> usize {
    usize::try_from(value % (count.max(1) as u64)).unwrap_or(0)
}
