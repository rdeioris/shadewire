//! MaterialX 1.37 to 1.38, on the element tree before the document is built.
//!
//! Ported from the 1.37 section of `Document::upgradeVersion` in upstream `MaterialXCore/Version.cpp`. 1.37 has
//! elements 1.38 no longer knows (`material` with `shaderref` and `bindinput`, `parameter`), so this runs on the
//! XML tree, where the typed document has no place for them. The rules, in upstream's order:
//!
//! - `color2` becomes `vector2`, and the `r`/`a` channels downstream of a node reading one become `x`/`y`;
//! - a `material` element becomes a shader node per `shaderref` (its `bindinput`s and `bindparam`s as inputs) and a
//!   `surfacematerial` node of the material's name;
//! - the BSDF nodes take their 1.38 names, a BSDF's `base` input becomes a `layer` node, `dielectric_btdf` gets
//!   `scatter_mode="T"` and `conductor_brdf` its artistic parameters through an `artistic_ior` node;
//! - `atan2` swaps `in1` and `in2`;
//! - a nodegraph node named like an interface input is renamed;
//! - `parameter` becomes `input`, uniform on a nodedef.

use shadewire_nodes::document::port_type::PortType;
use shadewire_nodes::element::Element;
use shadewire_nodes::library::Library;

/// Upgrade `root`, a 1.37 document, to 1.38. `library` resolves the type of a shader a `shaderref` names.
pub fn apply(root: &mut Element, library: &Library) {
    color2(root);
    materials(root, library);
    bsdfs_in(root);
    for child in root.children.iter_mut().filter(|c| c.category == "nodegraph") {
        bsdfs_in(child);
        child.attributes.retain(|(k, _)| k != "version");
        interface_names(child);
    }
    parameters(root, false);
    set_attr(root, "version", "1.38");
}

fn attr<'a>(element: &'a Element, key: &str) -> Option<&'a str> {
    element.attr(key)
}

fn set_attr(element: &mut Element, key: &str, value: &str) {
    match element.attributes.iter_mut().find(|(k, _)| k == key) {
        Some((_, v)) => *v = value.to_string(),
        None => element.attributes.push((key.to_string(), value.to_string())),
    }
}

fn remove_attr(element: &mut Element, key: &str) {
    element.attributes.retain(|(k, _)| k != key);
}

fn new_element(category: &str, attributes: &[(&str, &str)], line: u32) -> Element {
    Element {
        category: category.to_string(),
        attributes: attributes.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        children: Vec::new(),
        line,
    }
}

/// Is `element` a port (an input, output, parameter or binding) rather than a node?
fn is_port(category: &str) -> bool {
    matches!(category, "input" | "output" | "parameter" | "bindinput" | "bindparam" | "bindtoken" | "token")
}

/// A name not yet in `taken`: `name`, else `name2`, `name3`, ... as upstream's `createValidChildName` does.
fn unique_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name}{i}")).find(|n| !taken.iter().any(|t| t == n)).unwrap()
}

fn child_names(scope: &Element) -> Vec<String> {
    scope.children.iter().map(|c| c.name().to_string()).collect()
}

// --------------------------------------------------------------------------------------------- color2

fn replace_channels(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'r' => 'x',
            'a' => 'y',
            c => c,
        })
        .collect()
}

/// `color2` to `vector2` everywhere. A node with a `color2` port also has the channels read from it (the
/// `channels` and `output` of ports connected to it, and its own `channels` input) renamed, as upstream does.
fn color2(scope: &mut Element) {
    let mut remap = Vec::new();
    for child in &mut scope.children {
        if attr(child, "type") == Some("color2") {
            set_attr(child, "type", "vector2");
        }
        if !is_port(&child.category) && child.category != "nodegraph" && child.category != "nodedef" {
            let mut touched = false;
            for port in &mut child.children {
                if attr(port, "type") == Some("color2") {
                    set_attr(port, "type", "vector2");
                    touched = true;
                }
            }
            if touched {
                for port in child.children.iter_mut().filter(|p| p.name() == "channels") {
                    if let Some(value) = attr(port, "value").map(replace_channels) {
                        set_attr(port, "value", &value);
                    }
                }
                remap.push(child.name().to_string());
            }
        } else {
            for port in &mut child.children {
                if attr(port, "type") == Some("color2") {
                    set_attr(port, "type", "vector2");
                }
            }
        }
        if child.category == "nodegraph" {
            color2(child);
        }
    }
    for node in remap {
        for element in &mut scope.children {
            let ports: Vec<&mut Element> =
                if is_port(&element.category) { vec![element] } else { element.children.iter_mut().collect() };
            for port in ports {
                if attr(port, "nodename") != Some(node.as_str()) {
                    continue;
                }
                for key in ["channels", "output"] {
                    if let Some(value) = attr(port, key).map(replace_channels) {
                        set_attr(port, key, &value);
                    }
                }
            }
        }
    }
}

