//! Integer hashes as cell noise, for hosts without bit ops (Blender's shader nodes): every chain of integer ops
//! that runs through `^`, `|`, a run-time `&` mask or a run-time shift is a hash, and where its value leaves the
//! chain it becomes a uniformly random 32-bit integer drawn by `cellnoise3d` from the chain's inputs. Each input
//! gives the same draw wherever it is hashed the same way: a flake cell seen from any neighbour is the same flake,
//! a tile's variation the same on every pixel of it. The numbers differ from the original hash's; how they are
//! distributed does not.

use crate::optimize::rebuild::Rebuilder;
use crate::{Dag, Node, NodeId, NodeKind, Op, Type, Value};
use std::collections::HashMap;

/// `dag` with its integer hashes drawn from cell noise; unchanged when it has none. Leaves dead nodes behind:
/// run the optimizer after.
pub fn run(dag: &Dag) -> Dag {
    let hashed = hashed_nodes(dag);
    let outputs = outputs(dag, &hashed);
    if outputs.iter().all(|o| !o) {
        return dag.clone();
    }
    let mut rebuild = Rebuilder::new(dag);
    let mut drawn: HashMap<usize, (NodeId, NodeId)> = HashMap::new();
    for (index, old) in dag.nodes.iter().enumerate() {
        if outputs[index] {
            let (leaves, signature) = describe(dag, &hashed, NodeId(index as u32));
            let pair = draw(&mut rebuild, &leaves, signature, &old.origin);
            drawn.insert(index, pair);
            rebuild.alias(pair.0);
            continue;
        }
        // `float(hash)`: the draw as a float, without the integer's round trip.
        if let NodeKind::Op { op: Op::Convert, args } = &old.kind
            && old.ty == Type::Float
            && let Some(&(_, float)) = drawn.get(&args[0].index())
        {
            rebuild.alias(float);
            continue;
        }
        rebuild.copy(old);
    }
    let mut out = rebuild.finish(dag);
    out.approximations.push(
        "integer hashes (bitwise xor, or, run-time masks and shifts) drawn from cell noise: random as the hash, \
         not its numbers"
            .to_string(),
    );
    out
}

/// A `&` whose mask is a constant `2^k - 1`, a shift by a constant: hosts take these without bit ops.
fn constant_int(dag: &Dag, id: NodeId) -> Option<i32> {
    match dag.node(id).kind {
        NodeKind::Const(Value::Integer(v)) => Some(v),
        _ => None,
    }
}

fn is_low_mask(m: i32) -> bool {
    m == -1 || (m >= 0 && (m & m.wrapping_add(1)) == 0)
}

/// Starts a hash: an op hosts without bit ops cannot build.
fn starts_hash(dag: &Dag, op: Op, args: &[NodeId]) -> bool {
    match op {
        Op::BitwiseXor | Op::BitwiseOr => true,
        Op::BitwiseAnd => !args.iter().any(|a| constant_int(dag, *a).is_some_and(is_low_mask)),
        Op::ShiftLeft | Op::ShiftRight | Op::ShiftRightUnsigned => constant_int(dag, args[1]).is_none(),
        _ => false,
    }
}

/// Carries a hash on: an integer op that mixes bits as a hash does. A low mask (`h & 255`) takes from the hash
/// without carrying it, so the draw is the masked value's source.
fn carries_hash(dag: &Dag, op: Op, args: &[NodeId]) -> bool {
    match op {
        Op::BitwiseXor | Op::BitwiseOr | Op::ShiftLeft | Op::ShiftRight | Op::ShiftRightUnsigned => true,
        Op::Add | Op::Subtract | Op::Multiply => true,
        Op::BitwiseAnd => starts_hash(dag, op, args),
        _ => false,
    }
}

/// Which nodes compute part of a hash.
fn hashed_nodes(dag: &Dag) -> Vec<bool> {
    let mut hashed = vec![false; dag.nodes.len()];
    for (index, node) in dag.nodes.iter().enumerate() {
        if node.ty != Type::Integer {
            continue;
        }
        if let NodeKind::Op { op, args } = &node.kind {
            hashed[index] =
                starts_hash(dag, *op, args) || (carries_hash(dag, *op, args) && args.iter().any(|a| hashed[a.index()]));
        }
    }
    hashed
}

