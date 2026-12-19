//! A nodedef's implementation as a function: its signature, its inputs as params, its outputs as fields, and the
//! same values as the implementation inlined into a material.

use shadewire::interpret::{ContextSource, NoTextures, eval_surface};
use shadewire::{ContextRead, Error, NodeKind, Space, TransformKind, Type, Value};

use super::function::{elaborate_function, implemented_nodedefs};
use super::tests::doc;
use crate::library::standard;
use crate::{IrOptions, elaborate};

const PROBE: &str = r#"
    <nodedef name="ND_probe" node="probe">
      <input name="position" type="vector3" value="0, 0, 0" />
      <input name="scale" type="float" value="2" />
      <output name="color" type="color3" default="0.25, 0.5, 0.75" />
      <output name="height" type="float" default="0" />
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
    </nodegraph>"#;

/// The world position and a function's arguments.
struct Call {
    position: [f32; 3],
    args: Vec<Value>,
}

impl ContextSource for Call {
    fn read(&mut self, read: &ContextRead) -> Value {
        match read {
            ContextRead::Position(_) => Value::Vector3(self.position),
            other => Value::zero(other.ty()),
        }
    }

    fn transform(&mut self, _: TransformKind, _: Space, _: Space, v: [f32; 3]) -> [f32; 3] {
        v
    }

    fn param(&mut self, index: usize, _: Type) -> Value {
        self.args[index].clone()
    }
}

#[test]
fn the_implemented_nodedefs_are_listed_once_in_document_order() {
    let body = format!(
        r#"{PROBE}
        <nodedef name="ND_other" node="other"><output name="out" type="float"/></nodedef>
        <nodegraph name="NG_other"><output name="out" type="float"/></nodegraph>
        <implementation name="IM_other" nodedef="ND_other" nodegraph="NG_other"/>
        <nodegraph name="NG_probe_again" nodedef="ND_probe"><output name="color" type="color3"/></nodegraph>"#
    );
    assert_eq!(implemented_nodedefs(&doc(&body)), ["ND_probe", "ND_other"]);
}

#[test]
fn an_implementation_is_a_function_of_its_nodedef() {
    let dag = elaborate_function(&doc(PROBE), standard(), &IrOptions::default(), "ND_probe").unwrap();
    let signature = dag.signature.as_ref().unwrap();
    assert_eq!((signature.name.as_str(), signature.origin.as_str()), ("probe", "ND_probe"));
    assert_eq!(signature.inputs, [("position".to_string(), Type::Vector3), ("scale".to_string(), Type::Float)]);
    assert_eq!(signature.outputs[0], ("color".to_string(), Type::Color3, Value::Color3([0.25, 0.5, 0.75])));
    assert_eq!(dag.surface.model, shadewire::FUNCTION_MODEL);
    let fields: Vec<&str> = dag.surface.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(fields, ["color", "height"]);
    let params: Vec<&NodeKind> =
        dag.nodes.iter().map(|n| &n.kind).filter(|k| matches!(k, NodeKind::Param(_))).collect();
    assert_eq!(params, [&NodeKind::Param(0), &NodeKind::Param(1)]);
    assert_eq!(dag.textures.len(), 1);
    assert!(dag.nodes.iter().all(|n| !matches!(n.kind, NodeKind::Uniform { .. })), "{}", dag.dump());
}