// -------------------------------------------------------------------------------------------- materials

/// The type of the shader node `category` (a document or library nodedef's output), `surfaceshader` when unknown.
fn shader_type(root: &Element, library: &Library, nodedef: Option<&str>, category: &str) -> String {
    let own = root.children.iter().filter(|c| c.category == "nodedef").find(|d| match nodedef {
        Some(name) => d.name() == name,
        None => attr(d, "node") == Some(category),
    });
    if let Some(def) = own {
        let output = def.children.iter().find(|c| c.category == "output").and_then(|o| attr(o, "type"));
        if let Some(t) = output.or(attr(def, "type")) {
            return t.to_string();
        }
    }
    let defs = library.documents.iter().flat_map(|d| d.nodedefs.iter());
    let found = defs
        .filter(|d| match nodedef {
            Some(name) => d.name == name,
            None => d.node == category,
        })
        .find_map(|d| d.outputs.first().map(|o| o.port_type.clone()));
    match found {
        Some(port_type @ (PortType::SurfaceShader | PortType::DisplacementShader)) => port_type.mtlx_name(),
        Some(other) if other.mtlx_name().ends_with("shader") => other.mtlx_name(),
        _ => "surfaceshader".to_string(),
    }
}

/// The category of the shader a `shaderref` names: its `node`, else the node of its `nodedef`.
fn shader_category(root: &Element, library: &Library, shaderref: &Element) -> String {
    if let Some(node) = attr(shaderref, "node") {
        return node.to_string();
    }
    let Some(nodedef) = attr(shaderref, "nodedef") else {
        return String::new();
    };
    let own = root.children.iter().find(|c| c.category == "nodedef" && c.name() == nodedef);
    if let Some(node) = own.and_then(|d| attr(d, "node")) {
        return node.to_string();
    }
    let mut defs = library.documents.iter().flat_map(|d| d.nodedefs.iter());
    defs.find(|d| d.name == nodedef).map(|d| d.node.clone()).unwrap_or_default()
}

/// Each `material` element becomes its shader nodes and a `surfacematerial` node, in its place.
fn materials(root: &mut Element, library: &Library) {
    let mut index = 0;
    while index < root.children.len() {
        if root.children[index].category != "material" {
            index += 1;
            continue;
        }
        let material = root.children.remove(index);
        let mut taken = child_names(root);
        let mut added = Vec::new();
        let mut material_node: Option<Element> = None;
        for shaderref in material.children.iter().filter(|c| c.category == "shaderref") {
            let category = shader_category(root, library, shaderref);
            let shader_type = shader_type(root, library, attr(shaderref, "nodedef"), &category);
            let name = unique_name(shaderref.name(), &taken);
            taken.push(name.clone());
            let mut shader = new_element(&category, &[("name", &name), ("type", &shader_type)], shaderref.line);
            for key in ["nodedef", "target", "version"] {
                if let Some(value) = attr(shaderref, key) {
                    set_attr(&mut shader, key, value);
                }
            }
            for binding in &shaderref.children {
                let category = match binding.category.as_str() {
                    "bindinput" | "bindparam" => "input",
                    "bindtoken" => "token",
                    _ => continue,
                };
                let mut port = binding.clone();
                port.category = category.to_string();
                shader.children.push(port);
            }
            let node = material_node.get_or_insert_with(|| {
                new_element("surfacematerial", &[("name", material.name()), ("type", "material")], material.line)
            });
            if !node.children.iter().any(|c| c.name() == shader_type) {
                node.children.push(new_element(
                    "input",
                    &[("name", &shader_type), ("type", &shader_type), ("nodename", &name)],
                    shaderref.line,
                ));
            }
            added.push(shader);
        }
        if let Some(mut node) = material_node {
            for (key, value) in &material.attributes {
                if attr(&node, key).is_none() {
                    node.attributes.push((key.clone(), value.clone()));
                }
            }
            added.push(node);
        }
        let count = added.len();
        root.children.splice(index..index, added);
        index += count;
    }
}

// ------------------------------------------------------------------------------------------------ bsdfs