/// The hash nodes whose value something outside the hash reads.
fn outputs(dag: &Dag, hashed: &[bool]) -> Vec<bool> {
    let mut out = vec![false; dag.nodes.len()];
    for (index, node) in dag.nodes.iter().enumerate() {
        if hashed[index] {
            continue;
        }
        for arg in crate::dag::node_args(&node.kind) {
            if hashed[arg.index()] {
                out[arg.index()] = true;
            }
        }
    }
    for field in &dag.surface.fields {
        if hashed[field.node.index()] {
            out[field.node.index()] = true;
        }
    }
    out
}

/// The hash's inputs, in the order it first reads them, and a number for how it combines them (its ops and
/// constants, the inputs by position): two hashes of the same shape over different inputs share it.
fn describe(dag: &Dag, hashed: &[bool], output: NodeId) -> (Vec<NodeId>, u32) {
    struct Walk<'a> {
        dag: &'a Dag,
        hashed: &'a [bool],
        leaves: Vec<NodeId>,
        memo: HashMap<NodeId, u64>,
    }
    impl Walk<'_> {
        fn sign(&mut self, id: NodeId) -> u64 {
            if let Some(&s) = self.memo.get(&id) {
                return s;
            }
            let node = self.dag.node(id);
            let s = if let NodeKind::Const(v) = &node.kind {
                fnv(&format!("const {v:?}"))
            } else if !self.hashed[id.index()] && !self.scales(id) {
                let position = self.leaves.len();
                self.leaves.push(id);
                fnv(&format!("input {position}"))
            } else {
                let NodeKind::Op { op, args } = &node.kind else { unreachable!("a hash node is an op") };
                let (op, args) = (*op, args.clone());
                let mut text = format!("{op:?}");
                for arg in &args {
                    let s = self.sign(*arg);
                    text.push_str(&format!(" {s:x}"));
                }
                fnv(&text)
            };
            self.memo.insert(id, s);
            s
        }
    }
    impl Walk<'_> {
        /// A shift or a multiply by a constant of a value the hash reads: the hash reads the value. (An added
        /// constant stays an input: a neighbour's cell, `base + 1`, must be the cell itself.)
        fn scales(&self, id: NodeId) -> bool {
            let node = self.dag.node(id);
            let NodeKind::Op { op, args } = &node.kind else { return false };
            node.ty == Type::Integer
                && matches!(op, Op::ShiftLeft | Op::ShiftRight | Op::ShiftRightUnsigned | Op::Multiply)
                && args.iter().filter(|a| constant_int(self.dag, **a).is_some()).count() == 1
                && args.len() == 2
        }
    }
    let mut walk = Walk { dag, hashed, leaves: Vec::new(), memo: HashMap::new() };
    let s = walk.sign(output);
    // 20 bits: a float holds the number exactly.
    (walk.leaves, ((s ^ (s >> 20) ^ (s >> 40)) & 0xF_FFFF) as u32)
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// The draw for a hash: `(integer, float)`, the integer uniform over the 32 bits (low bits random too, for a
/// later mask), the float the same number as a float.
fn draw(rebuild: &mut Rebuilder, leaves: &[NodeId], signature: u32, origin: &str) -> (NodeId, NodeId) {
    let leaves: Vec<NodeId> = leaves.iter().map(|l| rebuild.remap(*l)).collect();
    let mut b = Build { dag: &mut rebuild.new, origin };
    let zero = b.float(0.0);
    let scale24 = b.float(16_777_216.0);
    let inputs: Vec<NodeId> = leaves.iter().map(|l| b.op(Op::Convert, &[*l], Type::Float)).collect();
    // Three inputs to a cell noise; more fold in two at a time beside the draw so far, scaled to its 24 bits.
    let at = |i: usize| inputs.get(i).copied().unwrap_or(zero);
    let mut acc = b.cell([at(0), at(1), at(2)]);
    let mut next = 3;
    while next < inputs.len() {
        let scaled = b.op(Op::Multiply, &[acc, scale24], Type::Float);
        acc = b.cell([scaled, at(next), at(next + 1)]);
        next += 2;
    }
    let scaled = b.op(Op::Multiply, &[acc, scale24], Type::Float);
    let shape = b.float(signature as f32);
    let u = b.cell([scaled, shape, zero]);
    // The float: u * 2^32 - 2^31, over the signed range.
    let k32 = b.float(4_294_967_296.0);
    let k31 = b.float(2_147_483_648.0);
    let spread = b.op(Op::Multiply, &[u, k32], Type::Float);
    let as_float = b.op(Op::Subtract, &[spread, k31], Type::Float);
    // The integer: hi = int(u * 2^24), then (hi - 2^23) * 256 + (hi & 255), which never wraps.
    let hi_f = b.op(Op::Multiply, &[u, scale24], Type::Float);
    let hi = b.op(Op::Convert, &[hi_f], Type::Integer);
    let half = b.int(8_388_608);
    let centred = b.op(Op::Subtract, &[hi, half], Type::Integer);
    let k256 = b.int(256);
    let high = b.op(Op::Multiply, &[centred, k256], Type::Integer);
    let k255 = b.int(255);
    let low = b.op(Op::BitwiseAnd, &[hi, k255], Type::Integer);
    let as_int = b.op(Op::Add, &[high, low], Type::Integer);
    (as_int, as_float)
}

