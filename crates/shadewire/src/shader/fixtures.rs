//! Materials that exercise every part of the generated code, for the back ends' tests: each back end compiles
//! these and checks its output with its own compiler.

use std::collections::BTreeMap;

use crate::*;

/// Adds a node.
pub fn add(dag: &mut Dag, kind: NodeKind, ty: Type) -> NodeId {
    dag.add(Node { kind, ty, origin: String::new() })
}

/// Reflection at group 0, first binding 0.
pub fn reflection(dag: &Dag) -> Reflection {
    let info = SourceInfo { source: "t".into(), mtlx_version: "1.39".into() };
    reflect(dag, &BindingOptions { group: 0, first_binding: 0, reserve_uniform_binding: false }, &info).unwrap()
}

/// Uniforms of every kind, two textures (one with constant addressing), host reads (a geomprop, a transform,
/// time), logic, a switch, conversions and most math.
pub fn everything() -> Dag {
    let mut dag = Dag::new("standard_surface");
    let tex = |u| TextureDesc {
        file: "a.png".into(),
        colorspace: None,
        address_u: u,
        address_v: AddressMode::Constant,
        filter: FilterMode::Linear,
    };
    let t0 = dag.add_texture(tex(AddressMode::Periodic));
    let t1 = dag.add_texture(tex(AddressMode::Constant));
    let uv = add(&mut dag, NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }), Type::Vector2);
    let c =
        add(&mut dag, NodeKind::Sample { texture: t0, uv, default: Value::Color3([0.0; 3]), grad: None }, Type::Color3);
    let a = add(&mut dag, NodeKind::Sample { texture: t1, uv, default: Value::Float(1.0), grad: None }, Type::Float);
    let flag = add(&mut dag, NodeKind::Uniform { name: "flag".into(), value: Value::Boolean(true) }, Type::Boolean);
    let n = add(&mut dag, NodeKind::Uniform { name: "n".into(), value: Value::Integer(2) }, Type::Integer);
    let prop = add(
        &mut dag,
        NodeKind::Context(ContextRead::GeomProp { name: "my-prop".into(), ty: Type::Color3 }),
        Type::Color3,
    );
    let normal = add(&mut dag, NodeKind::Context(ContextRead::Normal(Space::Object)), Type::Vector3);
    let time = add(&mut dag, NodeKind::Context(ContextRead::Time), Type::Float);
    let op = Op::Transform { kind: TransformKind::Normal, from: Space::Object, to: Space::World };
    let wn = add(&mut dag, NodeKind::Op { op, args: vec![normal] }, Type::Vector3);
    let not = add(&mut dag, NodeKind::Op { op: Op::Not, args: vec![flag] }, Type::Boolean);
    let and = add(&mut dag, NodeKind::Op { op: Op::And, args: vec![not, flag] }, Type::Boolean);
    let sel = add(&mut dag, NodeKind::Op { op: Op::IfEqual, args: vec![and, flag, c, prop] }, Type::Color3);
    let mut sw_args: Vec<NodeId> = vec![sel; 10];
    sw_args.push(n);
    let sw = add(&mut dag, NodeKind::Op { op: Op::Switch, args: sw_args }, Type::Color3);
    let n2 = add(&mut dag, NodeKind::Op { op: Op::Multiply, args: vec![n, n] }, Type::Integer);
    let nf = add(&mut dag, NodeKind::Op { op: Op::Convert, args: vec![n2] }, Type::Float);
    let st = add(&mut dag, NodeKind::Op { op: Op::Smoothstep, args: vec![sw, a, nf] }, Type::Color3);
    let m = add(&mut dag, NodeKind::Op { op: Op::Modulo, args: vec![st, time] }, Type::Color3);
    let c4 = add(&mut dag, NodeKind::Op { op: Op::Convert, args: vec![m] }, Type::Color4);
    let e = add(&mut dag, NodeKind::Op { op: Op::Extract(3), args: vec![c4] }, Type::Float);
    let cross = add(&mut dag, NodeKind::Op { op: Op::CrossProduct, args: vec![wn, m] }, Type::Vector3);
    let dot = add(&mut dag, NodeKind::Op { op: Op::DotProduct, args: vec![cross, wn] }, Type::Float);
    let at = add(&mut dag, NodeKind::Op { op: Op::Atan2, args: vec![dot, e] }, Type::Float);
    let rm = add(&mut dag, NodeKind::Op { op: Op::Remap, args: vec![at, a, e, dot, nf] }, Type::Float);
    let comb = add(&mut dag, NodeKind::Op { op: Op::Combine, args: vec![rm, at, e] }, Type::Color3);
    let mixed = add(&mut dag, NodeKind::Op { op: Op::Mix, args: vec![comb, m, rm] }, Type::Color3);
    let sp = add(&mut dag, NodeKind::Op { op: Op::SafePower, args: vec![mixed, e] }, Type::Color3);
    let rounded = add(&mut dag, NodeKind::Op { op: Op::Round, args: vec![sp] }, Type::Color3);
    let fr = add(&mut dag, NodeKind::Op { op: Op::Fract, args: vec![rounded] }, Type::Color3);
    let gt = add(&mut dag, NodeKind::Op { op: Op::IfGreater, args: vec![e, rm, fr, m] }, Type::Color3);
    let eq = add(&mut dag, NodeKind::Op { op: Op::Equal, args: vec![gt, m] }, Type::Boolean);
    let or = add(&mut dag, NodeKind::Op { op: Op::Or, args: vec![eq, and] }, Type::Boolean);
    dag.surface.fields.push(SurfaceField { name: "base_color".into(), ty: Type::Color3, node: gt });
    dag.surface.fields.push(SurfaceField { name: "thin_walled".into(), ty: Type::Boolean, node: or });
    dag.surface.fields.push(SurfaceField { name: "normal".into(), ty: Type::Vector3, node: wn });
    dag.surface.fields.push(SurfaceField { name: "sample".into(), ty: Type::Float, node: n2 });
    dag
}

