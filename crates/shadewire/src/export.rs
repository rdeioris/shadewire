//! The IR as a flat, serializable document, for hosts in other languages (the Blender add-on reads it as JSON
//! from `shadewire ir --json`).
//!
//! Every node is an object with `kind` and `type` (MaterialX type names), in dependency order; arguments are
//! indices into `nodes`. Ops are named in snake case (`safe_power`, `if_greater_eq`, `worley_noise3d`), with
//! `index` on `extract`, `transform_kind`/`from`/`to` on `transform`, and `tile` on the hextile ops. Values are
//! numbers, lists of numbers (vectors, colors), or booleans. `compounds` lists the library nodes the graph was built
//! from (`Compound`), by node index.
//!
//! A `sample` names its `texture`, its `uv` node and its `value` (the default), and, when the lookup takes
//! explicit gradients, `grad`: the `[dx, dy]` nodes holding the screen-space derivatives of `uv` along x and y
//! (`textureSampleGrad`, HLSL `SampleGrad`). Without `grad` the GPU takes the derivatives from `uv` itself.
//! `grad` was added within version 1: a reader that ignores it samples with implicit derivatives, as before.
//!
//! A `lookup` reads `tables[table]` (each `{"type", "values"}`, a constant array) at the integer node in `args`,
//! clamped to the table. Lookups and `tables` were added within version 1: a reader that does not know them reads
//! the node as it reads any unknown kind.
//!
//! A `stub` reads output `output` (its position in `index`) of a call to `stubs[stub]` (each `{"name", "inputs",
//! "outputs", "origin"}`, an output with its default `value`) with `args`, one per input; `name` is the stub's and
//! `value` the output's default, for a reader that cannot call the host. Stubs and `stubs` were added within version
//! 1, like lookups.
//!
//! A function (a nodedef's implementation, `Dag::signature`) has `signature`, shaped like a stub, and `fields` its
//! outputs; a `param` node reads input `index` (named by `name`). Functions were added within version 1, like
//! stubs.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{ClosureGraph, ContextRead, Dag, NodeKind, Op, StubDecl, TextureDesc, Type, Value};

/// The version of the document's layout; it changes when a field changes meaning.
pub const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ExportValue {
    Boolean(bool),
    Integer(i32),
    Floats(Vec<f32>),
}

