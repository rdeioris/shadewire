//! The HLSL back end over the shared fixtures: each library compiles in dxc as a library (its host functions
//! external), and completed with stub host functions and an entry point as a pixel shader, as HLSL 2018 and 2021.

use shadewire::shader::fixtures::{self, reflection};
use shadewire::shader::material::{MaterialOptions, material};

use super::*;

#[test]
fn every_fixture_compiles() {
    for (name, dag) in fixtures::all() {
        let r = reflection(&dag);
        for implicit_derivatives in [true, false] {
            let options = MaterialOptions { implicit_derivatives, ..MaterialOptions::default() };
            let module = material(&dag, &r, &options);
            let tag = format!("{name}_{implicit_derivatives}");
            if !crate::validate::check(&tag, &print(&module), &r).unwrap_or_else(|e| panic!("{tag}:\n{e}")) {
                eprintln!("dxc not found: {tag} not compiled");
            }
        }
    }
}

#[test]
fn resources_and_padding() {
    let dag = fixtures::library_ops();
    let r = reflection(&dag);
    let text = print(&material(&dag, &r, &MaterialOptions::default()));
    assert!(text.contains("ConstantBuffer<MaterialUniforms> shadewire_u : register(b0, space0);"), "{text}");
    // Padded to the reflected block size.
    assert!(
        text.contains("struct MaterialUniforms {\n    float amp;\n    int oct;\n    uint shadewire_pad0;\n    uint shadewire_pad1;\n};"),
        "{text}"
    );
    let dag = fixtures::everything();
    let r = reflection(&dag);
    let text = print(&material(&dag, &r, &MaterialOptions::default()));
    assert!(text.contains("Texture2D<float4> shadewire_t0 : register(t1, space0);"), "{text}");
    assert!(text.contains("SamplerState shadewire_s0 : register(s2, space0);"), "{text}");
    assert!(text.contains(".Sample(shadewire_s0, float2(n0.x, 1.0 - n0.y)).xyz"), "{text}");
    assert_eq!(hlsl_type(Type::Color3), "float3");
}

/// What Sandtable compiles with, the derivatives set by the caller.
fn sandtable_options(implicit_derivatives: bool, host_derivatives: bool) -> CompileOptions {
    CompileOptions {
        group: 0,
        first_binding: 0,
        reserve_uniform_binding: false,
        flip_v: true,
        optimize: true,
        implicit_derivatives,
        host_derivatives,
        explicit_bindings: false,
    }
}

fn compile_fixture(dag: &shadewire::Dag, options: &CompileOptions) -> Compiled {
    let info = SourceInfo { source: "t".into(), mtlx_version: "1.39".into() };
    compile(dag, &info, options).unwrap()
}

/// Whether dxc ran: with `SHADEWIRE_REQUIRE_TOOLS` set a missing dxc panics, and the count is printed.
fn assert_validated(tag: &str, ran: Result<bool, String>) {
    match ran.unwrap_or_else(|e| panic!("{tag}:\n{e}")) {
        true => eprintln!("dxc validated: {tag}"),
        false => eprintln!("dxc not found: {tag} not compiled"),
    }
}

#[test]
fn with_host_derivatives_every_fixture_validates() {
    // The host derivatives replace the implicit ones whatever `implicit_derivatives` says: no `ddx`, `ddy` or
    // implicit-gradient `Sample` is left, so the code also runs in a compute shader.
    for (name, dag) in fixtures::all() {
        for implicit_derivatives in [true, false] {
            let c = compile_fixture(&dag, &sandtable_options(implicit_derivatives, true));
            let tag = format!("{name}_host_{implicit_derivatives}");
            assert!(
                !c.code.contains("ddx(") && !c.code.contains("ddy(") && !c.code.contains(".Sample("),
                "{tag}: {}",
                c.code
            );
            assert!(!c.code.contains("register("), "{tag}: {}", c.code);
            assert_validated(&tag, crate::validate::check_with_compute(&tag, &c.code, &c.reflection));
        }
    }
}

#[test]
fn without_implicit_derivatives_every_fixture_validates_as_compute() {
    for (name, dag) in fixtures::all() {
        let c = compile_fixture(&dag, &sandtable_options(false, false));
        let tag = format!("{name}_noimplicit");
        assert!(
            !c.code.contains("ddx(") && !c.code.contains("ddy(") && !c.code.contains(".Sample("),
            "{tag}: {}",
            c.code
        );
        assert_validated(&tag, crate::validate::check_with_compute(&tag, &c.code, &c.reflection));
    }
}

#[test]
fn implicit_derivatives_are_what_the_other_variants_leave_out() {
    // dxc accepts `ddx` and `Sample` in cs_6_6 (derivatives there come from the thread group's quads), so the
    // compute check cannot show their absence: the text assertions of the other tests do, and this one that the
    // sampling fixture does use them when asked, so those assertions have something to catch.
    let c = compile_fixture(&fixtures::gradient_sample(), &sandtable_options(true, false));
    assert!(c.code.contains(".Sample(") || c.code.contains("ddx("), "{}", c.code);
    assert_validated(
        "gradient_sample_implicit",
        crate::validate::check("gradient_sample_implicit", &c.code, &c.reflection),
    );
}