/// Derivatives feeding an explicit-gradient lookup with constant addressing.
pub fn gradient_sample() -> Dag {
    let mut dag = Dag::new("standard_surface");
    let t = dag.add_texture(TextureDesc {
        file: "a.png".into(),
        colorspace: None,
        address_u: AddressMode::Periodic,
        address_v: AddressMode::Constant,
        filter: FilterMode::Linear,
    });
    let uv = add(&mut dag, NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }), Type::Vector2);
    let dx = add(&mut dag, NodeKind::Op { op: Op::Dpdx, args: vec![uv] }, Type::Vector2);
    let dy = add(&mut dag, NodeKind::Op { op: Op::Dpdy, args: vec![uv] }, Type::Vector2);
    let kind = NodeKind::Sample { texture: t, uv, default: Value::Color3([0.0; 3]), grad: Some([dx, dy]) };
    let c = add(&mut dag, kind, Type::Color3);
    dag.surface.fields.push(SurfaceField { name: "base_color".into(), ty: Type::Color3, node: c });
    dag
}

/// The stub [`stub_calls`] calls: an input and an output named after reserved words.
pub fn stub_decl() -> StubDecl {
    StubDecl {
        name: "unreal_vt_env".into(),
        inputs: vec![("position".into(), Type::Vector3), ("out".into(), Type::Float)],
        outputs: vec![
            ("basecolor".into(), Type::Color3, Value::Color3([0.5, 0.25, 0.125])),
            ("out".into(), Type::Float, Value::Float(0.75)),
            ("uv".into(), Type::Vector2, Value::Vector2([0.25, 0.5])),
        ],
        origin: "ND_unreal_vt_env".into(),
        ..StubDecl::default()
    }
}

