//! `to_ir_with_occlusion`: a linked AmbientOcclusion pin, clamped to 0..1 as Unreal reads it, as one more surface
//! field, `occlusion`, through material attributes and their blends too; without the pin, or through `to_ir`, the
//! material is as before.

use serde_json::{Value, json};
use shadewire::interpret::{NoTextures, eval_surface};
use shadewire::testing::assert_same_material;
use shadewire::{ContextRead, Space, TransformKind};
use shadewire_unreal::{IrOptions, to_ir, to_ir_with_occlusion};

fn outputs(n: usize) -> Value {
    Value::Array((0..n).map(|_| json!({ "name": "", "mask": null })).collect())
}

fn constant(name: &str, value: f32) -> Value {
    json!({ "name": name, "class": "MaterialExpressionConstant", "properties": { "R": value },
            "inputs": [], "outputs": outputs(1) })
}

fn input(index: usize, name: &str, from: Option<&str>) -> Value {
    json!({ "index": index, "name": name, "from": from.map(|f| json!([f, 0])), "mask": null })
}

fn make(name: &str, pins: &[(&str, &str)]) -> Value {
    let inputs: Vec<Value> = pins.iter().enumerate().map(|(i, (pin, from))| input(i, pin, Some(from))).collect();
    json!({ "name": name, "class": "MaterialExpressionMakeMaterialAttributes", "properties": {},
            "inputs": inputs, "outputs": outputs(1) })
}

fn blend(name: &str, a: &str, b: &str, alpha: &str) -> Value {
    json!({ "name": name, "class": "MaterialExpressionBlendMaterialAttributes",
            "properties": { "PixelAttributeBlendType": "Blend", "VertexAttributeBlendType": "Blend" },
            "inputs": [input(0, "A", Some(a)), input(1, "B", Some(b)), input(2, "Alpha", Some(alpha))],
            "outputs": outputs(1) })
}

fn document(attributes: bool, expressions: Vec<Value>, pins: &[(&str, &str)]) -> String {
    let pins: Vec<Value> =
        pins.iter().map(|(pin, from)| json!({ "pin": pin, "from": [from, 0], "mask": null })).collect();
    json!({
        "format": "shadewire-unreal-graph", "version": 1, "producer": "test", "substrate": false,
        "materials": [{
            "path": "/Game/Test/M_Test.M_Test", "name": "M_Test", "class": "Material", "parent": null,
            "settings": {
                "MaterialDomain": "MD_Surface", "BlendMode": "BLEND_Opaque", "ShadingModel": "MSM_DefaultLit",
                "TwoSided": false, "bTangentSpaceNormal": true, "bUseMaterialAttributes": attributes,
                "OpacityMaskClipValue": 0.3333, "TranslucencyLightingMode": "TLM_VolumetricNonDirectional",
                "bIsThinSurface": false, "ShadingModels": ["MSM_DefaultLit"]
            },
            "pins": pins, "expressions": expressions
        }],
        "parents": [], "functions": [], "textures": []
    })
    .to_string()
}

struct Zero;
impl shadewire::interpret::ContextSource for Zero {
    fn read(&mut self, read: &ContextRead) -> shadewire::Value {
        shadewire::Value::zero(read.ty())
    }
    fn transform(&mut self, _: TransformKind, _: Space, _: Space, v: [f32; 3]) -> [f32; 3] {
        v
    }
}

fn occlusion(text: &str) -> Option<f32> {
    let ir = to_ir_with_occlusion(text, None, &IrOptions::default()).unwrap();
    assert!(ir.warnings.is_empty(), "{:?}", ir.warnings);
    let fields = eval_surface(&ir.dag, &mut Zero, &NoTextures);
    fields.iter().find(|(n, _)| n == "occlusion").map(|(_, v)| match v {
        shadewire::Value::Float(f) => *f,
        other => panic!("occlusion is {other:?}"),
    })
}

#[test]
fn a_linked_pin_is_the_occlusion_field_clamped_to_one() {
    let half = document(false, vec![constant("AO", 0.3)], &[("AmbientOcclusion", "AO")]);
    assert_eq!(occlusion(&half), Some(0.3));
    let over = document(false, vec![constant("AO", 1000.0)], &[("AmbientOcclusion", "AO")]);
    assert_eq!(occlusion(&over), Some(1.0));
}

#[test]
fn blended_attributes_blend_the_occlusion_with_unreal_default_of_one() {
    // A sets occlusion 0.2, B leaves it at Unreal's 1: a quarter of the way to B is 0.4.
    let text = document(
        true,
        vec![
            constant("AO", 0.2),
            constant("R", 0.5),
            constant("Alpha", 0.25),
            make("A", &[("AmbientOcclusion", "AO")]),
            make("B", &[("Roughness", "R")]),
            blend("Blend", "A", "B", "Alpha"),
        ],
        &[("MaterialAttributes", "Blend")],
    );
    let ao = occlusion(&text).unwrap();
    assert!((ao - 0.4).abs() < 1e-6, "{ao}");
}

#[test]
fn without_the_pin_or_through_to_ir_the_material_is_unchanged() {
    let plain = document(false, vec![constant("R", 0.2)], &[("Roughness", "R")]);
    assert_eq!(occlusion(&plain), None);
    let options = IrOptions::default();
    let a = to_ir(&plain, None, &options).unwrap();
    let b = to_ir_with_occlusion(&plain, None, &options).unwrap();
    assert_same_material(&a.dag, &b.dag, "no AmbientOcclusion pin");

    let with_ao = document(
        false,
        vec![constant("R", 0.2), constant("AO", 0.3)],
        &[("Roughness", "R"), ("AmbientOcclusion", "AO")],
    );
    let old = to_ir(&with_ao, None, &options).unwrap();
    assert!(old.dag.surface.fields.iter().all(|f| f.name != "occlusion"));
    assert_eq!(old.warnings, vec!["Material \"M_Test\": AmbientOcclusion ignored".to_string()]);
}
