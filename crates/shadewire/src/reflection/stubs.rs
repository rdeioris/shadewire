use serde::Serialize;

use crate::{Dag, NodeKind, StubCode, StubDecl, Type, Value};

/// A host stub the code calls (`StubDecl`): the host defines `function`, returning the struct `struct_name` whose
/// members are the outputs in order. Names are as authored; the code's parameter and member names are those
/// `contract.host_functions` lists. A function's own signature (`Reflection::function`) has the same shape, its
/// `function` the one the code defines.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StubReflection {
    pub name: String,
    /// `shadewire_stub_<name>`, or for `Reflection::function` `shadewire_fn_<name>`.
    pub function: String,
    /// `<name>_out`.
    #[serde(rename = "struct")]
    pub struct_name: String,
    pub inputs: Vec<StubPort>,
    pub outputs: Vec<StubPort>,
    /// The nodedef the stub declares.
    pub origin: String,
    /// The texture inputs (`StubDecl::textures`): the function takes each as a texture and its sampler, after the
    /// value inputs and their derivatives.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<String>,
    /// Whether the call passes the value inputs' derivatives and reads the outputs' from the result
    /// (`StubDecl::derivatives`, in code compiled with host derivatives).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub derivatives: bool,
    /// The source code the declaration carries for the host (`StubDecl::code`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<StubCode>,
}

/// A stub input, or an output with its `default`: what a host without the stub's implementation returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StubPort {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Type,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

/// The stubs live nodes call, in `Dag::stubs` order.
pub fn stubs(dag: &Dag, live: &[bool]) -> Vec<StubReflection> {
    let mut called = vec![false; dag.stubs.len()];
    for (i, node) in dag.nodes.iter().enumerate() {
        if let NodeKind::Stub { stub, .. } = node.kind
            && live[i]
        {
            called[stub] = true;
        }
    }
    dag.stubs.iter().zip(called).filter(|(_, c)| *c).map(|(s, _)| reflect_decl(s, s.function_name())).collect()
}

/// A function's signature (`Dag::signature`), as a stub's: the code defines `shadewire_fn_<name>`.
pub fn function(dag: &Dag) -> Option<StubReflection> {
    dag.signature.as_ref().map(|s| reflect_decl(s, s.implementation_name()))
}

fn reflect_decl(s: &StubDecl, function: String) -> StubReflection {
    StubReflection {
        name: s.name.clone(),
        function,
        struct_name: s.struct_name(),
        inputs: s.inputs.iter().map(|(name, ty)| StubPort { name: name.clone(), ty: *ty, default: None }).collect(),
        outputs: s
            .outputs
            .iter()
            .map(|(name, ty, value)| StubPort { name: name.clone(), ty: *ty, default: Some(value.clone()) })
            .collect(),
        origin: s.origin.clone(),
        textures: s.textures.clone(),
        derivatives: false,
        code: s.code.clone(),
    }
}

/// For each texture, whether a live sample of it has coordinates (or explicit gradients) that depend on the output
/// of a stub without derivatives (`StubDecl::derivatives`), by `Dag::textures` index. With host derivatives such a
/// stub output's derivative is zero (the host cannot differentiate code it has not seen), so such a lookup's
/// gradients miss the stub's part.
pub fn derivative_through_stub(dag: &Dag, live: &[bool]) -> Vec<bool> {
    let mut through = vec![false; dag.nodes.len()];
    let mut out = vec![false; dag.textures.len()];
    for (i, node) in dag.nodes.iter().enumerate() {
        // A sample's own derivative is zero anyway (a dependent read): only ops carry a stub's.
        through[i] = match &node.kind {
            NodeKind::Stub { stub, .. } => !dag.stubs[*stub].derivatives,
            NodeKind::Sample { .. } => false,
            kind => crate::dag::node_args(kind).iter().any(|a| through[a.index()]),
        };
        if let NodeKind::Sample { texture, uv, grad, .. } = &node.kind
            && live[i]
            && (through[uv.index()] || grad.is_some_and(|g| g.iter().any(|d| through[d.index()])))
        {
            out[*texture] = true;
        }
    }
    out
}
