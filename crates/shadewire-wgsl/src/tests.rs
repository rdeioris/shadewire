//! The WGSL back end over the shared fixtures: every generated module validates in naga, with the stage rules of
//! a fragment shader.

use shadewire::shader::fixtures::{self, add, reflection};
use shadewire::*;

use crate::validate::{check, naga};
use crate::{MaterialOptions, emit};

fn wgsl(dag: &Dag) -> (String, Reflection) {
    let r = reflection(dag);
    (emit(dag, &r, &MaterialOptions::default()), r)
}

#[test]
fn every_fixture_validates() {
    for (name, dag) in fixtures::all() {
        let (text, r) = wgsl(&dag);
        assert!(!text.contains("fn shadewire_host_"), "{name}: host functions are the host's");
        check(&text, &r).unwrap();
    }
}

#[test]
fn without_implicit_derivatives_every_fixture_validates() {
    let options = MaterialOptions { implicit_derivatives: false, ..MaterialOptions::default() };
    for (name, dag) in fixtures::all() {
        let r = reflection(&dag);
        let text = emit(&dag, &r, &options);
        assert!(!text.contains("textureSample(") && !text.contains("dpdx"), "{name}: {text}");
        check(&text, &r).unwrap();
    }
}

/// Host derivatives: reflection with the derivative reads, then the module.
fn host_wgsl(dag: &Dag) -> (String, Reflection) {
    let mut r = reflection(dag);
    shadewire::shader::material::derivative::reflect(dag, &mut r);
    let options = MaterialOptions { host_derivatives: true, ..MaterialOptions::default() };
    (emit(dag, &r, &options), r)
}

#[test]
fn with_host_derivatives_every_fixture_validates() {
    for (name, dag) in fixtures::all() {
        let (text, r) = host_wgsl(&dag);
        assert!(
            !text.contains("textureSample(") && !text.contains("dpdx(") && !text.contains("dpdy("),
            "{name}: {text}"
        );
        check(&text, &r).unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
    }
}

#[test]
fn host_derivatives_carry_a_scaled_uv_to_its_sample() {
    // uv × 4 sampled: the gradients are the uv's derivatives times 4, the V flipped.
    let mut dag = Dag::new("open_pbr_surface");
    let t = dag.add_texture(TextureDesc {
        file: "a.png".into(),
        colorspace: None,
        address_u: AddressMode::Periodic,
        address_v: AddressMode::Periodic,
        filter: FilterMode::Linear,
    });
    let uv = add(&mut dag, NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }), Type::Vector2);
    let four = add(&mut dag, NodeKind::Const(Value::Float(4.0)), Type::Float);
    let scaled = add(&mut dag, NodeKind::Op { op: Op::Multiply, args: vec![uv, four] }, Type::Vector2);
    let c = add(
        &mut dag,
        NodeKind::Sample { texture: t, uv: scaled, default: Value::Color3([0.0; 3]), grad: None },
        Type::Color3,
    );
    dag.surface.fields.push(SurfaceField { name: "base_color".into(), ty: Type::Color3, node: c });
    let (text, r) = host_wgsl(&dag);
    assert_eq!(r.context.derivatives, vec![ContextEntry { name: "texcoord_0".into(), ty: Type::Vector2 }]);
    let expected_lets = "\
    let n0: vec2<f32> = shadewire_host_texcoord_0();
    let n0_dx: vec2<f32> = shadewire_host_texcoord_0_dx();
    let n0_dy: vec2<f32> = shadewire_host_texcoord_0_dy();
    let n1: f32 = 4.0;
    let n2: vec2<f32> = n0 * vec2<f32>(n1);
    let n2_dx: vec2<f32> = n0_dx * vec2<f32>(n1) + n0 * vec2<f32>(0.0);
    let n2_dy: vec2<f32> = n0_dy * vec2<f32>(n1) + n0 * vec2<f32>(0.0);
";
    assert!(text.contains(expected_lets), "{text}");
    assert!(text.contains("textureSampleGrad(shadewire_t0, shadewire_s0, vec2<f32>(n2.x, 1.0 - n2.y), vec2<f32>(n2_dx.x, -n2_dx.y), vec2<f32>(n2_dy.x, -n2_dy.y))"), "{text}");
    check(&text, &r).unwrap();
}

