use crate::dag::node_args;
use crate::{Dag, Node, NodeId, NodeKind, SurfaceField};

/// Drops nodes no surface field reaches and compacts the ids.
pub fn run(dag: &Dag) -> Dag {
    let mut live = vec![false; dag.nodes.len()];
    for field in &dag.surface.fields {
        live[field.node.index()] = true;
    }
    for index in (0..dag.nodes.len()).rev() {
        if live[index] {
            for arg in node_args(&dag.nodes[index].kind) {
                live[arg.index()] = true;
            }
        }
    }
    let mut new = Dag::new(&dag.surface.model);
    new.textures = dag.textures.clone();
    new.tables = dag.tables.clone();
    new.stubs = dag.stubs.clone();
    new.signature = dag.signature.clone();
    new.approximations = dag.approximations.clone();
    new.geomprop_defaults = dag.geomprop_defaults.clone();
    new.uniform_ui = dag.uniform_ui.clone();
    new.surface.closure = dag.surface.closure.clone();
    let mut map: Vec<Option<NodeId>> = vec![None; dag.nodes.len()];
    for (index, old) in dag.nodes.iter().enumerate() {
        if !live[index] {
            continue;
        }
        let kind = remap_kind(&old.kind, &map);
        map[index] = Some(new.add(Node { kind, ty: old.ty, origin: old.origin.clone() }));
    }
    new.surface.fields = dag
        .surface
        .fields
        .iter()
        .map(|f| SurfaceField {
            name: f.name.clone(),
            ty: f.ty,
            node: map[f.node.index()].expect("surface node is live"),
        })
        .collect();
    new
}

fn remap_kind(kind: &NodeKind, map: &[Option<NodeId>]) -> NodeKind {
    let get = |id: &NodeId| map[id.index()].expect("argument of a live node is live");
    match kind {
        NodeKind::Op { op, args } => NodeKind::Op { op: *op, args: args.iter().map(get).collect() },
        NodeKind::Sample { texture, uv, default, grad } => NodeKind::Sample {
            texture: *texture,
            uv: get(uv),
            default: default.clone(),
            grad: grad.map(|[dx, dy]| [get(&dx), get(&dy)]),
        },
        NodeKind::Lookup { table, index } => NodeKind::Lookup { table: *table, index: get(index) },
        NodeKind::Stub { stub, args, output, textures } => NodeKind::Stub {
            stub: *stub,
            args: args.iter().map(get).collect(),
            output: *output,
            textures: textures.clone(),
        },
        other @ (NodeKind::Const(_) | NodeKind::Uniform { .. } | NodeKind::Context(_) | NodeKind::Param(_)) => {
            other.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn unused_nodes_disappear_and_ids_are_compacted() {
        let mut dag = Dag::new("m");
        dag.add(Node { kind: NodeKind::Const(Value::Float(9.0)), ty: Type::Float, origin: String::new() });
        let u = dag.add(Node {
            kind: NodeKind::Uniform { name: "k".into(), value: Value::Float(1.0) },
            ty: Type::Float,
            origin: String::new(),
        });
        let s =
            dag.add(Node { kind: NodeKind::Op { op: Op::Sin, args: vec![u] }, ty: Type::Float, origin: String::new() });
        dag.surface.fields.push(SurfaceField { name: "f".into(), ty: Type::Float, node: s });
        let out = super::run(&dag);
        assert_eq!(out.nodes.len(), 2);
        assert_eq!(out.surface.fields[0].node, NodeId(1));
        assert_eq!(out.node(NodeId(1)).kind, NodeKind::Op { op: Op::Sin, args: vec![NodeId(0)] });
    }

    #[test]
    fn sample_gradients_stay_live_and_are_remapped() {
        let mut dag = Dag::new("m");
        let t = dag.add_texture(TextureDesc {
            file: "a.png".into(),
            colorspace: None,
            address_u: AddressMode::Periodic,
            address_v: AddressMode::Periodic,
            filter: FilterMode::Linear,
        });
        dag.add(Node { kind: NodeKind::Const(Value::Float(9.0)), ty: Type::Float, origin: String::new() });
        let uv = dag.add(Node {
            kind: NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }),
            ty: Type::Vector2,
            origin: String::new(),
        });
        let dx = dag.add(Node {
            kind: NodeKind::Op { op: Op::Sin, args: vec![uv] },
            ty: Type::Vector2,
            origin: String::new(),
        });
        let dy = dag.add(Node {
            kind: NodeKind::Op { op: Op::Cos, args: vec![uv] },
            ty: Type::Vector2,
            origin: String::new(),
        });
        let kind = NodeKind::Sample { texture: t, uv, default: Value::Float(0.0), grad: Some([dx, dy]) };
        let s = dag.add(Node { kind, ty: Type::Float, origin: String::new() });
        dag.surface.fields.push(SurfaceField { name: "f".into(), ty: Type::Float, node: s });
        let out = super::run(&dag);
        assert_eq!(out.nodes.len(), 4);
        let NodeKind::Sample { uv, grad, .. } = &out.node(out.surface.fields[0].node).kind else { panic!() };
        assert_eq!((*uv, *grad), (NodeId(0), Some([NodeId(1), NodeId(2)])));
    }
}
