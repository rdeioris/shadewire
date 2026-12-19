//! The host contract: what a renderer that splices the generated code into its own shader must match, versioned
//! so it can refuse code it was not written for.

use serde::Serialize;

use super::depends::{FieldDepends, depends};
use super::{ContextReflection, Reflection, StubReflection};
use crate::classify::node_kinds;
use crate::opacity::{coverage_dag, has_transmission, opacity_dag};
use crate::shader::names::{ident, param_names, struct_name};
use crate::{Dag, HOST_PREFIX, ParamKind, Type};

/// The contract's version. It goes up whenever a host function's signature, the model struct's layout rules, an
/// entry point's signature or the meaning of a contract member changes; a host refuses a version it does not know.
pub const CONTRACT_VERSION: u32 = 1;

/// The functions the generated code defines for its host.
pub const EVAL_SURFACE: &str = "shadewire_eval_surface";
pub const EVAL_OPACITY: &str = "shadewire_eval_opacity";
pub const EVAL_COVERAGE: &str = "shadewire_eval_coverage";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Contract {
    pub version: u32,
    /// The shading model, as `Reflection::model`.
    pub model: String,
    /// The struct `shadewire_eval_surface()` returns, or a function's result struct.
    #[serde(rename = "struct")]
    pub struct_name: String,
    /// The struct's members, in declaration order.
    pub fields: Vec<ContractParam>,
    /// The functions the generated code defines, each taking nothing. `None` for a function, which defines
    /// `function` instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_points: Option<EntryPoints>,
    /// For a function (a nodedef's implementation): `shadewire_fn_<name>(inputs) -> <name>_out`, what the code
    /// defines, with the parameters and result of `shadewire_stub_<name>`. Its `opacity` and `coverage` are opaque.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<HostFunction>,
    /// Every `shadewire_host_*` and `shadewire_stub_*` function the code calls and the host defines, sorted by name.
    pub host_functions: Vec<HostFunction>,
    /// What `shadewire_eval_opacity()` returns: 1 opaque, 0 cut away, between them partly transparent.
    pub opacity: Coverage,
    /// What `shadewire_eval_coverage()` returns: the opacity, less what transmission lets through.
    pub coverage: Coverage,
    /// Whether the model's transmission is on, so coverage may be below opacity.
    pub transmission: bool,
    /// The module a depth, pick or shadow pass compiles instead of the material's (`opacity_code`).
    pub opacity_module: OpacityModule,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct OpacityModule {
    /// The host functions it calls: `opacity.host_functions` and `coverage.host_functions` together, sorted.
    pub host_functions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ContractParam {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EntryPoints {
    /// `-> <struct>`.
    pub surface: &'static str,
    /// `-> f32`.
    pub opacity: &'static str,
    /// `-> f32`.
    pub coverage: &'static str,
}

impl Default for Contract {
    /// A placeholder until [`contract`] fills it in.
    fn default() -> Contract {
        let none =
            Coverage { kind: "opaque", value: Some(1.0), host_functions: Vec::new(), depends: FieldDepends::default() };
        Contract {
            version: CONTRACT_VERSION,
            model: String::new(),
            struct_name: String::new(),
            fields: Vec::new(),
            entry_points: Some(EntryPoints { surface: EVAL_SURFACE, opacity: EVAL_OPACITY, coverage: EVAL_COVERAGE }),
            function: None,
            host_functions: Vec::new(),
            opacity: none.clone(),
            coverage: none,
            transmission: false,
            opacity_module: OpacityModule::default(),
        }
    }
}

/// A host function: `name(params) -> returns`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HostFunction {
    pub name: String,
    pub params: Vec<ContractParam>,
    pub returns: HostReturn,
    /// After `params`, a texture and its sampler for each name (a stub's texture inputs): `<name>` and
    /// `<name>_sampler`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<String>,
}

/// What a host function returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum HostReturn {
    /// A value, serialized as its MaterialX type name (`"vector3"`).
    Value(Type),
    /// A struct the code declares, serialized as `{"struct": name, "fields": [...]}`: a stub's result
    /// (`StubDecl::struct_name`), its members the stub's outputs in order.
    Struct {
        #[serde(rename = "struct")]
        name: String,
        fields: Vec<ContractParam>,
    },
}

/// How an opacity-like value varies and what computing it reads.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Coverage {
    /// "opaque" (the constant 1), "constant" (see `value`), "uniform" (from uniforms only: one value per draw) or
    /// "varying" (per fragment).
    pub kind: &'static str,
    /// The value when `kind` is "opaque" or "constant".
    pub value: Option<f32>,
    /// The host functions its entry point calls: a subset of `Contract::host_functions`, so a depth, pick or
    /// shadow pass can define only those.
    pub host_functions: Vec<String>,
    /// The uniforms, textures and context reads it depends on.
    pub depends: FieldDepends,
}

/// The host functions the code calls, from what reflection lists: the context reads, the geomprops, the
/// derivatives of the reads (with host derivatives), the transforms and the stubs.
pub fn host_functions(reflection: &Reflection) -> Vec<HostFunction> {
    let mut out = context_functions(&reflection.context);
    out.extend(reflection.stubs.iter().map(stub_function));
    out
}

