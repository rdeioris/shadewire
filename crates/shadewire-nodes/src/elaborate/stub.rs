//! Nodes whose nodedef has no implementation, under `Stubs::Host`: calls of a host stub (`NodeKind::Stub`), one per
//! output read, sharing the arguments of their node.

use shadewire::stub::valid_stub_name;
use shadewire::{Error, Location, Node as IrNode, NodeId, NodeKind, StubDecl, Value};

use super::{Elaborator, Scope};
use crate::document::{Node, NodeDef, PortDef};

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
        let (stub, args) = match self.stub_calls.get(&key) {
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
                let stub = self.dag.add_stub(decl);
                let mut args = Vec::with_capacity(nd.inputs.len());
                for port in &nd.inputs {
                    args.push(self.input_value(scope, node, nd, &port.name)?);
                }
                self.stub_calls.insert(key, (stub, args.clone()));
                (stub, args)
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
        let kind = NodeKind::Stub { stub, args, output: index };
        Ok(self.dag.add(IrNode { kind, ty, origin: at.path.clone() }))
    }

    /// The nodedef as a stub declaration: every input and output of a value type, outputs with their `default`
    /// (or `value`) or zero.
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
        let mut inputs = Vec::with_capacity(nd.inputs.len());
        for p in &nd.inputs {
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
        Ok(StubDecl { name: nd.node.clone(), inputs, outputs, origin: nd.name.clone() })
    }
}
