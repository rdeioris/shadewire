//! The writer's acceptance: every material `to_ir` reads survives `from_ir` and a second `to_ir`.

mod common;
use common::{assert_same_evaluation, assert_same_material, assert_same_material_but_texture_colorspaces, roundtrip};
use shadewire_mtlx::WriteOptions;
use shadewire_nodes::IrOptions;
use std::path::{Path, PathBuf};

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/materialx/resources/Materials/Examples")
}

/// Every example that `to_ir` accepts, under both model lists and both writer modes.
#[test]
fn every_readable_example_survives_a_round_trip() {
    let mut count = 0;
    for folder in ["StandardSurface", "OpenPbr", "GltfPbr"] {
        let mut files: Vec<_> =
            std::fs::read_dir(examples().join(folder)).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        for file in files.into_iter().filter(|f| f.extension().is_some_and(|e| e == "mtlx")) {
            let text = std::fs::read_to_string(&file).unwrap();
            let location = file.to_str().unwrap();
            for options in [IrOptions::default(), IrOptions::with_models(&["surface", "surface_unlit"])] {
                let Ok(names) = shadewire_mtlx::material_names(&text, Some(location), &Default::default()) else {
                    continue;
                };
                for material in names {
                    if shadewire_mtlx::to_ir(&text, Some(location), Some(&material), &options, &Default::default())
                        .is_err()
                    {
                        continue; // allow-listed in examples.rs; the writer needs a dag to write
                    }
                    for inline in [false, true] {
                        let write = WriteOptions { inline, name: material.clone(), ..WriteOptions::default() };
                        let (a, written, b) =
                            common::roundtrip_material(&text, Some(location), Some(&material), &options, &write);
                        match location.contains("hextiled") {
                            true => assert_same_material_but_texture_colorspaces(&a, &b, &written),
                            false => assert_same_material(&a, &b, &written),
                        }
                        count += 1;
                    }
                }
            }
        }
    }
    assert!(count >= 200, "{count} round trips");
}