#[test]
fn a_small_module_reads_as_written() {
    let mut dag = Dag::new("open_pbr_surface");
    let fg =
        add(&mut dag, NodeKind::Uniform { name: "tint".into(), value: Value::Color3([1.0, 0.5, 0.25]) }, Type::Color3);
    let bg = add(&mut dag, NodeKind::Const(Value::Color3([0.0, 0.0, 1.0])), Type::Color3);
    add(&mut dag, NodeKind::Const(Value::Float(9.0)), Type::Float);
    let uv = add(&mut dag, NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }), Type::Vector2);
    let x = add(&mut dag, NodeKind::Op { op: Op::Extract(0), args: vec![uv] }, Type::Float);
    let mix = add(&mut dag, NodeKind::Op { op: Op::Mix, args: vec![fg, bg, x] }, Type::Color3);
    dag.surface.fields.push(SurfaceField { name: "base_color".into(), ty: Type::Color3, node: mix });
    dag.surface.fields.push(SurfaceField { name: "base_weight".into(), ty: Type::Float, node: x });
    let (text, r) = wgsl(&dag);
    let expected = "\
struct OpenPbrSurface {
    base_color: vec3<f32>,
    base_weight: f32,
}

struct MaterialUniforms {
    tint: vec3<f32>,
}

@group(0) @binding(0) var<uniform> shadewire_u: MaterialUniforms;

fn shadewire_eval_surface() -> OpenPbrSurface {
    let n0: vec3<f32> = shadewire_u.tint;
    let n1: vec3<f32> = vec3<f32>(0.0, 0.0, 1.0);
    let n3: vec2<f32> = shadewire_host_texcoord_0();
    let n4: f32 = n3[0i];
    let n5: vec3<f32> = n1 + (n0 - n1) * n4;
    return OpenPbrSurface(n5, n4);
}

fn shadewire_eval_opacity() -> f32 {
    let n0: f32 = 1.0;
    return n0;
}

fn shadewire_eval_coverage() -> f32 {
    let n0: f32 = 1.0;
    return n0;
}
";
    assert_eq!(text, expected);
    check(&text, &r).unwrap();
}

#[test]
fn uniforms_reads_and_samples() {
    let (text, _) = wgsl(&fixtures::everything());
    assert!(text.contains("let n3: bool = shadewire_u.flag != 0u;"), "{text}");
    assert!(text.contains("shadewire_host_geomprop_my_prop()"), "{text}");
    assert!(text.contains("normalize(shadewire_host_transform_normal_object_to_world(n6))"), "{text}");
    assert!(
        text.contains("select(textureSample(shadewire_t1, shadewire_s1, vec2<f32>(n0.x, 1.0 - n0.y)).x, 1.0, ((n0.x < 0.0) || (n0.x > 1.0)) || ((n0.y < 0.0) || (n0.y > 1.0)))"),
        "{text}"
    );
    // A field named after a keyword of another language keeps one name everywhere.
    assert!(text.contains("    sample_: f32,"), "{text}");
}

#[test]
fn gradient_samples_flip_their_v() {
    let (text, _) = wgsl(&fixtures::gradient_sample());
    assert!(
        text.contains("textureSampleGrad(shadewire_t0, shadewire_s0, vec2<f32>(n0.x, 1.0 - n0.y), vec2<f32>(n1.x, -n1.y), vec2<f32>(n2.x, -n2.y))"),
        "{text}"
    );
}

#[test]
fn library_functions_come_once_before_the_entry() {
    let (text, _) = wgsl(&fixtures::library_ops());
    assert_eq!(text.matches("fn shadewire_worley_noise_vec3_3d(").count(), 1, "{text}");
    let entry = text.find("fn shadewire_eval_surface").expect("entry");
    assert!(text.find("fn shadewire_worley_noise_vec3_3d").expect("worley") < entry, "{text}");
    // Library comments survive.
    assert!(text.contains("// mx_bjfinal (Rust bjfinal)"), "{text}");
}

