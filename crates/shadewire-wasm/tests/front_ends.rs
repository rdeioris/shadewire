//! Each front end through the same calls the page makes (natively): the WGSL and the opacity module validate in
//! naga with stub host functions, and the reflection carries the contract.

use std::path::Path;

use shadewire_wasm::{Options, any, blender, mdl, mtlx};

fn read(relative: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(relative)).unwrap()
}

/// Every host function the reflection names, returning zero (or its argument), then `code`.
fn with_stubs(code: &str, reflection: &serde_json::Value, names: &[serde_json::Value]) -> String {
    let wgsl = |t: &str| match t {
        "float" => "f32",
        "integer" => "i32",
        "boolean" => "bool",
        "vector2" => "vec2<f32>",
        "vector3" | "color3" => "vec3<f32>",
        _ => "vec4<f32>",
    };
    let mut out = String::new();
    for f in reflection["contract"]["host_functions"].as_array().unwrap() {
        if !names.contains(&f["name"]) {
            continue;
        }
        let ret = wgsl(f["returns"].as_str().unwrap());
        match f["params"].as_array().unwrap().first() {
            Some(p) => out.push_str(&format!(
                "fn {}(v: {}) -> {ret} {{ return v; }}\n",
                f["name"].as_str().unwrap(),
                wgsl(p["type"].as_str().unwrap())
            )),
            None => out.push_str(&format!("fn {}() -> {ret} {{ return {ret}(); }}\n", f["name"].as_str().unwrap())),
        }
    }
    out.push_str(code);
    out.push_str("\n@fragment fn depth() -> @location(0) vec4<f32> { return vec4<f32>(shadewire_eval_opacity(), shadewire_eval_coverage(), 0.0, 1.0); }\n");
    out
}

fn validate(text: &str) {
    let module = naga::front::wgsl::parse_str(text).unwrap_or_else(|e| panic!("{}", e.emit_to_string(text)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{text}\n{e:?}"));
}

fn check(out: shadewire_wasm::Compiled) -> serde_json::Value {
    let r: serde_json::Value = serde_json::from_str(&out.reflection()).unwrap();
    assert_eq!(r["contract"]["version"], shadewire::reflection::CONTRACT_VERSION);
    let all: Vec<_> = r["contract"]["host_functions"].as_array().unwrap().iter().map(|f| f["name"].clone()).collect();
    validate(&with_stubs(&out.code(), &r, &all));
    let only = r["contract"]["opacity_module"]["host_functions"].as_array().unwrap().clone();
    validate(&with_stubs(&out.opacity_code(), &r, &only));
    r
}

#[test]
fn materialx() {
    let options = Options::parse(r#"{"location": "perforated_metal.mtlx"}"#).unwrap();
    let r = check(mtlx(&read("crates/shadewire-mtlx/tests/fixtures/perforated_metal.mtlx"), &options).unwrap());
    assert_eq!(r["contract"]["opacity"]["kind"], "varying");
}

#[test]
fn materialx_includes_come_from_the_options() {
    let doc = r#"<?xml version="1.0"?><materialx version="1.39"><xi:include href="lib.mtlx" /></materialx>"#;
    let lib = read("crates/shadewire-mtlx/tests/fixtures/glass.mtlx");
    let options = Options {
        location: Some("main.mtlx".into()),
        includes: [("lib.mtlx".into(), lib)].into(),
        ..Options::default()
    };
    let r = check(mtlx(doc, &options).unwrap());
    assert_eq!(r["contract"]["transmission"], true);
    assert!(mtlx(doc, &Options { location: Some("main.mtlx".into()), ..Options::default() }).is_err());
}

#[test]
fn blender_graph() {
    let r = check(blender(&read("blender/fixtures/graphs/principled_defaults.json"), &Options::default()).unwrap());
    assert_eq!(r["model"], "open_pbr_surface");
}

#[test]
fn mdl_distills_to_open_pbr() {
    let options = Options { material: Some("glass".into()), ..Options::default() };
    let r = check(mdl(&read("crates/shadewire-mdl/tests/fixtures/glossy.mdl"), &options).unwrap());
    assert_eq!(r["model"], "open_pbr_surface");
    assert_eq!(r["contract"]["transmission"], true);
}

#[test]
fn unknown_options_are_refused() {
    assert!(Options::parse(r#"{"materal": "x"}"#).is_err());
    assert!(Options::parse("").is_ok());
}

#[test]
fn compile_picks_the_front_end_by_format() {
    let options = Options::parse(r#"{"format": "blender"}"#).unwrap();
    let r = check(any(&read("blender/fixtures/graphs/principled_defaults.json"), &options).unwrap());
    assert_eq!(r["model"], "open_pbr_surface");
    let unknown = Options::parse(r#"{"format": "usd"}"#).unwrap();
    assert!(any("", &unknown).unwrap_err().contains("unknown format"));
}

#[test]
fn mdl_imports_come_from_the_options() {
    let module = "mdl 1.7;
import ::df::*;
import ::studio::paint::*;
                  export material m() = material(surface: material_surface(scattering: df::diffuse_reflection_bsdf(tint: ::studio::paint::tint())));
";
    let lib = "mdl 1.7;
export color tint() { return color(0.25); }
";
    let options = Options { includes: [("::studio::paint".into(), lib.into())].into(), ..Options::default() };
    let r = check(mdl(module, &options).unwrap());
    assert_eq!(r["model"], "open_pbr_surface");
    assert!(mdl(module, &Options::default()).is_err());
}