/// Host stub calls: three outputs of one call at the world position (one the coordinates of a texture lookup) and
/// a second call at another position, whose output is the opacity.
pub fn stub_calls() -> Dag {
    let mut dag = Dag::new("open_pbr_surface");
    let vt = dag.add_stub(stub_decl());
    let texture = dag.add_texture(TextureDesc {
        file: "a.png".into(),
        colorspace: None,
        address_u: AddressMode::Periodic,
        address_v: AddressMode::Periodic,
        filter: FilterMode::Linear,
    });
    let p = add(&mut dag, NodeKind::Context(ContextRead::Position(Space::World)), Type::Vector3);
    let k = add(&mut dag, NodeKind::Uniform { name: "k".into(), value: Value::Float(2.0) }, Type::Float);
    let call = |output| NodeKind::Stub { stub: vt, args: vec![p, k], output, textures: Vec::new() };
    let color = add(&mut dag, call(0), Type::Color3);
    let rough = add(&mut dag, call(1), Type::Float);
    let uv = add(&mut dag, call(2), Type::Vector2);
    let sample = add(&mut dag, NodeKind::Sample { texture, uv, default: Value::Float(0.0), grad: None }, Type::Float);
    let p2 = add(&mut dag, NodeKind::Op { op: Op::Add, args: vec![p, p] }, Type::Vector3);
    let opacity = add(&mut dag, NodeKind::Stub { stub: vt, args: vec![p2, k], output: 1, textures: Vec::new() }, Type::Float);
    for (name, ty, node) in [
        ("base_color", Type::Color3, color),
        ("specular_roughness", Type::Float, rough),
        ("base_weight", Type::Float, sample),
        ("geometry_opacity", Type::Float, opacity),
    ] {
        dag.surface.fields.push(SurfaceField { name: name.into(), ty, node });
    }
    dag
}

/// An implementation of `stub_decl()`'s nodedef as a function: a texture lookup at texture coordinate 0 tinted by a
/// uniform, an output from both inputs, and texture coordinate 0 itself.
pub fn function() -> Dag {
    let mut dag = Dag::function(stub_decl());
    let texture = dag.add_texture(TextureDesc {
        file: "vt.png".into(),
        colorspace: None,
        address_u: AddressMode::Periodic,
        address_v: AddressMode::Periodic,
        filter: FilterMode::Linear,
    });
    let p = add(&mut dag, NodeKind::Param(0), Type::Vector3);
    let o = add(&mut dag, NodeKind::Param(1), Type::Float);
    let uv = add(&mut dag, NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }), Type::Vector2);
    let tint =
        add(&mut dag, NodeKind::Uniform { name: "tint".into(), value: Value::Color3([1.0, 0.5, 0.25]) }, Type::Color3);
    let sample =
        add(&mut dag, NodeKind::Sample { texture, uv, default: Value::Color3([0.0; 3]), grad: None }, Type::Color3);
    let color = add(&mut dag, NodeKind::Op { op: Op::Multiply, args: vec![sample, tint] }, Type::Color3);
    let length = add(&mut dag, NodeKind::Op { op: Op::Magnitude, args: vec![p] }, Type::Float);
    let out = add(&mut dag, NodeKind::Op { op: Op::Multiply, args: vec![length, o] }, Type::Float);
    for (name, ty, node) in [("basecolor", Type::Color3, color), ("out", Type::Float, out), ("uv", Type::Vector2, uv)] {
        dag.surface.fields.push(SurfaceField { name: name.into(), ty, node });
    }
    dag
}