/// 1.37 BSDF categories and their 1.38 names; `true` where the BSDF's `base` input becomes a `layer`.
const BSDF_RENAMES: &[(&str, &str, bool)] = &[
    ("dielectric_brdf", "dielectric_bsdf", true),
    ("dielectric_btdf", "dielectric_bsdf", false),
    ("generalized_schlick_brdf", "generalized_schlick_bsdf", true),
    ("conductor_brdf", "conductor_bsdf", false),
    ("sheen_brdf", "sheen_bsdf", true),
    ("diffuse_brdf", "oren_nayar_diffuse_bsdf", false),
    ("burley_diffuse_brdf", "burley_diffuse_bsdf", false),
    ("diffuse_btdf", "translucent_bsdf", false),
    ("subsurface_brdf", "subsurface_bsdf", false),
    ("thin_film_brdf", "thin_film_bsdf", true),
];

/// The node rules of the 1.37 upgrade over the nodes directly in `scope` (the document or a nodegraph).
fn bsdfs_in(scope: &mut Element) {
    let mut added = Vec::new();
    let mut taken = child_names(scope);
    for index in 0..scope.children.len() {
        let node = &mut scope.children[index];
        if is_port(&node.category) || matches!(node.category.as_str(), "nodegraph" | "nodedef") {
            continue;
        }
        let category = node.category.clone();
        if category == "atan2" {
            for port in node.children.iter_mut() {
                match port.name() {
                    "in1" => set_attr(port, "name", "in2"),
                    "in2" => set_attr(port, "name", "in1"),
                    _ => {}
                }
            }
            continue;
        }
        if category == "artistic_ior" {
            for output in node.children.iter_mut().filter(|c| c.category == "output") {
                set_attr(output, "type", "color3");
            }
            continue;
        }
        let Some(&(_, renamed, layered)) = BSDF_RENAMES.iter().find(|(old, _, _)| *old == category) else {
            continue;
        };
        node.category = renamed.to_string();
        if layered {
            let base = node.children.iter().position(|c| c.name() == "base");
            if let Some(base) = base.map(|b| node.children.remove(b))
                && let Some(base_node) = attr(&base, "nodename")
            {
                let name = node.name().to_string();
                let top = unique_name(&format!("{name}__layer_top"), &taken);
                taken.push(top.clone());
                set_attr(node, "name", &top);
                let mut layer = new_element("layer", &[("name", &name), ("type", "BSDF")], node.line);
                layer.children.push(new_element(
                    "input",
                    &[("name", "top"), ("type", "BSDF"), ("nodename", &top)],
                    node.line,
                ));
                layer.children.push(new_element(
                    "input",
                    &[("name", "base"), ("type", "BSDF"), ("nodename", base_node)],
                    node.line,
                ));
                added.push(layer);
            }
        }
        if category == "dielectric_btdf" {
            node.children.retain(|c| c.name() != "interior");
            node.children.push(new_element(
                "input",
                &[("name", "scatter_mode"), ("type", "string"), ("value", "T")],
                node.line,
            ));
        }
        if category == "conductor_brdf" {
            let name = node.name().to_string();
            let artistic_name = unique_name(&format!("{name}__artistic_ior"), &taken);
            taken.push(artistic_name.clone());
            let mut artistic =
                new_element("artistic_ior", &[("name", &artistic_name), ("type", "multioutput")], node.line);
            artistic.children.push(new_element("output", &[("name", "ior"), ("type", "color3")], node.line));
            artistic.children.push(new_element("output", &[("name", "extinction"), ("type", "color3")], node.line));
            let (moved, kept): (Vec<Element>, Vec<Element>) = std::mem::take(&mut node.children)
                .into_iter()
                .partition(|c| matches!(c.name(), "reflectivity" | "edge_color"));
            node.children = kept;
            artistic.children.extend(moved);
            for output in ["ior", "extinction"] {
                node.children.push(new_element(
                    "input",
                    &[("name", output), ("type", "color3"), ("nodename", &artistic_name), ("output", output)],
                    node.line,
                ));
            }
            added.push(artistic);
        }
    }
    scope.children.extend(added);
    artistic_ior_conversions(scope);
}

