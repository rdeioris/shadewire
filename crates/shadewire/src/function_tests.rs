//! Nodedefs' implementations as functions: the DAG, its reflection and contract, its code alone and beside a
//! material.

use crate::shader::fixtures::{self, function, stub_calls, stub_decl};
use crate::shader::{CompileOptions, Item, Module, Ty, compile_with_functions, lower};
use crate::*;

fn info() -> SourceInfo {
    SourceInfo { source: "t".into(), mtlx_version: "1.39".into() }
}

fn function_named(module: &Module, name: &str) -> crate::shader::Function {
    module.functions().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}")).clone()
}

#[test]
fn a_function_dumps_its_signature_and_params() {
    let dump = function().dump();
    assert!(dump.starts_with("model function\nfunction unreal_vt_env(position: vector3, out: float) -> ("), "{dump}");
    assert!(dump.contains("%0 vector3 = param 0"), "{dump}");
    assert!(dump.contains("%1 float = param 1"), "{dump}");
}

#[test]
#[should_panic(expected = "no function input")]
fn a_param_needs_a_signature() {
    let mut dag = Dag::new("m");
    dag.add(Node { kind: NodeKind::Param(0), ty: Type::Float, origin: String::new() });
}

#[test]
fn optimizing_keeps_the_signature_and_the_hash_covers_it() {
    let dag = function();
    let optimized = optimize::optimize(&dag);
    assert_eq!(optimized.signature, dag.signature);
    assert!(optimized.nodes.iter().any(|n| n.kind == NodeKind::Param(1)));
    let mut renamed = dag.clone();
    renamed.signature.as_mut().unwrap().name = "other".into();
    assert_ne!(structure_hash(&dag), structure_hash(&renamed));
}

#[test]
fn a_function_reflects_its_signature_and_defines_it_instead_of_the_entry_points() {
    let r = fixtures::reflection(&function());
    let f = r.function.as_ref().unwrap();
    assert_eq!((f.function.as_str(), f.struct_name.as_str()), ("shadewire_fn_unreal_vt_env", "unreal_vt_env_out"));
    assert_eq!(r.contract.entry_points, None);
    let c = r.contract.function.as_ref().unwrap();
    let params: Vec<&str> = c.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(params, ["position", "out_"]);
    assert_eq!(r.contract.struct_name, "unreal_vt_env_out");
    assert_eq!(r.params["out"].depends.inputs, ["out", "position"]);
    assert_eq!(r.params["basecolor"].depends.uniforms, ["tint"]);
    assert_eq!(r.textures.len(), 1);
    let names: Vec<&str> = r.contract.host_functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["shadewire_host_texcoord_0"]);
    let json = serde_json::to_value(&r).unwrap();
    assert!(json["contract"].get("entry_points").is_none());
    assert_eq!(json["contract"]["function"]["returns"]["struct"], "unreal_vt_env_out");
    assert_eq!(json["function"]["inputs"][1]["name"], "out");
    // A material's contract is unchanged.
    let m = fixtures::reflection(&stub_calls());
    assert!(m.function.is_none() && m.contract.function.is_none() && m.contract.entry_points.is_some());
}

#[test]
fn a_function_alone_is_its_struct_resources_and_function() {
    let (module, r, _) = lower(&function(), &info(), &CompileOptions::default()).unwrap();
    let f = function_named(&module, "shadewire_fn_unreal_vt_env");
    assert_eq!(f.params, [("position".to_string(), Ty::vec(3)), ("out_".to_string(), Ty::F32)]);
    assert_eq!(f.ret, Ty::Struct("unreal_vt_env_out".into()));
    assert!(module.functions().all(|f| !f.name.starts_with("shadewire_eval_")));
    let resources: Vec<&str> = module.resources().map(|r| r.name.as_str()).collect();
    assert_eq!(
        resources,
        ["shadewire_fn_unreal_vt_env_u", "shadewire_fn_unreal_vt_env_t0", "shadewire_fn_unreal_vt_env_s0"]
    );
    assert!(module.structs().any(|s| s.name == "shadewire_fn_unreal_vt_env_Uniforms"));
    assert_eq!(module.structs().filter(|s| s.name == "unreal_vt_env_out").count(), 1);
    assert_eq!((r.uniform_binding, r.textures[0].binding), (Some(0), 1));
    let externs: Vec<&str> = module
        .items
        .iter()
        .filter_map(|i| if let Item::Extern(f) = i { Some(f.name.as_str()) } else { None })
        .collect();
    assert_eq!(externs, ["shadewire_host_texcoord_0"]);
}

fn print(module: &Module, _: &Reflection) -> String {
    format!("{module:?}")
}

#[test]
fn functions_compile_beside_a_material_after_its_bindings() {
    let options = CompileOptions::default();
    let out = compile_with_functions(&stub_calls(), &[function()], &info(), &options, print).unwrap();
    let material = &out.reflection;
    let used = material.textures.iter().map(|t| t.sampler_binding).chain(material.uniform_binding).max().unwrap();
    let f = &out.functions[0];
    assert_eq!(f.uniform_binding, Some(used + 1));
    assert_eq!((f.textures[0].binding, f.textures[0].sampler_binding), (used + 2, used + 3));
    assert_eq!(out.code.matches("name: \"unreal_vt_env_out\", members").count(), 1, "one result struct");
    assert!(out.code.contains("name: \"shadewire_eval_surface\""));
    assert!(out.code.contains("name: \"shadewire_fn_unreal_vt_env\""));
    // The opacity reads the stub: its module holds the function too.
    assert!(out.opacity_code.as_deref().unwrap().contains("name: \"shadewire_fn_unreal_vt_env\""));
}

#[test]
fn a_function_of_another_declaration_of_the_nodedef_or_twice_is_refused() {
    let options = CompileOptions::default();
    let mut other = stub_decl();
    other.outputs[1].2 = Value::Float(0.5);
    let mut dag = function();
    dag.signature = Some(other);
    let err = compile_with_functions(&stub_calls(), &[dag], &info(), &options, print).unwrap_err();
    assert!(err.to_string().contains("declare the nodedef differently"), "{err}");
    let err = compile_with_functions(&stub_calls(), &[function(), function()], &info(), &options, print).unwrap_err();
    assert!(err.to_string().contains("declared twice"), "{err}");
    let err = compile_with_functions(&function(), &[function()], &info(), &options, print).unwrap_err();
    assert!(err.to_string().contains("beside a material"), "{err}");
}
