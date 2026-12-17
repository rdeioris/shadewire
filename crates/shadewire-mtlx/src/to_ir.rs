//! The MaterialX front end in one call: text to the IR.

use shadewire::{Error, SourceInfo};

use crate::include::{Resolver, resolve_includes};
use crate::upgrade::{upgrade, upgrade_elements};
use shadewire_nodes::document::build::build;
use shadewire_nodes::elaborate::function::elaborate_function;
use shadewire_nodes::elaborate::{self, elaborate};
use shadewire_nodes::library::standard;
use shadewire_nodes::parse::parse_str;
use shadewire_nodes::version::document_version;
use shadewire_nodes::{FunctionIr, IrOptions, MaterialIr};

/// MaterialX text to the IR: parse, includes, build, upgrade (1.37 on the element tree, before the build), elaborate.
/// Not optimized.
/// `location` names the document (in messages, and as the base `resolver` joins includes to): an OS path, or any
/// string the resolver understands. `resolver` joins and reads each `xi:include`; `Resolver::default()` reads the
/// file system.
pub fn to_ir(
    text: &str,
    location: Option<&str>,
    material: Option<&str>,
    options: &IrOptions,
    resolver: &Resolver,
) -> Result<MaterialIr, Error> {
    let (document, source) = read(text, location, resolver)?;
    let dag = elaborate(&document, standard(), options, material)?;
    Ok(MaterialIr::new(dag, source, Vec::new()))
}

/// The implementation of nodedef `nodedef` (a `<nodegraph nodedef=...>` in `text`, its includes or the standard
/// library) as a function: its parameters the nodedef's inputs (`NodeKind::Param`), its fields the nodedef's
/// outputs, its `dag.signature` the nodedef's, equal to a stub of it (`Stubs::Host`). Not optimized. A host links a
/// stub call to the function by nodedef name; two declarations of one nodedef that differ are not the same
/// function (`StubDecl` equality is the check).
pub fn function_ir(
    text: &str,
    location: Option<&str>,
    nodedef: &str,
    options: &IrOptions,
    resolver: &Resolver,
) -> Result<FunctionIr, Error> {
    let (document, source) = read(text, location, resolver)?;
    let dag = elaborate_function(&document, standard(), options, nodedef)?;
    Ok(FunctionIr::new(dag, source, Vec::new()))
}

/// The nodedefs `text` (with its includes) implements with nodegraphs, in document order: what a host can compile
/// with [`function_ir`].
pub fn implemented_nodedefs(text: &str, location: Option<&str>, resolver: &Resolver) -> Result<Vec<String>, Error> {
    let (document, _) = read(text, location, resolver)?;
    Ok(elaborate::function::implemented_nodedefs(&document))
}

/// Parse, includes, build and upgrade, as `to_ir` does.
fn read(
    text: &str,
    location: Option<&str>,
    resolver: &Resolver,
) -> Result<(shadewire_nodes::Document, SourceInfo), Error> {
    let root = parse_str(text, location)?;
    let mut root = resolve_includes(root, location, resolver)?;
    let (major, minor) = document_version(&root)?;
    upgrade_elements(&mut root, standard());
    let document = upgrade(build(&root, location)?)?;
    Ok((document, SourceInfo { source: "mtlx".to_string(), mtlx_version: format!("{major}.{minor}") }))
}

