//! A runtime virtual texture sample in a material that writes none reads what the landscape writes into that texture
//! as geomprops named after the texture and the output (0 by default, so a host without them sees what it saw before),
//! only for the outputs the texture's material type stores. And `to_ir_with` exports what a landscape writes into its
//! virtual textures as `rvt_<input>` surface fields.

use serde_json::{Value, json};
use shadewire::interpret::{ContextSource, eval_surface};
use shadewire::testing::{ProbeTextures, assert_same_evaluation};
use shadewire::{ContextRead, NodeKind, Space, TransformKind, Type};
use shadewire_unreal::{
    Extras, IrOptions, VIRTUAL_TEXTURE_CHANNELS, parse_virtual_texture_geomprop, to_ir, to_ir_with,
    virtual_texture_geomprop,
};

const RGB: [u8; 4] = [1, 1, 1, 0];

fn outputs(n: usize) -> Value {
    Value::Array((0..n).map(|_| json!({ "name": "", "mask": null })).collect())
}

fn constant3(name: &str, value: [f32; 3]) -> Value {
    json!({ "name": name, "class": "MaterialExpressionConstant3Vector",
            "properties": { "Constant": [value[0], value[1], value[2], 1.0] }, "inputs": [], "outputs": outputs(1) })
}

fn constant(name: &str, value: f32) -> Value {
    json!({ "name": name, "class": "MaterialExpressionConstant", "properties": { "R": value }, "inputs": [], "outputs": outputs(1) })
}

fn sample(name: &str, texture: &str, material_type: &str) -> Value {
    let sample_outputs: Vec<Value> =
        VIRTUAL_TEXTURE_CHANNELS.iter().map(|n| json!({ "name": n, "mask": null })).collect();
    json!({
        "name": name, "class": "MaterialExpressionRuntimeVirtualTextureSample",
        "properties": { "VirtualTexture": texture, "MaterialType": material_type },
        "inputs": [{ "index": 0, "name": "Coordinates", "from": null, "mask": null },
                   { "index": 1, "name": "World Position", "from": null, "mask": null }],
        "outputs": sample_outputs
    })
}

fn binary(name: &str, class: &str, a: (&str, usize), b: (&str, usize)) -> Value {
    json!({ "name": name, "class": format!("MaterialExpression{class}"), "properties": {},
            "inputs": [{ "index": 0, "name": "A", "from": [a.0, a.1], "mask": null },
                       { "index": 1, "name": "B", "from": [b.0, b.1], "mask": null }], "outputs": outputs(1) })
}

/// `pins` are (pin, expression, output, mask).
fn document(expressions: Vec<Value>, pins: &[(&str, &str, usize, Option<[u8; 4]>)]) -> String {
    let pins: Vec<Value> = pins
        .iter()
        .map(|(pin, from, output, mask)| json!({ "pin": pin, "from": [from, output], "mask": mask }))
        .collect();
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
            "pins": pins, "expressions": expressions
        }],
        "parents": [], "functions": [], "textures": []
    })
    .to_string()
}