struct Build<'a> {
    dag: &'a mut Dag,
    origin: &'a str,
}

impl Build<'_> {
    fn add(&mut self, kind: NodeKind, ty: Type) -> NodeId {
        self.dag.add(Node { kind, ty, origin: self.origin.to_string() })
    }
    fn float(&mut self, v: f32) -> NodeId {
        self.add(NodeKind::Const(Value::Float(v)), Type::Float)
    }
    fn int(&mut self, v: i32) -> NodeId {
        self.add(NodeKind::Const(Value::Integer(v)), Type::Integer)
    }
    fn op(&mut self, op: Op, args: &[NodeId], ty: Type) -> NodeId {
        self.add(NodeKind::Op { op, args: args.to_vec() }, ty)
    }
    fn cell(&mut self, xyz: [NodeId; 3]) -> NodeId {
        let p = self.op(Op::Combine, &xyz, Type::Vector3);
        self.op(Op::CellNoise3d, &[p], Type::Float)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interpret::{ContextSource, NoTextures, eval_surface};
    use crate::{ContextRead, Space, SurfaceField, TransformKind, optimize::optimize};

    struct NoHost;
    impl ContextSource for NoHost {
        fn read(&mut self, read: &ContextRead) -> Value {
            Value::zero(read.ty())
        }
        fn transform(&mut self, _: TransformKind, _: Space, _: Space, v: [f32; 3]) -> [f32; 3] {
            v
        }
    }

    struct Graph(Dag);

    impl Graph {
        fn add(&mut self, kind: NodeKind, ty: Type) -> NodeId {
            self.0.add(Node { kind, ty, origin: String::new() })
        }
        fn int(&mut self, v: i32) -> NodeId {
            self.add(NodeKind::Const(Value::Integer(v)), Type::Integer)
        }
        fn input(&mut self, name: &str, v: i32) -> NodeId {
            self.add(NodeKind::Uniform { name: name.into(), value: Value::Integer(v) }, Type::Integer)
        }
        fn op(&mut self, op: Op, args: &[NodeId], ty: Type) -> NodeId {
            self.add(NodeKind::Op { op, args: args.to_vec() }, ty)
        }
        fn iop(&mut self, op: Op, a: NodeId, b: NodeId) -> NodeId {
            self.op(op, &[a, b], Type::Integer)
        }
        /// vMaterials' flake hash: `(i ^ seed) * 1075385539` over a cell, then a xorshift32 step.
        fn flake_seed(&mut self, cell: [NodeId; 3]) -> NodeId {
            let k = self.int(1_075_385_539);
            let mut seed = self.iop(Op::Multiply, cell[0], k);
            for c in &cell[1..] {
                let x = self.iop(Op::BitwiseXor, *c, seed);
                seed = self.iop(Op::Multiply, x, k);
            }
            for (shift, op) in [(13, Op::ShiftLeft), (17, Op::ShiftRightUnsigned), (5, Op::ShiftLeft)] {
                let s = self.int(shift);
                let moved = self.iop(op, seed, s);
                seed = self.iop(Op::BitwiseXor, seed, moved);
            }
            seed
        }
        /// `abs(float(seed) * 4.6566e-10)`: the hash as a number in [0, 1].
        fn unit(&mut self, seed: NodeId) -> NodeId {
            let f = self.op(Op::Convert, &[seed], Type::Float);
            let k = self.add(NodeKind::Const(Value::Float(0.000_000_000_465_66)), Type::Float);
            let scaled = self.op(Op::Multiply, &[f, k], Type::Float);
            self.op(Op::Absval, &[scaled], Type::Float)
        }
        fn field(&mut self, name: &str, node: NodeId) {
            let ty = self.0.node(node).ty;
            self.0.surface.fields.push(SurfaceField { name: name.into(), ty, node });
        }
    }

    fn floats(dag: &Dag) -> Vec<f32> {
        let processed = optimize(&run(&optimize(dag)));
        for node in &processed.nodes {
            if let NodeKind::Op { op, .. } = &node.kind {
                assert!(!matches!(op, Op::BitwiseXor | Op::BitwiseOr), "{op:?} left");
            }
        }
        eval_surface(&processed, &mut NoHost, &NoTextures)
            .into_iter()
            .map(|(_, v)| match v {
                Value::Float(f) => f,
                Value::Integer(i) => i as f32,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// One flake cell's number, seen from base cell `base` at offset `offset` along x.
    fn cell_value(base: i32, offset: i32) -> f32 {
        let mut g = Graph(Dag::new("m"));
        let x = g.input("x", base);
        let y = g.input("y", 3);
        let z = g.input("z", -2);
        let o = g.int(offset);
        let cx = g.iop(Op::Add, x, o);
        let seed = g.flake_seed([cx, y, z]);
        let u = g.unit(seed);
        g.field("u", u);
        floats(&g.0)[0]
    }

    #[test]
    fn a_hash_is_a_number_in_range_that_varies_by_cell() {
        let values: Vec<f32> = (0..16).map(|x| cell_value(x, 0)).collect();
        assert!(values.iter().all(|v| (0.0..=1.0).contains(v)), "{values:?}");
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        assert!((0.25..0.75).contains(&mean), "{values:?}");
        let mut distinct = values.clone();
        distinct.sort_by(f32::total_cmp);
        distinct.dedup();
        assert_eq!(distinct.len(), values.len(), "{values:?}");
    }

    #[test]
    fn a_cell_is_the_same_seen_from_a_neighbour() {
        assert_eq!(cell_value(4, 1), cell_value(5, 0));
        assert_eq!(cell_value(4, -1), cell_value(3, 0));
        assert_ne!(cell_value(4, 0), cell_value(5, 0));
    }

    #[test]
    fn hashes_of_different_shapes_differ_over_the_same_cell() {
        let mut g = Graph(Dag::new("m"));
        let cell = [g.input("x", 1), g.input("y", 2), g.input("z", 3)];
        let first = g.flake_seed(cell);
        // The next xorshift step from the first: another draw over the same cell.
        let s = g.int(13);
        let moved = g.iop(Op::ShiftLeft, first, s);
        let second = g.iop(Op::BitwiseXor, first, moved);
        let (a, b) = (g.unit(first), g.unit(second));
        g.field("a", a);
        g.field("b", b);
        let v = floats(&g.0);
        assert_ne!(v[0], v[1]);
    }

    #[test]
    fn a_low_mask_takes_from_the_draw() {
        for x in 0..8 {
            let mut g = Graph(Dag::new("m"));
            let cell = [g.input("x", x), g.input("y", 0), g.input("z", 0)];
            let seed = g.flake_seed(cell);
            let seven = g.int(7);
            let masked = g.iop(Op::BitwiseAnd, seed, seven);
            g.field("tile", masked);
            let v = floats(&g.0)[0];
            assert!((0.0..8.0).contains(&v) && v == v.floor(), "{v}");
        }
    }

    #[test]
    fn a_dag_without_hashes_is_unchanged() {
        let mut g = Graph(Dag::new("m"));
        let x = g.input("x", 6);
        let seven = g.int(7);
        let masked = g.iop(Op::BitwiseAnd, x, seven);
        g.field("m", masked);
        let out = run(&g.0);
        assert_eq!(out.nodes, g.0.nodes);
        assert!(out.approximations.is_empty());
    }
}
