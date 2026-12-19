use crate::{ContextRead, Op, Type, Value};

/// Index of a node in `Dag::nodes`. Nodes are stored in dependency order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    /// A value baked into the shader.
    Const(Value),
    /// A value the host may change without recompiling.
    Uniform {
        name: String,
        value: Value,
    },
    /// A value the host supplies per fragment, per frame or per geometry.
    Context(ContextRead),
    /// A texture lookup; `texture` indexes `Dag::textures`. `grad` is the screen-space
    /// derivative of `uv` along x and y, in MaterialX uv space, for an explicit-gradient
    /// lookup (`textureSampleGrad`); `None` lets the GPU take it from `uv` itself.
    Sample {
        texture: usize,
        uv: NodeId,
        default: Value,
        grad: Option<[NodeId; 2]>,
    },
    Op {
        op: Op,
        args: Vec<NodeId>,
    },
    /// `Dag::tables[table]` at the integer `index`, clamped to the table: a constant array indexed by a value
    /// known only at run time. The node's type is the table's element type.
    Lookup {
        table: usize,
        index: NodeId,
    },
    /// Output `output` of a call to `Dag::stubs[stub]` with `args`, one per input in order: a value the host
    /// computes (`shadewire_stub_<name>`). Pure: the same arguments give the same outputs within one evaluation, so
    /// back ends make one call per `(stub, args, textures)` and read every output of it. The node's type is the
    /// output's. `textures` index `Dag::textures`, one per texture input of the declaration.
    Stub {
        stub: usize,
        args: Vec<NodeId>,
        output: usize,
        textures: Vec<usize>,
    },
    /// Input `index` of a function (`Dag::signature`): the argument its caller passes. The node's type is the
    /// input's.
    Param(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: NodeKind,
    pub ty: Type,
    /// MaterialX path such as `NG_marble/noise1`, for dumps and errors.
    pub origin: String,
}