#[test]
fn closure_functions_call_the_lobes() {
    let (text, _) = wgsl(&fixtures::every_lobe());
    for f in [
        "fn shadewire_eval_bsdf(",
        "fn shadewire_eval_albedo(",
        "fn shadewire_eval_emission(",
        "fn shadewire_eval_ambient(",
        "fn shadewire_mx_fresnel_airy(",
    ] {
        assert!(text.contains(f), "{f} missing: {text}");
    }
    assert!(
        text.contains("let c4: ShadewireBsdf = shadewire_dielectric_bsdf_light(to_light, to_viewer, surface.c4_weight, surface.c4_tint, surface.c4_ior"),
        "{text}"
    );
    assert!(text.contains("surface.c4_tangent, 2i);"), "scatter_mode RT is 2: {text}");
    assert!(
        text.contains("let c7: ShadewireBsdf = shadewire_sheen_bsdf_albedo(to_viewer, surface.c7_weight, surface.c7_color, surface.c7_roughness, surface.c7_normal, 1i);"),
        "{text}"
    );
    assert!(
        text.contains("let c8: ShadewireBsdf = shadewire_bsdf_none();  // chiang_hair_bsdf: not evaluated"),
        "{text}"
    );
    // An input the material leaves out takes the nodedef default.
    assert!(
        text.contains("shadewire_conductor_bsdf_light(to_light, to_viewer, surface.c5_weight, surface.c5_ior, surface.c5_extinction, surface.c5_roughness, false, 0.0, 1.5, surface.c5_normal, vec3<f32>(0.0))"),
        "{text}"
    );
    assert!(
        text.contains("shadewire_generalized_schlick_edf(to_viewer, shading_normal, vec3<f32>(1.0), vec3<f32>(1.0), surface.edf_exponent, c"),
        "{text}"
    );
    let root = fixtures::every_lobe().surface.closure.unwrap().bsdf.unwrap();
    let albedo = text.split("fn shadewire_eval_albedo").nth(1).unwrap();
    assert!(albedo.contains(&format!("return c{root}.response;")), "{albedo}");
}

#[test]
fn an_empty_tree_scatters_and_emits_nothing() {
    let (text, _) = wgsl(&fixtures::empty_closure());
    assert!(text.contains("return shadewire_bsdf_none();"), "{text}");
    assert!(text.contains("return shadewire_bsdf_none().response;"), "{text}");
    assert!(text.contains("return vec3<f32>(0.0);"), "{text}");
}

#[test]
fn an_empty_side_of_a_mix_scatters_and_emits_nothing() {
    let (text, _) = wgsl(&fixtures::mix_with_empty());
    assert!(text.contains("let c1: ShadewireBsdf = shadewire_bsdf_none();"), "{text}");
    assert!(text.contains("let c2: ShadewireBsdf = shadewire_mix_bsdf(c0, c1, surface.c2_mix);"), "{text}");
    assert!(text.contains("let c6: vec3<f32> = vec3<f32>(0.0);"), "{text}");
    assert!(text.contains("let d1: vec3<f32> = vec3<f32>(0.0);"), "{text}");
}

#[test]
fn no_closure_tree_no_closure_code() {
    let mut dag = Dag::new("gltf_pbr");
    fixtures::surface_field(&mut dag, "base_color", Type::Color3);
    let (text, _) = wgsl(&dag);
    assert!(!text.contains("ShadewireBsdf"), "{text}");
}

/// The fragment entry `validates` appends makes naga check stage rules on everything `shadewire_eval_surface`
/// reaches: a compute-only builtin is refused.
#[test]
#[should_panic(expected = "Stage")]
fn validates_checks_the_fragment_stage() {
    let dag = Dag::new("m");
    let text =
        "struct M { x: f32 }\nfn shadewire_eval_surface() -> M {\n    workgroupBarrier();\n    return M(1.0);\n}\n";
    check(text, &reflection(&dag)).map_err(|e| panic!("{e}")).unwrap();
}

#[test]
fn naga_validates_accepts_a_plain_function() {
    naga("fn f() -> f32 { return 1.0; }").unwrap();
}

