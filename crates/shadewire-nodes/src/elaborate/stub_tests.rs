//! Nodes without implementation: refused by default, host stub calls under `Stubs::Host`.

use shadewire::{Error, NodeKind, Type, Value};

use super::tests::doc;
use crate::library::standard;
use crate::{IrOptions, Stubs, elaborate};

const DEFS: &str = r#"
    <nodedef name="ND_unreal_vt_RVT_Env" node="unreal_vt_RVT_Env" nodegroup="texture2d">
      <input name="position" type="vector3" value="0, 0, 0" />
      <input name="scale" type="float" value="2" />
      <output name="basecolor" type="color3" default="0.5, 0.25, 0.125" />
      <output name="specular" type="float" value="0.5" />
      <output name="roughness" type="float" />
    </nodedef>"#;

/// A standard_surface reading two outputs of one call of the stub at the world position.
fn material(category: &str) -> String {
    format!(
        r#"{DEFS}
        <nodedef name="ND_{category}" node="{category}"><output name="out" type="float"/></nodedef>
        <position name="p" type="vector3"><input name="space" type="string" value="world"/></position>
        <unreal_vt_RVT_Env name="vt1" type="multioutput">
          <input name="position" type="vector3" nodename="p" />
        </unreal_vt_RVT_Env>
        <{category} name="other" type="float"/>
        <standard_surface name="s" type="surfaceshader">
          <input name="base_color" type="color3" nodename="vt1" output="basecolor"/>
          <input name="specular_roughness" type="float" nodename="vt1" output="roughness"/>
          <input name="base" type="float" nodename="other"/>
        </standard_surface>
        <surfacematerial name="m" type="material"><input name="surfaceshader" type="surfaceshader" nodename="s"/></surfacematerial>"#
    )
}

fn compile(category: &str, stubs: Stubs) -> Result<shadewire::Dag, Error> {
    let options = IrOptions { stubs, ..IrOptions::with_models(&["standard_surface"]) };
    elaborate(&doc(&material(category)), &standard(), &options, None)
}

#[test]
fn a_node_without_implementation_is_refused_by_default() {
    let err = compile("probe", Stubs::default()).unwrap_err();
    assert!(matches!(err, Error::MissingLeafImpl { .. }), "{err}");
    let err = compile("probe", Stubs::Host(Some(vec!["probe".into()]))).unwrap_err();
    assert_eq!(err.to_string(), "test.mtlx:11 (vt1): no implementation for ND_unreal_vt_RVT_Env");
}

#[test]
fn under_host_every_output_read_is_a_stub_node_of_one_call() {
    let dag = compile("probe", Stubs::Host(None)).unwrap();
    assert_eq!(dag.stubs.len(), 2);
    let s = dag.stubs.iter().position(|s| s.name == "unreal_vt_RVT_Env").unwrap();
    let vt = &dag.stubs[s];
    assert_eq!(vt.name, "unreal_vt_RVT_Env");
    assert_eq!(vt.origin, "ND_unreal_vt_RVT_Env");
    assert_eq!(vt.inputs, [("position".to_string(), Type::Vector3), ("scale".to_string(), Type::Float)]);
    let outputs: Vec<_> = vt.outputs.iter().map(|(n, t, v)| (n.as_str(), *t, v.clone())).collect();
    assert_eq!(
        outputs,
        [
            ("basecolor", Type::Color3, Value::Color3([0.5, 0.25, 0.125])),
            ("specular", Type::Float, Value::Float(0.5)),
            ("roughness", Type::Float, Value::Float(0.0)),
        ]
    );
    let field = |name: &str| dag.node(dag.surface.fields.iter().find(|f| f.name == name).unwrap().node);
    let NodeKind::Stub { stub, args: color_args, output: 0 } = &field("base_color").kind else {
        panic!("{:?}", field("base_color"))
    };
    assert_eq!(*stub, s);
    let NodeKind::Stub { stub, args: rough_args, output: 2 } = &field("specular_roughness").kind else {
        panic!("{:?}", field("specular_roughness"))
    };
    assert_eq!(*stub, s);
    // The node's inputs are elaborated once: both reads share the arguments, the default included.
    assert_eq!(color_args, rough_args);
    assert!(matches!(dag.node(color_args[0]).kind, NodeKind::Context(_)));
    assert_eq!(dag.node(color_args[1]).kind, NodeKind::Const(Value::Float(2.0)));
    assert!(matches!(&field("base").kind, NodeKind::Stub { stub, output: 0, .. } if *stub == 1 - s));
}

#[test]
fn a_listed_prefix_accepts_only_the_names_it_matches() {
    let listed = || Stubs::Host(Some(vec!["unreal_vt_*".into()]));
    let err = compile("probe", listed()).unwrap_err();
    assert!(matches!(&err, Error::MissingLeafImpl { nodedef, .. } if nodedef == "ND_probe"), "{err}");
    let named = Stubs::Host(Some(vec!["unreal_vt_*".into(), "probe".into()]));
    assert_eq!(compile("probe", named).unwrap().stubs.len(), 2);
}

#[test]
fn a_stub_call_is_one_node_per_output_read() {
    // Towards `max_nodes` a call weighs what its reads do: one node each.
    let dag = compile("probe", Stubs::Host(None)).unwrap();
    let reads = dag.nodes.iter().filter(|n| matches!(n.kind, NodeKind::Stub { .. })).count();
    assert_eq!(reads, 3);
}

#[test]
fn a_stub_needs_value_ports_and_an_identifier_name() {
    let text = r#"<nodedef name="ND_named" node="named">
          <input name="file" type="filename" value="" /><output name="out" type="float" />
        </nodedef>
        <named name="n" type="float"/>
        <standard_surface name="s" type="surfaceshader"><input name="base" type="float" nodename="n"/></standard_surface>
        <surfacematerial name="m" type="material"><input name="surfaceshader" type="surfaceshader" nodename="s"/></surfacematerial>"#;
    let options = IrOptions { stubs: Stubs::Host(None), ..IrOptions::with_models(&["standard_surface"]) };
    let err = elaborate(&doc(text), &standard(), &options, None).unwrap_err();
    assert!(err.to_string().contains("port file of a host stub must be of a value type"), "{err}");
}