/// A `vector3` input reading `ior` or `extinction` of an `artistic_ior` node, whose outputs are now `color3`, reads
/// them through a `convert` node.
fn artistic_ior_conversions(scope: &mut Element) {
    let artistic: Vec<String> =
        scope.children.iter().filter(|c| c.category == "artistic_ior").map(|c| c.name().to_string()).collect();
    let mut taken = child_names(scope);
    let mut added = Vec::new();
    for node in &mut scope.children {
        if is_port(&node.category) {
            continue;
        }
        let node_name = node.name().to_string();
        let line = node.line;
        for input in node.children.iter_mut().filter(|c| c.category == "input") {
            let Some(output) = attr(input, "output").map(str::to_string) else {
                continue;
            };
            let Some(source) = attr(input, "nodename").map(str::to_string) else {
                continue;
            };
            if attr(input, "type") != Some("vector3")
                || !(output == "ior" || output == "extinction")
                || !artistic.contains(&source)
            {
                continue;
            }
            let name = unique_name(&format!("{node_name}__convert_{output}"), &taken);
            taken.push(name.clone());
            let mut convert = new_element("convert", &[("name", &name), ("type", "vector3")], line);
            convert.children.push(new_element(
                "input",
                &[("name", "in"), ("type", "color3"), ("nodename", &source), ("output", &output)],
                line,
            ));
            added.push(convert);
            set_attr(input, "nodename", &name);
            remove_attr(input, "output");
        }
    }
    scope.children.extend(added);
}

// ----------------------------------------------------------------------------------------- nodegraphs

/// A node in `graph` named like an interface input one of the graph's nodes reads is renamed, and its readers
/// follow.
fn interface_names(graph: &mut Element) {
    let mut interface: Vec<String> = Vec::new();
    for node in graph.children.iter().filter(|c| !is_port(&c.category)) {
        for port in &node.children {
            if let Some(name) = attr(port, "interfacename")
                && !interface.iter().any(|i| i == name)
            {
                interface.push(name.to_string());
            }
        }
    }
    for name in interface {
        let Some(index) = graph.children.iter().position(|c| !is_port(&c.category) && c.name() == name) else {
            continue;
        };
        let renamed = unique_name(&name, &child_names(graph));
        set_attr(&mut graph.children[index], "name", &renamed);
        for element in &mut graph.children {
            let ports: Vec<&mut Element> =
                if is_port(&element.category) { vec![element] } else { element.children.iter_mut().collect() };
            for port in ports {
                if attr(port, "nodename") == Some(name.as_str()) {
                    set_attr(port, "nodename", &renamed);
                }
            }
        }
    }
}

// ----------------------------------------------------------------------------------------- parameters

/// `parameter` to `input` throughout; uniform on a nodedef.
fn parameters(element: &mut Element, in_nodedef: bool) {
    let is_nodedef = element.category == "nodedef";
    for child in &mut element.children {
        if child.category == "parameter" {
            child.category = "input".to_string();
            if is_nodedef || in_nodedef {
                set_attr(child, "uniform", "true");
            }
        }
        parameters(child, false);
    }
}

#[cfg(test)]
mod tests {
    use super::apply;
    use shadewire_nodes::element::Element;
    use shadewire_nodes::library::standard;
    use shadewire_nodes::parse::parse_str;

    fn upgraded(body: &str) -> Element {
        let mut root = parse_str(&format!(r#"<materialx version="1.37">{body}</materialx>"#), None).unwrap();
        apply(&mut root, standard());
        root
    }

    fn find<'a>(scope: &'a Element, name: &str) -> &'a Element {
        scope.children.iter().find(|c| c.name() == name).unwrap_or_else(|| panic!("no {name} in {scope:?}"))
    }

    #[test]
    fn a_material_becomes_a_shader_node_and_a_surfacematerial() {
        let root = upgraded(
            r#"<material name="M">
                 <shaderref name="SR" node="standard_surface">
                   <bindinput name="base_color" type="color3" value="1,0,1"/>
                   <bindinput name="coat" type="float" value="0.75"/>
                 </shaderref>
               </material>"#,
        );
        assert_eq!(root.attr("version"), Some("1.38"));
        let names: Vec<&str> = root.children.iter().map(|c| c.name()).collect();
        assert_eq!(names, ["SR", "M"]);
        let shader = find(&root, "SR");
        assert_eq!(shader.category, "standard_surface");
        assert_eq!(shader.attr("type"), Some("surfaceshader"));
        assert_eq!(shader.children.len(), 2);
        assert!(shader.children.iter().all(|c| c.category == "input"));
        let material = find(&root, "M");
        assert_eq!(material.category, "surfacematerial");
        let input = &material.children[0];
        assert_eq!((input.name(), input.attr("nodename")), ("surfaceshader", Some("SR")));
    }

    #[test]
    fn a_shaderref_named_like_a_document_element_takes_a_fresh_name() {
        let root = upgraded(
            r#"<nodegraph name="SR"/>
               <material name="M"><shaderref name="SR" node="standard_surface"/></material>"#,
        );
        assert_eq!(find(&root, "M").children[0].attr("nodename"), Some("SR2"));
        assert_eq!(find(&root, "SR2").category, "standard_surface");
    }