#[test]
fn host_derivatives_carry_a_scaled_uv_to_its_sample() {
    use shadewire::shader::fixtures::add;
    use shadewire::*;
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
    let c = compile_fixture(&dag, &sandtable_options(true, true));
    assert_eq!(c.reflection.context.derivatives, vec![ContextEntry { name: "texcoord_0".into(), ty: Type::Vector2 }]);
    let text = &c.code;
    assert!(text.contains("float2 n0 = shadewire_host_texcoord_0();"), "{text}");
    assert!(text.contains("n0_dx = shadewire_host_texcoord_0_dx();"), "{text}");
    assert!(text.contains("n0_dy = shadewire_host_texcoord_0_dy();"), "{text}");
    assert!(
        text.contains(
            ".SampleGrad(shadewire_s0, float2(n2.x, 1.0 - n2.y), float2(n2_dx.x, -n2_dx.y), float2(n2_dy.x, -n2_dy.y))"
        ),
        "{text}"
    );
    assert!(text.contains("Texture2D<float4> shadewire_t0;") && text.contains("SamplerState shadewire_s0;"), "{text}");
    assert!(!text.contains("register("), "{text}");
    assert_validated("scaled_uv_host", crate::validate::check_with_compute("scaled_uv_host", text, &c.reflection));
}

#[test]
fn without_explicit_bindings_no_register_is_printed() {
    // Sandtable's options, the derivatives as its visibility buffer shades: every resource is bare, whatever
    // the fixture, and still validates as pixel and compute shader (the registers left to dxc).
    for (name, dag) in fixtures::all() {
        let c = compile_fixture(&dag, &sandtable_options(true, true));
        let tag = format!("{name}_bare");
        assert!(!c.code.contains("register(") && !c.code.contains(", space"), "{tag}: {}", c.code);
        assert_validated(&tag, crate::validate::check_with_compute(&tag, &c.code, &c.reflection));
    }
    let c = compile_fixture(&fixtures::everything(), &sandtable_options(true, true));
    assert!(c.code.contains("ConstantBuffer<MaterialUniforms> shadewire_u;"), "{}", c.code);
    assert!(c.code.contains("Texture2D<float4> shadewire_t0;"), "{}", c.code);
    assert!(c.code.contains("SamplerState shadewire_s0;"), "{}", c.code);
}

#[test]
fn explicit_bindings_only_change_the_printed_registers() {
    // On (the default), the text is as before; off, the same text with the annotations gone, and the reflection,
    // names and numbers alike, is the same.
    let dag = fixtures::everything();
    let on = CompileOptions { explicit_bindings: true, ..sandtable_options(true, false) };
    let off = sandtable_options(true, false);
    let (a, b) = (compile_fixture(&dag, &on), compile_fixture(&dag, &off));
    assert!(a.code.contains("register(b0, space0)") && a.code.contains("register(t1, space0)"), "{}", a.code);
    let stripped: Vec<String> = a
        .code
        .lines()
        .map(|l| match l.find(" : register(") {
            Some(i) => format!("{};", &l[..i]),
            None => l.to_string(),
        })
        .collect();
    assert_eq!(stripped.join("\n"), b.code.trim_end_matches('\n'));
    assert_eq!(format!("{:?}", a.reflection), format!("{:?}", b.reflection));
    assert!(CompileOptions::default().explicit_bindings);
}

#[test]
fn a_zero_layer_weight_skips_its_samples() {
    use shadewire::shader::fixtures::add;
    use shadewire::*;
    // Two layers, each a texture times its weight, and a texture both use: only that one is always sampled.
    let mut dag = Dag::new("open_pbr_surface");
    let uv = add(&mut dag, NodeKind::Context(ContextRead::TexCoord { index: 0, ty: Type::Vector2 }), Type::Vector2);
    let sampled = |dag: &mut Dag, file: &str| {
        let texture = dag.add_texture(TextureDesc {
            file: file.into(),
            colorspace: None,
            address_u: AddressMode::Periodic,
            address_v: AddressMode::Periodic,
            filter: FilterMode::Linear,
        });
        add(dag, NodeKind::Sample { texture, uv, default: Value::Color3([0.0; 3]), grad: None }, Type::Color3)
    };
    let shared = sampled(&mut dag, "shared.png");
    let mut layers = Vec::new();
    for name in ["a", "b"] {
        let read = ContextRead::GeomProp { name: name.into(), ty: Type::Float };
        let weight = add(&mut dag, NodeKind::Context(read), Type::Float);
        let splat = add(&mut dag, NodeKind::Op { op: Op::Convert, args: vec![weight] }, Type::Color3);
        let own = sampled(&mut dag, &format!("{name}.png"));
        let mixed = add(&mut dag, NodeKind::Op { op: Op::Add, args: vec![own, shared] }, Type::Color3);
        layers.push(add(&mut dag, NodeKind::Op { op: Op::Multiply, args: vec![mixed, splat] }, Type::Color3));
    }
    let sum = add(&mut dag, NodeKind::Op { op: Op::Add, args: layers }, Type::Color3);
    dag.surface.fields.push(SurfaceField { name: "base_color".into(), ty: Type::Color3, node: sum });

    let gated = compile_fixture(&dag, &sandtable_options(false, true));
    let body = &gated.code[gated.code.find("shadewire_eval_surface() {").unwrap()..];
    let body = &body[..body.find("\n}").unwrap()];
    assert_eq!(body.matches("!= 0.0) {").count(), 2, "{body}");
    let first = body.find("if (").unwrap();
    assert_eq!(body[..first].matches("SampleGrad(").count(), 1, "{body}");
    assert_eq!(body.matches("SampleGrad(").count(), 3, "{body}");
    assert_validated("gates", crate::validate::check_with_compute("gates", &gated.code, &gated.reflection));
    // Implicit derivatives do not survive a branch.
    let plain = compile_fixture(&dag, &sandtable_options(true, false));
    assert!(!plain.code.contains("!= 0.0) {"), "{}", plain.code);
}