/// The names of the document's materials (`surfacematerial` nodes), in document order.
pub fn material_names(text: &str, location: Option<&str>, resolver: &Resolver) -> Result<Vec<String>, Error> {
    let root = parse_str(text, location)?;
    let mut root = resolve_includes(root, location, resolver)?;
    upgrade_elements(&mut root, standard());
    let document = build(&root, location)?;
    Ok(document.nodes.iter().filter(|n| n.category == "surfacematerial").map(|n| n.name.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/materialx/resources/Materials/Examples/StandardSurface/standard_surface_default.mtlx"
    );

    #[test]
    fn an_example_lowers_to_a_printable_dag() {
        let text = std::fs::read_to_string(DEFAULT).unwrap();
        let ir = to_ir(&text, Some(DEFAULT), None, &IrOptions::default(), &Resolver::default()).unwrap();
        assert_eq!(ir.dag.surface.model, "standard_surface");
        assert_eq!(ir.source.mtlx_version, "1.39");
        assert!(ir.dag.dump().starts_with("model standard_surface\n"), "{}", ir.dag.dump());
    }

    #[test]
    fn a_model_the_options_refuse_is_no_translation() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/materialx/resources/Materials/Examples/OpenPbr/open_pbr_default.mtlx"
        ))
        .unwrap();
        let options = IrOptions::with_models(&["standard_surface"]);
        let err = to_ir(&text, None, None, &options, &Resolver::default()).unwrap_err();
        assert!(matches!(err, Error::NoTranslation { .. }), "{err}");
    }

    #[test]
    fn material_names_are_listed_in_document_order() {
        let text = r#"<materialx version="1.39">
          <surfacematerial name="b" type="material"/><surfacematerial name="a" type="material"/></materialx>"#;
        assert_eq!(material_names(text, None, &Resolver::default()).unwrap(), ["b", "a"]);
    }

    /// A porcelain glaze over a diffuse and subsurface mix, as 1.38 wrote it: `radius` of the subsurface BSDF is a
    /// vector3.
    #[test]
    fn a_1_38_subsurface_document_upgrades_into_a_closure_tree() {
        let text = r#"<materialx version="1.38">
          <nodegraph name="NG_porcelain">
            <subsurface_bsdf name="node1" type="BSDF">
              <input name="color" type="color3" value="0.75, 0.75, 0.75" />
            </subsurface_bsdf>
            <subsurface_bsdf name="node2" type="BSDF">
              <input name="radius" type="vector3" value="0.3, 0.3, 0.3" />
              <input name="color" type="color3" value="0.75, 0.75, 0.75" />
            </subsurface_bsdf>
            <mix name="node3" type="BSDF">
              <input name="bg" type="BSDF" nodename="node1" />
              <input name="fg" type="BSDF" nodename="node2" />
              <input name="mix" type="float" value="0.35" />
            </mix>
            <oren_nayar_diffuse_bsdf name="node4" type="BSDF">
              <input name="color" type="color3" value="0.9, 0.9, 0.9" />
              <input name="roughness" type="float" value="0.65" />
            </oren_nayar_diffuse_bsdf>
            <mix name="node5" type="BSDF">
              <input name="bg" type="BSDF" nodename="node4" />
              <input name="fg" type="BSDF" nodename="node3" />
              <input name="mix" type="float" value="0.35" />
            </mix>
            <dielectric_bsdf name="node6" type="BSDF">
              <input name="weight" type="float" value="0.35" />
            </dielectric_bsdf>
            <layer name="node7" type="BSDF">
              <input name="top" type="BSDF" nodename="node6" />
              <input name="base" type="BSDF" nodename="node5" />
            </layer>
            <output name="out_bsdf" type="BSDF" nodename="node7" />
          </nodegraph>
          <surface name="SR_porcelain" type="surfaceshader">
            <input name="bsdf" type="BSDF" nodegraph="NG_porcelain" output="out_bsdf" />
          </surface>
          <surfacematerial name="porcelain" type="material">
            <input name="surfaceshader" type="surfaceshader" nodename="SR_porcelain" />
          </surfacematerial>
        </materialx>"#;
        let ir = to_ir(text, None, None, &IrOptions::with_models(&["surface"]), &Resolver::default()).unwrap();
        assert_eq!(ir.dag.surface.model, "surface");
        let closure = ir.dag.surface.closure.as_ref().unwrap();
        let kinds: Vec<&str> = closure
            .nodes
            .iter()
            .filter_map(|n| match n {
                shadewire::ClosureNode::Lobe { kind, .. } => Some(kind.as_str()),
                _ => None,
            })
            .collect();
        assert!(kinds.contains(&"subsurface_bsdf"), "{kinds:?}");
    }

    /// A 1.37 material: a `shaderref` binding a nodegraph output and values, upgraded on the element tree.
    #[test]
    fn a_1_37_material_upgrades_and_lowers() {
        let text = r#"<materialx version="1.37">
          <nodegraph name="NG">
            <constant name="c" type="color3"><parameter name="value" type="color3" value="1, 0.1, 0"/></constant>
            <output name="out" type="color3" nodename="c"/>
          </nodegraph>
          <material name="M">
            <shaderref name="SR" node="standard_surface">
              <bindinput name="base_color" type="color3" nodegraph="NG" output="out"/>
              <bindinput name="specular_roughness" type="float" value="0.6"/>
            </shaderref>
          </material>
        </materialx>"#;
        assert_eq!(material_names(text, None, &Resolver::default()).unwrap(), ["M"]);
        let options = IrOptions::with_models(&["standard_surface"]);
        let ir = to_ir(text, None, None, &options, &Resolver::default()).unwrap();
        assert_eq!(ir.source.mtlx_version, "1.37");
        let dump = ir.dag.dump();
        assert!(dump.contains("1, 0.1, 0"), "{dump}");
        assert!(dump.contains("specular_roughness = 0.6"), "{dump}");
    }

    /// Autodesk's Prism shaders lower through the `adsk` library graphs to the standard_surface inside them.
    #[test]
    fn an_adsk_metal_lowers_to_standard_surface() {
        let text = r#"<materialx version="1.38">
          <adsk:metal name="SR" type="surfaceshader">
            <input name="metal_f0" type="color3" value="0.9, 0.6, 0.2"/>
            <input name="surface_roughness" type="float" value="0.3"/>
          </adsk:metal>
          <surfacematerial name="M" type="material">
            <input name="surfaceshader" type="surfaceshader" nodename="SR"/>
          </surfacematerial>
        </materialx>"#;
        let options = IrOptions::with_models(&["standard_surface"]);
        let ir = to_ir(text, None, None, &options, &Resolver::default()).unwrap();
        assert_eq!(ir.dag.surface.model, "standard_surface");
        let dump = ir.dag.dump();
        assert!(dump.contains("metal_f0 = 0.9, 0.6, 0.2"), "{dump}");
    }

    #[test]
    fn includes_without_a_file_are_an_error() {
        let text = r#"<materialx version="1.39"><xi:include href="other.mtlx"/></materialx>"#;
        let err = to_ir(text, None, None, &IrOptions::default(), &Resolver::default()).unwrap_err();
        assert!(err.to_string().contains("includes need a document location"), "{err}");
    }
}
