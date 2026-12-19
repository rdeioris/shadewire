//! Runtime virtual textures as host stubs and functions: a sample is one call of `ND_unreal_vt_<asset>` at its
//! world position, with an output per channel its material type stores; a writer (the primitives drawing the
//! material into virtual textures) gets one function per texture from the material's Runtime Virtual Texture
//! Output, at the function's `position`, with texture coordinate 0 made from it on a landscape.

use serde_json::{Value, json};
use shadewire::interpret::{ContextSource, eval_surface};
use shadewire::testing::{ProbeTextures, assert_same_evaluation, assert_same_material};
use shadewire::{ContextRead, Dag, NodeKind, Space, TransformKind, Type};
use shadewire_unreal::{
    Extras, IrOptions, LandscapeTransform, VIRTUAL_TEXTURE_CHANNELS, VirtualTextureWrite, WriterContext, to_ir,
    to_ir_with, virtual_texture_name, virtual_texture_stub,
};

const RGB: [u8; 4] = [1, 1, 1, 0];

fn outputs(n: usize) -> Value {
    Value::Array((0..n).map(|_| json!({ "name": "", "mask": null })).collect())
}

fn input(index: usize, name: &str, from: Option<(&str, usize)>, mask: Option<[u8; 4]>) -> Value {
    json!({ "index": index, "name": name, "from": from.map(|(e, o)| json!([e, o])), "mask": mask })
}

fn constant3(name: &str, value: [f32; 3]) -> Value {
    json!({ "name": name, "class": "MaterialExpressionConstant3Vector",
            "properties": { "Constant": [value[0], value[1], value[2], 1.0] }, "inputs": [], "outputs": outputs(1) })
}

fn constant(name: &str, value: f32) -> Value {
    json!({ "name": name, "class": "MaterialExpressionConstant", "properties": { "R": value }, "inputs": [], "outputs": outputs(1) })
}

fn expression(name: &str, class: &str, properties: Value, inputs: Vec<Value>) -> Value {
    json!({ "name": name, "class": format!("MaterialExpression{class}"), "properties": properties,
            "inputs": inputs, "outputs": outputs(1) })
}

