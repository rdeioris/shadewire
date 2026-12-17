//! With the landscape's layers (`to_ir_with_layers`), a layer's paint weight is read from its image at texture
//! coordinate 0, texel centres on the landscape's vertices, instead of from a geomprop: a material that needs no
//! host for its weights, as a MaterialX file does.

use serde_json::{Value, json};
use shadewire::interpret::{ContextSource, TextureSource, eval_surface};
use shadewire::{ContextRead, NodeKind, Space, TextureDesc, TransformKind};
use shadewire_unreal::{Extras, IrOptions, LandscapeLayers, to_ir, to_ir_with_layers};

fn outputs(n: usize) -> Value {
    Value::Array((0..n).map(|_| json!({ "name": "", "mask": null })).collect())
}

fn sample(name: &str, layer: &str) -> Value {
    json!({ "name": name, "class": "MaterialExpressionLandscapeLayerSample",
            "properties": { "ParameterName": layer, "PreviewWeight": 1.0 }, "inputs": [], "outputs": outputs(1) })
}

/// A material whose base colour is the weight of `layer`.
fn document(layer: &str) -> String {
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
            "pins": [{ "pin": "BaseColor", "from": ["Weight", 0], "mask": null }],
            "expressions": [sample("Weight", layer)]
        }],
        "parents": [], "functions": [], "textures": []
    })
    .to_string()
}

/// A 5 x 4 texel export whose texel (0, 0) is the landscape vertex (10, 20).
fn layers() -> LandscapeLayers {
    let text = json!({
        "format": "shadewire-unreal-landscape", "version": 1, "landscape": "L",
        "location": [0, 0, 0], "rotation": [0, 0, 0], "scale": [100, 100, 100],
        "extent": [10, 20, 14, 23], "size": [5, 4], "component_quads": 4, "overrides": [],
        "layers": [{ "name": "Grass Layer", "file": "Grass_Layer.png" }, { "name": "Rock", "file": "Rock.png" }]
    });
    LandscapeLayers::parse(&text.to_string(), "layers/").unwrap()
}

/// Texture coordinate 0 as a landscape gives it: Shadewire's `(x, 1 - y)` of the landscape space point.
struct Landscape {
    quads: [f32; 2],
}

impl ContextSource for Landscape {
    fn read(&mut self, read: &ContextRead) -> shadewire::Value {
        match read {
            ContextRead::TexCoord { index: 0, .. } => shadewire::Value::Vector2([self.quads[0], 1.0 - self.quads[1]]),
            other => shadewire::Value::zero(other.ty()),
        }
    }

    fn transform(&mut self, _: TransformKind, _: Space, _: Space, v: [f32; 3]) -> [f32; 3] {
        v
    }
}

/// An image that reads back where it is sampled: u in red, v in green.
struct Uv;

impl TextureSource for Uv {
    fn sample(&self, _: &TextureDesc, uv: [f32; 2]) -> Option<[f32; 4]> {
        Some([uv[0], uv[1], 0.0, 1.0])
    }
}

fn image_files(ir: &shadewire_unreal::MaterialIr) -> Vec<String> {
    ir.dag.textures.iter().map(|t| t.file.clone()).collect()
}

