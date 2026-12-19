//! The IR as a MaterialX document.

pub(crate) mod catalog;
pub(crate) mod elements;
pub(crate) mod emit;
pub(crate) mod names;
pub(crate) mod patterns;
pub(crate) mod plan;
pub(crate) mod reach;
pub(crate) mod readers;
pub(crate) mod shader;
pub(crate) mod shadewire_defs;
pub(crate) mod surface;
pub mod values;
pub(crate) mod xml;

use shadewire::{Dag, Error, StubDecl};
use shadewire_nodes::Index;
use shadewire_nodes::document::empty_document;
use shadewire_nodes::library::standard;

use catalog::is_shadewire_category;
use elements::{Source, input, stub_definition, stub_nodedef};
use names::{Names, sanitize_name};
use patterns::write_patterns;
use plan::plan;
use shadewire_defs::shadewire_declarations;
use surface::write_surface;
use xml::{Element, to_text};

/// How `from_ir` writes a document.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteOptions {
    /// Write every library node expanded into the nodes it was built from, instead of as one node.
    pub inline: bool,
    /// Embed the declarations of Shadewire's own nodedefs in documents that use them.
    pub embed_shadewire_defs: bool,
    /// The material's name; the nodegraph and shader names derive from it.
    pub name: String,
}

impl Default for WriteOptions {
    fn default() -> WriteOptions {
        WriteOptions { inline: false, embed_shadewire_defs: true, name: "material".to_string() }
    }
}

/// A written document, and what it loses or needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    /// The MaterialX 1.39 document.
    pub text: String,
    /// Compounds written expanded, Shadewire nodedefs the document uses.
    pub warnings: Vec<String>,
}

/// The dag as a MaterialX document: the nodegraph `NG_{name}` (when it has any element), the shader level, and
/// the `surfacematerial` `{name}`, `name` the sanitized `options.name`. Library nodes and folded colorspace
/// conversions are written from the dag's compounds, so an optimized dag (which has none) writes as leaf ops.
///
/// A function (`Dag::signature`) is written as its nodedef and the nodegraph implementing it, `NG_{node}`, whose
/// outputs are the nodedef's; `options.name` is not used.
pub fn from_ir(dag: &Dag, options: &WriteOptions) -> Result<Written, Error> {
    from_ir_with_functions(dag, &[], options)
}

/// The parts of a document one dag writes: nodedefs, the elements after them, the Shadewire categories it uses.
struct Parts {
    nodedefs: Vec<Element>,
    body: Vec<Element>,
    used: Vec<String>,
    warnings: Vec<String>,
}