fn sample(name: &str, texture: &str, material_type: &str, position: Option<(&str, usize)>) -> Value {
    let sample_outputs: Vec<Value> =
        VIRTUAL_TEXTURE_CHANNELS.iter().map(|n| json!({ "name": n, "mask": null })).collect();
    json!({
        "name": name, "class": "MaterialExpressionRuntimeVirtualTextureSample",
        "properties": { "VirtualTexture": texture, "MaterialType": material_type },
        "inputs": [input(0, "Coordinates", None, None), input(1, "WorldPosition", position, None)],
        "outputs": sample_outputs
    })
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

/// A host reading the shading point at `position` (Shadewire's world, metres) and a function's parameters as
/// `params`.
struct Host {
    position: [f32; 3],
    params: Vec<shadewire::Value>,
}

impl ContextSource for Host {
    fn read(&mut self, read: &ContextRead) -> shadewire::Value {
        match read {
            ContextRead::Position(_) => shadewire::Value::Vector3(self.position),
            ContextRead::Normal(_) => shadewire::Value::Vector3([0.0, 0.0, 1.0]),
            other => shadewire::Value::zero(other.ty()),
        }
    }

    fn transform(&mut self, _: TransformKind, _: Space, _: Space, v: [f32; 3]) -> [f32; 3] {
        v
    }

    fn param(&mut self, index: usize, ty: Type) -> shadewire::Value {
        self.params.get(index).cloned().unwrap_or(shadewire::Value::zero(ty))
    }
}

fn field(fields: &[(String, shadewire::Value)], name: &str) -> Vec<f32> {
    fields.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no field {name}")).1.floats()
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
}

/// The value of `node` in `dag` for `host`.
fn value_of(dag: &Dag, node: shadewire::NodeId, host: &mut Host) -> Vec<f32> {
    let mut probe = dag.clone();
    probe.surface.fields = vec![shadewire::SurfaceField { name: "v".into(), ty: dag.node(node).ty, node }];
    field(&eval_surface(&probe, host, &ProbeTextures), "v")
}

/// The stub calls of `dag`: stub name, output name, arguments.
fn calls(dag: &Dag) -> Vec<(String, String, Vec<shadewire::NodeId>)> {
    let mut out: Vec<_> = dag
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::Stub { stub, args, output, .. } => {
                let decl = &dag.stubs[*stub];
                Some((decl.name.clone(), decl.outputs[*output].0.clone(), args.clone()))
            }
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    out
}

#[test]
fn names_and_nodedefs_follow_the_asset_and_its_material_type() {
    // An object path: the package path below /Game/, the object name when it differs from the package's.
    assert_eq!(virtual_texture_name("/Game/RVT_Env.RVT_Env"), "RVT_Env");
    assert_eq!(virtual_texture_name("/Game/Env/RVT/RVT_Height.RVT_Height"), "Env_RVT_RVT_Height");
    assert_eq!(virtual_texture_name("/Game/Env/RVT_Height.Other"), "Env_RVT_Height_Other");
    assert_eq!(virtual_texture_name("/Game/Env/RVT_Height"), "Env_RVT_Height");
    // A plugin's mount point stays, as the first component.
    assert_eq!(virtual_texture_name("/MyPlugin/Tools/RVT_Height.RVT_Height"), "MyPlugin_Tools_RVT_Height");
    // Two assets of one name in different folders are two stubs.
    assert_ne!(
        virtual_texture_name("/Game/A/Textures/RVT_Height.RVT_Height"),
        virtual_texture_name("/Game/B/Tools/RVT/RVT_Height.RVT_Height")
    );
    assert_eq!(virtual_texture_name("/Game/A/Textures/RVT_Height.RVT_Height"), "A_Textures_RVT_Height");
    assert_eq!(virtual_texture_name("/Game/My RVT--2/RVT.RVT"), "My_RVT_2_RVT");
    // A bare name is its object name.
    assert_eq!(virtual_texture_name("RVT_Env"), "RVT_Env");
    assert_eq!(virtual_texture_name("Package.RVT_Env"), "RVT_Env");
    assert_eq!(virtual_texture_name("My RVT--2_"), "My_RVT_2");
    assert_eq!(virtual_texture_name("..."), "unnamed");
    let stub = virtual_texture_stub("/Game/RVT_Env.RVT_Env", Some("BaseColor_Normal_Specular"));
    assert_eq!(stub.name, "unreal_vt_RVT_Env");
    assert_eq!(stub.origin, "ND_unreal_vt_RVT_Env");
    assert_eq!(stub.inputs, [("position".to_string(), Type::Vector3)]);
    let outputs: Vec<(&str, Type)> = stub.outputs.iter().map(|(n, t, _)| (n.as_str(), *t)).collect();
    assert_eq!(
        outputs,
        [("basecolor", Type::Color3), ("normal", Type::Vector3), ("specular", Type::Float), ("roughness", Type::Float)]
    );
    assert!(stub.outputs.iter().all(|(_, _, v)| v.floats().iter().all(|x| *x == 0.0)));
    let all = virtual_texture_stub("RVT_Any", None);
    assert_eq!(all.outputs.len(), 8);
    assert_eq!(all.outputs[7].0, "mask4");
    assert_eq!(all.outputs[7].1, Type::Vector4);
}

#[test]
fn a_sample_is_one_call_with_the_stored_channels() {
    let env = "/Game/RVT_Env.RVT_Env";
    let doc = document(
        vec![sample("Env", env, "BaseColor_Normal_Specular", None)],
        &[
            ("BaseColor", "Env", 0, Some(RGB)),
            ("Specular", "Env", 1, None),
            ("Roughness", "Env", 2, None),
            // WorldHeight is not stored by this type: 0, no call.
            ("Metallic", "Env", 4, None),
        ],
    );
    let ir = to_ir(&doc, None, &IrOptions::default()).unwrap();
    assert_eq!(ir.dag.stubs.len(), 1);
    assert_eq!(ir.dag.stubs[0], virtual_texture_stub(env, Some("BaseColor_Normal_Specular")));
    let reads = calls(&ir.dag);
    let names: Vec<&str> = reads.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(names, ["basecolor", "roughness", "specular"]);
    assert!(reads.iter().all(|r| r.2 == reads[0].2), "one argument list: {reads:?}");
    // The argument is the shading point in Unreal's world: centimetres, Y flipped.
    let mut host = Host { position: [1.0, 2.0, 3.0], params: Vec::new() };
    assert!(close(&value_of(&ir.dag, reads[0].2[0], &mut host), &[100.0, -200.0, 300.0]));
    // Optimized, it is one call.
    let optimized = shadewire::optimize::optimize(&ir.dag);
    let args: Vec<_> = calls(&optimized).into_iter().map(|r| r.2).collect();
    assert_eq!(args.len(), 3);
    assert!(args.iter().all(|a| *a == args[0]));
    // Without a host it reads the defaults: what a material wired to zeros gives.
    let zero = document(
        vec![constant3("Zero3", [0.0; 3]), constant("Zero", 0.0)],
        &[("BaseColor", "Zero3", 0, Some(RGB)), ("Specular", "Zero", 0, None), ("Roughness", "Zero", 0, None)],
    );
    let zero = to_ir(&zero, None, &IrOptions::default()).unwrap();
    let (defaults, warnings) = shadewire::stub::stubs_as_defaults(&ir.dag);
    assert_eq!(warnings.len(), 1);
    assert_same_evaluation(&defaults, &zero.dag, "a sample at its defaults");
}

#[test]
fn a_linked_world_position_is_the_argument() {
    let height = "/Game/RVT_Height.RVT_Height";
    let doc = document(
        vec![
            expression("Position", "WorldPosition", json!({}), Vec::new()),
            constant3("Offset", [10.0, 20.0, 30.0]),
            expression(
                "Moved",
                "Add",
                json!({}),
                vec![input(0, "A", Some(("Position", 0)), None), input(1, "B", Some(("Offset", 0)), None)],
            ),
            sample("Height", height, "WorldHeight", Some(("Moved", 0))),
        ],
        &[("Roughness", "Height", 4, None)],
    );
    let ir = to_ir(&doc, None, &IrOptions::default()).unwrap();
    let reads = calls(&ir.dag);
    assert_eq!(reads.len(), 1);
    assert_eq!((reads[0].0.as_str(), reads[0].1.as_str()), ("unreal_vt_RVT_Height", "worldheight"));
    let mut host = Host { position: [1.0, 2.0, 3.0], params: Vec::new() };
    assert!(close(&value_of(&ir.dag, reads[0].2[0], &mut host), &[110.0, -180.0, 330.0]));
}

#[test]
fn one_asset_sampled_with_two_material_types_is_an_error() {
    let env = "/Game/RVT_Env.RVT_Env";
    let doc = document(
        vec![sample("A", env, "BaseColor", None), sample("B", env, "WorldHeight", None)],
        &[("BaseColor", "A", 0, Some(RGB)), ("Roughness", "B", 4, None)],
    );
    let error = to_ir(&doc, None, &IrOptions::default()).unwrap_err();
    assert!(error.to_string().contains("two material types"), "{error}");
}

/// A landscape material writing a colour (its layer coordinates as a colour, the vertex normal) and, implicitly, a
/// height; shown in another colour.
fn landscape_writer() -> String {
    let writer = json!({
        "name": "Write", "class": "MaterialExpressionRuntimeVirtualTextureOutput", "properties": {},
        "inputs": [input(0, "BaseColor", Some(("Coords", 0)), None),
                   input(2, "Roughness", Some(("Rough", 0)), None),
                   input(3, "Normal", Some(("N", 0)), None)],
        "outputs": []
    });
    document(
        vec![
            expression("UV", "TextureCoordinate", json!({ "CoordinateIndex": 0 }), Vec::new()),
            constant("Zero", 0.0),
            expression(
                "Coords",
                "AppendVector",
                json!({}),
                vec![input(0, "A", Some(("UV", 0)), None), input(1, "B", Some(("Zero", 0)), None)],
            ),
            constant("Rough", 0.7),
            expression("N", "VertexNormalWS", json!({}), Vec::new()),
            constant3("Shown", [0.9, 0.9, 0.9]),
            writer,
        ],
        &[("BaseColor", "Shown", 0, Some(RGB))],
    )
}

fn landscape_context() -> WriterContext {
    WriterContext {
        writes: vec![
            VirtualTextureWrite {
                asset: "/Game/RVT_Env.RVT_Env".into(),
                material_type: "BaseColor_Normal_Specular".into(),
            },
            VirtualTextureWrite { asset: "/Game/RVT_Height.RVT_Height".into(), material_type: "WorldHeight".into() },
        ],
        landscape: Some(LandscapeTransform { location: [-1000.0, 500.0, 20.0], quad_size: [200.0, 100.0] }),
    }
}

#[test]
fn a_landscape_writing_two_textures_gives_two_functions() {
    let doc = landscape_writer();
    let options = IrOptions::default();
    let plain = to_ir(&doc, None, &options).unwrap();
    assert!(plain.functions.is_empty());
    let ir = to_ir_with(&doc, None, &options, Extras::default(), Some(&landscape_context())).unwrap();
    // The material itself is the same.
    assert_same_material(&plain.dag, &ir.dag, "the writer's material");
    assert_eq!(ir.functions.len(), 2);
    let (env, height) = (&ir.functions[0], &ir.functions[1]);
    assert_eq!(env.signature, Some(virtual_texture_stub("RVT_Env", Some("BaseColor_Normal_Specular"))));
    assert_eq!(height.signature, Some(virtual_texture_stub("RVT_Height", Some("WorldHeight"))));
    // Texture coordinate 0 is the landscape coordinates of `position`: (x - location.x) / quad_size.x, ...
    let at = shadewire::Value::Vector3([-1000.0 + 3.0 * 200.0, 500.0 + 5.0 * 100.0, 1234.0]);
    let mut host = Host { position: [0.0; 3], params: vec![at] };
    let s = eval_surface(env, &mut host, &ProbeTextures);
    assert!(close(&field(&s, "basecolor"), &[3.0, 5.0, 0.0]), "{:?}", field(&s, "basecolor"));
    assert!(close(&field(&s, "roughness"), &[0.7]));
    // Not written: 0.
    assert!(close(&field(&s, "specular"), &[0.0]));
    // The normal is the host's, in Unreal's world.
    assert!(close(&field(&s, "normal"), &[0.0, 0.0, 1.0]));
    assert!(env.nodes.iter().any(|n| matches!(n.kind, NodeKind::Context(ContextRead::Normal(_)))));
    // No texture coordinate or position is read from the host.
    let reads_host = |d: &Dag| {
        d.nodes
            .iter()
            .any(|n| matches!(n.kind, NodeKind::Context(ContextRead::TexCoord { .. } | ContextRead::Position(_))))
    };
    assert!(!reads_host(&shadewire::optimize::optimize(env)));
    // An unwritten world height is the position's.
    let s = eval_surface(height, &mut host, &ProbeTextures);
    assert!(close(&field(&s, "worldheight"), &[1234.0]));
}

#[test]
fn the_written_materialx_validates_shape_and_round_trips() {
    let doc = landscape_writer();
    let options = IrOptions { models: vec!["open_pbr_surface".to_string()], ..IrOptions::default() };
    let ir = to_ir_with(&doc, None, &options, Extras::default(), Some(&landscape_context())).unwrap();
    let write = shadewire_mtlx::WriteOptions { name: "M_Test".into(), ..Default::default() };
    let written = shadewire_mtlx::from_ir_with_functions(&ir.dag, &ir.functions, &write).unwrap();
    let text = &written.text;
    if let Ok(dir) = std::env::var("SHADEWIRE_WRITE_VT_MTLX") {
        std::fs::write(std::path::Path::new(&dir).join("vt_writer.mtlx"), text).unwrap();
    }
    for nodedef in ["ND_unreal_vt_RVT_Env", "ND_unreal_vt_RVT_Height"] {
        assert_eq!(text.matches(&format!(r#"<nodedef name="{nodedef}""#)).count(), 1, "{text}");
        assert!(text.contains(&format!(r#"nodedef="{nodedef}">"#)), "{text}");
    }
    assert!(!text.contains("rvt_"), "{text}");
    let resolver = Default::default();
    assert_eq!(
        shadewire_mtlx::implemented_nodedefs(text, None, &resolver).unwrap(),
        ["ND_unreal_vt_RVT_Env", "ND_unreal_vt_RVT_Height"]
    );
    let material = shadewire_mtlx::to_ir(text, None, None, &options, &resolver).unwrap();
    assert_same_evaluation(&ir.dag, &material.dag, text);
    for function in &ir.functions {
        let nodedef = &function.signature.as_ref().unwrap().origin;
        let back = shadewire_mtlx::function_ir(text, None, nodedef, &options, &resolver).unwrap();
        assert_same_material(function, &back.dag, text);
    }
}

#[test]
fn writes_are_checked_and_a_material_without_an_output_writes_nothing() {
    let options = IrOptions::default();
    let mut context = landscape_context();
    context
        .writes
        .push(VirtualTextureWrite { asset: "RVT_Env".into(), material_type: "BaseColor_Normal_Specular".into() });
    let ir = to_ir_with(&landscape_writer(), None, &options, Extras::default(), Some(&context)).unwrap();
    assert_eq!(ir.functions.len(), 2, "a texture written twice is one function");
    // One of the same name in another folder is another texture.
    let mut other = context.clone();
    other.writes.push(VirtualTextureWrite {
        asset: "/Game/Other/RVT_Env.RVT_Env".into(),
        material_type: "BaseColor_Normal_Specular".into(),
    });
    let ir = to_ir_with(&landscape_writer(), None, &options, Extras::default(), Some(&other)).unwrap();
    let names: Vec<&str> = ir.functions.iter().map(|f| f.signature.as_ref().unwrap().name.as_str()).collect();
    assert_eq!(names, ["unreal_vt_RVT_Env", "unreal_vt_RVT_Height", "unreal_vt_Other_RVT_Env"]);
    context.writes.push(VirtualTextureWrite { asset: "RVT_Env".into(), material_type: "WorldHeight".into() });
    let error = to_ir_with(&landscape_writer(), None, &options, Extras::default(), Some(&context)).unwrap_err();
    assert!(error.to_string().contains("two material types"), "{error}");

    let plain = document(vec![constant3("Shown", [0.9, 0.9, 0.9])], &[("BaseColor", "Shown", 0, Some(RGB))]);
    let ir = to_ir_with(&plain, None, &options, Extras::default(), Some(&landscape_context())).unwrap();
    assert!(ir.functions.is_empty());
    assert!(ir.warnings.iter().any(|w| w.contains("no Runtime Virtual Texture Output")), "{:?}", ir.warnings);
}

#[test]
fn the_landscape_transform_is_read_from_the_layer_export() {
    let json = r#"{ "format": "shadewire-unreal-landscape", "location": [-1000, 500, 20], "rotation": [0, 0, 0],
                   "scale": [200, 100, 50], "extent": [0, 0, 63, 63], "size": [64, 64], "layers": [] }"#;
    let t = LandscapeTransform::parse(json).unwrap();
    assert_eq!(t, LandscapeTransform { location: [-1000.0, 500.0, 20.0], quad_size: [200.0, 100.0] });
    let rotated = json.replace(r#""rotation": [0, 0, 0]"#, r#""rotation": [0, 90, 0]"#);
    assert!(LandscapeTransform::parse(&rotated).unwrap_err().to_string().contains("rotated"));
}
