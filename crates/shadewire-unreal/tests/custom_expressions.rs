//! Custom expressions are host stubs carrying their HLSL: `ND_unreal_custom_<hash>`, with an input per value
//! input (typed by what is linked), a texture input per texture object linked, the return value then the
//! additional outputs, derivatives, and the code after its defines. PixelDepth is the stub `unreal_pixel_depth`.

use serde_json::{Value, json};
use shadewire::{Dag, NodeKind, StubDecl, Type};
use shadewire_unreal::{IrOptions, to_ir};

const TEXTURE: &str = "/Game/Test/T_Detail.T_Detail";
const CODE: &str = "float2 uv = WP.xy / 1200.0; Extra = ddx(uv); return Tex.Sample(TexSampler, uv).rgb * Depth;";

fn input(index: usize, name: &str, from: Option<(&str, usize)>) -> Value {
    json!({ "index": index, "name": name, "from": from.map(|(e, o)| json!([e, o])), "mask": null })
}

fn expression(name: &str, class: &str, properties: Value, inputs: Vec<Value>, outputs: usize) -> Value {
    let outputs: Vec<Value> = (0..outputs).map(|_| json!({ "name": "", "mask": null })).collect();
    json!({ "name": name, "class": format!("MaterialExpression{class}"), "properties": properties,
            "inputs": inputs, "outputs": outputs })
}

fn document(code: &str, include: bool) -> String {
    let custom = expression(
        "Custom",
        "Custom",
        json!({
            "Code": code, "OutputType": "CMOT_Float3", "Description": "Detail",
            "Inputs": [{ "InputName": "WP" }, { "InputName": "Tex" }, { "InputName": "Depth" }],
            "AdditionalOutputs": [{ "OutputName": "Extra", "OutputType": "CMOT_Float2" }],
            "AdditionalDefines": [{ "DefineName": "SCALE", "DefineValue": "2" }],
            "IncludeFilePaths": if include { json!(["/Engine/Private/Common.ush"]) } else { json!([]) },
        }),
        vec![input(0, "WP", Some(("Position", 0))), input(1, "Tex", Some(("Object", 0))), input(2, "Depth", Some(("Depth", 0)))],
        2,
    );
    json!({
        "format": "shadewire-unreal-graph", "version": 1, "producer": "test", "substrate": false,
        "materials": [{
            "path": "/Game/Test/M_Test.M_Test", "name": "M_Test", "class": "Material", "parent": null,
            "settings": {
                "MaterialDomain": "MD_Surface", "BlendMode": "BLEND_Opaque", "ShadingModel": "MSM_DefaultLit",
                "TwoSided": false, "bTangentSpaceNormal": true, "bUseMaterialAttributes": false,
                "OpacityMaskClipValue": 0.3333, "TranslucencyLightingMode": "TLM_VolumetricNonDirectional",
                "bIsThinSurface": false, "ShadingModels": ["MSM_DefaultLit"]
            },
            "pins": [
                { "pin": "BaseColor", "from": ["Custom", 0], "mask": null },
                { "pin": "Roughness", "from": ["Custom", 1], "mask": [1, 0, 0, 0] }
            ],
            "expressions": [
                expression("Position", "WorldPosition", json!({}), vec![], 1),
                expression("Object", "TextureObject", json!({ "Texture": TEXTURE }), vec![], 1),
                expression("Depth", "PixelDepth", json!({}), vec![], 1),
                custom,
            ]
        }],
        "parents": [], "functions": [],
        "textures": [{
            "path": TEXTURE, "name": "T_Detail", "class": "Texture2D", "file": "Textures/T_Detail.png", "srgb": true,
            "address_x": "TA_Clamp", "address_y": "TA_Wrap"
        }]
    })
    .to_string()
}

fn lower(code: &str) -> Dag {
    to_ir(&document(code, false), None, &IrOptions::default()).unwrap().dag
}