#[test]
fn a_stub_is_declared_once_and_called_once_per_argument_list() {
    let dag = fixtures::stub_calls();
    let source = shadewire::SourceInfo { source: "t".into(), mtlx_version: "1.39".into() };
    let compiled = compile(&dag, &source, &CompileOptions::default()).unwrap();
    let text = &compiled.code;
    assert_eq!(text.matches("struct unreal_vt_env_out {").count(), 1, "{text}");
    assert_eq!(
        text.matches("unreal_vt_env_out shadewire_stub_unreal_vt_env(float3 position, float out_);\n").count(),
        1,
        "{text}"
    );
    let surface = text.split("shadewire_eval_surface() {").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert_eq!(surface.matches("= shadewire_stub_unreal_vt_env(").count(), 2, "two argument lists:\n{text}");
    let opacity = compiled.opacity_code.as_deref().unwrap();
    assert_eq!(opacity.matches("struct unreal_vt_env_out {").count(), 1, "{opacity}");
    assert_eq!(opacity.matches("unreal_vt_env_out shadewire_stub_unreal_vt_env(").count(), 1, "{opacity}");
    // The opacity module alone, with the host's definitions and a pixel shader reading both its entry points.
    let stubs = fixtures::host_stub_text(&crate::Hlsl::default(), &compiled.reflection);
    let whole = format!(
        "{opacity}{stubs}\nfloat4 main() : SV_Target {{\n    \
         return float4(shadewire_eval_opacity(), shadewire_eval_coverage(), 0.0, 1.0);\n}}\n"
    );
    let args = ["-T", "ps_6_0", "-E", "main", "-HV", "2021"];
    let ran =
        fixtures::run_tool("dxc", "stub_calls_opacity.hlsl", &whole, &args, &["-Fo", "{dir}/stub_calls_opacity.dxil"]);
    assert_validated("stub_calls_opacity", ran);
}

#[test]
fn a_function_compiles_alone_and_beside_a_material_whose_stub_calls_it() {
    use fixtures::{host_stub_text, host_stub_text_with_functions};
    let source = shadewire::SourceInfo { source: "t".into(), mtlx_version: "1.39".into() };
    let alone = compile(&fixtures::function(), &source, &CompileOptions::default()).unwrap();
    let code = &alone.code;
    assert!(code.contains("unreal_vt_env_out shadewire_fn_unreal_vt_env(float3 position, float out_) {"), "{code}");
    let hosts = host_stub_text(&crate::Hlsl::default(), &alone.reflection);
    let whole = format!(
        "{code}{hosts}\nfloat4 main() : SV_Target {{\n    \
         unreal_vt_env_out r = shadewire_fn_unreal_vt_env(float3(1.0, 2.0, 3.0), 0.5);\n    \
         return float4(r.basecolor, r.out_);\n}}\n"
    );
    let args = ["-T", "ps_6_0", "-E", "main", "-HV", "2021"];
    let ran = fixtures::run_tool("dxc", "function_alone.hlsl", &whole, &args, &["-Fo", "{dir}/function_alone.dxil"]);
    assert_validated("function_alone", ran);

    let functions = [fixtures::function()];
    let both = crate::compile_with_functions(&fixtures::stub_calls(), &functions, &source, &CompileOptions::default())
        .unwrap();
    let code = &both.code;
    assert_eq!(code.matches("struct unreal_vt_env_out {").count(), 1, "{code}");
    let hosts = host_stub_text_with_functions(&crate::Hlsl::default(), &both.reflection, &both.functions);
    assert!(hosts.contains("return shadewire_fn_unreal_vt_env(position, out_);"), "{hosts}");
    let whole = format!(
        "{code}{hosts}\nfloat4 main() : SV_Target {{\n    OpenPbrSurface s = shadewire_eval_surface();\n    \
         return float4(s.base_color, shadewire_eval_opacity());\n}}\n"
    );
    let ran = fixtures::run_tool("dxc", "function_beside.hlsl", &whole, &args, &["-Fo", "{dir}/function_beside.dxil"]);
    assert_validated("function_beside", ran);
}
