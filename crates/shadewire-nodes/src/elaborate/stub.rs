//! Nodes whose nodedef has no implementation, under `Stubs::Host`: calls of a host stub (`NodeKind::Stub`), one per
//! output read, sharing the arguments of their node.
//!
//! A `filename` input of the nodedef is a texture input (`StubDecl::textures`): the call is given the node's file as
//! a texture, sampled with the string inputs `<input>_uaddressmode`, `<input>_vaddressmode` and
//! `<input>_filtertype` when the nodedef declares them (as an `image` node's), else periodic and linear. An
//! `<implementation>` of the nodedef with inline `sourcecode` is carried to the host as the stub's code.

use shadewire::stub::valid_stub_name;
use shadewire::{
    AddressMode, Error, FilterMode, Location, Node as IrNode, NodeId, NodeKind, StubCode, StubDecl, TextureDesc, Value,
};

use super::{Elaborator, Scope};
use crate::document::{Node, NodeDef, PortDef, PortType};

/// The sampler settings a texture input `<input>` may have, as string inputs `<input><suffix>`.
const SAMPLER_SUFFIXES: [&str; 3] = ["_uaddressmode", "_vaddressmode", "_filtertype"];

impl<'a> Elaborator<'a> {
    /// Output `output` (or the first) of `node` as a stub call: the nodedef becomes a `StubDecl`, the node's inputs
    /// (nodedef defaults where unconnected) its arguments, elaborated once for all the node's outputs.
    pub(crate) fn stub_call(
        &mut self,
        scope: &Scope<'a>,
        node: &'a Node,
        nd: &'a NodeDef,
        output: Option<&str>,
        at: &Location,
    ) -> Result<NodeId, Error> {
        let key = (scope.id, node.name.clone());
        let (stub, args, textures) = match self.stub_calls.get(&key) {
            Some(call) => call.clone(),
            None => {
                let decl = self.stub_decl(nd, at)?;
                if let Some(other) = self.dag.stubs.iter().find(|s| s.name == decl.name && **s != decl) {
                    return Err(Error::BadValue {
                        at: at.clone(),
                        message: format!(
                            "stub {} is declared by {} and {} with different ports",
                            decl.name, other.origin, decl.origin
                        ),
                    });
                }
                let mut args = Vec::with_capacity(decl.inputs.len());
                for (name, _) in &decl.inputs {
                    args.push(self.input_value(scope, node, nd, name)?);
                }
                let mut textures = Vec::with_capacity(decl.textures.len());
                for name in &decl.textures {
                    textures.push(self.stub_texture(scope, node, nd, name, at)?);
                }
                let stub = self.dag.add_stub(decl);
                self.stub_calls.insert(key, (stub, args.clone(), textures.clone()));
                (stub, args, textures)
            }
        };
        let decl = &self.dag.stubs[stub];
        let index = match output {
            None => 0,
            Some(name) => decl.outputs.iter().position(|o| o.0 == name).ok_or_else(|| Error::BadValue {
                at: at.clone(),
                message: format!("{} has no output {name}", nd.name),
            })?,
        };
        let ty = decl.outputs[index].1;
        let kind = NodeKind::Stub { stub, args, output: index, textures };
        Ok(self.dag.add(IrNode { kind, ty, origin: at.path.clone() }))
    }

    /// The nodedef as a stub declaration: inputs of a value type, `filename` inputs as textures (their sampler
    /// settings' string inputs aside), outputs of a value type with their `default` (or `value`) or zero; its
    /// `derivatives`, and its inline source code if an implementation has some.
    pub(crate) fn stub_decl(&self, nd: &NodeDef, at: &Location) -> Result<StubDecl, Error> {
        if !valid_stub_name(&nd.node) {
            return Err(Error::BadValue {
                at: at.clone(),
                message: format!("{}: node name {:?} cannot name a host stub", nd.name, nd.node),
            });
        }
        let port_type = |p: &PortDef| {
            self.value_type(&p.port_type, at).map_err(|_| Error::BadValue {
                at: at.clone(),
                message: format!("{}: port {} of a host stub must be of a value type", nd.name, p.name),
            })
        };
        let textures: Vec<String> =
            nd.inputs.iter().filter(|p| p.port_type == PortType::Filename).map(|p| p.name.clone()).collect();
        let sampler_setting = |p: &PortDef| {
            p.port_type == PortType::String
                && SAMPLER_SUFFIXES.iter().any(|s| p.name.strip_suffix(s).is_some_and(|t| textures.iter().any(|n| n == t)))
        };
        let mut inputs = Vec::with_capacity(nd.inputs.len());
        for p in nd.inputs.iter().filter(|p| p.port_type != PortType::Filename && !sampler_setting(p)) {
            inputs.push((p.name.clone(), port_type(p)?));
        }
        let mut outputs = Vec::with_capacity(nd.outputs.len());
        for p in &nd.outputs {
            let ty = port_type(p)?;
            // A `default` naming a geomprop, or not parsing, reads as zero.
            let value = p.value.as_deref().and_then(|text| Value::parse(ty, text).ok()).unwrap_or(Value::zero(ty));
            outputs.push((p.name.clone(), ty, value));
        }
        if outputs.is_empty() {
            return Err(Error::BadValue { at: at.clone(), message: format!("{} has no output", nd.name) });
        }
        let code = self
            .index
            .source_implementation(&nd.name)
            .map(|s| StubCode { target: s.target.clone(), source: s.source.clone() });
        Ok(StubDecl {
            name: nd.node.clone(),
            inputs,
            outputs,
            origin: nd.name.clone(),
            textures,
            derivatives: nd.derivatives,
            code,
        })
    }

    /// The texture the node gives texture input `name`: its file and colorspace, sampled with its sampler settings.
    fn stub_texture(
        &mut self,
        scope: &Scope<'a>,
        node: &'a Node,
        nd: &'a NodeDef,
        name: &str,
        at: &Location,
    ) -> Result<usize, Error> {
        let file = self.text_input(scope, node, nd, name)?.unwrap_or_default();
        let mut setting = |suffix: &str| -> Result<String, Error> {
            let input = format!("{name}{suffix}");
            if nd.inputs.iter().any(|p| p.name == input) {
                Ok(self.string_input(scope, node, nd, &input)?.unwrap_or_default())
            } else {
                Ok(String::new())
            }
        };
        let bad = |what: &str, text: &str| Error::BadValue { at: at.clone(), message: format!("{name}: unknown {what} {text}") };
        let address = |text: String| match text.as_str() {
            "" => Ok(AddressMode::Periodic),
            t => AddressMode::from_mtlx(t).ok_or_else(|| bad("address mode", t)),
        };
        let address_u = address(setting("_uaddressmode")?)?;
        let address_v = address(setting("_vaddressmode")?)?;
        let filter = match setting("_filtertype")?.as_str() {
            "" => FilterMode::Linear,
            t => FilterMode::from_mtlx(t).ok_or_else(|| bad("filtertype", t))?,
        };
        Ok(self.dag.add_texture(TextureDesc { file: file.text, colorspace: file.colorspace, address_u, address_v, filter }))
    }
}
