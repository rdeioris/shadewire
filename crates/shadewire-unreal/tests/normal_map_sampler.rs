//! Unreal unpacks a normal map (a TC_Normalmap texture) whatever the sample node's sampler type says: a material
//! function samples the texture objects it is given with a Color sampler (a landscape material's layer
//! functions, given its Normal texture object parameters), and reads them unpacked. The texture's compression decides.

use serde_json::json;
use shadewire::testing::assert_same_evaluation;
use shadewire_unreal::{IrOptions, MaterialIr, to_ir};

fn normal_from(sampler: &str, compression: &str) -> MaterialIr {
    let texture = "/Game/Test/T_Rock_N.T_Rock_N";
    let document = json!({
        "format": "shadewire-unreal-graph",
        "version": 1,
        "producer": "test",
        "substrate": false,
        "materials": [{
            "path": "/Game/Test/M_Test.M_Test", "name": "M_Test", "class": "Material", "parent": null,
            "settings": {
                "MaterialDomain": "MD_Surface", "BlendMode": "BLEND_Opaque", "ShadingModel": "MSM_DefaultLit",
                "TwoSided": false, "bTangentSpaceNormal": true, "bUseMaterialAttributes": false,
                "OpacityMaskClipValue": 0.3333, "TranslucencyLightingMode": "TLM_VolumetricNonDirectional",
                "bIsThinSurface": false, "ShadingModels": ["MSM_DefaultLit"]
            },
            "pins": [{ "pin": "Normal", "from": ["Sample", 0], "mask": [1, 1, 1, 0] }],
            "expressions": [{
                "name": "Sample", "class": "MaterialExpressionTextureSample",
                "properties": { "Texture": texture, "SamplerType": sampler },
                "inputs": [], "outputs": [{ "name": "RGB", "mask": [1, 1, 1, 0] }]
            }]
        }],
        "parents": [],
        "functions": [],
        "textures": [{
            "path": texture, "name": "T_Rock_N", "class": "Texture2D", "file": "Textures/T_Rock_N.png", "srgb": false,
            "compression": compression, "flip_green": true
        }]
    })
    .to_string();
    to_ir(&document, None, &IrOptions::default()).unwrap()
}

#[test]
fn a_normal_map_is_unpacked_whatever_the_sampler_type() {
    let normal = normal_from("SAMPLERTYPE_Normal", "TC_Normalmap");
    for sampler in ["SAMPLERTYPE_Color", "SAMPLERTYPE_LinearColor", "SAMPLERTYPE_Masks"] {
        assert_same_evaluation(&normal_from(sampler, "TC_Normalmap").dag, &normal.dag, sampler);
    }
}

#[test]
fn another_texture_is_read_as_stored_by_a_color_sampler() {
    let color = normal_from("SAMPLERTYPE_Color", "TC_Default");
    let unpacked = normal_from("SAMPLERTYPE_Color", "TC_Normalmap");
    let result = std::panic::catch_unwind(|| assert_same_evaluation(&color.dag, &unpacked.dag, "TC_Default"));
    assert!(result.is_err(), "a TC_Default texture read like a normal map");
}