#[test]
fn a_function_gives_what_its_implementation_inlined_gives() {
    let material = format!(
        r#"{PROBE}
        <position name="p" type="vector3"><input name="space" type="string" value="world"/></position>
        <probe name="pr" type="multioutput">
          <input name="position" type="vector3" nodename="p" />
          <input name="scale" type="float" value="3" />
        </probe>
        <surface_unlit name="s" type="surfaceshader"><input name="emission" type="float" nodename="pr" output="height"/></surface_unlit>
        <surfacematerial name="m" type="material"><input name="surfaceshader" type="surfaceshader" nodename="s"/></surfacematerial>"#
    );
    let options = IrOptions { values_as_uniforms: false, ..IrOptions::default() };
    let inlined = elaborate(&doc(&material), standard(), &options, None).unwrap();
    let function = elaborate_function(&doc(PROBE), standard(), &options, "ND_probe").unwrap();
    let position = [1.0, 2.0, 5.0];
    let mut call = Call { position, args: vec![Value::Vector3(position), Value::Float(3.0)] };
    let emission = eval_surface(&inlined, &mut call, &NoTextures).into_iter().find(|(n, _)| n == "emission").unwrap();
    let height = eval_surface(&function, &mut call, &NoTextures).into_iter().find(|(n, _)| n == "height").unwrap();
    assert_eq!(emission.1, Value::Float(15.0));
    assert_eq!(height.1, emission.1);
}

#[test]
fn a_nodedef_needs_a_nodegraph_and_outputs_of_its_types() {
    let at = |e: Error| e.to_string();
    let missing = elaborate_function(&doc(PROBE), standard(), &IrOptions::default(), "ND_nothing").unwrap_err();
    assert!(at(missing).contains("no nodedef ND_nothing"));
    let bare = r#"<nodedef name="ND_bare" node="bare"><output name="out" type="float"/></nodedef>"#;
    let err = elaborate_function(&doc(bare), standard(), &IrOptions::default(), "ND_bare").unwrap_err();
    assert!(at(err).contains("ND_bare has no nodegraph implementation"));
    let wrong = r#"
        <nodedef name="ND_wrong" node="wrong"><output name="out" type="float"/></nodedef>
        <nodegraph name="NG_wrong" nodedef="ND_wrong">
          <constant name="c" type="color3"><input name="value" type="color3" value="1, 1, 1"/></constant>
          <output name="out" type="float" nodename="c"/>
        </nodegraph>"#;
    let err = elaborate_function(&doc(wrong), standard(), &IrOptions::default(), "ND_wrong").unwrap_err();
    assert!(matches!(err, Error::TypeMismatch { .. }), "{err}");
    let closure = r#"<nodedef name="ND_c" node="c"><output name="out" type="BSDF"/></nodedef>
        <nodegraph name="NG_c" nodedef="ND_c"><output name="out" type="BSDF"/></nodegraph>"#;
    let err = elaborate_function(&doc(closure), standard(), &IrOptions::default(), "ND_c").unwrap_err();
    assert!(at(err).contains("must be of a value type"));
}

#[test]
fn a_front_end_builds_a_function_from_its_own_graph() {
    use crate::{Arg, Elaborator, Synthetic};
    let signature = shadewire::StubDecl {
        name: "probe".into(),
        inputs: vec![("position".into(), Type::Vector3)],
        outputs: vec![("height".into(), Type::Float, Value::Float(0.0))],
        origin: "ND_probe".into(),
        ..shadewire::StubDecl::default()
    };
    let options = IrOptions::default();
    let synthetic = Synthetic::new();
    let mut e = Elaborator::standalone(&synthetic, &options);
    let params = e.begin_function(signature.clone());
    assert_eq!(params.len(), 1);
    let z = e
        .instantiate(
            "extract",
            Type::Float,
            &[("in", Arg::Node(params[0])), ("index", Arg::Value(Value::Integer(2)))],
            "z",
        )
        .unwrap();
    let dag = e.finish_function(&[z]).unwrap();
    assert_eq!(dag.signature, Some(signature.clone()));
    assert_eq!(dag.surface.fields[0].name, "height");
    assert_eq!(dag.node(params[0]).kind, NodeKind::Param(0));

    // An output of the wrong type is refused.
    let mut e = Elaborator::standalone(&synthetic, &options);
    let params = e.begin_function(signature);
    assert!(matches!(e.finish_function(&params), Err(Error::TypeMismatch { .. })));
}
