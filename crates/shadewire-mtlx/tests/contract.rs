//! The host contract and the opacity entry points over a procedural cutout (perforated metal), a constant-opaque
//! material, a uniform opacity and clear glass: the contract JSON and the opacity module, snapshotted; both entry
//! points validated by naga in the whole module and in the opacity module alone.

use std::path::{Path, PathBuf};

mod common;

use common::compile_mtlx;
use shadewire::reflection::CONTRACT_VERSION;
use shadewire_nodes::IrOptions;
use shadewire_wgsl::validate::{check, check_opacity};
use shadewire_wgsl::{CompileOptions, Compiled};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn compile_with(relative: &str, lower: &IrOptions, options: &CompileOptions) -> Compiled {
    let path = root().join(relative);
    let text = std::fs::read_to_string(&path).unwrap();
    compile_mtlx(&text, Some(&path), None, lower, options).unwrap_or_else(|e| panic!("{relative}: {e}"))
}

/// Authored values as constants, so what they decide folds.
fn compile(relative: &str) -> Compiled {
    let lower = IrOptions { values_as_uniforms: false, ..IrOptions::default() };
    compile_with(relative, &lower, &CompileOptions::default())
}

const PERFORATED: &str = "crates/shadewire-mtlx/tests/fixtures/perforated_metal.mtlx";
const GLASS: &str = "crates/shadewire-mtlx/tests/fixtures/glass.mtlx";
const OPEN_PBR_DEFAULT: &str = "vendor/materialx/resources/Materials/Examples/OpenPbr/open_pbr_default.mtlx";

/// Snapshots the contract and the opacity module, and validates both modules with naga.
fn snapshot(name: &str, out: &Compiled) {
    let opacity = out.opacity_code.as_deref().expect("WGSL writes an opacity module");
    check(&out.code, &out.reflection).unwrap_or_else(|e| panic!("{name}: {e}\n{}", out.code));
    check_opacity(opacity, &out.reflection).unwrap_or_else(|e| panic!("{name}: {e}\n{opacity}"));
    insta::assert_snapshot!(
        format!("{name}_contract"),
        serde_json::to_string_pretty(&out.reflection.contract).unwrap()
    );
    insta::assert_snapshot!(format!("{name}_opacity"), opacity);
}

#[test]
fn perforated_metal_opacity_is_its_procedural_cutout_alone() {
    let out = compile(PERFORATED);
    let c = &out.reflection.contract;
    assert_eq!(c.version, CONTRACT_VERSION);
    assert_eq!((c.model.as_str(), c.struct_name.as_str()), ("open_pbr_surface", "OpenPbrSurface"));
    assert_eq!(c.opacity.kind, "varying");
    assert_eq!(c.opacity.host_functions, ["shadewire_host_texcoord_0"]);
    assert!(!c.transmission);
    // The noise roughness is in the material, not in the opacity.
    assert!(c.host_functions.iter().any(|f| f.name == "shadewire_host_position_object"), "{:?}", c.host_functions);
    let opacity = out.opacity_code.as_deref().unwrap();
    assert!(!opacity.contains("position") && !opacity.contains("noise"), "{opacity}");
    assert!(out.code.contains("fn shadewire_eval_opacity() -> f32"), "{}", out.code);
    snapshot("perforated_metal", &out);
}

#[test]
fn default_open_pbr_is_opaque() {
    let out = compile(OPEN_PBR_DEFAULT);
    let c = &out.reflection.contract;
    assert_eq!((c.opacity.kind, c.opacity.value), ("opaque", Some(1.0)));
    assert_eq!((c.coverage.kind, c.coverage.value), ("opaque", Some(1.0)));
    assert!(c.opacity_module.host_functions.is_empty());
    snapshot("open_pbr_default", &out);
}

#[test]
fn an_authored_value_as_uniform_is_a_uniform_opacity() {
    let out = compile_with(OPEN_PBR_DEFAULT, &IrOptions::default(), &CompileOptions::default());
    let c = &out.reflection.contract;
    assert_eq!((c.opacity.kind, c.opacity.value), ("uniform", None));
    assert_eq!(c.opacity.depends.uniforms, ["geometry_opacity"]);
    let opacity = out.opacity_code.as_deref().unwrap();
    assert!(opacity.contains("shadewire_u.geometry_opacity"), "{opacity}");
    check_opacity(opacity, &out.reflection).unwrap_or_else(|e| panic!("{e}\n{opacity}"));
}

#[test]
fn clear_glass_is_opaque_but_covers_little() {
    let out = compile(GLASS);
    let c = &out.reflection.contract;
    assert!(c.transmission);
    assert_eq!(c.opacity.kind, "opaque");
    assert_eq!(c.coverage.kind, "constant");
    // 1 - 1 × luminance(0.9, 0.95, 1) × (1 - 0.04)
    let luminance = 0.2126 * 0.9 + 0.7152 * 0.95 + 0.0722 * 1.0;
    let want = 1.0 - luminance * 0.96;
    assert!((c.coverage.value.unwrap() - want).abs() < 1e-5, "{:?} vs {want}", c.coverage.value);
    snapshot("glass", &out);
}

#[test]
fn every_library_back_end_writes_both_entry_points() {
    let ir = {
        let path = root().join(PERFORATED);
        let text = std::fs::read_to_string(&path).unwrap();
        shadewire_mtlx::to_ir(&text, path.to_str(), None, &IrOptions::default(), &Default::default()).unwrap()
    };
    let options = CompileOptions::default();
    let outputs = [
        ("glsl", shadewire_glsl::compile(&ir.dag, &ir.source, &options, shadewire_glsl::Version::default()).unwrap()),
        ("hlsl", shadewire_hlsl::compile(&ir.dag, &ir.source, &options).unwrap()),
        ("msl", shadewire_msl::compile(&ir.dag, &ir.source, &options).unwrap()),
    ];
    for (lang, out) in outputs {
        let opacity = out.opacity_code.as_deref().unwrap();
        for text in [&out.code, opacity] {
            assert!(text.contains("shadewire_eval_opacity(") && text.contains("shadewire_eval_coverage("), "{lang}");
        }
        assert!(!opacity.contains("shadewire_eval_surface") && !opacity.contains("noise"), "{lang}: {opacity}");
    }
}