fn stub<'d>(dag: &'d Dag, prefix: &str) -> &'d StubDecl {
    dag.stubs.iter().find(|s| s.name.starts_with(prefix)).unwrap_or_else(|| panic!("no {prefix} stub: {:?}", dag.stubs))
}

#[test]
fn a_custom_expression_is_a_stub_with_its_code() {
    let dag = lower(CODE);
    let s = stub(&dag, "unreal_custom_");
    assert_eq!(s.origin, format!("ND_{}", s.name));
    assert_eq!(s.inputs, vec![("WP".to_string(), Type::Vector3), ("Depth".to_string(), Type::Float)]);
    assert_eq!(s.textures, vec!["Tex".to_string()]);
    let outputs: Vec<(&str, Type)> = s.outputs.iter().map(|(n, t, _)| (n.as_str(), *t)).collect();
    assert_eq!(outputs, vec![("out", Type::Vector3), ("Extra", Type::Vector2)]);
    assert!(s.derivatives);
    let code = s.code.as_ref().unwrap();
    assert_eq!(code.target, "unreal_hlsl");
    assert_eq!(code.source, format!("#define SCALE 2\n{CODE}"));
    // The texture the call passes: the texture object's, with its sampler settings.
    let calls: Vec<&Vec<usize>> = dag
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::Stub { stub, textures, .. } if dag.stubs[*stub].name == s.name => Some(textures),
            _ => None,
        })
        .collect();
    assert!(!calls.is_empty());
    let t = &dag.textures[calls[0][0]];
    assert_eq!(t.file, "Textures/T_Detail.png");
    assert_eq!(t.colorspace.as_deref(), Some("srgb_texture"));
    assert_eq!(t.address_u, shadewire::AddressMode::Clamp);
    assert_eq!(t.address_v, shadewire::AddressMode::Periodic);
    // PixelDepth is a stub too.
    let depth = stub(&dag, "unreal_pixel_depth");
    assert!(depth.inputs.is_empty());
    assert_eq!(depth.outputs.len(), 1);
}

#[test]
fn the_stub_name_is_stable_and_follows_the_code() {
    let a = stub(&lower(CODE), "unreal_custom_").name.clone();
    assert_eq!(a, stub(&lower(CODE), "unreal_custom_").name);
    assert_ne!(a, stub(&lower(&format!("{CODE} ")), "unreal_custom_").name);
}

#[test]
fn include_files_keep_the_zero_fallback() {
    let ir = to_ir(&document(CODE, true), None, &IrOptions::default()).unwrap();
    assert!(ir.dag.stubs.iter().all(|s| !s.name.starts_with("unreal_custom_")));
    assert!(ir.warnings.iter().any(|w| w.contains("include files")), "{:?}", ir.warnings);
}

#[test]
fn a_custom_expression_reads_back_from_materialx() {
    let dag = lower(CODE);
    let written = shadewire_mtlx::from_ir(&dag, &Default::default()).unwrap();
    assert!(written.text.contains("target=\"unreal_hlsl\""), "{}", written.text);
    let options = IrOptions { stubs: shadewire_nodes::Stubs::Host(None), ..IrOptions::default() };
    let back = shadewire_mtlx::to_ir(&written.text, None, None, &options, &Default::default())
        .unwrap_or_else(|e| panic!("{e}\n{}", written.text));
    let (a, b) = (stub(&dag, "unreal_custom_"), stub(&back.dag, "unreal_custom_"));
    assert_eq!(a.name, b.name);
    assert_eq!(a.inputs, b.inputs);
    assert_eq!(a.textures, b.textures);
    assert_eq!(a.derivatives, b.derivatives);
    assert_eq!(a.code, b.code);
    let ports = |s: &StubDecl| s.outputs.iter().map(|(n, t, _)| (n.clone(), *t)).collect::<Vec<_>>();
    assert_eq!(ports(a), ports(b));
    assert_eq!(back.dag.textures.len(), dag.textures.len());
    assert_eq!(back.dag.textures[0].address_u, dag.textures[0].address_u);
}