/// Every color, noise, normal, rotate and hextile op at every result width, so every support library file.
pub fn library_ops() -> Dag {
    let mut dag = Dag::new("m");
    let ctx = |dag: &mut Dag, read: ContextRead| {
        let ty = read.ty();
        add(dag, NodeKind::Context(read), ty)
    };
    let uv = ctx(&mut dag, ContextRead::TexCoord { index: 0, ty: Type::Vector2 });
    let pos = ctx(&mut dag, ContextRead::Position(Space::Object));
    let n = ctx(&mut dag, ContextRead::Normal(Space::World));
    let t = ctx(&mut dag, ContextRead::Tangent(Space::World));
    let b = ctx(&mut dag, ContextRead::Bitangent(Space::World));
    let col = add(&mut dag, NodeKind::Const(Value::Color4([0.2, 0.4, 0.6, 1.0])), Type::Color4);
    let col3 = add(&mut dag, NodeKind::Const(Value::Color3([0.2, 0.4, 0.6])), Type::Color3);
    let amp = add(&mut dag, NodeKind::Uniform { name: "amp".into(), value: Value::Float(1.0) }, Type::Float);
    let oct = add(&mut dag, NodeKind::Uniform { name: "oct".into(), value: Value::Integer(3) }, Type::Integer);
    let style = add(&mut dag, NodeKind::Const(Value::Integer(1)), Type::Integer);
    let mut fields: Vec<(Op, Vec<NodeId>, Type)> = vec![
        (Op::Luminance, vec![col3, col3], Type::Color3),
        (Op::Luminance, vec![col, col3], Type::Color4),
        (Op::RgbToHsv, vec![col], Type::Color4),
        (Op::HsvToRgb, vec![col3], Type::Color3),
        (Op::CellNoise2d, vec![uv], Type::Float),
        (Op::CellNoise3d, vec![pos], Type::Float),
        (Op::NormalMap, vec![col3, amp, n, t, b], Type::Vector3),
        (Op::Rotate2d, vec![uv, amp], Type::Vector2),
        (Op::HextileCoord(1), vec![uv, amp, uv, amp, uv, amp, uv], Type::Vector2),
        (Op::HextileGrad(2), vec![uv, uv, amp, uv, amp, uv], Type::Vector2),
        (Op::HextileWeights, vec![uv, col3, amp], Type::Vector3),
    ];
    for ty in [Type::Float, Type::Vector2, Type::Vector3, Type::Vector4] {
        fields.push((Op::Noise2d, vec![amp, amp, uv], ty));
        fields.push((Op::Noise3d, vec![amp, amp, pos], ty));
        fields.push((Op::Fractal2d, vec![amp, oct, amp, amp, uv], ty));
        fields.push((Op::Fractal3d, vec![amp, oct, amp, amp, pos], ty));
        if ty != Type::Vector4 {
            fields.push((Op::WorleyNoise2d, vec![uv, amp, style], ty));
            fields.push((Op::WorleyNoise3d, vec![pos, amp, style], ty));
        }
    }
    for (i, (op, args, ty)) in fields.into_iter().enumerate() {
        let node = add(&mut dag, NodeKind::Op { op, args }, ty);
        dag.surface.fields.push(SurfaceField { name: format!("f{i}"), ty, node });
    }
    dag
}

const F: Type = Type::Float;
const C: Type = Type::Color3;
const V2: Type = Type::Vector2;
const V3: Type = Type::Vector3;
const B: Type = Type::Boolean;