/// [`from_ir`] of a material with nodedefs' implementations (`functions`, each a `Dag::function`) in its document:
/// each function's nodedef and `<nodegraph nodedef=...>` after the material, as [`from_ir`] writes a function
/// alone. A nodedef the material's stubs and a function both declare is written once; declared differently, or
/// implemented twice, it is an error.
pub fn from_ir_with_functions(dag: &Dag, functions: &[Dag], options: &WriteOptions) -> Result<Written, Error> {
    let mut all = vec![match &dag.signature {
        Some(signature) => function_parts(dag, signature, options)?,
        None => material_parts(dag, options)?,
    }];
    for function in functions {
        let Some(signature) = &function.signature else {
            let at = shadewire::Location { file: None, line: 0, path: function.surface.model.clone(), source: None };
            return Err(Error::BadValue { at, message: "only a function is written beside a material".to_string() });
        };
        all.push(function_parts(function, signature, options)?);
    }
    let mut document = Element::new("materialx").attr("version", "1.39");
    let mut taken: Vec<String> = Vec::new();
    let name_of = |e: &Element| e.attrs.iter().find(|(k, _)| k == "name").map(|(_, v)| v.clone()).unwrap_or_default();
    for nodedef in all.iter().flat_map(|p| &p.nodedefs) {
        let name = name_of(nodedef);
        match document.children.iter().find(|e| name_of(e) == name) {
            Some(existing) if existing == nodedef => {}
            Some(_) => {
                let at = shadewire::Location { file: None, line: 0, path: name.clone(), source: None };
                return Err(Error::BadValue { at, message: format!("{name} is declared twice, differently") });
            }
            None => {
                taken.push(name);
                document.push(nodedef.clone());
            }
        }
    }
    let mut used: Vec<String> = Vec::new();
    let mut warnings = Vec::new();
    let mut implemented: Vec<String> = Vec::new();
    for parts in all {
        for mut element in parts.body {
            let nodedef = match element.tag == "nodegraph" {
                true => element.attrs.iter().find(|(k, _)| k == "nodedef").map(|(_, v)| v.clone()),
                false => None,
            };
            if let Some(nodedef) = &nodedef {
                if implemented.contains(nodedef) {
                    let at = shadewire::Location { file: None, line: 0, path: nodedef.clone(), source: None };
                    return Err(Error::BadValue { at, message: format!("{nodedef} is implemented twice") });
                }
                implemented.push(nodedef.clone());
            }
            // Keep every top-level name unique. Nothing refers to a function's nodegraph by name, so it can be
            // renamed; the material's elements refer to each other.
            let name = name_of(&element);
            if taken.contains(&name) {
                if nodedef.is_none() {
                    let at = shadewire::Location { file: None, line: 0, path: name.clone(), source: None };
                    return Err(Error::BadValue { at, message: format!("{name} names two elements") });
                }
                let unique = (2..).map(|i| format!("{name}_{i}")).find(|n| !taken.contains(n)).expect("a free name");
                element = element.attr("name", &unique);
                taken.push(unique);
            } else {
                taken.push(name);
            }
            document.push(element);
        }
        for tag in parts.used {
            if !used.contains(&tag) {
                used.push(tag);
            }
        }
        warnings.extend(parts.warnings);
    }
    if options.embed_shadewire_defs {
        let used: Vec<&str> = used.iter().map(String::as_str).collect();
        document.children.extend(shadewire_declarations(&used));
    }
    Ok(Written { text: to_text(&document), warnings })
}

/// The Shadewire categories among `graph`'s tags, each once.
fn shadewire_categories(graph: &[Element]) -> Vec<String> {
    let mut used: Vec<String> = Vec::new();
    for tag in graph.iter().map(|e| e.tag.as_str()).filter(|tag| is_shadewire_category(tag)) {
        if !used.iter().any(|u| u == tag) {
            used.push(tag.to_string());
        }
    }
    used
}

fn material_parts(dag: &Dag, options: &WriteOptions) -> Result<Parts, Error> {
    let index = Index::new(empty_document(), standard());
    let plan = plan(dag, &index, options.inline);
    let mut names = Names::new();
    let name = sanitize_name(&options.name);
    names.reserve(&name);
    let mut patterns = write_patterns(dag, &plan, &index, options, &mut names)?;
    let shader_name = names.unique(&format!("{name}_shader"));
    let shader_level = write_surface(dag, &index, &mut patterns, &mut names, &name, &shader_name)?;
    write_extra_fields(dag, &index, &mut patterns)?;
    // The host stubs called, as nodedefs without implementation.
    let nodedefs = patterns.stubs_written.iter().flat_map(|s| stub_definition(&dag.stubs[*s])).collect();
    let graph: Vec<Element> = patterns.inputs.iter().chain(&patterns.nodes).chain(&patterns.outputs).cloned().collect();
    let used = shadewire_categories(&graph);
    let mut body = Vec::new();
    if !graph.is_empty() {
        let mut nodegraph = Element::new("nodegraph").attr("name", &patterns.graph_name);
        nodegraph.children = graph;
        body.push(nodegraph);
    }
    body.extend(shader_level);
    let shader = input("surfaceshader", "surfaceshader", &Source::Node { name: shader_name, output: None });
    body.push(Element::new("surfacematerial").attr("name", &name).attr("type", "material").child(shader));
    Ok(Parts { nodedefs, body, used, warnings: patterns.warnings })
}