#[test]
fn a_stub_is_declared_once_and_called_once_per_argument_list() {
    let dag = fixtures::stub_calls();
    let compiled =
        crate::compile(&dag, &SourceInfo { source: "t".into(), mtlx_version: "1.39".into() }, &Default::default())
            .unwrap();
    let (text, r) = (&compiled.code, &compiled.reflection);
    // WGSL cannot declare a function without its body: the host defines it in the module, as its other functions.
    assert!(!text.contains("fn shadewire_stub_"), "{text}");
    assert_eq!(text.matches("struct unreal_vt_env_out {").count(), 1, "{text}");
    assert!(
        text.contains("struct unreal_vt_env_out {\n    basecolor: vec3<f32>,\n    out_: f32,\n    uv: vec2<f32>,\n}"),
        "{text}"
    );
    let surface = text.split("fn shadewire_eval_surface()").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert_eq!(surface.matches("shadewire_stub_unreal_vt_env(").count(), 2, "two argument lists:\n{text}");
    let opacity = text.split("fn shadewire_eval_opacity()").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert_eq!(opacity.matches("shadewire_stub_unreal_vt_env(").count(), 1, "{text}");
    check(text, r).unwrap();
    let opacity_code = compiled.opacity_code.as_deref().unwrap();
    assert_eq!(opacity_code.matches("struct unreal_vt_env_out {").count(), 1, "{opacity_code}");
    crate::validate::check_opacity(opacity_code, r).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_function_compiles_alone_and_beside_a_material_whose_stub_calls_it() {
    use shadewire::shader::fixtures::{host_stub_text, host_stub_text_with_functions};
    let source = SourceInfo { source: "t".into(), mtlx_version: "1.39".into() };
    let alone = crate::compile(&fixtures::function(), &source, &Default::default()).unwrap();
    let code = &alone.code;
    assert!(
        code.contains("fn shadewire_fn_unreal_vt_env(position: vec3<f32>, out_: f32) -> unreal_vt_env_out {"),
        "{code}"
    );
    assert!(code.contains("var<uniform> shadewire_fn_unreal_vt_env_u: shadewire_fn_unreal_vt_env_Uniforms;"), "{code}");
    assert!(!code.contains("shadewire_eval_"), "{code}");
    assert!(alone.opacity_code.is_none());
    let hosts = host_stub_text(&crate::Wgsl, &alone.reflection);
    naga(&format!(
        "{hosts}\n{code}\n@fragment\nfn main() -> @location(0) vec4<f32> {{\n    \
         let r = shadewire_fn_unreal_vt_env(vec3<f32>(1.0, 2.0, 3.0), 0.5);\n    return vec4<f32>(r.basecolor, r.out_);\n}}\n"
    ))
    .unwrap_or_else(|e| panic!("{e}"));

    let both =
        crate::compile_with_functions(&fixtures::stub_calls(), &[fixtures::function()], &source, &Default::default())
            .unwrap();
    let code = &both.code;
    assert_eq!(code.matches("struct unreal_vt_env_out {").count(), 1, "{code}");
    let hosts = host_stub_text_with_functions(&crate::Wgsl, &both.reflection, &both.functions);
    assert!(hosts.contains("return shadewire_fn_unreal_vt_env(position, out_);"), "{hosts}");
    naga(&format!(
        "{hosts}\n{code}\n@fragment\nfn main() -> @location(0) vec4<f32> {{\n    \
         _ = shadewire_eval_surface();\n    return vec4<f32>(shadewire_eval_opacity());\n}}\n"
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    let opacity = both.opacity_code.as_deref().unwrap();
    assert!(opacity.contains("fn shadewire_fn_unreal_vt_env("), "{opacity}");
    naga(&format!(
        "{hosts}\n{opacity}\n@fragment\nfn main() -> @location(0) vec4<f32> {{\n    \
         return vec4<f32>(shadewire_eval_opacity(), shadewire_eval_coverage(), 0.0, 1.0);\n}}\n"
    ))
    .unwrap_or_else(|e| panic!("{e}"));
}