impl From<&Value> for ExportValue {
    fn from(value: &Value) -> ExportValue {
        match value {
            Value::Boolean(b) => ExportValue::Boolean(*b),
            Value::Integer(i) => ExportValue::Integer(*i),
            other => ExportValue::Floats(other.floats()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportNode {
    pub kind: &'static str,
    #[serde(rename = "type")]
    pub ty: Type,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<ExportValue>,
    /// A uniform's name, a geomprop's, or a stub's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A context read: `position`, `normal`, `tangent`, `bitangent`, `texcoord`, `geomcolor`, `geomprop`,
    /// `view_direction`, `time`, `frame`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space: Option<&'static str>,
    /// A texcoord or geomcolor set; an `extract` channel; a hextile tile; the output a stub node reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<u32>,
    /// `point`, `vector` or `normal`, for `transform`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<&'static str>,
    /// A sample's texture, an index into `textures`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texture: Option<usize>,
    /// A lookup's table, an index into `tables`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<usize>,
    /// A sample's texture coordinate node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uv: Option<u32>,
    /// A sample's explicit gradients: the nodes of d(uv)/dx and d(uv)/dy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grad: Option<[u32; 2]>,
    /// A stub call's declaration, an index into `stubs`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stub: Option<usize>,
    /// A stub call's textures, indices into `textures`, one per texture input of its declaration.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<usize>,
    /// The output of the stub a stub node reads, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportField {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Type,
    pub node: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportCompound {
    pub nodedef: String,
    pub inputs: Vec<(String, u32)>,
    pub outputs: Vec<(String, u32)>,
    pub origin: String,
}

/// A host stub declaration (`StubDecl`): the function `shadewire_stub_<name>` and its result struct.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportStub {
    pub name: String,
    pub inputs: Vec<ExportPort>,
    pub outputs: Vec<ExportPort>,
    pub origin: String,
}

/// A stub's input, or an output with its default.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportPort {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Type,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<ExportValue>,
}

/// A constant array lookups read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportTable {
    #[serde(rename = "type")]
    pub ty: Type,
    pub values: Vec<ExportValue>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportDocument {
    pub format: &'static str,
    pub version: u32,
    pub model: String,
    pub nodes: Vec<ExportNode>,
    pub textures: Vec<TextureDesc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<ExportTable>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stubs: Vec<ExportStub>,
    /// A function's signature (`Dag::signature`): `param` nodes read its inputs, `fields` are its outputs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<ExportStub>,
    pub fields: Vec<ExportField>,
    pub compounds: Vec<ExportCompound>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closure: Option<ClosureGraph>,
    pub geomprop_defaults: BTreeMap<String, ExportValue>,
    pub approximations: Vec<String>,
}

/// `SafePower` as `safe_power`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn empty(kind: &'static str, ty: Type) -> ExportNode {
    ExportNode {
        kind,
        ty,
        value: None,
        name: None,
        read: None,
        space: None,
        index: None,
        op: None,
        args: Vec::new(),
        transform_kind: None,
        from: None,
        to: None,
        texture: None,
        table: None,
        uv: None,
        grad: None,
        stub: None,
        textures: Vec::new(),
        output: None,
        origin: None,
    }
}

fn context_node(read: &ContextRead, ty: Type) -> ExportNode {
    let mut node = empty("context", ty);
    let (name, space, index, geomprop) = match read {
        ContextRead::Position(s) => ("position", Some(s.name()), None, None),
        ContextRead::Normal(s) => ("normal", Some(s.name()), None, None),
        ContextRead::Tangent(s) => ("tangent", Some(s.name()), None, None),
        ContextRead::Bitangent(s) => ("bitangent", Some(s.name()), None, None),
        ContextRead::ViewDirection(s) => ("view_direction", Some(s.name()), None, None),
        ContextRead::TexCoord { index, .. } => ("texcoord", None, Some(*index), None),
        ContextRead::GeomColor { index, .. } => ("geomcolor", None, Some(*index), None),
        ContextRead::GeomProp { name, .. } => ("geomprop", None, None, Some(name.clone())),
        ContextRead::Time => ("time", None, None, None),
        ContextRead::Frame => ("frame", None, None, None),
    };
    node.read = Some(name);
    node.space = space;
    node.index = index;
    node.name = geomprop;
    node
}

fn op_node(op: &Op, args: &[crate::NodeId], ty: Type) -> ExportNode {
    let mut node = empty("op", ty);
    node.args = args.iter().map(|a| a.0).collect();
    let name = match op {
        Op::Extract(i) => {
            node.index = Some(*i);
            "extract".to_string()
        }
        Op::Transform { kind, from, to } => {
            node.transform_kind = Some(kind.name());
            node.from = Some(from.name());
            node.to = Some(to.name());
            "transform".to_string()
        }
        Op::HextileCoord(t) => {
            node.index = Some(u32::from(*t));
            "hextile_coord".to_string()
        }
        Op::HextileGrad(t) => {
            node.index = Some(u32::from(*t));
            "hextile_grad".to_string()
        }
        other => snake(&format!("{other:?}")),
    };
    node.op = Some(name);
    node
}

fn export_stub(s: &StubDecl) -> ExportStub {
    ExportStub {
        name: s.name.clone(),
        inputs: s.inputs.iter().map(|(name, ty)| ExportPort { name: name.clone(), ty: *ty, value: None }).collect(),
        outputs: s
            .outputs
            .iter()
            .map(|(name, ty, value)| ExportPort { name: name.clone(), ty: *ty, value: Some(value.into()) })
            .collect(),
        origin: s.origin.clone(),
    }
}

/// The document for `dag`.
pub fn export(dag: &Dag) -> ExportDocument {
    let nodes = dag
        .nodes
        .iter()
        .map(|n| {
            let mut out = match &n.kind {
                NodeKind::Const(v) => ExportNode { value: Some(v.into()), ..empty("const", n.ty) },
                NodeKind::Uniform { name, value } => {
                    ExportNode { value: Some(value.into()), name: Some(name.clone()), ..empty("uniform", n.ty) }
                }
                NodeKind::Context(read) => context_node(read, n.ty),
                NodeKind::Sample { texture, uv, default, grad } => ExportNode {
                    texture: Some(*texture),
                    uv: Some(uv.0),
                    grad: grad.map(|[dx, dy]| [dx.0, dy.0]),
                    value: Some(default.into()),
                    ..empty("sample", n.ty)
                },
                NodeKind::Op { op, args } => op_node(op, args, n.ty),
                NodeKind::Lookup { table, index } => {
                    ExportNode { table: Some(*table), args: vec![index.0], ..empty("lookup", n.ty) }
                }
                NodeKind::Stub { stub, args, output, textures } => {
                    let decl = &dag.stubs[*stub];
                    ExportNode {
                        stub: Some(*stub),
                        name: Some(decl.name.clone()),
                        output: Some(decl.outputs[*output].0.clone()),
                        index: Some(*output as u32),
                        args: args.iter().map(|a| a.0).collect(),
                        textures: textures.clone(),
                        value: Some((&decl.outputs[*output].2).into()),
                        ..empty("stub", n.ty)
                    }
                }
                NodeKind::Param(index) => ExportNode {
                    index: Some(*index as u32),
                    name: dag.signature.as_ref().map(|s| s.inputs[*index].0.clone()),
                    ..empty("param", n.ty)
                },
            };
            out.origin = (!n.origin.is_empty()).then(|| n.origin.clone());
            out
        })
        .collect();
    ExportDocument {
        format: "shadewire-ir",
        version: FORMAT_VERSION,
        model: dag.surface.model.clone(),
        nodes,
        textures: dag.textures.clone(),
        tables: dag
            .tables
            .iter()
            .map(|t| ExportTable { ty: t.ty, values: t.values.iter().map(ExportValue::from).collect() })
            .collect(),
        stubs: dag.stubs.iter().map(export_stub).collect(),
        signature: dag.signature.as_ref().map(export_stub),
        fields: dag
            .surface
            .fields
            .iter()
            .map(|f| ExportField { name: f.name.clone(), ty: f.ty, node: f.node.0 })
            .collect(),
        compounds: dag
            .compounds
            .iter()
            .map(|c| ExportCompound {
                nodedef: c.nodedef.clone(),
                inputs: c.inputs.iter().map(|(name, id)| (name.clone(), id.0)).collect(),
                outputs: c.outputs.iter().map(|(name, id)| (name.clone(), id.0)).collect(),
                origin: c.origin.clone(),
            })
            .collect(),
        closure: dag.surface.closure.clone(),
        geomprop_defaults: dag.geomprop_defaults.iter().map(|(k, v)| (k.clone(), v.into())).collect(),
        approximations: dag.approximations.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;

    #[test]
    fn ops_are_snake_case_with_their_parameters() {
        let mut dag = Dag::new("open_pbr_surface");
        let c = dag.add(Node {
            kind: NodeKind::Const(Value::Color3([1.0, 0.5, 0.25])),
            ty: Type::Color3,
            origin: String::new(),
        });
        let e = dag.add(Node {
            kind: NodeKind::Op { op: Op::Extract(1), args: vec![c] },
            ty: Type::Float,
            origin: String::new(),
        });
        let p = dag.add(Node {
            kind: NodeKind::Op { op: Op::SafePower, args: vec![e, e] },
            ty: Type::Float,
            origin: "g/pow".into(),
        });
        dag.surface.fields.push(SurfaceField { name: "base_weight".into(), ty: Type::Float, node: p });
        let json = serde_json::to_string(&export(&dag).nodes).unwrap();
        assert_eq!(
            json,
            r#"[{"kind":"const","type":"color3","value":[1.0,0.5,0.25]},{"kind":"op","type":"float","index":1,"op":"extract","args":[0]},{"kind":"op","type":"float","op":"safe_power","args":[1,1],"origin":"g/pow"}]"#
        );
    }

    #[test]
    fn samples_carry_their_gradients_when_they_have_them() {
        let mut dag = Dag::new("m");
        let t = 0;
        let uv = dag.add(Node {
            kind: NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }),
            ty: Type::Vector2,
            origin: String::new(),
        });
        let dx = dag.add(Node {
            kind: NodeKind::Op { op: Op::Dpdx, args: vec![uv] },
            ty: Type::Vector2,
            origin: String::new(),
        });
        let dy = dag.add(Node {
            kind: NodeKind::Op { op: Op::Dpdy, args: vec![uv] },
            ty: Type::Vector2,
            origin: String::new(),
        });
        for grad in [None, Some([dx, dy])] {
            dag.add(Node {
                kind: NodeKind::Sample { texture: t, uv, default: Value::Float(0.0), grad },
                ty: Type::Float,
                origin: String::new(),
            });
        }
        let json = serde_json::to_value(&export(&dag).nodes).unwrap();
        assert_eq!(
            json[3],
            serde_json::json!({"kind": "sample", "type": "float", "value": [0.0], "texture": 0, "uv": 0})
        );
        assert_eq!(json[4]["grad"], serde_json::json!([1, 2]));
    }

    #[test]
    fn stub_reads_name_their_stub_output_and_default() {
        let json = serde_json::to_value(export(&crate::shader::fixtures::stub_calls())).unwrap();
        assert_eq!(
            json["nodes"][3],
            serde_json::json!({
                "kind": "stub", "type": "float", "value": [0.75], "name": "unreal_vt_env", "index": 1,
                "args": [0, 1], "stub": 0, "output": "out"
            })
        );
        assert_eq!(
            json["stubs"][0]["outputs"][0],
            serde_json::json!({"name": "basecolor", "type": "color3", "value": [0.5, 0.25, 0.125]})
        );
        assert_eq!(json["stubs"][0]["inputs"][0], serde_json::json!({"name": "position", "type": "vector3"}));
    }

    #[test]
    fn context_reads_name_their_space_and_set() {
        let n = context_node(&ContextRead::Normal(Space::World), Type::Vector3);
        assert_eq!((n.read, n.space), (Some("normal"), Some("world")));
        let t = context_node(&ContextRead::TexCoord { index: 1, ty: Type::Vector2 }, Type::Vector2);
        assert_eq!((t.read, t.index), (Some("texcoord"), Some(1)));
    }
}