#[test]
fn a_hextiled_image_survives_a_round_trip_through_shadewire_nodes() {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/oracle/materials/hextile_grid.mtlx"),
    )
    .unwrap();
    let (a, written, b) = roundtrip(&text, &IrOptions::default(), &WriteOptions::default());
    assert!(written.contains("<shadewire_hextile_coord ") && written.contains("<shadewire_image_grad "), "{written}");
    assert!(
        written.contains(r#"<nodedef name="ND_shadewire_hextile_coord_vector2""#),
        "the declarations are embedded:\n{written}"
    );
    assert!(!written.contains(r#"colorspace="srgb_texture""#), "the blend converts, the samples must not:\n{written}");
    assert_same_material_but_texture_colorspaces(&a, &b, &written);
    let ir = shadewire_mtlx::to_ir(&text, None, None, &IrOptions::default(), &Default::default()).unwrap();
    let w = shadewire_mtlx::from_ir(&ir.dag, &WriteOptions::default()).unwrap();
    assert!(w.warnings.iter().any(|w| w.contains("shadewire_hextile_coord")), "{:?}", w.warnings);
    let bare =
        shadewire_mtlx::from_ir(&ir.dag, &WriteOptions { embed_shadewire_defs: false, ..WriteOptions::default() })
            .unwrap();
    assert!(!bare.text.contains("<nodedef"), "{}", bare.text);
}

/// A copy of the 1.39 PORCELAIN document from shadewire-nodes' closure_tests.rs.
const PORCELAIN: &str = include_str!("fixtures/porcelain.mtlx");
/// The image/uniform document of the writer's pattern tests, with a uniform nodegraph input.
const UNIFORMS_AND_IMAGE: &str = include_str!("fixtures/uniforms_and_image.mtlx");

#[test]
fn closure_trees_and_uniforms_survive_a_round_trip() {
    for (doc, models) in [(PORCELAIN, &["surface", "surface_unlit"][..]), (UNIFORMS_AND_IMAGE, &["surface_unlit"][..])]
    {
        let options = IrOptions::with_models(models);
        for inline in [false, true] {
            let (a, written, b) = roundtrip(doc, &options, &WriteOptions { inline, ..WriteOptions::default() });
            assert_same_material(&a, &b, &written);
        }
    }
}

/// The empty closure is an unconnected closure input: written as none, read back as the same tree.
#[test]
fn a_mix_with_an_unconnected_side_survives_a_round_trip() {
    let text = r#"<materialx version="1.39">
      <conductor_bsdf name="c" type="BSDF" />
      <oren_nayar_diffuse_bsdf name="d" type="BSDF" />
      <mix name="m" type="BSDF">
        <input name="fg" type="BSDF" nodename="c" />
        <input name="mix" type="float" value="0.25" />
      </mix>
      <layer name="l" type="BSDF">
        <input name="top" type="BSDF" nodename="m" />
        <input name="base" type="BSDF" nodename="d" />
      </layer>
      <uniform_edf name="u" type="EDF" />
      <mix name="e" type="EDF">
        <input name="bg" type="EDF" nodename="u" />
        <input name="mix" type="float" value="0.5" />
      </mix>
      <surface name="s" type="surfaceshader">
        <input name="bsdf" type="BSDF" nodename="l" />
        <input name="edf" type="EDF" nodename="e" />
      </surface>
      <surfacematerial name="M" type="material"><input name="surfaceshader" type="surfaceshader" nodename="s" /></surfacematerial>
    </materialx>"#;
    let options = IrOptions::with_models(&["surface"]);
    for inline in [false, true] {
        let (a, written, b) = roundtrip(text, &options, &WriteOptions { inline, ..WriteOptions::default() });
        let dump = a.surface.closure.as_ref().unwrap().dump();
        assert!(dump.contains("empty_bsdf") && dump.contains("empty_edf"), "{dump}");
        assert!(!written.contains("empty"), "{written}");
        assert_same_material(&a, &b, &written);
    }
}

#[test]
fn ui_hints_on_a_shader_value_survive_a_round_trip() {
    let text = r#"<materialx version="1.39">
      <standard_surface name="s" type="surfaceshader">
        <input name="base" type="float" value="0.6" uisoftmin="0.2" uimax="0.9" uifolder="Mine/Sub"/>
      </standard_surface>
      <surfacematerial name="m" type="material">
        <input name="surfaceshader" type="surfaceshader" nodename="s"/>
      </surfacematerial>
    </materialx>"#;
    for inline in [false, true] {
        let (a, written, b) =
            roundtrip(text, &IrOptions::default(), &WriteOptions { inline, ..WriteOptions::default() });
        assert!(a.uniform_ui.contains_key("base"), "{:?}", a.uniform_ui);
        assert_same_material(&a, &b, &written);
    }
}

#[test]
fn a_user_nodedef_compound_is_expanded_with_a_warning() {
    let text = r#"<materialx version="1.39">
      <nodedef name="ND_twice" node="twice"><input name="in" type="float" value="0"/><output name="out" type="float"/></nodedef>
      <nodegraph name="NG_twice" nodedef="ND_twice">
        <multiply name="m" type="float"><input name="in1" type="float" interfacename="in"/><input name="in2" type="float" value="2"/></multiply>
        <output name="out" type="float" nodename="m"/>
      </nodegraph>
      <nodegraph name="g"><twice name="t" type="float"><input name="in" type="float" value="0.25"/></twice><output name="out" type="float" nodename="t"/></nodegraph>
      <surface_unlit name="s" type="surfaceshader"><input name="emission" type="float" nodegraph="g" output="out"/></surface_unlit>
      <surfacematerial name="m" type="material"><input name="surfaceshader" type="surfaceshader" nodename="s"/></surfacematerial>
    </materialx>"#;
    let ir = shadewire_mtlx::to_ir(text, None, None, &IrOptions::default(), &Default::default()).unwrap();
    let written = shadewire_mtlx::from_ir(&ir.dag, &WriteOptions::default()).unwrap();
    assert!(written.text.contains("<multiply"), "{}", written.text);
    assert!(!written.text.contains("<twice"), "{}", written.text);
    assert_eq!(written.warnings, ["compound ND_twice at g/t written expanded: not a library nodedef"]);
}

#[test]
fn a_uniform_on_an_input_with_a_defaultgeomprop_is_reached_through_the_nodegraph() {
    // The reader ignores a value on `normal` (it reads the geometric property): the uniform must stay connected.
    let text = r#"<materialx version="1.39">
      <nodegraph name="g">
        <input name="normal" type="vector3" value="0, 0, 1"/>
        <dot name="d" type="vector3"><input name="in" type="vector3" interfacename="normal"/></dot>
        <output name="out" type="vector3" nodename="d"/>
      </nodegraph>
      <standard_surface name="s" type="surfaceshader">
        <input name="normal" type="vector3" nodegraph="g" output="out"/>
      </standard_surface>
      <surfacematerial name="m" type="material">
        <input name="surfaceshader" type="surfaceshader" nodename="s"/>
      </surfacematerial>
    </materialx>"#;
    for inline in [false, true] {
        let write = WriteOptions { inline, ..WriteOptions::default() };
        let (a, written, b) = roundtrip(text, &IrOptions::default(), &write);
        assert_same_material(&a, &b, &written);
        // The nodegraph input carries the value; the shader's `normal` must not.
        let start = written.find("<standard_surface").unwrap();
        let shader = &written[start..written[start..].find("</standard_surface>").unwrap() + start];
        assert!(!shader.contains(r#"name="normal" type="vector3" value="#), "{written}");
    }
}

#[test]
fn an_optimized_dag_converts_its_colour_textures_once() {
    // The optimizer drops the compounds and keeps the conversion's leaf ops: the image must not convert again.
    let file = examples().join("StandardSurface/standard_surface_brass_tiled.mtlx");
    let text = std::fs::read_to_string(&file).unwrap();
    let location = file.to_str();
    let ir = shadewire_mtlx::to_ir(&text, location, Some("Tiled_Brass"), &IrOptions::default(), &Default::default());
    let a = shadewire::optimize::optimize(&ir.unwrap().dag);
    let written = shadewire_mtlx::from_ir(&a, &WriteOptions::default()).unwrap().text;
    assert!(!written.contains(r#"colorspace="srgb_texture""#), "{written}");
    let b = shadewire_mtlx::to_ir(&written, None, None, &IrOptions::default(), &Default::default())
        .unwrap_or_else(|e| panic!("{e}\n{written}"))
        .dag;
    assert_same_evaluation(&a, &b, &written);
}

/// A material calling a host stub: one call node reading two of its outputs, an input left at its default, a
/// single-output stub read by an op.
const STUBS: &str = r#"<materialx version="1.39">
  <nodedef name="ND_unreal_vt_RVT_Env" node="unreal_vt_RVT_Env" nodegroup="texture2d">
    <input name="position" type="vector3" value="0, 0, 0" />
    <input name="scale" type="float" value="2" />
    <output name="basecolor" type="color3" default="0.5, 0.25, 0.125" />
    <output name="specular" type="float" default="0" />
    <output name="roughness" type="float" default="0.75" />
  </nodedef>
  <nodedef name="ND_probe_float" node="probe"><input name="in" type="float" value="1" /><output name="out" type="float" default="0.5" /></nodedef>
  <nodegraph name="g">
    <position name="p" type="vector3"><input name="space" type="string" value="world"/></position>
    <unreal_vt_RVT_Env name="vt1" type="multioutput">
      <input name="position" type="vector3" nodename="p" />
    </unreal_vt_RVT_Env>
    <probe name="pr" type="float"><input name="in" type="float" nodename="vt1" output="specular" /></probe>
    <multiply name="m" type="float">
      <input name="in1" type="float" nodename="vt1" output="roughness" />
      <input name="in2" type="float" nodename="pr" />
    </multiply>
    <output name="color" type="color3" nodename="vt1" output="basecolor" />
    <output name="rough" type="float" nodename="m" />
  </nodegraph>
  <standard_surface name="s" type="surfaceshader">
    <input name="base_color" type="color3" nodegraph="g" output="color" />
    <input name="specular_roughness" type="float" nodegraph="g" output="rough" />
  </standard_surface>
  <surfacematerial name="mat" type="material"><input name="surfaceshader" type="surfaceshader" nodename="s" /></surfacematerial>
</materialx>"#;

const FUNCTION: &str = r#"<materialx version="1.39">
  <nodedef name="ND_probe" node="probe">
    <input name="position" type="vector3" value="0, 0, 0" />
    <input name="scale" type="float" value="2" />
    <output name="color" type="color3" default="0.25, 0.5, 0.75" />
    <output name="height" type="float" default="0" />
    <output name="again" type="float" default="0" />
  </nodedef>
  <nodegraph name="NG_probe" nodedef="ND_probe">
    <separate3 name="split" type="multioutput"><input name="in" type="vector3" interfacename="position" /></separate3>
    <multiply name="h" type="float">
      <input name="in1" type="float" nodename="split" output="outz" />
      <input name="in2" type="float" interfacename="scale" />
    </multiply>
    <texcoord name="uv" type="vector2" />
    <image name="img" type="color3">
      <input name="file" type="filename" value="probe.png" />
      <input name="texcoord" type="vector2" nodename="uv" />
    </image>
    <output name="color" type="color3" nodename="img" />
    <output name="height" type="float" nodename="h" />
    <output name="again" type="float" nodename="h" />
  </nodegraph>
</materialx>"#;

#[test]
fn a_function_survives_a_round_trip() {
    let read = |text: &str| {
        shadewire_mtlx::function_ir(text, None, "ND_probe", &IrOptions::default(), &Default::default())
            .unwrap_or_else(|e| panic!("{e}\n{text}"))
            .dag
    };
    for optimized in [false, true] {
        let a = read(FUNCTION);
        let a = if optimized { shadewire::optimize::optimize(&a) } else { a };
        let written = shadewire_mtlx::from_ir(&a, &WriteOptions::default()).unwrap();
        let text = &written.text;
        assert!(written.warnings.is_empty(), "{:?}", written.warnings);
        assert_eq!(text.matches(r#"<nodedef name="ND_probe" node="probe">"#).count(), 1, "{text}");
        assert!(text.contains(r#"<nodegraph name="NG_probe" nodedef="ND_probe">"#), "{text}");
        assert!(text.contains(r#"interfacename="position""#), "{text}");
        for output in ["color", "height", "again"] {
            assert_eq!(text.matches(&format!(r#"<output name="{output}""#)).count(), 2, "{output}:\n{text}");
        }
        assert!(!text.contains("surfacematerial"), "{text}");
        assert_eq!(shadewire_mtlx::implemented_nodedefs(text, None, &Default::default()).unwrap(), ["ND_probe"]);
        common::assert_same_material(&a, &read(text), text);
    }
}

#[test]
fn host_stubs_survive_a_round_trip() {
    let options = IrOptions { stubs: shadewire_nodes::Stubs::Host(None), ..IrOptions::default() };
    for optimized in [false, true] {
        let a = shadewire_mtlx::to_ir(STUBS, None, None, &options, &Default::default()).unwrap().dag;
        let a = if optimized { shadewire::optimize::optimize(&a) } else { a };
        let written = shadewire_mtlx::from_ir(&a, &WriteOptions::default()).unwrap().text;
        assert_eq!(written.matches(r#"<nodedef name="ND_unreal_vt_RVT_Env" node="unreal_vt_RVT_Env">"#).count(), 1);
        assert!(written.contains(r#"<output name="roughness" type="float" default="0.75" />"#), "{written}");
        assert_eq!(written.matches("<unreal_vt_RVT_Env ").count(), 1, "one call:\n{written}");
        assert!(
            written.contains(r#"<unreal_vt_RVT_Env name="vt1" type="multioutput" nodedef="ND_unreal_vt_RVT_Env">"#),
            "{written}"
        );
        assert!(written.contains(r#"<input name="scale" type="float" value="2" />"#), "{written}");
        assert!(written.contains(r#"<probe name="pr" type="float" nodedef="ND_probe_float">"#), "{written}");
        let b = shadewire_mtlx::to_ir(&written, None, None, &options, &Default::default())
            .unwrap_or_else(|e| panic!("{e}\n{written}"))
            .dag;
        common::assert_same_material(&a, &b, &written);
        // Refused by default, read back or not.
        assert!(shadewire_mtlx::to_ir(&written, None, None, &IrOptions::default(), &Default::default()).is_err());
    }
}

#[test]
fn a_material_document_ships_its_functions() {
    let function = shadewire_mtlx::function_ir(FUNCTION, None, "ND_probe", &IrOptions::default(), &Default::default())
        .unwrap()
        .dag;
    let material_text = r#"<materialx version="1.39">
  <surface_unlit name="s" type="surfaceshader"><input name="emission" type="float" value="0.5"/></surface_unlit>
  <surfacematerial name="m" type="material"><input name="surfaceshader" type="surfaceshader" nodename="s"/></surfacematerial>
</materialx>"#;
    let material =
        shadewire_mtlx::to_ir(material_text, None, None, &IrOptions::default(), &Default::default()).unwrap().dag;
    let options = WriteOptions { name: "probe".into(), ..WriteOptions::default() };
    let written = shadewire_mtlx::from_ir_with_functions(&material, std::slice::from_ref(&function), &options).unwrap();
    let text = &written.text;
    assert_eq!(text.matches(r#"<nodedef name="ND_probe""#).count(), 1, "{text}");
    assert!(text.contains(r#"<surfacematerial name="probe""#), "{text}");
    assert!(text.contains(r#"nodedef="ND_probe">"#), "{text}");
    assert_eq!(shadewire_mtlx::implemented_nodedefs(text, None, &Default::default()).unwrap(), ["ND_probe"]);
    let back = shadewire_mtlx::to_ir(text, None, None, &IrOptions::default(), &Default::default()).unwrap().dag;
    assert_same_material(&material, &back, text);
    let back = shadewire_mtlx::function_ir(text, None, "ND_probe", &IrOptions::default(), &Default::default());
    assert_same_material(&function, &back.unwrap().dag, text);

    // One implementation per nodedef, and only functions beside the material.
    let twice = [function.clone(), function.clone()];
    assert!(shadewire_mtlx::from_ir_with_functions(&material, &twice, &options).is_err());
    assert!(shadewire_mtlx::from_ir_with_functions(&material, std::slice::from_ref(&material), &options).is_err());
}
