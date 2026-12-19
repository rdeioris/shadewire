use std::collections::BTreeMap;

use crate::{Compound, Node, NodeId, NodeKind, StubDecl, Surface, Table, TextureDesc, UiHints, Value};

#[derive(Clone, Debug)]
pub struct Dag {
    pub nodes: Vec<Node>,
    pub textures: Vec<TextureDesc>,
    /// The constant arrays `NodeKind::Lookup` nodes read.
    pub tables: Vec<Table>,
    /// The host functions `NodeKind::Stub` nodes call, one per distinct declaration. Like textures, a declaration
    /// stays when the optimizer drops its last call; reflection and the back ends list only those called.
    pub stubs: Vec<StubDecl>,
    /// For a nodedef's implementation compiled as a function (`Dag::function`): its signature, the same as a stub
    /// of the nodedef. Its inputs are `NodeKind::Param` nodes, its outputs the surface fields in order. `None` for a
    /// material.
    pub signature: Option<StubDecl>,
    pub surface: Surface,
    pub approximations: Vec<String>,
    /// `geompropvalue` defaults by property name; reflection reports them to the host.
    pub geomprop_defaults: BTreeMap<String, Value>,
    /// MaterialX ui attributes by uniform name; reflection reports them on each live uniform.
    pub uniform_ui: BTreeMap<String, UiHints>,
    /// The library nodes this dag was built from, for graph back ends; see `Compound`.
    pub compounds: Vec<Compound>,
}

impl Dag {
    pub fn new(model: &str) -> Dag {
        Dag {
            nodes: Vec::new(),
            textures: Vec::new(),
            tables: Vec::new(),
            stubs: Vec::new(),
            signature: None,
            surface: Surface { model: model.to_string(), fields: Vec::new(), closure: None },
            approximations: Vec::new(),
            geomprop_defaults: BTreeMap::new(),
            uniform_ui: BTreeMap::new(),
            compounds: Vec::new(),
        }
    }

    /// Nodes are stored in dependency order: every argument already exists.
    pub fn add(&mut self, node: Node) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        for arg in node_args(&node.kind) {
            assert!(arg.0 < id.0, "forward reference from {:?} to {:?}", id, arg);
        }
        if let NodeKind::Stub { stub, args, output, textures } = &node.kind {
            let decl = self.stubs.get(*stub).unwrap_or_else(|| panic!("{id:?} calls undeclared stub {stub}"));
            assert_eq!(textures.len(), decl.textures.len(), "{id:?}: stub {} takes {} textures", decl.name, decl.textures.len());
            for t in textures {
                assert!(*t < self.textures.len(), "{id:?}: stub {} is given undeclared texture {t}", decl.name);
            }
            assert_eq!(
                args.len(),
                decl.inputs.len(),
                "{id:?}: stub {} takes {} arguments",
                decl.name,
                decl.inputs.len()
            );
            let ty = decl.outputs.get(*output).map(|o| o.1);
            assert_eq!(ty, Some(node.ty), "{id:?}: stub {} has no output {output} of type {:?}", decl.name, node.ty);
        }
        if let NodeKind::Param(index) = node.kind {
            let ty = self.signature.as_ref().and_then(|s| s.inputs.get(index)).map(|i| i.1);
            assert_eq!(ty, Some(node.ty), "{id:?}: no function input {index} of type {:?}", node.ty);
        }
        self.nodes.push(node);
        id
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    pub fn args(&self, id: NodeId) -> Vec<NodeId> {
        node_args(&self.node(id).kind)
    }

    /// Returns the index of an equal texture, adding it if none exists.
    pub fn add_texture(&mut self, texture: TextureDesc) -> usize {
        if let Some(index) = self.textures.iter().position(|t| *t == texture) {
            return index;
        }
        self.textures.push(texture);
        self.textures.len() - 1
    }

    /// An empty function of `signature`: model `FUNCTION_MODEL`, no fields yet.
    pub fn function(signature: StubDecl) -> Dag {
        let mut dag = Dag::new(crate::FUNCTION_MODEL);
        dag.signature = Some(signature);
        dag
    }

    /// Returns the index of an equal stub declaration, adding it if none exists.
    pub fn add_stub(&mut self, stub: StubDecl) -> usize {
        if let Some(index) = self.stubs.iter().position(|s| *s == stub) {
            return index;
        }
        self.stubs.push(stub);
        self.stubs.len() - 1
    }

    /// Returns the index of an equal table, adding it if none exists.
    pub fn add_table(&mut self, table: Table) -> usize {
        if let Some(index) = self.tables.iter().position(|t| *t == table) {
            return index;
        }
        self.tables.push(table);
        self.tables.len() - 1
    }
}

/// The nodes a kind reads: the uv and gradients of a sample, the arguments of an op or a stub call.
pub fn node_args(kind: &NodeKind) -> Vec<NodeId> {
    match kind {
        NodeKind::Op { args, .. } | NodeKind::Stub { args, .. } => args.clone(),
        NodeKind::Sample { uv, grad: None, .. } => vec![*uv],
        NodeKind::Sample { uv, grad: Some([dx, dy]), .. } => vec![*uv, *dx, *dy],
        NodeKind::Lookup { index, .. } => vec![*index],
        NodeKind::Const(_) | NodeKind::Uniform { .. } | NodeKind::Context(_) | NodeKind::Param(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    #[should_panic(expected = "forward reference")]
    fn args_must_exist_before_their_user() {
        let mut dag = Dag::new("open_pbr_surface");
        dag.add(Node {
            kind: NodeKind::Op { op: Op::Sin, args: vec![NodeId(5)] },
            ty: Type::Float,
            origin: String::new(),
        });
    }

    #[test]
    fn textures_are_deduplicated() {
        let mut dag = Dag::new("open_pbr_surface");
        let t = TextureDesc {
            file: "a.png".into(),
            colorspace: None,
            address_u: AddressMode::Periodic,
            address_v: AddressMode::Periodic,
            filter: FilterMode::Linear,
        };
        assert_eq!(dag.add_texture(t.clone()), 0);
        assert_eq!(dag.add_texture(t), 0);
    }
}
