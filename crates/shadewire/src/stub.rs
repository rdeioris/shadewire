use crate::{Dag, Node, NodeKind, Type, Value};

/// Prefix of the function a host implements for a stub: `shadewire_stub_<name>`.
pub const STUB_PREFIX: &str = "shadewire_stub_";

/// Prefix of the function a nodedef's implementation compiles to: `shadewire_fn_<name>`.
pub const FN_PREFIX: &str = "shadewire_fn_";

/// The model of a function's `Dag` (`Dag::function`): its surface fields are the function's outputs.
pub const FUNCTION_MODEL: &str = "function";

/// A node the host implements (`NodeKind::Stub`): a MaterialX nodedef without implementation, compiled as a call
/// to `shadewire_stub_<name>` returning the struct `<name>_out`. One per distinct nodedef called; the same shape is
/// the signature of a nodedef's implementation compiled as a function.
///
/// The call's arguments are the value inputs in order; then, when `derivatives` and the code carries host
/// derivatives, the derivatives of the value inputs that have them (all `_dx`, then all `_dy`); then, per texture
/// input, the texture and its sampler.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StubDecl {
    /// The node name, `unreal_vt_RVT_Env`: a valid identifier.
    pub name: String,
    /// Name and type of each input, the call's arguments in order.
    pub inputs: Vec<(String, Type)>,
    /// Name, type and default of each output: the result struct's members in order. Back ends that cannot call the
    /// host read the default.
    pub outputs: Vec<(String, Type, Value)>,
    /// The nodedef, for errors and dumps.
    pub origin: String,
    /// The names of the texture inputs (MaterialX `filename` ports), each passed as a texture and its sampler after
    /// the value inputs.
    pub textures: Vec<String>,
    /// Under host derivatives (`CompileOptions::host_derivatives`), the call also passes the screen-space
    /// derivatives of its value inputs, and the result struct has `<output>_dx` and `<output>_dy` members after the
    /// outputs, for each output of a float type, which the code reads as the outputs' derivatives.
    pub derivatives: bool,
    /// Source code the host may compile as the stub's body (a MaterialX `<implementation sourcecode>` of a target
    /// no back end implements), or `None`.
    pub code: Option<StubCode>,
}

/// A stub's source code for one target: what a host that knows the target's language compiles as the body.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct StubCode {
    /// The MaterialX implementation's `target`, `unreal_hlsl`.
    pub target: String,
    /// The implementation's `sourcecode`.
    pub source: String,
}

impl StubDecl {
    /// The function the host implements: `shadewire_stub_<name>`.
    pub fn function_name(&self) -> String {
        format!("{STUB_PREFIX}{}", self.name)
    }

    /// The struct the function returns: `<name>_out`.
    pub fn struct_name(&self) -> String {
        format!("{}_out", self.name)
    }

    /// The function the nodedef's implementation compiles to: `shadewire_fn_<name>`, taking the same arguments and
    /// returning the same struct as `function_name`, so a host can define the stub as a call of it.
    pub fn implementation_name(&self) -> String {
        format!("{FN_PREFIX}{}", self.name)
    }
}

/// Whether `name` can name a stub, so `shadewire_stub_<name>` and `<name>_out` are identifiers in every language a
/// back end writes: an ASCII letter or `_`, then letters, digits and `_`, without `__` (reserved in GLSL), a
/// trailing `_` (which `_out` would double) or a `gl_` prefix.
pub fn valid_stub_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.contains("__")
        && !name.ends_with('_')
        && !name.starts_with("gl_")
}

/// `dag` with every stub output replaced by its default, for back ends that cannot call host code, and one warning
/// per stub replaced (in stub order). The declarations stay.
pub fn stubs_as_defaults(dag: &Dag) -> (Dag, Vec<String>) {
    let mut out = dag.clone();
    let mut replaced = vec![false; dag.stubs.len()];
    for node in &mut out.nodes {
        if let NodeKind::Stub { stub, output, .. } = node.kind {
            replaced[stub] = true;
            let value = dag.stubs[stub].outputs[output].2.clone();
            *node = Node { kind: NodeKind::Const(value), ty: node.ty, origin: std::mem::take(&mut node.origin) };
        }
    }
    let warnings = dag
        .stubs
        .iter()
        .zip(replaced)
        .filter(|(_, r)| *r)
        .map(|(s, _)| {
            format!("host stub {} ({}) reads its defaults: this target cannot call host code", s.name, s.origin)
        })
        .collect();
    (out, warnings)
}

#[cfg(test)]
mod tests {
    use crate::*;

    fn decl() -> StubDecl {
        StubDecl {
            name: "vt".into(),
            inputs: vec![("position".into(), Type::Vector3)],
            outputs: vec![
                ("basecolor".into(), Type::Color3, Value::Color3([0.5; 3])),
                ("roughness".into(), Type::Float, Value::Float(0.25)),
            ],
            origin: "ND_vt".into(),
            ..StubDecl::default()
        }
    }

    #[test]
    fn names_follow_the_stub() {
        assert_eq!(decl().function_name(), "shadewire_stub_vt");
        assert_eq!(decl().struct_name(), "vt_out");
        assert!(stub::valid_stub_name("unreal_vt_RVT_Env"));
        for bad in ["2d", "a-b", "", "a__b", "a_", "gl_x"] {
            assert!(!stub::valid_stub_name(bad), "{bad}");
        }
    }

