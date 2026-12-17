//! The GLSL back end over the shared fixtures: each library, completed with stub host functions and a `main`,
//! compiles in glslangValidator at every version.

use shadewire::shader::fixtures::{self, reflection};
use shadewire::shader::material::{MaterialOptions, material};
use shadewire::shader::{Item, Ty};

use super::*;

const VERSIONS: [Version; 5] =
    [Version::Desktop(330), Version::Desktop(420), Version::Desktop(450), Version::Es(300), Version::Es(310)];

#[test]
fn every_fixture_compiles_at_every_version() {
    for (name, dag) in fixtures::all() {
        let r = reflection(&dag);
        for implicit_derivatives in [true, false] {
            let options = MaterialOptions { implicit_derivatives, ..MaterialOptions::default() };
            let module = material(&dag, &r, &options);
            for version in VERSIONS {
                let tag = format!("{name}_{version:?}_{implicit_derivatives}").replace(['(', ')'], "");
                let compiled = crate::validate::check(&tag, &print(&module, version), &r, version);
                if !compiled.unwrap_or_else(|e| panic!("{tag}:\n{e}")) {
                    eprintln!("glslangValidator not found: {tag} not compiled");
                }
            }
        }
    }
}

#[test]
fn bindings_follow_the_version() {
    let dag = fixtures::everything();
    let r = reflection(&dag);
    let module = material(&dag, &r, &MaterialOptions::default());
    let new = print(&module, Version::Desktop(420));
    assert!(new.starts_with("#version 420 core\n"), "{new}");
    assert!(new.contains("layout(std140, binding = 0) uniform MaterialUniforms {"), "{new}");
    assert!(new.contains("layout(binding = 1) uniform sampler2D shadewire_t0;"), "{new}");
    assert!(!new.contains("shadewire_s0"), "samplers are combined: {new}");
    let old = print(&module, Version::Es(300));
    assert!(old.starts_with("#version 300 es\nprecision highp float;"), "{old}");
    assert!(old.contains("layout(std140) uniform MaterialUniforms {"), "{old}");
    assert!(old.contains("\nuniform sampler2D shadewire_t0;"), "{old}");
}

#[test]
fn host_functions_are_declared() {
    let dag = fixtures::everything();
    let r = reflection(&dag);
    let text = print(&material(&dag, &r, &MaterialOptions::default()), Version::default());
    assert!(text.contains("vec2 shadewire_host_texcoord_0();\n"), "{text}");
    assert!(text.contains("vec3 shadewire_host_transform_normal_object_to_world(vec3 v);\n"), "{text}");
    assert!(text.contains("StandardSurface shadewire_eval_surface() {"), "{text}");
    assert!(text.contains("float sample_;"), "{text}");
}

#[test]
fn closures_and_types() {
    let dag = fixtures::every_lobe();
    let r = reflection(&dag);
    let text = print(&material(&dag, &r, &MaterialOptions::default()), Version::default());
    assert!(
        text.contains(
            "ShadewireBsdf shadewire_eval_bsdf(Surface surface, vec3 to_light, vec3 to_viewer, vec3 shading_normal) {"
        ),
        "{text}"
    );
    assert!(text.contains("ShadewireBsdf c4 = shadewire_dielectric_bsdf_light(to_light, to_viewer,"), "{text}");
    assert_eq!(glsl_type(Type::Color4), "vec4");
    assert_eq!(Glsl { version: Version::default() }.ty(&Ty::Vector(3, Scalar::U32)), "uvec3");
    let _ = Item::Comment(String::new());
}

#[test]
fn compile_refuses_versions_glsl_lacks() {
    let dag = fixtures::everything();
    let source = SourceInfo { source: "test".into(), mtlx_version: "1.39".into() };
    for version in [Version::Desktop(300), Version::Desktop(470), Version::Es(330), Version::Es(100)] {
        let err = compile(&dag, &source, &CompileOptions::default(), version).unwrap_err();
        assert!(matches!(err, Error::UnsupportedTarget(_)), "{version:?}: {err}");
    }
    assert_eq!(Version::new(false, None), Version::Desktop(420));
    assert_eq!(Version::new(true, None), Version::Es(300));
    assert_eq!(Version::new(true, Some(310)).check(), Ok(Version::Es(310)));
}

#[test]
fn a_stub_is_declared_once_and_called_once_per_argument_list() {
    let dag = fixtures::stub_calls();
    let r = reflection(&dag);
    let text = print(&material(&dag, &r, &MaterialOptions::default()), Version::default());
    assert_eq!(text.matches("struct unreal_vt_env_out {").count(), 1, "{text}");
    assert_eq!(
        text.matches("unreal_vt_env_out shadewire_stub_unreal_vt_env(vec3 position, float out_);\n").count(),
        1,
        "{text}"
    );
    let surface = text.split("shadewire_eval_surface() {").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert_eq!(surface.matches("= shadewire_stub_unreal_vt_env(").count(), 2, "two argument lists:\n{text}");
    assert!(surface.contains("float n3 = n2_call.out_;"), "{text}");
    let opacity = text.split("shadewire_eval_opacity() {").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert_eq!(opacity.matches("= shadewire_stub_unreal_vt_env(").count(), 1, "{text}");
}

#[test]
fn a_function_compiles_alone_and_beside_a_material_whose_stub_calls_it() {
    use fixtures::{host_stub_text, host_stub_text_with_functions};
    let source = shadewire::SourceInfo { source: "t".into(), mtlx_version: "1.39".into() };
    let version = Version::Desktop(450);
    let alone = compile(&fixtures::function(), &source, &CompileOptions::default(), version).unwrap();
    let code = &alone.code;
    assert!(code.contains("unreal_vt_env_out shadewire_fn_unreal_vt_env(vec3 position, float out_) {"), "{code}");
    let hosts = host_stub_text(&Glsl { version }, &alone.reflection);
    let whole = format!(
        "{code}{hosts}\nlayout(location = 0) out vec4 shadewire_test_color;\nvoid main() {{\n    \
         unreal_vt_env_out r = shadewire_fn_unreal_vt_env(vec3(1.0, 2.0, 3.0), 0.5);\n    \
         shadewire_test_color = vec4(r.basecolor, r.out_);\n}}\n"
    );
    let ran = fixtures::run_tool("glslangValidator", "function_alone.frag", &whole, &["-S", "frag"], &[]);
    if !ran.unwrap_or_else(|e| panic!("{e}")) {
        eprintln!("glslangValidator not found: functions not compiled");
    }

    let functions = [fixtures::function()];
    let both =
        compile_with_functions(&fixtures::stub_calls(), &functions, &source, &CompileOptions::default(), version)
            .unwrap();
    let code = &both.code;
    assert_eq!(code.matches("struct unreal_vt_env_out {").count(), 1, "{code}");
    let hosts = host_stub_text_with_functions(&Glsl { version }, &both.reflection, &both.functions);
    let whole = format!(
        "{code}{hosts}\nlayout(location = 0) out vec4 shadewire_test_color;\nvoid main() {{\n    \
         OpenPbrSurface s = shadewire_eval_surface();\n    \
         shadewire_test_color = vec4(s.base_color, shadewire_eval_opacity());\n}}\n"
    );
    let ran = fixtures::run_tool("glslangValidator", "function_beside.frag", &whole, &["-S", "frag"], &[]);
    if !ran.unwrap_or_else(|e| panic!("{e}")) {
        eprintln!("glslangValidator not found: functions not compiled");
    }
}
