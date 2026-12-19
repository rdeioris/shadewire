use crate::{Dag, Node, NodeId, NodeKind, SurfaceField};

/// Copies nodes from an old DAG into a new one, remapping arguments.
/// `copy` and `alias` are called once per old node, in order, so `map[i]` is old node `i`.
pub struct Rebuilder {
    pub new: Dag,
    pub map: Vec<NodeId>,
}

impl Rebuilder {
    pub fn new(old: &Dag) -> Rebuilder {
        let mut new = Dag::new(&old.surface.model);
        new.textures = old.textures.clone();
        new.tables = old.tables.clone();
        new.stubs = old.stubs.clone();
        new.signature = old.signature.clone();
        new.approximations = old.approximations.clone();
        new.geomprop_defaults = old.geomprop_defaults.clone();
        new.uniform_ui = old.uniform_ui.clone();
        new.surface.closure = old.surface.closure.clone();
        // compounds are left empty: after a pass their interiors may be gone.
        Rebuilder { new, map: Vec::with_capacity(old.nodes.len()) }
    }

    pub fn remap(&self, old: NodeId) -> NodeId {
        self.map[old.index()]
    }

    pub fn remapped_kind(&self, kind: &NodeKind) -> NodeKind {
        match kind {
            NodeKind::Op { op, args } => NodeKind::Op { op: *op, args: args.iter().map(|a| self.remap(*a)).collect() },
            NodeKind::Sample { texture, uv, default, grad } => NodeKind::Sample {
                texture: *texture,
                uv: self.remap(*uv),
                default: default.clone(),
                grad: grad.map(|[dx, dy]| [self.remap(dx), self.remap(dy)]),
            },
            NodeKind::Lookup { table, index } => NodeKind::Lookup { table: *table, index: self.remap(*index) },
            NodeKind::Stub { stub, args, output, textures } => NodeKind::Stub {
                stub: *stub,
                args: args.iter().map(|a| self.remap(*a)).collect(),
                output: *output,
                textures: textures.clone(),
            },
            other @ (NodeKind::Const(_) | NodeKind::Uniform { .. } | NodeKind::Context(_) | NodeKind::Param(_)) => {
            other.clone()
        }
        }
    }

    /// Adds `old`'s copy and records the mapping for the next old node.
    pub fn copy(&mut self, old: &Node) -> NodeId {
        let id = self.new.add(Node { kind: self.remapped_kind(&old.kind), ty: old.ty, origin: old.origin.clone() });
        self.map.push(id);
        id
    }

    /// Records that the next old node is replaced by an existing new node.
    pub fn alias(&mut self, to_new: NodeId) {
        self.map.push(to_new);
    }

    pub fn finish(mut self, old: &Dag) -> Dag {
        self.new.surface.fields = old
            .surface
            .fields
            .iter()
            .map(|f| SurfaceField { name: f.name.clone(), ty: f.ty, node: self.remap(f.node) })
            .collect();
        self.new
    }
}