/// The geomprops a dag reads: name and type.
fn geomprops(dag: &shadewire::Dag) -> Vec<(String, Type)> {
    let mut out: Vec<(String, Type)> = dag
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::Context(ContextRead::GeomProp { name, ty }) => Some((name.clone(), *ty)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup();
    out
}

/// A host that answers the geomprops by name (`values`), 0 for anything else, and reads the position as `position`.
struct Host {
    values: Vec<(String, Vec<f32>)>,
    position: [f32; 3],
}

impl ContextSource for Host {
    fn read(&mut self, read: &ContextRead) -> shadewire::Value {
        match read {
            ContextRead::GeomProp { name, ty } => match self.values.iter().find(|(n, _)| n == name) {
                Some((_, v)) => shadewire::Value::from_floats(*ty, &v[..ty.component_count()]),
                None => shadewire::Value::zero(*ty),
            },
            ContextRead::Position(_) => shadewire::Value::Vector3(self.position),
            other => shadewire::Value::zero(other.ty()),
        }
    }

    fn transform(&mut self, _: TransformKind, _: Space, _: Space, v: [f32; 3]) -> [f32; 3] {
        v
    }
}

fn field(fields: &[(String, shadewire::Value)], name: &str) -> Vec<f32> {
    fields.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no field {name}")).1.floats()
}

#[test]
fn names_round_trip() {
    let name = virtual_texture_geomprop("/Game/AlaskaVideo/RockRVT/RVT_AK_Env.RVT_AK_Env", "BaseColor");
    assert_eq!(name, "unreal_rvt_BaseColor_RVT_AK_Env");
    assert_eq!(parse_virtual_texture_geomprop(&name), Some(("BaseColor", "RVT_AK_Env")));
    assert_eq!(parse_virtual_texture_geomprop("unreal_rvt_Mask4_My_RVT-2"), Some(("Mask4", "My_RVT-2")));
    assert_eq!(parse_virtual_texture_geomprop("unreal_rvt_Colour_X"), None);
    assert_eq!(parse_virtual_texture_geomprop("landscape_layer_Grass"), None);
}

#[test]
fn an_environment_texture_reads_the_outputs_it_stores_as_geomprops() {
    let env = "/Game/RVT/RVT_Env.RVT_Env";
    let doc = document(
        vec![sample("Env", env, "BaseColor_Normal_Specular")],
        &[
            ("BaseColor", "Env", 0, Some(RGB)),
            ("Specular", "Env", 1, None),
            ("Roughness", "Env", 2, None),
            ("Metallic", "Env", 4, None),
        ],
    );
    let ir = to_ir(&doc, None, &IrOptions::default()).unwrap();
    // WorldHeight is not stored by this type: it reads 0, no geomprop.
    assert_eq!(
        geomprops(&ir.dag),
        vec![
            ("unreal_rvt_BaseColor_RVT_Env".to_string(), Type::Vector3),
            ("unreal_rvt_Roughness_RVT_Env".to_string(), Type::Float),
            ("unreal_rvt_Specular_RVT_Env".to_string(), Type::Float),
        ]
    );
    for (name, _) in geomprops(&ir.dag) {
        assert!(ir.dag.geomprop_defaults.get(&name).is_some_and(|d| d.floats().iter().all(|x| *x == 0.0)), "{name}");
    }
    let mut host = Host {
        values: vec![
            ("unreal_rvt_BaseColor_RVT_Env".into(), vec![0.3, 0.2, 0.1]),
            ("unreal_rvt_Roughness_RVT_Env".into(), vec![0.8]),
        ],
        position: [0.0; 3],
    };
    let s = eval_surface(&ir.dag, &mut host, &ProbeTextures);
    let base = field(&s, "base_color");
    assert!((base[0] - 0.3).abs() < 1e-6 && (base[1] - 0.2).abs() < 1e-6 && (base[2] - 0.1).abs() < 1e-6, "{base:?}");
    assert!((field(&s, "specular_roughness")[0] - 0.8).abs() < 1e-6);
}

#[test]
fn without_the_geomprops_a_sample_reads_zero_as_before() {
    let env = "/Game/RVT/RVT_Env.RVT_Env";
    let reads = document(
        vec![sample("Env", env, "BaseColor_Normal_Specular")],
        &[("BaseColor", "Env", 0, Some(RGB)), ("Roughness", "Env", 2, None)],
    );
    let zero = document(
        vec![constant3("Zero3", [0.0; 3]), constant("Zero", 0.0)],
        &[("BaseColor", "Zero3", 0, Some(RGB)), ("Roughness", "Zero", 0, None)],
    );
    let options = IrOptions::default();
    let a = to_ir(&reads, None, &options).unwrap();
    let b = to_ir(&zero, None, &options).unwrap();
    // (The probes give geomprops 0.25: compare at their defaults.)
    let mut host = Host { values: Vec::new(), position: [0.0; 3] };
    assert_eq!(eval_surface(&a.dag, &mut host, &ProbeTextures), eval_surface(&b.dag, &mut host, &ProbeTextures));
}

#[test]
fn a_height_texture_blends_by_the_distance_above_the_ground() {
    // The rock's blend (M_MasterBark_AK): alpha = saturate((WorldPosition.z - WorldHeight) / 4 cm), landscape colour
    // below, the rock's above.
    let height = "/Game/RVT/RVT_Height.RVT_Height";
    let env = "/Game/RVT/RVT_Env.RVT_Env";
    let position = json!({ "name": "Position", "class": "MaterialExpressionWorldPosition", "properties": {},
                           "inputs": [], "outputs": outputs(1) });
    let mask_z = json!({ "name": "Z", "class": "MaterialExpressionComponentMask",
                         "properties": { "R": false, "G": false, "B": true, "A": false },
                         "inputs": [{ "index": 0, "name": "Input", "from": ["Position", 0], "mask": null }],
                         "outputs": outputs(1) });
    let blend_height = json!({ "name": "Divide", "class": "MaterialExpressionDivide", "properties": { "ConstB": 4.0 },
                               "inputs": [{ "index": 0, "name": "A", "from": ["Above", 0], "mask": null }],
                               "outputs": outputs(1) });
    let saturate = json!({ "name": "Alpha", "class": "MaterialExpressionSaturate", "properties": {},
                           "inputs": [{ "index": 0, "name": "Input", "from": ["Divide", 0], "mask": null }],
                           "outputs": outputs(1) });
    let lerp = json!({ "name": "Lerp", "class": "MaterialExpressionLinearInterpolate", "properties": {},
                       "inputs": [{ "index": 0, "name": "A", "from": ["Env", 0], "mask": RGB },
                                  { "index": 1, "name": "B", "from": ["Rock", 0], "mask": null },
                                  { "index": 2, "name": "Alpha", "from": ["Alpha", 0], "mask": null }],
                       "outputs": outputs(1) });
    let doc = document(
        vec![
            position,
            mask_z,
            sample("Height", height, "WorldHeight"),
            sample("Env", env, "BaseColor_Normal_Specular"),
            binary("Above", "Subtract", ("Z", 0), ("Height", 4)),
            blend_height,
            saturate,
            constant3("Rock", [0.5, 0.5, 0.5]),
            lerp,
        ],
        &[("BaseColor", "Lerp", 0, None)],
    );
    let ir = to_ir(&doc, None, &IrOptions::default()).unwrap();
    assert!(geomprops(&ir.dag).contains(&("unreal_rvt_WorldHeight_RVT_Height".to_string(), Type::Float)));
    assert!(!geomprops(&ir.dag).iter().any(|(n, _)| n == "unreal_rvt_BaseColor_RVT_Height"));
    // The ground at 100 cm (z 1 m in the stage: Unreal's world is the stage's in centimetres).
    let at = |z_metres: f32| {
        let mut host = Host {
            values: vec![
                ("unreal_rvt_WorldHeight_RVT_Height".into(), vec![100.0]),
                ("unreal_rvt_BaseColor_RVT_Env".into(), vec![0.4, 0.3, 0.2]),
            ],
            position: [0.0, 0.0, z_metres],
        };
        field(&eval_surface(&ir.dag, &mut host, &ProbeTextures), "base_color")
    };
    let on = at(1.0);
    assert!((on[0] - 0.4).abs() < 1e-5 && (on[2] - 0.2).abs() < 1e-5, "on the ground: {on:?}");
    let half = at(1.02);
    assert!((half[0] - 0.45).abs() < 1e-4, "2 cm up, half way: {half:?}");
    let above = at(1.1);
    assert!((above[0] - 0.5).abs() < 1e-5, "10 cm up: {above:?}");
}

#[test]
fn the_landscape_exports_what_it_writes_into_its_virtual_textures() {
    let colour = [0.3, 0.5, 0.2];
    let writer = json!({
        "name": "Write", "class": "MaterialExpressionRuntimeVirtualTextureOutput", "properties": {},
        "inputs": [{ "index": 0, "name": "BaseColor", "from": ["Written", 0], "mask": RGB },
                   { "index": 2, "name": "Roughness", "from": ["Rough", 0], "mask": null },
                   { "index": 4, "name": "WorldHeight", "from": ["Height", 0], "mask": null }],
        "outputs": []
    });
    // Its own shading is not what it writes: a different base colour.
    let doc = document(
        vec![
            constant3("Written", colour),
            constant3("Shown", [0.9, 0.9, 0.9]),
            constant("Rough", 0.7),
            constant("Height", 1234.0),
            writer,
        ],
        &[("BaseColor", "Shown", 0, Some(RGB))],
    );
    let options = IrOptions::default();
    let plain = to_ir(&doc, None, &options).unwrap();
    assert!(!plain.dag.surface.fields.iter().any(|f| f.name.starts_with("rvt_")));
    let ir = to_ir_with(&doc, None, &options, Extras { virtual_texture_output: true, ..Extras::default() }).unwrap();
    let names: Vec<&str> =
        ir.dag.surface.fields.iter().map(|f| f.name.as_str()).filter(|n| n.starts_with("rvt_")).collect();
    assert_eq!(names, ["rvt_basecolor", "rvt_roughness", "rvt_worldheight"]);
    let mut host = Host { values: Vec::new(), position: [0.0; 3] };
    let s = eval_surface(&ir.dag, &mut host, &ProbeTextures);
    let base = field(&s, "rvt_basecolor");
    assert_eq!(base.len(), 3);
    assert!(base.iter().zip(colour).all(|(a, b)| (a - b).abs() < 1e-6), "{base:?}");
    assert!((field(&s, "rvt_roughness")[0] - 0.7).abs() < 1e-6);
    assert!((field(&s, "rvt_worldheight")[0] - 1234.0).abs() < 1e-3);
    assert!((field(&s, "base_color")[0] - 0.9).abs() < 1e-6);
    // Everything else is the material without the export.
    let mut stripped = ir.dag.clone();
    stripped.surface.fields.retain(|f| !f.name.starts_with("rvt_"));
    assert_same_evaluation(&plain.dag, &stripped, "the surface beside the export");
}

#[test]
fn what_the_landscape_writes_is_written_into_materialx_as_outputs() {
    let writer = json!({
        "name": "Write", "class": "MaterialExpressionRuntimeVirtualTextureOutput", "properties": {},
        "inputs": [{ "index": 0, "name": "BaseColor", "from": ["Shown", 0], "mask": RGB },
                   { "index": 4, "name": "WorldHeight", "from": ["Height", 0], "mask": null }],
        "outputs": []
    });
    // The base colour it writes is the one it shows: one node behind two outputs.
    let doc = document(
        vec![constant3("Shown", [0.3, 0.5, 0.2]), constant("Height", 1234.0), writer],
        &[("BaseColor", "Shown", 0, Some(RGB))],
    );
    let options = IrOptions { models: vec!["open_pbr_surface".to_string()], ..IrOptions::default() };
    let ir = to_ir_with(&doc, None, &options, Extras { virtual_texture_output: true, ..Extras::default() }).unwrap();
    let written = shadewire_mtlx::from_ir(&ir.dag, &shadewire_mtlx::WriteOptions::default()).unwrap().text;
    for name in ["rvt_basecolor", "rvt_worldheight"] {
        assert!(written.contains(&format!(r#"<output name="{name}""#)), "{name} in\n{written}");
    }
    assert!(written.contains(r#"name="base_color""#), "{written}");
    // They are outputs only: the shader declares no such input.
    assert!(!written.contains(r#"<input name="rvt_"#), "{written}");
    // The plain material writes no such output.
    let plain = to_ir(&doc, None, &options).unwrap();
    let plain = shadewire_mtlx::from_ir(&plain.dag, &shadewire_mtlx::WriteOptions::default()).unwrap().text;
    assert!(!plain.contains("rvt_"), "{plain}");
}