    #[test]
    fn equal_declarations_are_shared() {
        let mut dag = Dag::new("m");
        assert_eq!(dag.add_stub(decl()), 0);
        assert_eq!(dag.add_stub(decl()), 0);
        let mut other = decl();
        other.name = "other".into();
        assert_eq!(dag.add_stub(other), 1);
    }

    #[test]
    fn defaults_replace_the_outputs_with_a_warning() {
        let mut dag = Dag::new("m");
        let s = dag.add_stub(decl());
        let p = dag.add(Node {
            kind: NodeKind::Context(ContextRead::Position(Space::World)),
            ty: Type::Vector3,
            origin: String::new(),
        });
        let r = dag.add(Node {
            kind: NodeKind::Stub { stub: s, args: vec![p], output: 1, textures: Vec::new() },
            ty: Type::Float,
            origin: "vt1".into(),
        });
        dag.surface.fields.push(SurfaceField { name: "specular_roughness".into(), ty: Type::Float, node: r });
        let (out, warnings) = stub::stubs_as_defaults(&dag);
        assert_eq!(out.node(r).kind, NodeKind::Const(Value::Float(0.25)));
        assert_eq!(out.node(r).origin, "vt1");
        assert_eq!(warnings, ["host stub vt (ND_vt) reads its defaults: this target cannot call host code"]);
    }

    #[test]
    fn dumps_show_the_declaration_and_the_reads() {
        let dump = shader::fixtures::stub_calls().dump();
        assert!(
            dump.contains(
                "stub S0 unreal_vt_env(position: vector3, out: float) -> (basecolor: color3 = 0.5, 0.25, 0.125; \
                 out: float = 0.75; uv: vector2 = 0.25, 0.5)    # ND_unreal_vt_env\n"
            ),
            "{dump}"
        );
        assert!(dump.contains("%2 color3 = stub S0(%0, %1).0\n"), "{dump}");
    }

    #[test]
    fn reflection_lists_the_stub_and_its_host_function() {
        let dag = shader::fixtures::stub_calls();
        let r = shader::fixtures::reflection(&dag);
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(
            json["stubs"],
            serde_json::json!([{
                "name": "unreal_vt_env",
                "function": "shadewire_stub_unreal_vt_env",
                "struct": "unreal_vt_env_out",
                "inputs": [{"name": "position", "type": "vector3"}, {"name": "out", "type": "float"}],
                "outputs": [
                    {"name": "basecolor", "type": "color3", "default": [0.5, 0.25, 0.125]},
                    {"name": "out", "type": "float", "default": 0.75},
                    {"name": "uv", "type": "vector2", "default": [0.25, 0.5]},
                ],
                "origin": "ND_unreal_vt_env",
            }])
        );
        let f = json["contract"]["host_functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "shadewire_stub_unreal_vt_env")
            .unwrap()
            .clone();
        assert_eq!(
            f,
            serde_json::json!({
                "name": "shadewire_stub_unreal_vt_env",
                "params": [{"name": "position", "type": "vector3"}, {"name": "out_", "type": "float"}],
                "returns": {
                    "struct": "unreal_vt_env_out",
                    "fields": [
                        {"name": "basecolor", "type": "color3"},
                        {"name": "out_", "type": "float"},
                        {"name": "uv", "type": "vector2"},
                    ],
                },
            })
        );
        // A value-returning host function keeps its plain type name.
        let position = json["contract"]["host_functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "shadewire_host_position_world")
            .unwrap()
            .clone();
        assert_eq!(position["returns"], "vector3");
        // The opacity reads the second call.
        assert!(r.contract.opacity.host_functions.contains(&"shadewire_stub_unreal_vt_env".to_string()));
        assert_eq!(r.contract.opacity.depends.stubs, ["unreal_vt_env"]);
        assert!(r.contract.opacity_module.host_functions.contains(&"shadewire_stub_unreal_vt_env".to_string()));
        // The lookup at a stub output's coordinates is flagged.
        assert!(r.textures[0].derivative_through_stub);
        assert_eq!(json["textures"][0]["derivative_through_stub"], true);
    }

    #[test]
    fn a_dead_stub_is_not_reflected() {
        let mut dag = Dag::new("m");
        let s = dag.add_stub(decl());
        let p = dag.add(Node {
            kind: NodeKind::Context(ContextRead::Position(Space::World)),
            ty: Type::Vector3,
            origin: String::new(),
        });
        dag.add(Node {
            kind: NodeKind::Stub { stub: s, args: vec![p], output: 1, textures: Vec::new() },
            ty: Type::Float,
            origin: String::new(),
        });
        let r = shader::fixtures::reflection(&dag);
        assert!(r.stubs.is_empty());
        assert!(!serde_json::to_string(&r).unwrap().contains("stub"));
    }

    #[test]
    #[should_panic(expected = "stub")]
    fn a_stub_node_needs_one_argument_per_input() {
        let mut dag = Dag::new("m");
        let s = dag.add_stub(decl());
        dag.add(Node {
            kind: NodeKind::Stub { stub: s, args: Vec::new(), output: 0, textures: Vec::new() },
            ty: Type::Color3,
            origin: String::new(),
        });
    }
}
