//! A nodedef's implementation (`<nodegraph nodedef=...>`) as a function: its inputs `NodeKind::Param` nodes, its
//! outputs the DAG's surface fields, its signature the nodedef's as a stub (`StubDecl`).

use std::collections::HashMap;

use shadewire::{Dag, Error, Location, Node as IrNode, NodeId, NodeKind, StubDecl, SurfaceField};

use super::{Binding, Elaborator, STACK_BYTES, Scope};
use crate::document::{Document, Site};
use crate::library::Library;
use crate::options::IrOptions;

/// The implementation of nodedef `nodedef` (a nodegraph of the document or the library naming it) as a function:
/// `Dag::function` of the nodedef's signature, each output a surface field. Like a stub, every port must be of a
/// value type. Runs on a thread with a large stack, as `elaborate` does.
pub fn elaborate_function(doc: &Document, lib: &Library, options: &IrOptions, nodedef: &str) -> Result<Dag, Error> {
    std::thread::scope(|threads| {
        let builder = std::thread::Builder::new().name("shadewire-elaborate".to_string()).stack_size(STACK_BYTES);
        match builder.spawn_scoped(threads, || function_here(doc, lib, options, nodedef)) {
            Ok(handle) => match handle.join() {
                Ok(result) => result,
                Err(panic) => std::panic::resume_unwind(panic),
            },
            Err(_) => function_here(doc, lib, options, nodedef),
        }
    })
}

fn function_here(doc: &Document, lib: &Library, options: &IrOptions, nodedef: &str) -> Result<Dag, Error> {
    let mut elaborator = Elaborator::new(doc, lib, options, shadewire::FUNCTION_MODEL);
    elaborator.accept(options);
    let top = elaborator.top_scope(&doc.nodes);
    let at = elaborator.at(&top, Site::NONE, nodedef.to_string());
    let nd = elaborator
        .index
        .nodedef(nodedef)
        .ok_or_else(|| Error::BadValue { at: at.clone(), message: format!("no nodedef {nodedef}") })?;
    let at = elaborator.at(&top, Site { line: nd.line, source: None }, nodedef.to_string());
    let graph = elaborator.index.graph_for_nodedef(nodedef).ok_or_else(|| Error::BadValue {
        at: at.clone(),
        message: format!("{nodedef} has no nodegraph implementation"),
    })?;
    let signature = elaborator.stub_decl(nd, &at)?;
    elaborator.dag = Dag::function(signature.clone());
    let mut interface = HashMap::new();
    for (index, (name, ty)) in signature.inputs.iter().enumerate() {
        let origin = format!("{nodedef}/{name}");
        let id = elaborator.dag.add(IrNode { kind: NodeKind::Param(index), ty: *ty, origin });
        interface.insert(name.clone(), Binding::Node(id));
    }
    let scope = Scope {
        id: elaborator.new_scope_id(),
        graph: Some(graph),
        nodes: &graph.nodes,
        interface,
        user: false,
        path: graph.name.clone(),
        file: elaborator.index.graph_file(graph),
    };
    elaborator.inlining.insert(nd.name.clone());
    let mut fields = Vec::with_capacity(signature.outputs.len());
    for (name, ty, _) in &signature.outputs {
        let node = elaborator.graph_output(&scope, Some(name), &at)?;
        let found = elaborator.dag.node(node).ty;
        if found != *ty {
            return Err(Error::TypeMismatch {
                at: elaborator.at(&scope, graph.site(), scope.origin(name)),
                expected: ty.mtlx_name().to_string(),
                found: found.mtlx_name().to_string(),
            });
        }
        fields.push(SurfaceField { name: name.clone(), ty: *ty, node });
    }
    elaborator.dag.surface.fields = fields;
    elaborator.check_node_limit()?;
    elaborator.dag.geomprop_defaults = elaborator.geomprop_defaults.drain().collect();
    Ok(elaborator.dag)
}

impl<'a> Elaborator<'a> {
    /// Starts a function for a front end that lowers its own graph (on `Elaborator::standalone`): the dag becomes
    /// `Dag::function(signature)`, with one `NodeKind::Param` node per input, returned in order, for the front end
    /// to read its inputs from. Call it before adding any node; finish with [`Elaborator::finish_function`].
    pub fn begin_function(&mut self, signature: StubDecl) -> Vec<NodeId> {
        assert!(self.dag.nodes.is_empty(), "begin_function on a dag that has nodes");
        let inputs = signature.inputs.clone();
        let origin = signature.origin.clone();
        self.dag = Dag::function(signature);
        let params = inputs.iter().enumerate();
        params
            .map(|(i, (name, ty))| {
                self.dag.add(IrNode { kind: NodeKind::Param(i), ty: *ty, origin: format!("{origin}/{name}") })
            })
            .collect()
    }

    /// The function [`Elaborator::begin_function`] started, its outputs `outputs` (one node per signature output, in
    /// order, each of the output's type).
    pub fn finish_function(mut self, outputs: &[NodeId]) -> Result<Dag, Error> {
        let Some(signature) = self.dag.signature.clone() else {
            let at = Location { file: None, line: 0, path: String::new(), source: None };
            return Err(Error::BadValue { at, message: "finish_function needs begin_function".to_string() });
        };
        let at = Location { file: None, line: 0, path: signature.origin.clone(), source: None };
        if outputs.len() != signature.outputs.len() {
            let message =
                format!("{} has {} outputs, not {}", signature.origin, signature.outputs.len(), outputs.len());
            return Err(Error::BadValue { at, message });
        }
        let mut fields = Vec::with_capacity(outputs.len());
        for ((name, ty, _), &node) in signature.outputs.iter().zip(outputs) {
            let found = self.dag.node(node).ty;
            if found != *ty {
                return Err(Error::TypeMismatch {
                    at: Location { path: format!("{}/{name}", signature.origin), ..at },
                    expected: ty.mtlx_name().to_string(),
                    found: found.mtlx_name().to_string(),
                });
            }
            fields.push(SurfaceField { name: name.clone(), ty: *ty, node });
        }
        self.dag.surface.fields = fields;
        self.check_node_limit()?;
        self.dag.geomprop_defaults = self.geomprop_defaults.drain().collect();
        Ok(self.dag)
    }
}

/// The nodedefs `doc` implements with nodegraphs (`<nodegraph nodedef=...>`, or `<implementation>` naming a
/// nodegraph), in document order, each once: what a host can compile as functions.
pub fn implemented_nodedefs(doc: &Document) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let named = doc.nodegraphs.iter().filter_map(|g| g.nodedef.as_deref());
    for nodedef in named.chain(doc.graph_implementations.iter().map(|(nd, _)| nd.as_str())) {
        if !out.iter().any(|o| o == nodedef) {
            out.push(nodedef.to_string());
        }
    }
    out
}