/// `shadewire_stub_<name>(inputs) -> <name>_out` (or a function's `shadewire_fn_<name>`), its parameters and
/// members named as the code names them.
pub fn stub_function(stub: &StubReflection) -> HostFunction {
    // Value and texture inputs named together, so none collide.
    let mut names = param_names(stub.inputs.iter().map(|p| p.name.as_str()).chain(stub.textures.iter().map(String::as_str)));
    let textures = names.split_off(stub.inputs.len());
    let mut params: Vec<ContractParam> =
        stub.inputs.iter().zip(&names).map(|(p, name)| ContractParam { name: name.clone(), ty: p.ty }).collect();
    let mut fields: Vec<ContractParam> =
        stub.outputs.iter().map(|o| ContractParam { name: ident(&o.name), ty: o.ty }).collect();
    if stub.derivatives {
        for axis in ["_dx", "_dy"] {
            for (p, name) in stub.inputs.iter().zip(&names).filter(|(p, _)| differentiable(p.ty)) {
                params.push(ContractParam { name: format!("{name}{axis}"), ty: p.ty });
            }
        }
        for axis in ["_dx", "_dy"] {
            for o in stub.outputs.iter().filter(|o| differentiable(o.ty)) {
                fields.push(ContractParam { name: format!("{}{axis}", ident(&o.name)), ty: o.ty });
            }
        }
    }
    HostFunction {
        name: stub.function.clone(),
        params,
        returns: HostReturn::Struct { name: stub.struct_name.clone(), fields },
        textures,
    }
}

/// Whether values of `ty` carry derivatives: floats, vectors and colours.
fn differentiable(ty: Type) -> bool {
    matches!(ty, Type::Float | Type::Vector2 | Type::Vector3 | Type::Vector4 | Type::Color3 | Type::Color4)
}

fn context_functions(context: &ContextReflection) -> Vec<HostFunction> {
    let mut out = Vec::new();
    let read = |name: String, ty| HostFunction { name, params: Vec::new(), returns: HostReturn::Value(ty), textures: Vec::new() };
    for entry in context.varyings.iter().chain(&context.derived).chain(&context.globals) {
        out.push(read(format!("{HOST_PREFIX}{}", entry.name), entry.ty));
    }
    for g in &context.geomprops {
        out.push(read(g.function.clone(), g.ty));
    }
    for entry in &context.derivatives {
        for axis in ["_dx", "_dy"] {
            out.push(read(format!("{HOST_PREFIX}{}{axis}", entry.name), entry.ty));
        }
    }
    for t in &context.transforms {
        out.push(HostFunction {
            name: format!("{HOST_PREFIX}{t}"),
            params: vec![ContractParam { name: "v".into(), ty: Type::Vector3 }],
            returns: HostReturn::Value(Type::Vector3),
            textures: Vec::new(),
        });
    }
    out
}

fn coverage(sub: &Dag, reflection: &Reflection, all: &[HostFunction]) -> Coverage {
    let context = &reflection.context;
    let field = sub.surface.fields[0].node;
    let (kind, value) = match &node_kinds(sub)[field.index()] {
        ParamKind::Constant(v) if v.as_f32() == 1.0 => ("opaque", Some(1.0)),
        ParamKind::Constant(v) => ("constant", Some(v.as_f32())),
        ParamKind::Uniform => ("uniform", None),
        ParamKind::Varying => ("varying", None),
    };
    let depends = depends(sub, field);
    // The host names the value reads, without the prefix; a derivative is `<name>_dx` / `_dy`.
    let mut reads: Vec<String> = depends
        .varyings
        .iter()
        .chain(&depends.derived)
        .chain(&depends.globals)
        .chain(&depends.transforms)
        .cloned()
        .collect();
    for g in context.geomprops.iter().filter(|g| depends.geomprops.contains(&g.name)) {
        reads.push(g.function.trim_start_matches(HOST_PREFIX).to_string());
    }
    // With host derivatives, what differentiating the value reads besides: the reads' derivatives and the vector
    // transforms of differentiated points.
    if !context.derivatives.is_empty() {
        let mut own = reflection.clone();
        own.context.transforms = depends.transforms.clone();
        crate::shader::material::derivative::reflect_reads(sub, &mut own);
        reads.extend(own.context.transforms);
        for d in &own.context.derivatives {
            reads.extend([format!("{}_dx", d.name), format!("{}_dy", d.name)]);
        }
    }
    let stubs: Vec<&str> =
        reflection.stubs.iter().filter(|s| depends.stubs.contains(&s.name)).map(|s| s.function.as_str()).collect();
    let host_functions = all
        .iter()
        .map(|f| f.name.clone())
        .filter(|n| reads.iter().any(|r| r == n.trim_start_matches(HOST_PREFIX)) || stubs.contains(&n.as_str()))
        .collect();
    Coverage { kind, value, host_functions, depends }
}

/// The contract of `dag` as `reflection` (its context complete) describes it.
pub fn contract(dag: &Dag, reflection: &Reflection) -> Contract {
    let mut host = host_functions(reflection);
    host.sort_by(|a, b| a.name.cmp(&b.name));
    let opacity = coverage(&opacity_dag(dag), reflection, &host);
    let coverage = coverage(&coverage_dag(dag), reflection, &host);
    let mut module: Vec<String> = opacity.host_functions.iter().chain(&coverage.host_functions).cloned().collect();
    module.sort();
    module.dedup();
    let function = reflection.function.as_ref().map(stub_function);
    Contract {
        version: CONTRACT_VERSION,
        model: dag.surface.model.clone(),
        struct_name: match &reflection.function {
            Some(f) => f.struct_name.clone(),
            None => struct_name(&dag.surface.model),
        },
        fields: dag.surface.fields.iter().map(|f| ContractParam { name: ident(&f.name), ty: f.ty }).collect(),
        entry_points: function
            .is_none()
            .then_some(EntryPoints { surface: EVAL_SURFACE, opacity: EVAL_OPACITY, coverage: EVAL_COVERAGE }),
        function,
        opacity,
        coverage,
        transmission: has_transmission(dag),
        opacity_module: OpacityModule { host_functions: module },
        host_functions: host,
    }
}