/// A function as its nodedef (`stub_nodedef`) and the nodegraph implementing it: the nodedef's inputs read by
/// `interfacename`, an output per nodedef output.
fn function_parts(dag: &Dag, signature: &StubDecl, options: &WriteOptions) -> Result<Parts, Error> {
    let index = Index::new(empty_document(), standard());
    let plan = plan(dag, &index, options.inline);
    let mut names = Names::new();
    names.reserve(&signature.origin);
    let mut patterns = write_patterns(dag, &plan, &index, options, &mut names)?;
    let graph_name = names.unique(&format!("NG_{}", signature.name));
    // `reach` names an output after its field unless the name is taken, which `name_params` made every output
    // name: each is renamed, or copied when an earlier output reads the same node.
    let mut renamed: Vec<(String, String)> = Vec::new();
    for field in &dag.surface.fields {
        let patterns::Reach::Output(reached) = patterns.reach(field.node, &field.name, false, dag)? else {
            unreachable!("a reach without a value is an output")
        };
        let named = |e: &Element, name: &str| e.attrs.iter().any(|(k, v)| k == "name" && v == name);
        match renamed.iter().find(|(from, _)| *from == reached) {
            Some((_, first)) => {
                let first = patterns.outputs.iter().find(|e| named(e, first)).expect("the output was written").clone();
                patterns.outputs.push(first.attr("name", &field.name));
            }
            None => {
                let output = patterns.outputs.iter_mut().find(|e| named(e, &reached)).expect("reach wrote it");
                *output = output.clone().attr("name", &field.name);
                renamed.push((reached, field.name.clone()));
            }
        }
    }
    let mut nodedefs: Vec<Element> = patterns.stubs_written.iter().flat_map(|s| stub_definition(&dag.stubs[*s])).collect();
    nodedefs.push(stub_nodedef(signature));
    let graph: Vec<Element> = patterns.nodes.iter().chain(&patterns.outputs).cloned().collect();
    let used = shadewire_categories(&graph);
    let mut nodegraph = Element::new("nodegraph").attr("name", &graph_name).attr("nodedef", &signature.origin);
    nodegraph.children = graph;
    Ok(Parts { nodedefs, body: vec![nodegraph], used, warnings: patterns.warnings })
}

/// The surface fields the shader does not read (`shader::extra_fields`) as nodegraph outputs named after them. A
/// field whose node another output already carries gets its own output from the same source.
fn write_extra_fields(dag: &Dag, index: &Index, patterns: &mut patterns::Patterns<'_>) -> Result<(), Error> {
    for field in shader::extra_fields(dag, index) {
        let reach::Reach::Output(output) = patterns.reach(field.node, &field.name, false, dag)? else { continue };
        if output == field.name {
            continue;
        }
        let Some(existing) = patterns.outputs.iter().find(|e| e.attrs.iter().any(|(k, v)| k == "name" && *v == output))
        else {
            continue;
        };
        let mut copy = existing.clone();
        let own = match patterns.names.reserve(&field.name) {
            true => field.name.clone(),
            false => patterns.names.unique(&format!("{}_out", field.name)),
        };
        copy = copy.attr("name", own);
        patterns.outputs.push(copy);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{WriteOptions, from_ir};
    use crate::{IrOptions, Resolver};

    #[test]
    fn the_material_name_is_sanitized() {
        let text = r#"<materialx version="1.39">
          <surface_unlit name="s" type="surfaceshader"><input name="emission" type="float" value="0.5"/></surface_unlit>
          <surfacematerial name="m" type="material">
            <input name="surfaceshader" type="surfaceshader" nodename="s"/>
          </surfacematerial>
        </materialx>"#;
        let dag = crate::to_ir(text, None, None, &IrOptions::default(), &Resolver::default()).unwrap().dag;
        let written = from_ir(&dag, &WriteOptions { name: "my material/v2".into(), ..WriteOptions::default() });
        let written = written.unwrap().text;
        assert!(written.contains(r#"<surfacematerial name="my_material_v2""#), "{written}");
        assert!(written.contains(r#"name="my_material_v2_shader""#), "{written}");
    }
}
