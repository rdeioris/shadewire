//! Skipping what a weight of zero multiplies away: a landscape material's layers, each the product of everything
//! it samples and a painted weight that is zero over most of the land. The nodes whose every use ends in a
//! product with one such weight (a float geomprop) are computed in an `if` testing it.

use super::values::{bin, cast, literal, node};
use crate::shader::ast::*;
use crate::{ContextRead, Dag, NodeId, NodeKind, Op, Type, Value};

/// Why a node is computed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    Never,
    /// Only when the geomprop, by its node's index, is not zero.
    When(usize),
    Always,
}

impl Need {
    fn or(self, other: Need) -> Need {
        match (self, other) {
            (Need::Never, x) | (x, Need::Never) => x,
            (a, b) if a == b => a,
            _ => Need::Always,
        }
    }
}

/// The weight each node is computed for, `None` for those always computed. `carried` nodes have derivatives,
/// which a zero product does not make zero. Only weights that save a texture sample count.
fn gates(dag: &Dag, live: &[bool], carried: &[bool]) -> Vec<Option<usize>> {
    let count = dag.nodes.len();
    // The geomprop a node holds: itself, or splatted to a vector.
    let mut weight: Vec<Option<usize>> = vec![None; count];
    for (i, n) in dag.nodes.iter().enumerate() {
        weight[i] = match &n.kind {
            NodeKind::Context(ContextRead::GeomProp { ty: Type::Float, .. }) => Some(i),
            NodeKind::Op { op: Op::Combine | Op::Convert, args } => {
                weight[args[0].index()].filter(|w| args.iter().all(|a| weight[a.index()] == Some(*w)))
            }
            _ => None,
        };
    }
    let mut need = vec![Need::Never; count];
    for f in &dag.surface.fields {
        need[f.node.index()] = Need::Always;
    }
    for (i, n) in dag.nodes.iter().enumerate().rev().filter(|(i, _)| live[*i]) {
        let product = match &n.kind {
            NodeKind::Op { op: Op::Multiply, args } if !carried[i] => {
                match (weight[args[0].index()], weight[args[1].index()]) {
                    (Some(w), None) => Some((w, args[1])),
                    (None, Some(w)) => Some((w, args[0])),
                    _ => None,
                }
            }
            _ => None,
        };
        for a in dag.args(NodeId(i as u32)) {
            let use_need = match product {
                Some((w, factor)) if factor == a && need[i] == Need::Always => Need::When(w),
                _ => need[i],
            };
            need[a.index()] = need[a.index()].or(use_need);
        }
    }
    let mut out: Vec<Option<usize>> = (0..count)
        .map(|i| match (need[i], &dag.nodes[i].kind) {
            (Need::When(w), NodeKind::Op { .. } | NodeKind::Sample { .. } | NodeKind::Lookup { .. }) if live[i] => {
                Some(w)
            }
            _ => None,
        })
        .collect();
    let mut saves = vec![false; count];
    for (i, n) in dag.nodes.iter().enumerate() {
        if let (Some(w), NodeKind::Sample { .. }) = (out[i], &n.kind) {
            saves[w] = true;
        }
    }
    out.iter_mut().for_each(|g| *g = g.filter(|w| saves[*w]));
    out
}

/// The statements of the nodes, `lets[i]` node `i`'s (none when it is not live), in an order where each weight's
/// nodes gather in as few `if`s as their dependencies allow.
pub fn gated(dag: &Dag, live: &[bool], carried: &[bool], mut lets: Vec<Vec<Stmt>>) -> Vec<Stmt> {
    let gate = gates(dag, live, carried);
    if gate.iter().all(Option::is_none) {
        return lets.into_iter().flatten().collect();
    }
    // A level computes its ungated nodes, then each weight's: a node reading another weight's is a level up.
    let mut level = vec![0usize; lets.len()];
    for i in 0..lets.len() {
        for a in dag.args(NodeId(i as u32)) {
            let a = a.index();
            level[i] = level[i].max(level[a] + (gate[a].is_some() && gate[a] != gate[i]) as usize);
        }
    }
    let place = |i: usize| (level[i], gate[i]);
    // The gated nodes read outside their `if`.
    let mut escapes = vec![false; lets.len()];
    for i in (0..lets.len()).filter(|i| live[*i]) {
        for a in dag.args(NodeId(i as u32)) {
            escapes[a.index()] |= gate[a.index()].is_some() && place(a.index()) != place(i);
        }
    }
    let mut order: Vec<usize> = (0..lets.len()).filter(|i| live[*i]).collect();
    order.sort_by_key(|i| (place(*i), *i));
    let mut out = Vec::new();
    for group in order.chunk_by(|a, b| place(*a) == place(*b)) {
        let Some(weight) = gate[group[0]] else {
            group.iter().for_each(|i| out.append(&mut lets[*i]));
            continue;
        };
        let mut then = Vec::new();
        for &i in group {
            for s in std::mem::take(&mut lets[i]) {
                match s {
                    Stmt::Let { name, ty, value: Some(value), .. } if escapes[i] => {
                        then.push(Stmt::Assign { target: Expr::name(name.clone(), ty.clone()), op: None, value });
                        let zero = cast(literal(&Value::zero(dag.nodes[i].ty)), &ty);
                        out.push(Stmt::Let { name, ty, value: Some(zero), mutable: true });
                    }
                    s => then.push(s),
                }
            }
        }
        let cond = bin(BinaryOp::Ne, node(NodeId(weight as u32), Ty::F32), Expr::f32(0.0));
        out.push(Stmt::If { cond, then, otherwise: Vec::new() });
    }
    out
}
