pub mod closure;
pub mod const_fold;
pub mod cse;
pub mod dead_nodes;
pub mod hashes;
pub mod identities;
pub mod rebuild;

use crate::Dag;

/// Folds constants, removes identities, shares equal nodes, prunes closures constant weights turn off,
/// drops unused nodes. The result has no compounds: after a pass their interiors may be gone.
pub fn optimize(dag: &Dag) -> Dag {
    let folded = const_fold::run(dag);
    let simplified = identities::run(&folded);
    let shared = cse::run(&simplified);
    let pruned = closure::run(&shared);
    dead_nodes::run(&pruned)
}

#[cfg(test)]
mod tests {
    use crate::*;

    fn n(kind: NodeKind) -> Node {
        Node { kind, ty: Type::Float, origin: String::new() }
    }

    #[test]
    fn geomprop_defaults_survive_every_pass() {
        let mut dag = Dag::new("m");
        let g = dag.add(n(NodeKind::Context(ContextRead::GeomProp { name: "tint".into(), ty: Type::Float })));
        dag.surface.fields.push(SurfaceField { name: "x".into(), ty: Type::Float, node: g });
        dag.geomprop_defaults.insert("tint".into(), Value::Float(0.5));
        let out = super::optimize(&dag);
        assert_eq!(out.geomprop_defaults.get("tint"), Some(&Value::Float(0.5)));
    }

    #[test]
    fn stub_reads_share_their_call_and_are_never_folded() {
        let mut dag = Dag::new("m");
        let vt = dag.add_stub(crate::shader::fixtures::stub_decl());
        // Equal arguments built twice, one of them constant: shared, not folded into the stub.
        let position = || Node {
            kind: NodeKind::Context(ContextRead::Position(Space::World)),
            ty: Type::Vector3,
            origin: String::new(),
        };
        let p1 = dag.add(position());
        let p2 = dag.add(position());
        let k1 = dag.add(n(NodeKind::Const(Value::Float(2.0))));
        let k2 = dag.add(n(NodeKind::Const(Value::Float(2.0))));
        let stub =
            |args, output, ty| Node { kind: NodeKind::Stub { stub: vt, args, output, textures: Vec::new() }, ty, origin: String::new() };
        let color = dag.add(stub(vec![p1, k1], 0, Type::Color3));
        let rough = dag.add(stub(vec![p2, k2], 1, Type::Float));
        let again = dag.add(stub(vec![p2, k1], 1, Type::Float));
        dag.add(stub(vec![p1, k1], 2, Type::Vector2));
        let sum = dag.add(n(NodeKind::Op { op: Op::Add, args: vec![rough, again] }));
        dag.surface.fields.push(SurfaceField { name: "c".into(), ty: Type::Color3, node: color });
        dag.surface.fields.push(SurfaceField { name: "r".into(), ty: Type::Float, node: sum });
        let out = super::optimize(&dag);
        let reads: Vec<_> = out
            .nodes
            .iter()
            .filter_map(|n| match &n.kind {
                NodeKind::Stub { args, output, .. } => Some((args.clone(), *output)),
                _ => None,
            })
            .collect();
        // The unused read is gone, the two equal ones are one node, and both outputs read one argument list.
        assert_eq!(reads.len(), 2, "{}", out.dump());
        assert_eq!(reads[0].0, reads[1].0);
        assert_eq!((reads[0].1, reads[1].1), (0, 1));
        assert!(matches!(out.node(reads[0].0[1]).kind, NodeKind::Const(Value::Float(2.0))));
        let NodeKind::Op { args, .. } = &out.node(out.surface.fields[1].node).kind else { panic!("{}", out.dump()) };
        assert_eq!(args[0], args[1]);
        // The declaration stays, as textures do.
        assert_eq!(out.stubs, dag.stubs);
        let shader =
            crate::shader::material::material(&out, &crate::shader::fixtures::reflection(&out), &Default::default());
        let calls = format!("{shader:?}").matches("Call { function: \"shadewire_stub_unreal_vt_env\"").count();
        assert_eq!(calls, 1, "one call for both outputs");
    }

    #[test]
    fn whole_pipeline_folds_simplifies_shares_and_compacts() {
        let mut dag = Dag::new("m");
        let one = dag.add(n(NodeKind::Const(Value::Float(1.0))));
        let two = dag.add(n(NodeKind::Const(Value::Float(2.0))));
        let three = dag.add(n(NodeKind::Op { op: Op::Add, args: vec![one, two] }));
        let u = dag.add(n(NodeKind::Uniform { name: "k".into(), value: Value::Float(0.5) }));
        let s1 = dag.add(n(NodeKind::Op { op: Op::Sin, args: vec![u] }));
        let s2 = dag.add(n(NodeKind::Op { op: Op::Sin, args: vec![u] }));
        let m = dag.add(n(NodeKind::Op { op: Op::Multiply, args: vec![s1, one] }));
        let sum = dag.add(n(NodeKind::Op { op: Op::Add, args: vec![m, s2] }));
        let total = dag.add(n(NodeKind::Op { op: Op::Add, args: vec![sum, three] }));
        dag.surface.fields.push(SurfaceField { name: "x".into(), ty: Type::Float, node: total });
        let out = super::optimize(&dag);
        // live nodes: uniform, sin, sum(sin, sin), const 3.0, total
        let NodeKind::Op { args, .. } = &out.node(out.surface.fields[0].node).kind else { panic!() };
        assert_eq!(out.node(args[1]).kind, NodeKind::Const(Value::Float(3.0)));
        let NodeKind::Op { args: inner, .. } = &out.node(args[0]).kind else { panic!() };
        assert_eq!(inner[0], inner[1]);
        assert_eq!(out.nodes.len(), 5);
    }
}