#[test]
fn the_parsed_layers_place_texel_zero_on_the_extents_corner() {
    let l = layers();
    assert_eq!(l.min, [10.0, 20.0]);
    assert_eq!(l.size, [5, 4]);
    assert_eq!(l.files[0], ("Grass Layer".to_string(), "layers/Grass_Layer.png".to_string()));
    let bare = LandscapeLayers::parse(
        &json!({ "format": "shadewire-unreal-landscape", "extent": [0, 0, 1, 1], "size": [2, 2],
                 "layers": [{ "name": "A", "file": "A.png" }] })
        .to_string(),
        "",
    )
    .unwrap();
    assert_eq!(bare.files[0].1, "A.png");
    assert!(
        LandscapeLayers::parse(r#"{"format": "x", "extent": [0,0,0,0], "size": [1,1], "layers": []}"#, "").is_err()
    );
}

#[test]
fn a_weight_is_its_image_at_the_vertexs_texel_centre() {
    let ir =
        to_ir_with_layers(&document("Grass Layer"), None, &IrOptions::default(), Extras::default(), &layers(), None)
            .unwrap();
    assert!(ir.dag.nodes.iter().all(|n| !matches!(n.kind, NodeKind::Context(ContextRead::GeomProp { .. }))));
    assert_eq!(image_files(&ir), ["layers/Grass_Layer.png"]);
    // The vertex (12, 21) is texel column 2, row 1 (rows from the top): u = 2.5 / 5, v = 1 - 1.5 / 4.
    let read = |quads: [f32; 2]| {
        let s = eval_surface(&ir.dag, &mut Landscape { quads }, &Uv);
        let base = s.iter().find(|(n, _)| n == "base_color").unwrap().1.floats();
        base[0]
    };
    assert!((read([12.0, 21.0]) - 0.5).abs() < 1e-5);
    // Half way to the next vertex in x is half way to the next texel centre.
    assert!((read([12.5, 21.0]) - 0.6).abs() < 1e-5);
    // The corner vertex is the first texel's centre.
    assert!((read([10.0, 20.0]) - 0.1).abs() < 1e-5);
}

#[test]
fn rows_run_down_the_landscape_as_down_the_image() {
    // A float image reads its first channel: an image that answers v there shows the rows.
    struct V;
    impl TextureSource for V {
        fn sample(&self, _: &TextureDesc, uv: [f32; 2]) -> Option<[f32; 4]> {
            Some([uv[1], 0.0, 0.0, 1.0])
        }
    }
    let ir =
        to_ir_with_layers(&document("Rock"), None, &IrOptions::default(), Extras::default(), &layers(), None).unwrap();
    let read = |quads: [f32; 2]| {
        let s = eval_surface(&ir.dag, &mut Landscape { quads }, &V);
        s.iter().find(|(n, _)| n == "base_color").unwrap().1.floats()[0]
    };
    assert!((read([12.0, 21.0]) - 0.625).abs() < 1e-5, "{}", read([12.0, 21.0]));
    // The top row (y = min) is the image's top: v = 1 - 0.5 / 4.
    assert!((read([12.0, 20.0]) - 0.875).abs() < 1e-5);
    // The bottom row (y = min + 3) is its bottom: v = 0.5 / 4.
    assert!((read([12.0, 23.0]) - 0.125).abs() < 1e-5);
}

#[test]
fn a_layer_the_export_does_not_list_weighs_nothing() {
    let ir =
        to_ir_with_layers(&document("Snow"), None, &IrOptions::default(), Extras::default(), &layers(), None).unwrap();
    assert!(image_files(&ir).is_empty());
    assert!(ir.warnings.iter().any(|w| w.contains("no paint layer \"Snow\"")), "{:?}", ir.warnings);
}

#[test]
fn without_the_layers_a_weight_is_still_its_geomprop() {
    let ir = to_ir(&document("Grass Layer"), None, &IrOptions::default()).unwrap();
    assert!(image_files(&ir).is_empty());
    assert!(ir.dag.nodes.iter().any(|n| matches!(
        &n.kind,
        NodeKind::Context(ContextRead::GeomProp { name, .. }) if name == "landscape_layer_Grass_Layer"
    )));
}

#[test]
fn the_materialx_reads_the_images_and_no_geomprop() {
    let options = IrOptions { models: vec!["open_pbr_surface".to_string()], ..IrOptions::default() };
    let ir = to_ir_with_layers(&document("Grass Layer"), None, &options, Extras::default(), &layers(), None).unwrap();
    let written = shadewire_mtlx::from_ir(&ir.dag, &shadewire_mtlx::WriteOptions::default()).unwrap().text;
    assert!(written.contains(r#"value="layers/Grass_Layer.png""#), "{written}");
    assert!(!written.contains("geompropvalue"), "{written}");
}