/// A lobe kind, its closure type, and its inputs with their types.
type LobeInputs = (&'static str, ClosureType, &'static [(&'static str, Type)]);

/// Every lobe kind with its inputs' types, as the pbrlib nodedefs declare them (some left out, so they take
/// their defaults).
const LOBES: &[LobeInputs] = &[
    (
        "oren_nayar_diffuse_bsdf",
        ClosureType::Bsdf,
        &[("weight", F), ("color", C), ("roughness", F), ("normal", V3), ("energy_compensation", B)],
    ),
    ("burley_diffuse_bsdf", ClosureType::Bsdf, &[("weight", F), ("color", C), ("roughness", F), ("normal", V3)]),
    ("translucent_bsdf", ClosureType::Bsdf, &[("weight", F), ("color", C), ("normal", V3)]),
    (
        "subsurface_bsdf",
        ClosureType::Bsdf,
        &[("weight", F), ("color", C), ("radius", C), ("anisotropy", F), ("normal", V3)],
    ),
    (
        "dielectric_bsdf",
        ClosureType::Bsdf,
        &[
            ("weight", F),
            ("tint", C),
            ("ior", F),
            ("roughness", V2),
            ("retroreflective", B),
            ("thinfilm_thickness", F),
            ("thinfilm_ior", F),
            ("normal", V3),
            ("tangent", V3),
        ],
    ),
    (
        "conductor_bsdf",
        ClosureType::Bsdf,
        &[("weight", F), ("ior", C), ("extinction", C), ("roughness", V2), ("normal", V3)],
    ),
    (
        "generalized_schlick_bsdf",
        ClosureType::Bsdf,
        &[
            ("weight", F),
            ("color0", C),
            ("color82", C),
            ("color90", C),
            ("exponent", F),
            ("roughness", V2),
            ("tangent", V3),
        ],
    ),
    ("sheen_bsdf", ClosureType::Bsdf, &[("weight", F), ("color", C), ("roughness", F), ("normal", V3)]),
    ("chiang_hair_bsdf", ClosureType::Bsdf, &[("tint_R", C)]),
    ("uniform_edf", ClosureType::Edf, &[("color", C)]),
    ("conical_edf", ClosureType::Edf, &[("color", C), ("normal", V3), ("inner_angle", F)]),
    ("measured_edf", ClosureType::Edf, &[("color", C)]),
];

fn value(ty: Type) -> Value {
    match ty {
        Type::Float => Value::Float(0.5),
        Type::Color3 => Value::Color3([0.5; 3]),
        Type::Vector2 => Value::Vector2([0.1; 2]),
        Type::Vector3 => Value::Vector3([0.0, 0.0, 1.0]),
        _ => Value::Boolean(true),
    }
}

/// A constant surface field; returns its name.
pub fn surface_field(dag: &mut Dag, name: &str, ty: Type) -> String {
    let node = add(dag, NodeKind::Const(value(ty)), ty);
    dag.surface.fields.push(SurfaceField { name: name.into(), ty, node });
    name.into()
}

/// A closure tree with every lobe kind and every combination: the BSDFs layered, mixed, added and multiplied;
/// the EDFs added, mixed and shaped by a generalized Schlick EDF. Node `c4` is the dielectric (scatter mode RT),
/// `c5` the conductor (some inputs left out), `c7` the sheen (Zeltner), `c8` hair (not evaluated).
pub fn every_lobe() -> Dag {
    let mut dag = Dag::new("surface");
    let mut g = ClosureGraph::default();
    let mut bsdfs = Vec::new();
    let mut edfs = Vec::new();
    for (kind, ty, inputs) in LOBES {
        let id = g.nodes.len();
        let inputs =
            inputs.iter().map(|(n, t)| (n.to_string(), surface_field(&mut dag, &format!("c{id}_{n}"), *t))).collect();
        let settings = match *kind {
            "dielectric_bsdf" => BTreeMap::from([("scatter_mode".to_string(), "RT".to_string())]),
            "sheen_bsdf" => BTreeMap::from([("mode".to_string(), "zeltner".to_string())]),
            _ => BTreeMap::new(),
        };
        let node =
            g.add(ClosureNode::Lobe { kind: kind.to_string(), ty: *ty, inputs, settings, closures: BTreeMap::new() });
        if *ty == ClosureType::Bsdf { bsdfs.push(node) } else { edfs.push(node) }
    }
    let mut top = bsdfs[0];
    for (k, b) in bsdfs[1..].iter().enumerate() {
        top = match k % 4 {
            0 => g.add(ClosureNode::Layer { top: *b, base: top }),
            1 => g.add(ClosureNode::Mix { fg: *b, bg: top, mix: surface_field(&mut dag, &format!("m{k}"), F) }),
            2 => g.add(ClosureNode::Add { in1: *b, in2: top }),
            _ => {
                let scaled =
                    g.add(ClosureNode::Multiply { in1: *b, in2: surface_field(&mut dag, &format!("w{k}"), C) });
                g.add(ClosureNode::Add { in1: scaled, in2: top })
            }
        };
    }
    let sum = g.add(ClosureNode::Add { in1: edfs[0], in2: edfs[1] });
    let sum = g.add(ClosureNode::Mix { fg: sum, bg: edfs[2], mix: surface_field(&mut dag, "edf_mix", F) });
    let schlick = g.add(ClosureNode::Lobe {
        kind: "generalized_schlick_edf".into(),
        ty: ClosureType::Edf,
        inputs: BTreeMap::from([("exponent".to_string(), surface_field(&mut dag, "edf_exponent", F))]),
        settings: BTreeMap::new(),
        closures: BTreeMap::from([("base".to_string(), sum)]),
    });
    g.bsdf = Some(top);
    g.edf = Some(schlick);
    dag.surface.closure = Some(g);
    dag
}

/// A surface with an empty closure tree: it scatters and emits nothing.
pub fn empty_closure() -> Dag {
    let mut dag = Dag::new("surface");
    surface_field(&mut dag, "opacity", F);
    dag.surface.closure = Some(ClosureGraph::default());
    dag
}

/// A tree whose mixes have an empty side: `layer(mix(conductor, empty, m), diffuse)` scatters, `mix(empty, uniform,
/// m)` emits. Node `c1` is the empty BSDF, `c6` the empty EDF.
pub fn mix_with_empty() -> Dag {
    let mut dag = Dag::new("surface");
    let mut g = ClosureGraph::default();
    let lobe = |dag: &mut Dag, g: &mut ClosureGraph, kind: &str, ty: ClosureType, input: &str| {
        let field = surface_field(dag, &format!("c{}_{input}", g.nodes.len()), C);
        g.add(ClosureNode::Lobe {
            kind: kind.into(),
            ty,
            inputs: BTreeMap::from([(input.to_string(), field)]),
            settings: BTreeMap::new(),
            closures: BTreeMap::new(),
        })
    };
    let conductor = lobe(&mut dag, &mut g, "conductor_bsdf", ClosureType::Bsdf, "ior");
    let empty = g.empty(ClosureType::Bsdf);
    let mix = surface_field(&mut dag, "c2_mix", F);
    let top = g.add(ClosureNode::Mix { fg: conductor, bg: empty, mix });
    let diffuse = lobe(&mut dag, &mut g, "oren_nayar_diffuse_bsdf", ClosureType::Bsdf, "color");
    g.bsdf = Some(g.add(ClosureNode::Layer { top, base: diffuse }));
    let uniform = lobe(&mut dag, &mut g, "uniform_edf", ClosureType::Edf, "color");
    let empty = g.empty(ClosureType::Edf);
    let mix = surface_field(&mut dag, "c7_mix", F);
    g.edf = Some(g.add(ClosureNode::Mix { fg: empty, bg: uniform, mix }));
    dag.surface.closure = Some(g);
    dag
}

/// Every fixture with a name, for back ends that compile them all.
pub fn all() -> Vec<(&'static str, Dag)> {
    vec![
        ("everything", everything()),
        ("gradient_sample", gradient_sample()),
        ("library_ops", library_ops()),
        ("every_lobe", every_lobe()),
        ("empty_closure", empty_closure()),
        ("mix_with_empty", mix_with_empty()),
        ("stub_calls", stub_calls()),
    ]
}

/// Definitions of every host function the reflection lists, for a back end's tests to compile the code whole:
/// reads return zero, transforms return their argument, stubs their defaults.
pub fn host_stubs(reflection: &Reflection) -> Vec<crate::shader::Item> {
    use crate::shader::material::values::{cast, literal};
    use crate::shader::{Expr, Item, Stmt, Ty};
    crate::shader::material::host_functions(reflection)
        .into_iter()
        .map(|mut f| {
            let stub = reflection.stubs.iter().find(|s| s.function == f.name);
            let value = match (stub, f.params.first()) {
                (Some(stub), _) => Expr::construct(
                    f.ret.clone(),
                    stub.outputs
                        .iter()
                        .map(|o| cast(literal(o.default.as_ref().expect("an output has a default")), &Ty::of(o.ty)))
                        .collect(),
                ),
                (None, Some((name, ty))) => Expr::name(name.clone(), ty.clone()),
                (None, None) if f.ret.is_scalar() => zero_scalar(&f.ret),
                (None, None) => Expr::construct(f.ret.clone(), vec![Expr::f32(0.0)]),
            };
            f.body = vec![Stmt::Return(Some(value))];
            Item::Function(f)
        })
        .collect()
}

fn zero_scalar(ty: &crate::shader::Ty) -> crate::shader::Expr {
    use crate::shader::{Expr, Scalar, Ty};
    match ty {
        Ty::Scalar(Scalar::Bool) => Expr::bool(false),
        Ty::Scalar(Scalar::I32) => Expr::i32(0),
        Ty::Scalar(Scalar::U32) => Expr::u32(0),
        _ => Expr::f32(0.0),
    }
}

/// [`host_stubs`] of a material and of the functions compiled beside it (`compile_with_functions`), each function
/// once: a stub with a function of its nodedef among `functions` returns that function's result at its arguments.
pub fn host_stubs_with_functions(reflection: &Reflection, functions: &[Reflection]) -> Vec<crate::shader::Item> {
    use crate::shader::{Expr, Item, Stmt, Ty};
    let mut out: Vec<Item> = Vec::new();
    for r in std::iter::once(reflection).chain(functions) {
        for mut item in host_stubs(r) {
            let Item::Function(f) = &mut item else { continue };
            if out.iter().any(|i| matches!(i, Item::Function(g) if g.name == f.name)) {
                continue;
            }
            let stub = r.stubs.iter().find(|s| s.function == f.name);
            let implementation =
                functions.iter().filter_map(|r| r.function.as_ref()).find(|i| stub.is_some_and(|s| s.name == i.name));
            if let Some(implementation) = implementation {
                let args = f.params.iter().map(|(name, ty)| Expr::name(name.clone(), ty.clone())).collect();
                let call =
                    Expr::call(implementation.function.clone(), args, Ty::Struct(implementation.struct_name.clone()));
                f.body = vec![Stmt::Return(Some(call))];
            }
            out.push(item);
        }
    }
    out
}

/// [`host_stubs_with_functions`] printed in a back end's syntax.
pub fn host_stub_text_with_functions<S: crate::shader::print::Syntax>(
    syntax: &S,
    reflection: &Reflection,
    functions: &[Reflection],
) -> String {
    let printer = crate::shader::print::Printer::new(syntax);
    let empty = crate::shader::Module::default();
    host_stubs_with_functions(reflection, functions).iter().map(|s| printer.item(s, &empty)).collect()
}

/// The definitions of [`host_stubs`] printed in a back end's syntax.
pub fn host_stub_text<S: crate::shader::print::Syntax>(syntax: &S, reflection: &Reflection) -> String {
    let printer = crate::shader::print::Printer::new(syntax);
    let empty = crate::shader::Module::default();
    host_stubs(reflection).iter().map(|s| printer.item(s, &empty)).collect()
}

/// Runs an external compiler on `text`, written to `<temp>/shadewire-check/<file>` (`args`, then the file, then
/// `extra` after it): `Ok(false)` when the tool is not installed (see [`tool`]), the tool's output and the
/// numbered text when it fails.
pub fn run_tool(name: &str, file: &str, text: &str, args: &[&str], extra: &[&str]) -> Result<bool, String> {
    let Some(exe) = tool(name) else {
        return Ok(false);
    };
    let dir = std::env::temp_dir().join("shadewire-check");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(file);
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    let out = std::process::Command::new(exe)
        .args(args)
        .arg(&path)
        .args(extra.iter().map(|a| a.replace("{dir}", &dir.to_string_lossy())))
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(true);
    }
    let numbered: Vec<String> = text.lines().enumerate().map(|(i, l)| format!("{:4} {l}", i + 1)).collect();
    Err(format!(
        "{name} {args:?}:\n{}{}\n\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
        numbered.join("\n")
    ))
}

/// An external compiler for a back end's tests: `$SHADEWIRE_<NAME>` (the name upper-cased), else on PATH, else in
/// the Vulkan SDK's `Bin`. `None` when absent, and the test skips; with `SHADEWIRE_REQUIRE_TOOLS` set a missing
/// tool panics instead.
pub fn tool(name: &str) -> Option<std::path::PathBuf> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let env_name = format!("SHADEWIRE_{}", name.to_uppercase());
    let found = std::env::var_os(&env_name)
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path).map(|d| d.join(&exe)).find(|p| p.is_file())
        })
        .or_else(|| {
            let sdk = std::env::var_os("VULKAN_SDK")?;
            let p = std::path::PathBuf::from(sdk).join("Bin").join(&exe);
            p.is_file().then_some(p)
        });
    if found.is_none() && std::env::var_os("SHADEWIRE_REQUIRE_TOOLS").is_some() {
        panic!("{name} not found (set {env_name}, PATH or VULKAN_SDK)");
    }
    found
}