    #[test]
    fn parameters_become_inputs_uniform_on_nodedefs() {
        let root = upgraded(
            r#"<nodedef name="ND_x" node="x"><parameter name="p" type="float"/><output name="out" type="float"/></nodedef>
               <nodegraph name="g"><image name="i" type="color3"><parameter name="file" type="filename"/></image></nodegraph>"#,
        );
        let p = &find(&root, "ND_x").children[0];
        assert_eq!((p.category.as_str(), p.attr("uniform")), ("input", Some("true")));
        let file = &find(find(&root, "g"), "i").children[0];
        assert_eq!((file.category.as_str(), file.attr("uniform")), ("input", None));
    }

    #[test]
    fn color2_becomes_vector2_and_its_channels_follow() {
        let root = upgraded(
            r#"<nodegraph name="g">
                 <constant name="c" type="color2"><input name="value" type="color2" value="0.1, 0.2"/></constant>
                 <swizzle name="s" type="float"><input name="in" type="color2" nodename="c"/><input name="channels" type="string" value="a"/></swizzle>
                 <add name="a" type="float"><input name="in1" type="float" nodename="c" channels="r"/></add>
               </nodegraph>"#,
        );
        let g = find(&root, "g");
        assert_eq!(find(g, "c").attr("type"), Some("vector2"));
        assert_eq!(find(g, "s").children[1].attr("value"), Some("y"));
        assert_eq!(find(g, "a").children[0].attr("channels"), Some("x"));
    }

    #[test]
    fn a_layered_brdf_becomes_a_layer_node() {
        let root = upgraded(
            r#"<nodegraph name="g">
                 <diffuse_brdf name="d" type="BSDF"/>
                 <dielectric_brdf name="s" type="BSDF"><input name="base" type="BSDF" nodename="d"/></dielectric_brdf>
                 <output name="out" type="BSDF" nodename="s"/>
               </nodegraph>"#,
        );
        let g = find(&root, "g");
        assert_eq!(find(g, "d").category, "oren_nayar_diffuse_bsdf");
        let top = find(g, "s__layer_top");
        assert_eq!(top.category, "dielectric_bsdf");
        assert!(top.children.is_empty());
        let layer = find(g, "s");
        assert_eq!(layer.category, "layer");
        let inputs: Vec<(&str, Option<&str>)> = layer.children.iter().map(|c| (c.name(), c.attr("nodename"))).collect();
        assert_eq!(inputs, [("top", Some("s__layer_top")), ("base", Some("d"))]);
    }

    #[test]
    fn a_conductor_brdf_reads_an_artistic_ior_node() {
        let root = upgraded(
            r#"<nodegraph name="g">
                 <conductor_brdf name="m" type="BSDF"><input name="reflectivity" type="color3" value="0.9,0.6,0.2"/></conductor_brdf>
               </nodegraph>"#,
        );
        let g = find(&root, "g");
        let m = find(g, "m");
        assert_eq!(m.category, "conductor_bsdf");
        let inputs: Vec<(&str, Option<&str>)> = m.children.iter().map(|c| (c.name(), c.attr("output"))).collect();
        assert_eq!(inputs, [("ior", Some("ior")), ("extinction", Some("extinction"))]);
        let artistic = find(g, "m__artistic_ior");
        assert!(artistic.children.iter().any(|c| c.name() == "reflectivity"));
    }

    #[test]
    fn atan2_swaps_its_inputs() {
        let root = upgraded(
            r#"<atan2 name="a" type="float"><input name="in1" type="float" value="1"/><input name="in2" type="float" value="2"/></atan2>"#,
        );
        let names: Vec<(&str, Option<&str>)> =
            find(&root, "a").children.iter().map(|c| (c.name(), c.attr("value"))).collect();
        assert_eq!(names, [("in2", Some("1")), ("in1", Some("2"))]);
    }

    #[test]
    fn a_node_named_like_an_interface_input_is_renamed() {
        let root = upgraded(
            r#"<nodegraph name="g">
                 <input name="amount" type="float" value="1"/>
                 <constant name="amount" type="float"/>
                 <multiply name="m" type="float"><input name="in1" type="float" interfacename="amount"/><input name="in2" type="float" nodename="amount"/></multiply>
               </nodegraph>"#,
        );
        let g = find(&root, "g");
        let m = find(g, "m");
        assert_eq!(m.children[1].attr("nodename"), Some("amount2"));
        assert_eq!(find(g, "amount2").category, "constant");
    }
}
